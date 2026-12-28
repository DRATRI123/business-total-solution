//! Change feed for offline clients.
use std::collections::HashMap;

use axum::extract::State;
use businessos_contracts::{
    catalog::{CatalogItem, PriceList, PriceListItem},
    inventory::Warehouse,
    parties::Customer,
    sync::{Change, PullResponse, StockLevel, SyncEntity},
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use utoipa::IntoParams;

use crate::{
    kernel::{ledger::Account, today},
    prelude::*,
    sales::support::{channel, text_enum},
};

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(super) struct PullQuery {
    /// From the previous response. Omit to start from the beginning.
    cursor: Option<String>,
    /// Changes scanned per page, 1 to 1000 (default 500).
    limit: Option<i64>,
}

/// `epoch:txid:seq:entities`
struct Cursor {
    epoch: Uuid,
    txid: u64,
    seq: i64,
    /// Bit per entity the caller could read. A newly readable one has older records this cursor already passed.
    entities: u32,
}

impl Cursor {
    fn parse(text: &str) -> Option<Self> {
        fn number<T: std::str::FromStr>(v: &str) -> Option<T> {
            v.bytes().all(|b| b.is_ascii_digit()).then(|| v.parse().ok())?
        }
        let mut parts = text.split(':');
        let cursor = Self {
            epoch: Uuid::try_parse(parts.next()?).ok()?,
            txid: number(parts.next()?)?,
            seq: number(parts.next()?)?,
            entities: number(parts.next()?)?,
        };
        parts.next().is_none().then_some(cursor)
    }
}

fn data<T: Serialize>(v: T) -> ApiResult<Value> {
    Ok(serde_json::to_value(v).map_err(anyhow::Error::from)?)
}

#[derive(sqlx::FromRow)]
struct CatalogRow {
    variant_id: Uuid,
    product_id: Uuid,
    sku: String,
    barcode: Option<String>,
    name: String,
    brand: Option<String>,
    category_id: Option<Uuid>,
    hsn_code: Option<String>,
    gst_rate: Decimal,
    unit: String,
    track_batches: bool,
    mrp: Option<Decimal>,
    sale_price: Decimal,
    sale_price_includes_tax: bool,
    is_active: bool,
}

async fn catalog_items(tx: &mut Tx, ids: &[Uuid]) -> ApiResult<Vec<(Uuid, Value)>> {
    let rows: Vec<CatalogRow> = sqlx::query_as(
        "SELECT v.id AS variant_id, v.product_id, v.sku, v.barcode, trim(p.name || ' ' || v.name) AS name, p.brand, p.category_id,
                p.hsn_code, p.gst_rate, p.unit, p.track_batches, v.mrp, v.sale_price, v.sale_price_includes_tax,
                v.is_active AND p.is_active AS is_active
         FROM product_variants v JOIN products p ON p.organization_id = v.organization_id AND p.id = v.product_id WHERE v.id = ANY($1)",
    )
    .bind(ids)
    .fetch_all(&mut **tx)
    .await?;
    rows.into_iter()
        .map(|r| {
            let item = CatalogItem {
                variant_id: r.variant_id,
                product_id: r.product_id,
                sku: r.sku,
                barcode: r.barcode,
                name: r.name,
                brand: r.brand,
                category_id: r.category_id,
                hsn_code: r.hsn_code,
                gst_rate: r.gst_rate,
                unit: r.unit,
                track_batches: r.track_batches,
                mrp: r.mrp,
                sale_price: r.sale_price,
                sale_price_includes_tax: r.sale_price_includes_tax,
                is_active: r.is_active,
            };
            Ok((r.variant_id, data(item)?))
        })
        .collect()
}

#[derive(sqlx::FromRow)]
struct CustomerRow {
    id: Uuid,
    code: String,
    name: String,
    customer_type: String,
    contact_person: Option<String>,
    phone: Option<String>,
    email: Option<String>,
    gstin: Option<String>,
    drug_license_no: Option<String>,
    state_code: String,
    billing_address: Option<String>,
    shipping_address: Option<String>,
    credit_limit: Option<Decimal>,
    credit_days: i32,
    price_list_id: Option<Uuid>,
    territory_id: Option<Uuid>,
    status: String,
    email_opt_in: bool,
    sms_opt_in: bool,
    whatsapp_opt_in: bool,
    version: i32,
    outstanding: Decimal,
    created_at: DateTime<Utc>,
}

async fn customers(tx: &mut Tx, ids: &[Uuid]) -> ApiResult<Vec<(Uuid, Value)>> {
    let rows: Vec<CustomerRow> = sqlx::query_as(
        "SELECT c.id, c.code, c.name, c.customer_type, c.contact_person, c.phone, c.email, c.gstin, c.drug_license_no, c.state_code,
                c.billing_address, c.shipping_address, c.credit_limit, c.credit_days, c.price_list_id, c.territory_id, c.status,
                c.email_opt_in, c.sms_opt_in, c.whatsapp_opt_in, c.version, coalesce(b.balance, 0) AS outstanding, c.created_at
         FROM parties c LEFT JOIN (
           SELECT l.party_id, sum(l.debit - l.credit) AS balance FROM journal_lines l
           JOIN accounts a ON a.organization_id = l.organization_id AND a.id = l.account_id
           WHERE a.code = $2 AND l.party_id = ANY($1) GROUP BY l.party_id) b ON b.party_id = c.id
         WHERE c.kind = 'customer' AND c.id = ANY($1)",
    )
    .bind(ids)
    .bind(Account::Receivable.code())
    .fetch_all(&mut **tx)
    .await?;
    rows.into_iter()
        .map(|r| {
            let customer = Customer {
                id: r.id,
                code: r.code,
                name: r.name,
                customer_type: text_enum(&r.customer_type)?,
                contact_person: r.contact_person,
                phone: r.phone,
                email: r.email,
                gstin: r.gstin,
                drug_license_no: r.drug_license_no,
                state_code: r.state_code,
                billing_address: r.billing_address,
                shipping_address: r.shipping_address,
                credit_limit: r.credit_limit,
                credit_days: r.credit_days,
                price_list_id: r.price_list_id,
                territory_id: r.territory_id,
                status: text_enum(&r.status)?,
                email_opt_in: r.email_opt_in,
                sms_opt_in: r.sms_opt_in,
                whatsapp_opt_in: r.whatsapp_opt_in,
                version: r.version,
                outstanding: r.outstanding,
                created_at: r.created_at,
            };
            Ok((r.id, data(customer)?))
        })
        .collect()
}

async fn price_lists(tx: &mut Tx, ids: &[Uuid]) -> ApiResult<Vec<(Uuid, Value)>> {
    let rows: Vec<(Uuid, String, Option<String>, bool, bool, i64)> = sqlx::query_as(
        "SELECT l.id, l.name, l.channel, l.prices_include_tax, l.is_active,
                (SELECT count(*) FROM price_list_items i WHERE i.organization_id = l.organization_id AND i.price_list_id = l.id)
         FROM price_lists l WHERE l.id = ANY($1)",
    )
    .bind(ids)
    .fetch_all(&mut **tx)
    .await?;
    rows.into_iter()
        .map(|(id, name, list_channel, prices_include_tax, is_active, item_count)| {
            let channel = list_channel.as_deref().map(channel).transpose()?;
            Ok((id, data(PriceList { id, name, channel, prices_include_tax, is_active, item_count })?))
        })
        .collect()
}

async fn price_list_items(tx: &mut Tx, ids: &[Uuid]) -> ApiResult<Vec<(Uuid, Value)>> {
    let rows: Vec<(Uuid, Uuid, Uuid, String, String, Decimal, Decimal)> = sqlx::query_as(
        "SELECT i.id, i.price_list_id, i.variant_id, v.sku, trim(p.name || ' ' || v.name), i.min_qty, i.price
         FROM price_list_items i JOIN product_variants v ON v.organization_id = i.organization_id AND v.id = i.variant_id
         JOIN products p ON p.organization_id = v.organization_id AND p.id = v.product_id WHERE i.id = ANY($1)",
    )
    .bind(ids)
    .fetch_all(&mut **tx)
    .await?;
    rows.into_iter()
        .map(|(id, price_list_id, variant_id, sku, name, min_qty, price)| {
            Ok((id, data(PriceListItem { id, price_list_id, variant_id, sku, name, min_qty, price })?))
        })
        .collect()
}

type WarehouseRow = (Uuid, String, String, String, Option<String>, Option<String>, bool, bool);

async fn warehouses(tx: &mut Tx, ids: &[Uuid]) -> ApiResult<Vec<(Uuid, Value)>> {
    let rows: Vec<WarehouseRow> = sqlx::query_as(
        "SELECT id, code, name, state_code, gstin, address, is_default, is_active FROM warehouses WHERE id = ANY($1)",
    )
    .bind(ids)
    .fetch_all(&mut **tx)
    .await?;
    rows.into_iter()
        .map(|(id, code, name, state_code, gstin, address, is_default, is_active)| {
            Ok((id, data(Warehouse { id, code, name, state_code, gstin, address, is_default, is_active })?))
        })
        .collect()
}

fn permission(entity: SyncEntity) -> &'static str {
    match entity {
        SyncEntity::CatalogItem => "products.read",
        SyncEntity::Customer => "customers.read",
        SyncEntity::PriceList | SyncEntity::PriceListItem => "pricing.read",
        SyncEntity::Warehouse => "inventory.read",
    }
}

