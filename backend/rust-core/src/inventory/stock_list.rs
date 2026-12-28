use axum::extract::State;
use businessos_contracts::inventory::{MovementKind, StockMovement, StockRow};
use serde::Deserialize;
use utoipa::IntoParams;

use crate::{
    organizations::support::{enum_col, from_row, paged},
    prelude::*,
};

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(list_stock)).routes(routes!(list_stock_movements))
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct StockFilter {
    warehouse_id: Option<Uuid>,
    variant_id: Option<Uuid>,
    /// Only active products whose total available stock (in the warehouse, when given) is at or below
    /// the reorder level. A product that never had stock appears once, with zeros.
    low: Option<bool>,
    /// Only batches in stock that have expired or will within this many days.
    expiring_days: Option<i32>,
}

/// One row per warehouse, product and batch, by product name. Used-up batches are left out
/// unless `low` is set. `q` matches name, SKU, barcode or batch number.
#[utoipa::path(get, path = "/stock", tag = "inventory", params(ListQuery, StockFilter),
    responses((status = 200, body = Page<StockRow>), (status = "4XX", body = ErrorBody)))]
async fn list_stock(
    State(state): State<AppState>,
    s: Session,
    Query(l): Query<ListQuery>,
    Query(f): Query<StockFilter>,
) -> ApiResult<Json<Page<StockRow>>> {
    s.require("inventory.read")?;
    if f.expiring_days.is_some_and(|d| !(0..=36500).contains(&d)) {
        return Err(ApiError::field("expiring_days", "must be between 0 and 36500"));
    }
    let mut tx = s.tx(&state).await?;
    let until = match f.expiring_days {
        Some(d) => Some(crate::kernel::today(&mut tx).await? + chrono::Duration::days(d.into())),
        None => None,
    };
    let pattern = l.pattern();
    let mut page = paged!(
        tx,
        l,
        "SELECT s.warehouse_id, w.name AS warehouse_name, s.variant_id, v.sku, trim(p.name || ' ' || v.name) AS name,
                s.batch_id, b.batch_no, b.expiry_date, s.on_hand, s.reserved, s.on_hand - s.reserved AS available,
                v.reorder_level, round(s.on_hand * s.avg_cost, 2) AS stock_value",
        "FROM (SELECT warehouse_id, variant_id, batch_id, on_hand, reserved, avg_cost FROM stock_balances
               UNION ALL
               SELECT coalesce($1, (SELECT id FROM warehouses WHERE is_default)), v.id, NULL, 0, 0, 0
               FROM product_variants v WHERE $3 AND NOT EXISTS (SELECT 1 FROM stock_balances o
                 WHERE o.variant_id = v.id AND ($1::uuid IS NULL OR o.warehouse_id = $1))) s
         JOIN warehouses w ON w.id = s.warehouse_id
         JOIN product_variants v ON v.id = s.variant_id
         JOIN products p ON p.organization_id = v.organization_id AND p.id = v.product_id
         LEFT JOIN batches b ON b.id = s.batch_id
         WHERE ($1::uuid IS NULL OR s.warehouse_id = $1) AND ($2::uuid IS NULL OR s.variant_id = $2)
           AND CASE WHEN $3::boolean THEN v.is_active AND p.is_active AND v.reorder_level > 0 AND v.reorder_level >=
                 (SELECT coalesce(sum(t.on_hand - t.reserved), 0) FROM stock_balances t
                  WHERE t.variant_id = s.variant_id AND ($1::uuid IS NULL OR t.warehouse_id = $1))
               ELSE s.batch_id IS NULL OR s.on_hand <> 0 OR s.reserved <> 0 END
           AND ($4::date IS NULL OR (b.expiry_date <= $4 AND s.on_hand > 0))
           AND (p.name || ' ' || v.name ILIKE $5 OR v.sku ILIKE $5 OR v.barcode ILIKE $5 OR b.batch_no ILIKE $5)",
        "ORDER BY lower(p.name), lower(v.name), s.variant_id, lower(w.name), s.warehouse_id, b.expiry_date, s.batch_id
         LIMIT $6 OFFSET $7",
        [f.warehouse_id, f.variant_id, f.low.unwrap_or(false), until, &pattern],
        |r| from_row!(r => StockRow {
            warehouse_id, warehouse_name, variant_id, sku, name, batch_id, batch_no, expiry_date, on_hand, reserved,
            available, reorder_level, stock_value
        })
    );
    if !s.can("purchases.read") {
        page.items.iter_mut().for_each(|r| r.stock_value = Decimal::ZERO);
    }
    Ok(Json(page))
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct MovementFilter {
    variant_id: Option<Uuid>,
    warehouse_id: Option<Uuid>,
    kind: Option<MovementKind>,
}

/// `q` matches name, SKU or batch number.
#[utoipa::path(get, path = "/stock/movements", tag = "inventory", params(ListQuery, MovementFilter),
    responses((status = 200, body = Page<StockMovement>), (status = "4XX", body = ErrorBody)))]
async fn list_stock_movements(
    State(state): State<AppState>,
    s: Session,
    Query(l): Query<ListQuery>,
    Query(f): Query<MovementFilter>,
) -> ApiResult<Json<Page<StockMovement>>> {
    s.require("inventory.read")?;
    let mut tx = s.tx(&state).await?;
    let pattern = l.pattern();
    let page = paged!(
        tx,
        l,
        "SELECT m.id, m.warehouse_id, w.name AS warehouse_name, m.variant_id, v.sku,
                trim(p.name || ' ' || v.name) AS name, b.batch_no, m.quantity, m.kind, m.ref_type, m.ref_id, m.reason,
                u.full_name AS created_by_name, m.created_at",
        "FROM stock_movements m
         JOIN warehouses w ON w.organization_id = m.organization_id AND w.id = m.warehouse_id
         JOIN product_variants v ON v.organization_id = m.organization_id AND v.id = m.variant_id
         JOIN products p ON p.organization_id = v.organization_id AND p.id = v.product_id
         LEFT JOIN batches b ON b.organization_id = m.organization_id AND b.id = m.batch_id
         LEFT JOIN users u ON u.organization_id = m.organization_id AND u.id = m.created_by
         WHERE ($1::uuid IS NULL OR m.variant_id = $1) AND ($2::uuid IS NULL OR m.warehouse_id = $2)
           AND ($3::text IS NULL OR m.kind = $3)
           AND (p.name || ' ' || v.name ILIKE $4 OR v.sku ILIKE $4 OR b.batch_no ILIKE $4)",
        "ORDER BY m.created_at DESC, m.id DESC LIMIT $5 OFFSET $6",
        [f.variant_id, f.warehouse_id, f.kind.map(|k| k.as_str()), &pattern],
        |r| {
            let kind = enum_col(&r, "kind")?;
            from_row!(r => StockMovement {
                id, warehouse_id, warehouse_name, variant_id, sku, name, batch_no, quantity, ref_type, ref_id, reason,
                created_by_name, created_at
            } with { kind: kind })
        }
    );
    Ok(Json(page))
}
