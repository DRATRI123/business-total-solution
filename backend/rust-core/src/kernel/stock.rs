//! The only writer of stock. Balances are a projection of the immutable movement log plus
//! active reservations. Balance rows are locked in (variant, id) order to avoid deadlocks;
//! an operation touching several variants should go through one call or sort by variant.
use businessos_contracts::inventory::MovementKind;
use businessos_domain::{
    batch::{BatchStock, allocate_fefo},
    gst::round2,
};
use chrono::NaiveDate;
use rust_decimal::{Decimal, RoundingStrategy};
use uuid::Uuid;

use super::ledger::{Account, Entry, credit, debit, post};
use crate::{
    auth::Session,
    db::Tx,
    error::{ApiError, ApiResult},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct StockKey {
    pub warehouse_id: Uuid,
    pub variant_id: Uuid,
    pub batch_id: Option<Uuid>,
}

/// The document a movement belongs to.
#[derive(Clone, Copy)]
pub struct Source<'a> {
    pub kind: MovementKind,
    pub ref_type: &'a str,
    pub ref_id: Uuid,
    pub reason: Option<&'a str>,
}

#[derive(Debug, Clone)]
pub struct Issued {
    pub batch_id: Option<Uuid>,
    pub quantity: Decimal,
    /// Average cost at the time of issue, for cost of goods sold.
    pub unit_cost: Decimal,
}

#[derive(sqlx::FromRow)]
struct Balance {
    id: Uuid,
    variant_id: Uuid,
    batch_id: Option<Uuid>,
    expiry_date: Option<NaiveDate>,
    on_hand: Decimal,
    reserved: Decimal,
    avg_cost: Decimal,
}

fn insufficient(name: &str, short: Decimal) -> ApiError {
    ApiError::conflict("INSUFFICIENT_STOCK", format!("{name}: short by {}", short.normalize()))
}

async fn variant_name(tx: &mut Tx, id: Uuid) -> ApiResult<String> {
    sqlx::query_scalar(
        "SELECT trim(p.name || ' ' || v.name) FROM product_variants v
         JOIN products p ON p.organization_id = v.organization_id AND p.id = v.product_id WHERE v.id = $1",
    )
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(ApiError::NotFound("variant"))
}

async fn lock_row(tx: &mut Tx, s: &Session, k: StockKey) -> ApiResult<Balance> {
    sqlx::query(
        "INSERT INTO stock_balances (id, organization_id, warehouse_id, variant_id, batch_id) VALUES ($1,$2,$3,$4,$5)
         ON CONFLICT (organization_id, warehouse_id, variant_id, batch_id) DO NOTHING",
    )
    .bind(Uuid::now_v7())
    .bind(s.org_id)
    .bind(k.warehouse_id)
    .bind(k.variant_id)
    .bind(k.batch_id)
    .execute(&mut **tx)
    .await?;
    Ok(sqlx::query_as(
        "SELECT b.id, b.variant_id, b.batch_id, NULL::date AS expiry_date, b.on_hand, b.reserved, b.avg_cost
         FROM stock_balances b WHERE b.warehouse_id = $1 AND b.variant_id = $2 AND b.batch_id IS NOT DISTINCT FROM $3 FOR UPDATE",
    )
    .bind(k.warehouse_id)
    .bind(k.variant_id)
    .bind(k.batch_id)
    .fetch_one(&mut **tx)
    .await?)
}

/// Locks every balance row of the given variants in one warehouse.
async fn lock_variants(tx: &mut Tx, warehouse: Uuid, variants: &[Uuid]) -> ApiResult<Vec<Balance>> {
    Ok(sqlx::query_as(
        "SELECT s.id, s.variant_id, s.batch_id, b.expiry_date, s.on_hand, s.reserved, s.avg_cost
         FROM stock_balances s LEFT JOIN batches b ON b.organization_id = s.organization_id AND b.id = s.batch_id
         WHERE s.warehouse_id = $1 AND s.variant_id = ANY($2) ORDER BY s.variant_id, s.id FOR UPDATE OF s",
    )
    .bind(warehouse)
    .bind(variants)
    .fetch_all(&mut **tx)
    .await?)
}