/// Master data changed since `cursor`, each record once per page in its current state.
/// Only holds what the caller may read, which can be nothing. 409 SYNC_RESET means the cursor is from before a database
/// restore, an upgrade or a change of permissions: drop it and pull from the start.
#[utoipa::path(get, path = "/sync/pull", tag = "sync", params(PullQuery),
    responses((status = 200, body = PullResponse), (status = "4XX", body = ErrorBody)))]
pub(super) async fn pull_changes(
    State(state): State<AppState>,
    s: Session,
    Query(q): Query<PullQuery>,
) -> ApiResult<Json<PullResponse>> {
    let limit = q.limit.unwrap_or(500).clamp(1, 1000);
    let mut tx = s.tx(&state).await?;
    let epoch: Uuid = sqlx::query_scalar("SELECT epoch FROM sync_epoch").fetch_one(&mut *tx).await?;
    let allowed: Vec<&str> =
        SyncEntity::ALL.iter().filter(|e| s.can(permission(**e))).map(|e| e.as_str()).collect();
    let entities =
        SyncEntity::ALL.iter().enumerate().map(|(n, e)| u32::from(s.can(permission(*e))) << n).sum();
    let mut cursor = match q.cursor.as_deref() {
        None => Some(Cursor { epoch, txid: 0, seq: 0, entities }),
        // An unreadable cursor is from another version of the server.
        Some(text) => Cursor::parse(text).filter(|c| (c.epoch, c.entities) == (epoch, entities)),
    }
    .ok_or_else(|| {
        ApiError::conflict(
            "SYNC_RESET",
            "the server's data was restored or your permissions changed; pull again without a cursor",
        )
    })?;
    // Transactions still running may commit with a lower txid, so nothing at or above xmin is handed out.
    let mut rows: Vec<(String, i64, String, Uuid)> = sqlx::query_as(
        "SELECT txid::text, seq, entity, entity_id FROM sync_changes
         WHERE organization_id = app_current_org() AND (txid, seq) > ($1::text::xid8, $2)
           AND txid < pg_snapshot_xmin(pg_current_snapshot()) AND entity = ANY($3)
         ORDER BY txid, seq LIMIT $4",
    )
    .bind(cursor.txid.to_string())
    .bind(cursor.seq)
    .bind(&allowed)
    .bind(limit + 1)
    .fetch_all(&mut *tx)
    .await?;
    let has_more = rows.len() as i64 > limit;
    rows.truncate(limit as usize);
    if let Some((txid, seq, ..)) = rows.last() {
        cursor = Cursor { epoch, txid: txid.parse().map_err(anyhow::Error::from)?, seq: *seq, entities };
    }

    let mut last: HashMap<(SyncEntity, Uuid), usize> = HashMap::new();
    let mut order = Vec::with_capacity(rows.len());
    for (n, (_, _, entity, id)) in rows.iter().enumerate() {
        let key = (text_enum::<SyncEntity>(entity)?, *id);
        last.insert(key, n);
        order.push(key);
    }
    let mut records: HashMap<(SyncEntity, Uuid), Value> = HashMap::new();
    for &entity in SyncEntity::ALL {
        let ids: Vec<Uuid> = last.keys().filter(|k| k.0 == entity).map(|k| k.1).collect();
        if ids.is_empty() {
            continue;
        }
        let found = match entity {
            SyncEntity::CatalogItem => catalog_items(&mut tx, &ids).await?,
            SyncEntity::Customer => customers(&mut tx, &ids).await?,
            SyncEntity::PriceList => price_lists(&mut tx, &ids).await?,
            SyncEntity::PriceListItem => price_list_items(&mut tx, &ids).await?,
            SyncEntity::Warehouse => warehouses(&mut tx, &ids).await?,
        };
        records.extend(found.into_iter().map(|(id, v)| ((entity, id), v)));
    }
    // Records are read after the feed: one deleted since then is reported as deleted already.
    let changes = order
        .into_iter()
        .enumerate()
        .filter(|(n, key)| last[key] == *n)
        .map(|(_, key)| {
            let data = records.remove(&key);
            Change { entity: key.0, id: key.1, deleted: data.is_none(), data }
        })
        .collect();
    Ok(Json(PullResponse {
        cursor: format!("{}:{}:{}:{}", cursor.epoch, cursor.txid, cursor.seq, cursor.entities),
        has_more,
        changes,
    }))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(super) struct StockQuery {
    warehouse_id: Option<Uuid>,
}

/// Sellable stock per warehouse and variant: unreserved, without expired batches.
#[utoipa::path(get, path = "/sync/stock", tag = "sync", params(StockQuery),
    responses((status = 200, body = Vec<StockLevel>), (status = "4XX", body = ErrorBody)))]
