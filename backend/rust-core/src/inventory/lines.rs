//! Checks shared by every document that moves stock.
use std::collections::HashMap;

use businessos_contracts::inventory::BatchInput;
use chrono::NaiveDate;

use crate::prelude::*;

pub(crate) const MAX_LINES: usize = 500;

#[derive(sqlx::FromRow)]
pub(crate) struct VariantInfo {
    pub id: Uuid,
    pub track_batches: bool,
    pub is_active: bool,
    pub gst_rate: Decimal,
    pub purchase_price: Decimal,
}

impl VariantInfo {
    /// Batch-tracked products need a batch on every line, others must not have one.
    pub fn check_batch(&self, given: bool, field: String) -> ApiResult<()> {
        match (self.track_batches, given) {
            (true, false) => Err(ApiError::field(field, "is required for a batch-tracked product")),
            (false, true) => Err(ApiError::field(field, "is not allowed, this product is not batch-tracked")),
            _ => Ok(()),
        }
    }
}

pub(crate) struct WarehouseInfo {
    pub state_code: String,
    /// Trades under a GSTIN, so GST paid on purchases can be claimed back.
    pub registered: bool,
}

/// Fails unless the warehouse exists and is active; it cannot be deactivated until commit.
pub(crate) async fn open_warehouse(tx: &mut Tx, id: Uuid) -> ApiResult<WarehouseInfo> {
    let row: Option<(String, bool, String, bool)> = sqlx::query_as(
        "SELECT w.state_code, w.is_active, w.name,
                w.gstin IS NOT NULL OR (w.state_code = o.state_code AND o.gstin IS NOT NULL)
         FROM warehouses w JOIN organizations o ON o.id = w.organization_id WHERE w.id = $1 FOR SHARE OF w",
    )
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?;
    match row {
        None => Err(ApiError::NotFound("warehouse")),
        Some((_, false, name, _)) => {
            Err(ApiError::conflict("INVALID_STATE", format!("{name} is not active")))
        }
        Some((state_code, true, _, registered)) => Ok(WarehouseInfo { state_code, registered }),
    }
}

/// Loads the variants of a document. Their products are share-locked so that batch tracking
/// cannot be switched while stock is being moved.
pub(crate) async fn load_variants(
    tx: &mut Tx,
    ids: impl IntoIterator<Item = Uuid>,
) -> ApiResult<HashMap<Uuid, VariantInfo>> {
    let mut ids: Vec<Uuid> = ids.into_iter().collect();
    ids.sort();
    ids.dedup();
    let rows: Vec<VariantInfo> = sqlx::query_as(
        "SELECT v.id, p.track_batches, v.is_active AND p.is_active AS is_active, p.gst_rate, v.purchase_price
         FROM product_variants v JOIN products p ON p.organization_id = v.organization_id AND p.id = v.product_id
         WHERE v.id = ANY($1) ORDER BY p.id FOR SHARE OF p",
    )
    .bind(&ids)
    .fetch_all(&mut **tx)
    .await?;
    if rows.len() != ids.len() {
        return Err(ApiError::NotFound("variant"));
    }
    Ok(rows.into_iter().map(|v| (v.id, v)).collect())
}

/// Locks existing balances up front in the kernel's order, so documents that touch the same
/// goods in different sequences (or opposite transfers) queue instead of deadlocking.
pub(crate) async fn lock_balances(tx: &mut Tx, warehouses: &[Uuid], variants: &[Uuid]) -> ApiResult<()> {
    sqlx::query(
        "SELECT id FROM stock_balances WHERE warehouse_id = ANY($1) AND variant_id = ANY($2)
         ORDER BY variant_id, id FOR UPDATE",
    )
    .bind(warehouses)
    .bind(variants)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// 404 unless every (variant, batch) pair exists.
pub(crate) async fn check_batches(tx: &mut Tx, pairs: &[(Uuid, Uuid)]) -> ApiResult<()> {
    let (variants, batches): (Vec<Uuid>, Vec<Uuid>) = pairs.iter().copied().unzip();
    let missing: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM unnest($1::uuid[], $2::uuid[]) x(variant_id, id)
           WHERE NOT EXISTS (SELECT 1 FROM batches b WHERE b.id = x.id AND b.variant_id = x.variant_id))",
    )
    .bind(variants)
    .bind(batches)
    .fetch_one(&mut **tx)
    .await?;
    if missing { Err(ApiError::NotFound("batch")) } else { Ok(()) }
}

