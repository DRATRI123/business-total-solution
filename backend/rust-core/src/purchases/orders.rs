use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
};
use businessos_contracts::purchasing::{
    PurchaseOrder, PurchaseOrderInput, PurchaseOrderItem, PurchaseOrderStatus,
};
use businessos_domain::gst::{LineInput, Supply, compute_line};
use serde::Deserialize;
use serde_json::json;
use sqlx::postgres::PgRow;
use utoipa::IntoParams;

use super::active_supplier;
use crate::{
    inventory::lines::{
        COST, MAX_LINES, QUANTITY, load_variants, open_warehouse, valid_cost, valid_quantity,
    },
    kernel::{today, validate::clean},
    organizations::support::{enum_col, from_row, paged},
    prelude::*,
};

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(list_purchase_orders, create_purchase_order))
        .routes(routes!(get_purchase_order))
        .routes(routes!(cancel_purchase_order))
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct OrderFilter {
    status: Option<PurchaseOrderStatus>,
    supplier_id: Option<Uuid>,
}

fn order_row(r: PgRow) -> sqlx::Result<PurchaseOrder> {
    let status = enum_col(&r, "status")?;
    from_row!(r => PurchaseOrder {
        id, po_no, supplier_id, supplier_name, warehouse_id, warehouse_name, expected_date, notes, taxable_total,
        tax_total, grand_total, created_at
    } with { status: status, items: vec![] })
}

async fn load(tx: &mut Tx, id: Uuid) -> ApiResult<PurchaseOrder> {
    let mut po = sqlx::query(
        "SELECT o.*, p.name AS supplier_name, w.name AS warehouse_name FROM purchase_orders o
         JOIN parties p ON p.organization_id = o.organization_id AND p.id = o.supplier_id
         JOIN warehouses w ON w.organization_id = o.organization_id AND w.id = o.warehouse_id WHERE o.id = $1",
    )
    .bind(id)
    .try_map(order_row)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(ApiError::NotFound("purchase order"))?;
    po.items = sqlx::query(
        "SELECT i.id, i.variant_id, v.sku, trim(p.name || ' ' || v.name) AS name, p.track_batches, i.quantity,
                i.received_qty, i.unit_cost, i.gst_rate
         FROM purchase_order_items i
         JOIN product_variants v ON v.organization_id = i.organization_id AND v.id = i.variant_id
         JOIN products p ON p.organization_id = v.organization_id AND p.id = v.product_id
         WHERE i.purchase_order_id = $1 ORDER BY i.id",
    )
    .bind(id)
    .try_map(|r| {
        from_row!(r => PurchaseOrderItem {
            id, variant_id, sku, name, track_batches, quantity, received_qty, unit_cost, gst_rate
        })
    })
    .fetch_all(&mut **tx)
    .await?;
    Ok(po)
}

/// Without items. `q` matches the order number or supplier name.
#[utoipa::path(get, path = "/purchase-orders", tag = "purchasing", params(ListQuery, OrderFilter),
    responses((status = 200, body = Page<PurchaseOrder>), (status = "4XX", body = ErrorBody)))]
async fn list_purchase_orders(
    State(state): State<AppState>,
    s: Session,
    Query(l): Query<ListQuery>,
    Query(f): Query<OrderFilter>,
) -> ApiResult<Json<Page<PurchaseOrder>>> {
    s.require("purchases.read")?;
    let mut tx = s.tx(&state).await?;
    let pattern = l.pattern();
    let page = paged!(
        tx,
        l,
        "SELECT o.*, p.name AS supplier_name, w.name AS warehouse_name",
        "FROM purchase_orders o
         JOIN parties p ON p.organization_id = o.organization_id AND p.id = o.supplier_id
         JOIN warehouses w ON w.organization_id = o.organization_id AND w.id = o.warehouse_id
         WHERE ($1::text IS NULL OR o.status = $1) AND ($2::uuid IS NULL OR o.supplier_id = $2)
           AND (o.po_no ILIKE $3 OR p.name ILIKE $3)",
        "ORDER BY o.created_at DESC, o.id DESC LIMIT $4 OFFSET $5",
        [f.status.map(|x| x.as_str()), f.supplier_id, &pattern],
        order_row
    );
    Ok(Json(page))
}

#[utoipa::path(get, path = "/purchase-orders/{id}", tag = "purchasing", params(("id" = Uuid, Path)),
    responses((status = 200, body = PurchaseOrder), (status = "4XX", body = ErrorBody)))]
async fn get_purchase_order(
    State(state): State<AppState>,
    s: Session,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<PurchaseOrder>> {
    s.require("purchases.read")?;
    Ok(Json(load(&mut s.tx(&state).await?, id).await?))
}

/// Tax is estimated from the product's current rate and fixed on the order. An `Idempotency-Key`
/// is optional here, as an order moves neither stock nor money.
#[utoipa::path(post, path = "/purchase-orders", tag = "purchasing", request_body = PurchaseOrderInput,
    params(("Idempotency-Key" = Option<String>, Header)),
    responses((status = 201, body = PurchaseOrder), (status = "4XX", body = ErrorBody)))]