pub(super) async fn pull_stock(
    State(state): State<AppState>,
    s: Session,
    Query(q): Query<StockQuery>,
) -> ApiResult<Json<Vec<StockLevel>>> {
    s.require("inventory.read")?;
    let mut tx = s.tx(&state).await?;
    let date = today(&mut tx).await?;
    let rows: Vec<(Uuid, Uuid, Decimal)> = sqlx::query_as(
        "SELECT s.warehouse_id, s.variant_id,
                coalesce(sum(s.on_hand - s.reserved) FILTER (WHERE b.expiry_date IS NULL OR b.expiry_date >= $2), 0)
         FROM stock_balances s LEFT JOIN batches b ON b.organization_id = s.organization_id AND b.id = s.batch_id
         WHERE $1::uuid IS NULL OR s.warehouse_id = $1 GROUP BY s.warehouse_id, s.variant_id ORDER BY s.warehouse_id, s.variant_id",
    )
    .bind(q.warehouse_id)
    .bind(date)
    .fetch_all(&mut *tx)
    .await?;
    Ok(Json(
        rows.into_iter()
            .map(|(warehouse_id, variant_id, available)| StockLevel { warehouse_id, variant_id, available })
            .collect(),
    ))
}

#[cfg(test)]
mod tests {
    use super::Cursor;

    #[test]
    fn cursor_format() {
        let e = "0198c0de-0000-7000-8000-000000000001";
        let c = Cursor::parse(&format!("{e}:18446744073709551615:42:31")).unwrap();
        assert_eq!((c.epoch.to_string().as_str(), c.txid, c.seq, c.entities), (e, u64::MAX, 42, 31));
        for bad in ["", ":", "1:2", "x:1:2"] {
            assert!(Cursor::parse(bad).is_none(), "{bad}");
        }
        for tail in [
            "",
            ":",
            ":1",
            ":1:",
            ":1:2",
            "::1:2",
            ":-1:2:3",
            ":+1:2:3",
            ":1:2:3:4",
            ":1:a:3",
            ":1:2:a",
            ":18446744073709551616:1:2",
        ] {
            assert!(Cursor::parse(&format!("{e}{tail}")).is_none(), "{tail}");
        }
    }
}