pub(crate) fn validate_batch(v: &mut Validator, field: &str, b: &BatchInput) {
    v.text(format!("{field}.batch_no"), &b.batch_no, 50)
        .check(
            !matches!((b.mfg_date, b.expiry_date), (Some(m), Some(e)) if e <= m),
            format!("{field}.expiry_date"),
            "must be after the manufacturing date",
        )
        .money(format!("{field}.mrp"), b.mrp.unwrap_or_default());
}

/// Finds a batch by number or creates it. Details missing on the existing batch are filled in;
/// contradicting ones are refused, since a wrong expiry date would sell expired goods.
pub(crate) async fn resolve_batch(
    tx: &mut Tx,
    s: &Session,
    variant: Uuid,
    b: &BatchInput,
    field: &str,
) -> ApiResult<Uuid> {
    let no = b.batch_no.trim();
    sqlx::query(
        "INSERT INTO batches (id, organization_id, variant_id, batch_no, mfg_date, expiry_date, mrp)
         VALUES ($1,$2,$3,$4,$5,$6,$7) ON CONFLICT (organization_id, variant_id, batch_no) DO NOTHING",
    )
    .bind(Uuid::now_v7())
    .bind(s.org_id)
    .bind(variant)
    .bind(no)
    .bind(b.mfg_date)
    .bind(b.expiry_date)
    .bind(b.mrp)
    .execute(&mut **tx)
    .await?;
    let (id, mfg, expiry, mrp): (Uuid, Option<NaiveDate>, Option<NaiveDate>, Option<Decimal>) = sqlx::query_as(
        "SELECT id, mfg_date, expiry_date, mrp FROM batches WHERE variant_id = $1 AND batch_no = $2 FOR UPDATE",
    )
    .bind(variant)
    .bind(no)
    .fetch_one(&mut **tx)
    .await?;
    fn clash<T: PartialEq>(have: &Option<T>, given: &Option<T>) -> bool {
        matches!((have, given), (Some(h), Some(g)) if h != g)
    }
    if clash(&mfg, &b.mfg_date) || clash(&expiry, &b.expiry_date) || clash(&mrp, &b.mrp) {
        let problem = format!("batch {no} already exists with a different date or MRP");
        return Err(ApiError::field(field, problem));
    }
    if (mfg, expiry, mrp) != (mfg.or(b.mfg_date), expiry.or(b.expiry_date), mrp.or(b.mrp)) {
        sqlx::query(
            "UPDATE batches SET mfg_date=coalesce(mfg_date,$2), expiry_date=coalesce(expiry_date,$3), mrp=coalesce(mrp,$4)
             WHERE id=$1",
        )
        .bind(id)
        .bind(b.mfg_date)
        .bind(b.expiry_date)
        .bind(b.mrp)
        .execute(&mut **tx)
        .await?;
    }
    Ok(id)
}

pub(crate) fn valid_quantity(q: Decimal) -> bool {
    q > Decimal::ZERO && q.normalize().scale() <= 3 && q < Decimal::from(10_000_000_000i64)
}

pub(crate) fn valid_cost(c: Decimal) -> bool {
    c >= Decimal::ZERO && c.normalize().scale() <= 4 && c < Decimal::from(10_000_000_000i64)
}

pub(crate) const QUANTITY: &str = "must be a positive quantity with at most 3 decimals";
pub(crate) const COST: &str = "must be a non-negative cost with at most 4 decimals";
