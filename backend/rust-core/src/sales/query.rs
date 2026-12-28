use businessos_contracts::{
    Channel,
    sales::{Order, OrderItem, OrderStatus, OrderSummary, Shipment},
};
use chrono::{DateTime, NaiveDate, Utc};
use serde::Deserialize;
use utoipa::IntoParams;

use super::support::{TotalsRow, channel, check_dates, text_enum};
use crate::prelude::*;

#[derive(Debug, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct OrderFilter {
    pub status: Option<OrderStatus>,
    pub channel: Option<Channel>,
    pub customer_id: Option<Uuid>,
    pub from: Option<NaiveDate>,
    /// Inclusive.
    pub to: Option<NaiveDate>,
}

#[derive(sqlx::FromRow)]
struct OrderRow {
    order_no: String,
    channel: String,
    customer_id: Uuid,
    customer_name: String,
    warehouse_id: Uuid,
    warehouse_name: String,
    status: String,
    place_of_supply: String,
    #[sqlx(flatten)]
    totals: TotalsRow,
    notes: Option<String>,
    external_ref: Option<String>,
    cancel_reason: Option<String>,
    ordered_at: DateTime<Utc>,
    created_by_name: String,
    approved_at: Option<DateTime<Utc>>,
    invoice_id: Option<Uuid>,
    invoice_no: Option<String>,
    carrier: Option<String>,
    tracking_no: Option<String>,
    dispatched_at: Option<DateTime<Utc>>,
    delivered_at: Option<DateTime<Utc>>,
}

#[derive(sqlx::FromRow)]
struct ItemRow {
    id: Uuid,
    line_no: i32,
    variant_id: Uuid,
    sku: String,
    description: String,
    hsn_code: Option<String>,
    quantity: Decimal,
    unit_price: Decimal,
    price_includes_tax: bool,
    discount_percent: Decimal,
    gst_rate: Decimal,
    discount: Decimal,
    taxable: Decimal,
    cgst: Decimal,
    sgst: Decimal,
    igst: Decimal,
    line_total: Decimal,
}

pub(crate) async fn load_items(tx: &mut Tx, order_id: Uuid) -> ApiResult<Vec<OrderItem>> {
    let rows: Vec<ItemRow> = sqlx::query_as(
        "SELECT i.id, i.line_no, i.variant_id, v.sku, i.description, i.hsn_code, i.quantity, i.unit_price, i.price_includes_tax,
                i.discount_percent, i.gst_rate, i.discount, i.taxable, i.cgst, i.sgst, i.igst, i.line_total
         FROM sales_order_items i JOIN product_variants v ON v.organization_id = i.organization_id AND v.id = i.variant_id
         WHERE i.order_id = $1 ORDER BY i.line_no",
    )
    .bind(order_id)
    .fetch_all(&mut **tx)
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| OrderItem {
            id: r.id,
            line_no: r.line_no,
            variant_id: r.variant_id,
            sku: r.sku,
            description: r.description,
            hsn_code: r.hsn_code,
            quantity: r.quantity,
            unit_price: r.unit_price,
            price_includes_tax: r.price_includes_tax,
            discount_percent: r.discount_percent,
            gst_rate: r.gst_rate,
            discount: r.discount,
            taxable: r.taxable,
            cgst: r.cgst,
            sgst: r.sgst,
            igst: r.igst,
            line_total: r.line_total,
        })
        .collect())
}

pub(crate) async fn load(tx: &mut Tx, id: Uuid) -> ApiResult<Order> {
    let o: OrderRow = sqlx::query_as(
        "SELECT o.order_no, o.channel, o.customer_id, c.name AS customer_name, o.warehouse_id, w.name AS warehouse_name,
                o.status, o.place_of_supply, o.subtotal, o.discount_total, o.taxable_total, o.cgst_total, o.sgst_total,
                o.igst_total, o.round_off, o.grand_total, o.notes, o.external_ref, o.cancel_reason, o.ordered_at,
                u.full_name AS created_by_name, o.approved_at, i.id AS invoice_id, i.invoice_no,
                h.carrier, h.tracking_no, h.dispatched_at, h.delivered_at
         FROM sales_orders o
         JOIN parties c ON c.organization_id = o.organization_id AND c.id = o.customer_id
         JOIN warehouses w ON w.organization_id = o.organization_id AND w.id = o.warehouse_id
         JOIN users u ON u.organization_id = o.organization_id AND u.id = o.created_by
         LEFT JOIN invoices i ON i.organization_id = o.organization_id AND i.order_id = o.id
         LEFT JOIN shipments h ON h.organization_id = o.organization_id AND h.order_id = o.id
         WHERE o.id = $1",
    )
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(ApiError::NotFound("order"))?;
    let shipment = o.carrier.zip(o.dispatched_at).map(|(carrier, dispatched_at)| Shipment {
        carrier,
        tracking_no: o.tracking_no,
        dispatched_at,
        delivered_at: o.delivered_at,
    });
    Ok(Order {
        id,
        order_no: o.order_no,
        channel: channel(&o.channel)?,
        customer_id: o.customer_id,
        customer_name: o.customer_name,
        warehouse_id: o.warehouse_id,
        warehouse_name: o.warehouse_name,
        status: text_enum(&o.status)?,
        place_of_supply: o.place_of_supply,
        totals: o.totals.into(),
        notes: o.notes,
        external_ref: o.external_ref,
        cancel_reason: o.cancel_reason,
        ordered_at: o.ordered_at,
        created_by_name: o.created_by_name,
        approved_at: o.approved_at,
        invoice_id: o.invoice_id,
        invoice_no: o.invoice_no,
        shipment,
        items: load_items(tx, id).await?,
    })
}

