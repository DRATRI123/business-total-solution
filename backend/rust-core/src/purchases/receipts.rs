use std::collections::HashMap;

use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
};
use businessos_contracts::{
    inventory::MovementKind,
    purchasing::{GoodsReceipt, GoodsReceiptInput},
};
use businessos_domain::gst::{LineAmounts, LineInput, Supply, compute_line};
use rust_decimal::RoundingStrategy;
use serde_json::json;
use sqlx::postgres::PgRow;

use super::active_supplier;
use crate::{
    inventory::lines::{
        COST, MAX_LINES, QUANTITY, load_variants, lock_balances, open_warehouse, resolve_batch, valid_cost,
        valid_quantity, validate_batch,
    },
    kernel::{
        ledger::{Account, credit, debit},
        today,
    },
    organizations::support::{duplicate, from_row, paged},
    prelude::*,
};

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(list_goods_receipts, create_goods_receipt))
}

fn receipt_row(r: PgRow) -> sqlx::Result<GoodsReceipt> {
    from_row!(r => GoodsReceipt {
        id, receipt_no, purchase_order_id, supplier_id, supplier_name, warehouse_id, supplier_invoice_no,
        supplier_invoice_date, taxable_total, cgst_total, sgst_total, igst_total, grand_total, created_at
    })
}

/// `q` matches the receipt number, supplier name or supplier invoice number.
#[utoipa::path(get, path = "/goods-receipts", tag = "purchasing", params(ListQuery),
    responses((status = 200, body = Page<GoodsReceipt>), (status = "4XX", body = ErrorBody)))]
async fn list_goods_receipts(
    State(state): State<AppState>,
    s: Session,
    Query(l): Query<ListQuery>,
) -> ApiResult<Json<Page<GoodsReceipt>>> {
    s.require("purchases.read")?;
    let mut tx = s.tx(&state).await?;
    let pattern = l.pattern();
    let page = paged!(
        tx,
        l,
        "SELECT g.*, p.name AS supplier_name",
        "FROM goods_receipts g JOIN parties p ON p.organization_id = g.organization_id AND p.id = g.supplier_id
         WHERE g.receipt_no ILIKE $1 OR p.name ILIKE $1 OR g.supplier_invoice_no ILIKE $1",
        "ORDER BY g.created_at DESC, g.id DESC LIMIT $2 OFFSET $3",
        [&pattern],
        receipt_row
    );
    Ok(Json(page))
}

fn validate(b: &GoodsReceiptInput) -> ApiResult<()> {
    let mut v = Validator::new();
    v.text("supplier_invoice_no", &b.supplier_invoice_no, 50).check(
        (1..=MAX_LINES).contains(&b.items.len()),
        "items",
        "must have between 1 and 500 entries",
    );
    for (i, l) in b.items.iter().enumerate() {
        let f = format!("items[{i}]");
        v.check(valid_quantity(l.quantity), format!("{f}.quantity"), QUANTITY)
            .check(valid_cost(l.unit_cost), format!("{f}.unit_cost"), COST)
            .check(
                l.purchase_order_item_id.is_some() == b.purchase_order_id.is_some(),
                format!("{f}.purchase_order_item_id"),
                "is required with a purchase order and not allowed without one",
            );
        if let Some(batch) = &l.batch {
            validate_batch(&mut v, &format!("{f}.batch"), batch);
        }
    }
    v.finish()
}

#[derive(sqlx::FromRow)]
struct OrderItem {
    id: Uuid,
    variant_id: Uuid,
    remaining: Decimal,
    gst_rate: Decimal,
}

/// Locks the order and checks the receipt against what is still to come.
async fn match_order(tx: &mut Tx, b: &GoodsReceiptInput, po: Uuid) -> ApiResult<HashMap<Uuid, OrderItem>> {
    let row: Option<(Uuid, Uuid, String)> = sqlx::query_as(
        "SELECT supplier_id, warehouse_id, status FROM purchase_orders WHERE id = $1 FOR UPDATE",
    )
    .bind(po)
    .fetch_optional(&mut **tx)
    .await?;
    let (supplier, warehouse, status) = row.ok_or(ApiError::NotFound("purchase order"))?;
    if status != "ordered" && status != "partially_received" {
        return Err(ApiError::conflict("INVALID_STATE", format!("the purchase order is already {status}")));
    }
    Validator::new()
        .check(supplier == b.supplier_id, "supplier_id", "is not the supplier of the purchase order")
        .check(warehouse == b.warehouse_id, "warehouse_id", "is not the warehouse of the purchase order")
        .finish()?;
    let rows: Vec<OrderItem> = sqlx::query_as(
        "SELECT id, variant_id, quantity - received_qty AS remaining, gst_rate FROM purchase_order_items WHERE purchase_order_id = $1",
    )
    .bind(po)
    .fetch_all(&mut **tx)
    .await?;
    let mut items: HashMap<Uuid, OrderItem> = rows.into_iter().map(|i| (i.id, i)).collect();
    for (i, l) in b.items.iter().enumerate() {
        let item = l.purchase_order_item_id.and_then(|id| items.get_mut(&id));
        let item = item.ok_or(ApiError::NotFound("purchase order item"))?;
        if item.variant_id != l.variant_id {
            return Err(ApiError::field(
                format!("items[{i}].variant_id"),
                "is not the product that was ordered",
            ));
        }
        item.remaining -= l.quantity;
        if item.remaining < Decimal::ZERO {
            return Err(ApiError::field(
                format!("items[{i}].quantity"),
                format!("is {} more than is still on order", -item.remaining.normalize()),
            ));
        }
    }
    Ok(items)
}