async fn create_purchase_order(
    State(state): State<AppState>,
    s: Session,
    headers: HeaderMap,
    Json(b): Json<PurchaseOrderInput>,
) -> ApiResult<(StatusCode, Json<PurchaseOrder>)> {
    const SCOPE: &str = "purchase_orders.create";
    s.require("purchases.write")?;
    let notes = clean(b.notes.clone());
    let mut v = Validator::new();
    v.check((1..=MAX_LINES).contains(&b.items.len()), "items", "must have between 1 and 500 entries").check(
        notes.as_ref().is_none_or(|n| n.chars().count() <= 1000),
        "notes",
        "is too long",
    );
    for (i, l) in b.items.iter().enumerate() {
        v.check(valid_quantity(l.quantity), format!("items[{i}].quantity"), QUANTITY).check(
            valid_cost(l.unit_cost),
            format!("items[{i}].unit_cost"),
            COST,
        );
    }
    v.finish()?;
    let key = match headers.contains_key("idempotency-key") {
        true => Some(idempotency::key(&headers, None)?),
        false => None,
    };
    let mut tx = s.tx(&state).await?;
    if let Some(key) = &key
        && let Some(done) = idempotency::replay(&mut tx, &s, SCOPE, key, &b).await?
    {
        return Ok((StatusCode::CREATED, Json(done)));
    }
    let supplier = active_supplier(&mut tx, b.supplier_id).await?;
    let warehouse = open_warehouse(&mut tx, b.warehouse_id).await?;
    let supply = Supply::from_states(&supplier.state_code, &warehouse.state_code);
    let variants = load_variants(&mut tx, b.items.iter().map(|l| l.variant_id)).await?;
    let (mut taxable, mut tax) = (Decimal::ZERO, Decimal::ZERO);
    for (i, l) in b.items.iter().enumerate() {
        let info = &variants[&l.variant_id];
        if !info.is_active {
            return Err(ApiError::field(format!("items[{i}].variant_id"), "is not an active product"));
        }
        let a = compute_line(
            &LineInput {
                quantity: l.quantity,
                unit_price: l.unit_cost,
                price_includes_tax: false,
                discount_percent: Decimal::ZERO,
                gst_rate: supplier.rate(info.gst_rate),
            },
            supply,
        )
        .map_err(|e| ApiError::field(format!("items[{i}]"), e.to_string()))?;
        taxable += a.taxable;
        tax += a.cgst + a.sgst + a.igst;
    }
    let id = Uuid::now_v7();
    let date = today(&mut tx).await?;
    let no = numbering::next(&mut tx, s.org_id, "PO", date).await?;
    sqlx::query(
        "INSERT INTO purchase_orders (id, organization_id, po_no, supplier_id, warehouse_id, status, expected_date, notes,
           taxable_total, tax_total, grand_total, created_by) VALUES ($1,$2,$3,$4,$5,'ordered',$6,$7,$8,$9,$10,$11)",
    )
    .bind(id)
    .bind(s.org_id)
    .bind(&no)
    .bind(b.supplier_id)
    .bind(b.warehouse_id)
    .bind(b.expected_date)
    .bind(&notes)
    .bind(taxable)
    .bind(tax)
    .bind(taxable + tax)
    .bind(s.user_id)
    .execute(&mut *tx)
    .await?;
    for l in &b.items {
        sqlx::query(
            "INSERT INTO purchase_order_items (id, organization_id, purchase_order_id, variant_id, quantity, unit_cost, gst_rate)
             VALUES ($1,$2,$3,$4,$5,$6,$7)",
        )
        .bind(Uuid::now_v7())
        .bind(s.org_id)
        .bind(id)
        .bind(l.variant_id)
        .bind(l.quantity)
        .bind(l.unit_cost)
        .bind(supplier.rate(variants[&l.variant_id].gst_rate))
        .execute(&mut *tx)
        .await?;
    }
    let out = load(&mut tx, id).await?;
    let details = json!({"number": no, "supplier_id": b.supplier_id, "grand_total": out.grand_total});
    audit::record(&mut tx, &s, "purchase_order.created", "purchase_order", id, details).await?;
    if let Some(key) = &key {
        idempotency::store(&mut tx, &s, SCOPE, key, &b, &out).await?;
    }
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(out)))
}

/// Only while nothing has been received.
#[utoipa::path(post, path = "/purchase-orders/{id}/cancel", tag = "purchasing", params(("id" = Uuid, Path)),
    responses((status = 200, body = PurchaseOrder), (status = "4XX", body = ErrorBody)))]
async fn cancel_purchase_order(
    State(state): State<AppState>,
    s: Session,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<PurchaseOrder>> {
    s.require("purchases.write")?;
    let mut tx = s.tx(&state).await?;
    let status: Option<String> =
        sqlx::query_scalar("SELECT status FROM purchase_orders WHERE id = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
    let status = status.ok_or(ApiError::NotFound("purchase order"))?;
    if status != PurchaseOrderStatus::Ordered.as_str() {
        return Err(ApiError::conflict(
            "INVALID_STATE",
            format!("a purchase order that is {status} cannot be cancelled"),
        ));
    }
    sqlx::query("UPDATE purchase_orders SET status = 'cancelled' WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    let out = load(&mut tx, id).await?;
    audit::record(
        &mut tx,
        &s,
        "purchase_order.cancelled",
        "purchase_order",
        id,
        json!({"number": out.po_no}),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(out))
}