/// An order the caller may read; anything else does not exist for them.
pub(crate) async fn get(tx: &mut Tx, s: &Session, id: Uuid) -> ApiResult<Order> {
    s.require("orders.read")?;
    require_visible(tx, s, id).await?;
    load(tx, id).await
}

pub(crate) async fn require_visible(tx: &mut Tx, s: &Session, id: Uuid) -> ApiResult<()> {
    let visible: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM sales_orders WHERE id = $1 AND ($2::uuid IS NULL OR created_by = $2))")
            .bind(id)
            .bind(own_only(s))
            .fetch_one(&mut **tx)
            .await?;
    if visible { Ok(()) } else { Err(ApiError::NotFound("order")) }
}

/// The creator to filter by, or None for callers who see every order.
fn own_only(s: &Session) -> Option<Uuid> {
    (!s.can("orders.read_all")).then_some(s.user_id)
}

macro_rules! order_list {
    ($select:literal, $tail:literal) => {
        concat!(
            "SELECT ",
            $select,
            " FROM sales_orders o JOIN parties c ON c.organization_id = o.organization_id AND c.id = o.customer_id
              JOIN users u ON u.organization_id = o.organization_id AND u.id = o.created_by
              WHERE (o.order_no ILIKE $1 OR c.name ILIKE $1 OR o.external_ref ILIKE $1)
              AND ($2::uuid IS NULL OR o.created_by = $2) AND ($3::text IS NULL OR o.status = $3)
              AND ($4::text IS NULL OR o.channel = $4) AND ($5::uuid IS NULL OR o.customer_id = $5)
              AND ($6::date IS NULL OR o.ordered_at >= $6::timestamp AT TIME ZONE (SELECT timezone FROM organizations WHERE id = app_current_org()))
              AND ($7::date IS NULL OR o.ordered_at < ($7 + 1)::timestamp AT TIME ZONE (SELECT timezone FROM organizations WHERE id = app_current_org())) ",
            $tail
        )
    };
}

#[derive(sqlx::FromRow)]
struct SummaryRow {
    id: Uuid,
    order_no: String,
    channel: String,
    customer_id: Uuid,
    customer_name: String,
    status: String,
    grand_total: Decimal,
    created_by_name: String,
    ordered_at: DateTime<Utc>,
}

pub(crate) async fn list(tx: &mut Tx, s: &Session, l: &ListQuery, f: &OrderFilter) -> ApiResult<Page<OrderSummary>> {
    s.require("orders.read")?;
    check_dates(&[("from", f.from), ("to", f.to)])?;
    let (pattern, status, channel_name) =
        (l.pattern(), f.status.map(OrderStatus::as_str), f.channel.map(Channel::as_str));
    let total = sqlx::query_scalar(order_list!("count(*)", ""))
        .bind(&pattern)
        .bind(own_only(s))
        .bind(status)
        .bind(channel_name)
        .bind(f.customer_id)
        .bind(f.from)
        .bind(f.to)
        .fetch_one(&mut **tx)
        .await?;
    let rows: Vec<SummaryRow> = sqlx::query_as(order_list!(
        "o.id, o.order_no, o.channel, o.customer_id, c.name AS customer_name, o.status, o.grand_total, u.full_name AS created_by_name, o.ordered_at",
        "ORDER BY o.ordered_at DESC, o.id DESC LIMIT $8 OFFSET $9"
    ))
    .bind(&pattern)
    .bind(own_only(s))
    .bind(status)
    .bind(channel_name)
    .bind(f.customer_id)
    .bind(f.from)
    .bind(f.to)
    .bind(l.per_page())
    .bind(l.offset())
    .fetch_all(&mut **tx)
    .await?;
    let items = rows
        .into_iter()
        .map(|r| {
            Ok(OrderSummary {
                id: r.id,
                order_no: r.order_no,
                channel: channel(&r.channel)?,
                customer_id: r.customer_id,
                customer_name: r.customer_name,
                status: text_enum(&r.status)?,
                grand_total: r.grand_total,
                created_by_name: r.created_by_name,
                ordered_at: r.ordered_at,
            })
        })
        .collect::<ApiResult<_>>()?;
    Ok(Page { items, total, page: l.page(), per_page: l.per_page() })
}