/// Receives stock at the billed cost and books the supplier's bill. Needs an `Idempotency-Key`.
#[utoipa::path(post, path = "/goods-receipts", tag = "purchasing", request_body = GoodsReceiptInput,
    params(("Idempotency-Key" = String, Header)),
    responses((status = 201, body = GoodsReceipt), (status = "4XX", body = ErrorBody)))]
async fn create_goods_receipt(
    State(state): State<AppState>,
    s: Session,
    headers: HeaderMap,
    Json(b): Json<GoodsReceiptInput>,
) -> ApiResult<(StatusCode, Json<GoodsReceipt>)> {
    const SCOPE: &str = "goods_receipts.create";
    s.require("purchases.write")?;
    validate(&b)?;
    let key = idempotency::key(&headers, None)?;
    let mut tx = s.tx(&state).await?;
    if let Some(done) = idempotency::replay(&mut tx, &s, SCOPE, &key, &b).await? {
        return Ok((StatusCode::CREATED, Json(done)));
    }
    let date = today(&mut tx).await?;
    if b.supplier_invoice_date > date {
        return Err(ApiError::field("supplier_invoice_date", "cannot be in the future"));
    }
    let ordered = match b.purchase_order_id {
        Some(po) => match_order(&mut tx, &b, po).await?,
        None => HashMap::new(),
    };
    let supplier = active_supplier(&mut tx, b.supplier_id).await?;
    let warehouse = open_warehouse(&mut tx, b.warehouse_id).await?;
    let supply = Supply::from_states(&supplier.state_code, &warehouse.state_code);
    let variants = load_variants(&mut tx, b.items.iter().map(|l| l.variant_id)).await?;

    let mut amounts: Vec<(LineAmounts, Decimal)> = Vec::with_capacity(b.items.len());
    let mut t = LineAmounts::default();
    for (i, l) in b.items.iter().enumerate() {
        let info = &variants[&l.variant_id];
        info.check_batch(l.batch.is_some(), format!("items[{i}].batch"))?;
        let item = l.purchase_order_item_id.and_then(|id| ordered.get(&id));
        let gst_rate = supplier.rate(item.map_or(info.gst_rate, |x| x.gst_rate));
        let a = compute_line(
            &LineInput {
                quantity: l.quantity,
                unit_price: l.unit_cost,
                price_includes_tax: false,
                discount_percent: Decimal::ZERO,
                gst_rate,
            },
            supply,
        )
        .map_err(|e| ApiError::field(format!("items[{i}]"), e.to_string()))?;
        t.taxable += a.taxable;
        t.cgst += a.cgst;
        t.sgst += a.sgst;
        t.igst += a.igst;
        t.total += a.total;
        amounts.push((a, gst_rate));
    }

    // Batches are locked in this order by every document.
    let mut order: Vec<usize> = (0..b.items.len()).collect();
    order.sort_by_key(|&i| (b.items[i].variant_id, b.items[i].batch.as_ref().map(|x| x.batch_no.trim())));
    let mut batch_ids = vec![None; b.items.len()];
    for i in order {
        if let Some(batch) = &b.items[i].batch {
            let field = format!("items[{i}].batch");
            batch_ids[i] = Some(resolve_batch(&mut tx, &s, b.items[i].variant_id, batch, &field).await?);
        }
    }
    let ids: Vec<Uuid> = variants.keys().copied().collect();
    lock_balances(&mut tx, &[b.warehouse_id], &ids).await?;

    let id = Uuid::now_v7();
    let src =
        stock::Source { kind: MovementKind::Purchase, ref_type: "goods_receipt", ref_id: id, reason: None };
    let mut order: Vec<usize> = (0..b.items.len()).collect();
    order.sort_by_key(|&i| (b.items[i].variant_id, batch_ids[i]));
    let mut shortfall = Decimal::ZERO;
    for i in order {
        let l = &b.items[i];
        let k = stock::StockKey {
            warehouse_id: b.warehouse_id,
            variant_id: l.variant_id,
            batch_id: batch_ids[i],
        };
        // Without a GSTIN the GST paid cannot be claimed back, so it is part of the cost.
        let cost = if warehouse.registered {
            l.unit_cost
        } else {
            (amounts[i].0.total / l.quantity)
                .round_dp_with_strategy(4, RoundingStrategy::MidpointAwayFromZero)
        };
        shortfall += stock::receive(&mut tx, &s, k, l.quantity, cost, src).await?;
    }

    let no = numbering::next(&mut tx, s.org_id, "GRN", date).await?;
    let supplier_invoice_no = b.supplier_invoice_no.trim();
    sqlx::query(
        "INSERT INTO goods_receipts (id, organization_id, receipt_no, purchase_order_id, supplier_id, warehouse_id,
           supplier_invoice_no, supplier_invoice_date, taxable_total, cgst_total, sgst_total, igst_total, grand_total, created_by)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14)",
    )
    .bind(id)
    .bind(s.org_id)
    .bind(&no)
    .bind(b.purchase_order_id)
    .bind(b.supplier_id)
    .bind(b.warehouse_id)
    .bind(supplier_invoice_no)
    .bind(b.supplier_invoice_date)
    .bind(t.taxable)
    .bind(t.cgst)
    .bind(t.sgst)
    .bind(t.igst)
    .bind(t.total)
    .bind(s.user_id)
    .execute(&mut *tx)
    .await
    .map_err(duplicate(&[(
        "supplier_invoice_no",
        "this supplier invoice has already been booked for that fiscal year",
    )]))?;
    for (i, l) in b.items.iter().enumerate() {
        let (a, gst_rate) = &amounts[i];
        sqlx::query(
            "INSERT INTO goods_receipt_items (id, organization_id, goods_receipt_id, purchase_order_item_id, variant_id,
               batch_id, quantity, unit_cost, gst_rate, taxable, cgst, sgst, igst, line_total)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14)",
        )
        .bind(Uuid::now_v7())
        .bind(s.org_id)
        .bind(id)
        .bind(l.purchase_order_item_id)
        .bind(l.variant_id)
        .bind(batch_ids[i])
        .bind(l.quantity)
        .bind(l.unit_cost)
        .bind(gst_rate)
        .bind(a.taxable)
        .bind(a.cgst)
        .bind(a.sgst)
        .bind(a.igst)
        .bind(a.total)
        .execute(&mut *tx)
        .await?;
    }
    if let Some(po) = b.purchase_order_id {
        for l in &b.items {
            sqlx::query("UPDATE purchase_order_items SET received_qty = received_qty + $2 WHERE id = $1")
                .bind(l.purchase_order_item_id)
                .bind(l.quantity)
                .execute(&mut *tx)
                .await?;
        }
        let complete = ordered.values().all(|i| i.remaining.is_zero());
        sqlx::query("UPDATE purchase_orders SET status = $2 WHERE id = $1")
            .bind(po)
            .bind(if complete { "received" } else { "partially_received" })
            .execute(&mut *tx)
            .await?;
    }
    let claimable = |tax| if warehouse.registered { tax } else { Decimal::ZERO };
    let (cgst, sgst, igst) = (claimable(t.cgst), claimable(t.sgst), claimable(t.igst));
    let entry = ledger::Entry {
        date,
        ref_type: "goods_receipt",
        ref_id: id,
        narration: format!("Goods receipt {no}, supplier invoice {supplier_invoice_no}"),
        lines: vec![
            debit(Account::Inventory, t.total - cgst - sgst - igst),
            debit(Account::InputCgst, cgst),
            debit(Account::InputSgst, sgst),
            debit(Account::InputIgst, igst),
            credit(Account::Payable, t.total).party(b.supplier_id),
        ],
    };
    ledger::post(&mut tx, &s, entry).await?;
    stock::post_shortfall_cost(&mut tx, &s, date, (id, &no), shortfall).await?;
    let out = sqlx::query(
        "SELECT g.*, p.name AS supplier_name FROM goods_receipts g
         JOIN parties p ON p.organization_id = g.organization_id AND p.id = g.supplier_id WHERE g.id = $1",
    )
    .bind(id)
    .try_map(receipt_row)
    .fetch_one(&mut *tx)
    .await?;
    let details = json!({"number": no, "supplier_id": b.supplier_id, "supplier_invoice_no": supplier_invoice_no,
        "purchase_order_id": b.purchase_order_id, "grand_total": out.grand_total});
    audit::record(&mut tx, &s, "goods_receipt.created", "goods_receipt", id, details).await?;
    idempotency::store(&mut tx, &s, SCOPE, &key, &b, &out).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(out)))
}