#[allow(clippy::too_many_arguments)]
async fn write(
    tx: &mut Tx,
    s: &Session,
    k: StockKey,
    row: Uuid,
    quantity: Decimal,
    release: Decimal,
    cost: Decimal,
    new_avg: Decimal,
    src: Source<'_>,
) -> ApiResult<()> {
    sqlx::query("UPDATE stock_balances SET on_hand = on_hand + $2, reserved = reserved - $3, avg_cost = $4 WHERE id = $1")
        .bind(row)
        .bind(quantity)
        .bind(release)
        .bind(new_avg)
        .execute(&mut **tx)
        .await?;
    sqlx::query(
        "INSERT INTO stock_movements (id, organization_id, warehouse_id, variant_id, batch_id, quantity, kind, unit_cost, ref_type, ref_id, reason, created_by)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12)",
    )
    .bind(Uuid::now_v7())
    .bind(s.org_id)
    .bind(k.warehouse_id)
    .bind(k.variant_id)
    .bind(k.batch_id)
    .bind(quantity)
    .bind(src.kind.as_str())
    .bind(cost)
    .bind(src.ref_type)
    .bind(src.ref_id)
    .bind(src.reason)
    .bind(s.user_id)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Adds stock and folds `unit_cost` into the weighted average.
///
/// Goods sold before they were received (offline bills) left at a guessed cost. The return value is what they
/// really cost beyond that guess: sum it per document and pass it to [`post_shortfall_cost`].
#[must_use = "post it with post_shortfall_cost"]
pub async fn receive(
    tx: &mut Tx,
    s: &Session,
    k: StockKey,
    qty: Decimal,
    unit_cost: Decimal,
    src: Source<'_>,
) -> ApiResult<Decimal> {
    if qty <= Decimal::ZERO || qty.normalize().scale() > 3 {
        return Err(ApiError::invalid("quantity must be positive with at most 3 decimals"));
    }
    let b = lock_row(tx, s, k).await?;
    let avg = if b.on_hand <= Decimal::ZERO {
        unit_cost
    } else {
        ((b.on_hand * b.avg_cost + qty * unit_cost) / (b.on_hand + qty))
            .round_dp_with_strategy(4, RoundingStrategy::MidpointAwayFromZero)
    };
    write(tx, s, k, b.id, qty, Decimal::ZERO, unit_cost, avg, src).await?;
    Ok(if b.on_hand < Decimal::ZERO {
        round2(b.on_hand * b.avg_cost + qty * unit_cost - (b.on_hand + qty) * avg)
    } else {
        Decimal::ZERO
    })
}

/// Moves the missing cost of goods that were sold before they arrived from inventory to cost of goods.
pub async fn post_shortfall_cost(
    tx: &mut Tx,
    s: &Session,
    date: NaiveDate,
    document: (Uuid, &str),
    amount: Decimal,
) -> ApiResult<()> {
    let entry = Entry {
        date,
        ref_type: "shortfall_cost",
        ref_id: document.0,
        narration: format!("Cost of goods sold before they were received, {}", document.1),
        lines: vec![debit(Account::CostOfGoods, amount), credit(Account::Inventory, amount)],
    };
    post(tx, s, entry).await
}

/// Removes unreserved stock from one specific balance (transfers, write-offs).
pub async fn issue(
    tx: &mut Tx,
    s: &Session,
    k: StockKey,
    qty: Decimal,
    src: Source<'_>,
) -> ApiResult<Issued> {
    if qty <= Decimal::ZERO || qty.normalize().scale() > 3 {
        return Err(ApiError::invalid("quantity must be positive with at most 3 decimals"));
    }
    let b = lock_row(tx, s, k).await?;
    let available = b.on_hand - b.reserved;
    if available < qty {
        return Err(insufficient(&variant_name(tx, k.variant_id).await?, qty - available));
    }
    write(tx, s, k, b.id, -qty, Decimal::ZERO, b.avg_cost, b.avg_cost, src).await?;
    Ok(Issued { batch_id: k.batch_id, quantity: qty, unit_cost: b.avg_cost })
}

/// Counter sale: takes unreserved stock first-expiry-first-out. `lines` is (variant, quantity);
/// the result has one Vec per line. With `allow_negative` (bills already printed offline) a
/// shortfall drives an unbatched balance negative and is reported in `warnings`.
#[allow(clippy::too_many_arguments)]
pub async fn issue_fefo(
    tx: &mut Tx,
    s: &Session,
    warehouse_id: Uuid,
    lines: &[(Uuid, Decimal)],
    today: NaiveDate,
    allow_negative: bool,
    src: Source<'_>,
    warnings: &mut Vec<String>,
) -> ApiResult<Vec<Vec<Issued>>> {
    let variants: Vec<Uuid> = lines.iter().map(|l| l.0).collect();
    let mut rows = lock_variants(tx, warehouse_id, &variants).await?;
    let mut out = Vec::with_capacity(lines.len());
    for &(variant_id, qty) in lines {
        let mut picked = Vec::new();
        let (allocations, short) = match allocate_fefo(candidates(&rows, variant_id), qty, today) {
            Ok(a) => (a, Decimal::ZERO),
            Err(short) => {
                let name = variant_name(tx, variant_id).await?;
                if !allow_negative {
                    return Err(insufficient(&name, short));
                }
                warnings.push(format!("{name}: sold {} more than was in stock", short.normalize()));
                let have = qty - short;
                let a = if have > Decimal::ZERO {
                    allocate_fefo(candidates(&rows, variant_id), have, today).unwrap_or_default()
                } else {
                    vec![]
                };
                (a, short)
            }
        };
        for a in allocations {
            let k = StockKey { warehouse_id, variant_id, batch_id: a.batch_id };
            let r = rows.iter_mut().find(|r| r.variant_id == variant_id && r.batch_id == a.batch_id);
            let r = r.ok_or_else(|| anyhow::anyhow!("allocated a balance that was not locked"))?;
            r.on_hand -= a.quantity;
            write(tx, s, k, r.id, -a.quantity, Decimal::ZERO, r.avg_cost, r.avg_cost, src).await?;
            picked.push(Issued { batch_id: a.batch_id, quantity: a.quantity, unit_cost: r.avg_cost });
        }
        if short > Decimal::ZERO {
            let k = StockKey { warehouse_id, variant_id, batch_id: None };
            let b = lock_row(tx, s, k).await?;
            write(tx, s, k, b.id, -short, Decimal::ZERO, b.avg_cost, b.avg_cost, src).await?;
            if let Some(r) = rows.iter_mut().find(|r| r.id == b.id) {
                r.on_hand -= short;
            }
            picked.push(Issued { batch_id: None, quantity: short, unit_cost: b.avg_cost });
        }
        out.push(picked);
    }
    Ok(out)
}

fn candidates(rows: &[Balance], variant: Uuid) -> Vec<BatchStock> {
    rows.iter()
        .filter(|r| r.variant_id == variant)
        .map(|r| BatchStock {
            batch_id: r.batch_id,
            expiry_date: r.expiry_date,
            available: r.on_hand - r.reserved,
        })
        .collect()
}

/// Reserves stock for every item of an order (all or nothing), first-expiry-first-out.
pub async fn reserve_order(tx: &mut Tx, s: &Session, order_id: Uuid, today: NaiveDate) -> ApiResult<()> {
    let warehouse_id: Uuid = sqlx::query_scalar("SELECT warehouse_id FROM sales_orders WHERE id = $1")
        .bind(order_id)
        .fetch_one(&mut **tx)
        .await?;
    let items: Vec<(Uuid, Uuid, Decimal)> = sqlx::query_as(
        "SELECT id, variant_id, quantity FROM sales_order_items WHERE order_id = $1 ORDER BY line_no",
    )
    .bind(order_id)
    .fetch_all(&mut **tx)
    .await?;
    let variants: Vec<Uuid> = items.iter().map(|i| i.1).collect();
    let mut rows = lock_variants(tx, warehouse_id, &variants).await?;
    for (item_id, variant_id, qty) in items {
        let allocations = match allocate_fefo(candidates(&rows, variant_id), qty, today) {
            Ok(a) => a,
            Err(short) => return Err(insufficient(&variant_name(tx, variant_id).await?, short)),
        };
        for a in allocations {
            let r = rows.iter_mut().find(|r| r.variant_id == variant_id && r.batch_id == a.batch_id);
            let r = r.ok_or_else(|| anyhow::anyhow!("allocated a balance that was not locked"))?;
            r.reserved += a.quantity;
            sqlx::query("UPDATE stock_balances SET reserved = reserved + $2 WHERE id = $1")
                .bind(r.id)
                .bind(a.quantity)
                .execute(&mut **tx)
                .await?;
            sqlx::query(
                "INSERT INTO stock_reservations (id, organization_id, order_id, order_item_id, warehouse_id, variant_id, batch_id, quantity)
                 VALUES ($1,$2,$3,$4,$5,$6,$7,$8)",
            )
            .bind(Uuid::now_v7())
            .bind(s.org_id)
            .bind(order_id)
            .bind(item_id)
            .bind(warehouse_id)
            .bind(variant_id)
            .bind(a.batch_id)
            .bind(a.quantity)
            .execute(&mut **tx)
            .await?;
        }
    }
    Ok(())
}

#[derive(sqlx::FromRow)]
struct Reservation {
    id: Uuid,
    order_item_id: Uuid,
    warehouse_id: Uuid,
    variant_id: Uuid,
    batch_id: Option<Uuid>,
    quantity: Decimal,
}

async fn active_reservations(tx: &mut Tx, order_id: Uuid) -> ApiResult<Vec<Reservation>> {
    let rows: Vec<Reservation> = sqlx::query_as(
        "SELECT r.id, r.order_item_id, r.warehouse_id, r.variant_id, r.batch_id, r.quantity FROM stock_reservations r
         WHERE r.order_id = $1 AND r.status = 'active' ORDER BY r.variant_id, r.id FOR UPDATE",
    )
    .bind(order_id)
    .fetch_all(&mut **tx)
    .await?;
    if let Some(first) = rows.first() {
        let variants: Vec<Uuid> = rows.iter().map(|r| r.variant_id).collect();
        lock_variants(tx, first.warehouse_id, &variants).await?;
    }
    Ok(rows)
}

/// Gives an order's reserved stock back (cancellation).
pub async fn release_order(tx: &mut Tx, order_id: Uuid) -> ApiResult<()> {
    for r in active_reservations(tx, order_id).await? {
        sqlx::query(
            "UPDATE stock_balances SET reserved = reserved - $4
             WHERE warehouse_id = $1 AND variant_id = $2 AND batch_id IS NOT DISTINCT FROM $3",
        )
        .bind(r.warehouse_id)
        .bind(r.variant_id)
        .bind(r.batch_id)
        .bind(r.quantity)
        .execute(&mut **tx)
        .await?;
        sqlx::query("UPDATE stock_reservations SET status = 'released' WHERE id = $1")
            .bind(r.id)
            .execute(&mut **tx)
            .await?;
    }
    Ok(())
}

/// Turns an order's reservations into stock issues (invoicing). Returns (order item, issue) pairs.
pub async fn consume_order(
    tx: &mut Tx,
    s: &Session,
    order_id: Uuid,
    src: Source<'_>,
) -> ApiResult<Vec<(Uuid, Issued)>> {
    let mut out = Vec::new();
    for r in active_reservations(tx, order_id).await? {
        let k = StockKey { warehouse_id: r.warehouse_id, variant_id: r.variant_id, batch_id: r.batch_id };
        let b = lock_row(tx, s, k).await?;
        // Offline POS sync can have sold reserved goods from under the order.
        if b.on_hand < r.quantity {
            return Err(insufficient(&variant_name(tx, r.variant_id).await?, r.quantity - b.on_hand));
        }
        write(tx, s, k, b.id, -r.quantity, r.quantity, b.avg_cost, b.avg_cost, src).await?;
        sqlx::query("UPDATE stock_reservations SET status = 'consumed' WHERE id = $1")
            .bind(r.id)
            .execute(&mut **tx)
            .await?;
        out.push((
            r.order_item_id,
            Issued { batch_id: r.batch_id, quantity: r.quantity, unit_cost: b.avg_cost },
        ));
    }
    Ok(out)
}
