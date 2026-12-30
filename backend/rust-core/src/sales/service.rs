//! Order lifecycle. Lock order everywhere: order, customer, invoices, stock, numbering.
use businessos_contracts::{
    Channel,
    sales::{ApproveOrderRequest, CancelOrderRequest, DispatchRequest, Order, OrderInput, OrderStatus},
};
use chrono::{DateTime, Utc};
use serde_json::json;
use sqlx::QueryBuilder;

use super::{
    pricing::{Customer, Priced, Trust, Warehouse, load_warehouse, price_lines},
    query,
    support::{check_instant, check_optional, text_enum},
};
use crate::{
    kernel::{local_date, today, validate::clean},
    prelude::*,
};

pub(crate) struct NewOrder<'a> {
    pub id: Uuid,
    pub order_no: &'a str,
    pub channel: Channel,
    pub customer: &'a Customer,
    pub warehouse: &'a Warehouse,
    pub status: OrderStatus,
    pub notes: Option<String>,
    pub external_ref: Option<String>,
    pub ordered_at: DateTime<Utc>,
}

/// Saves the order and its lines; returns the line ids in order.
pub(crate) async fn insert(tx: &mut Tx, s: &Session, o: NewOrder<'_>, p: &Priced) -> ApiResult<Vec<Uuid>> {
    let approved = (o.status != OrderStatus::PendingApproval).then_some(s.user_id);
    let t = &p.totals;
    sqlx::query(
        "INSERT INTO sales_orders (id, organization_id, order_no, channel, customer_id, warehouse_id, status, place_of_supply,
           subtotal, discount_total, taxable_total, cgst_total, sgst_total, igst_total, round_off, grand_total,
           notes, external_ref, ordered_at, approved_by, approved_at, created_by, seller_registered)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,$19,$20,
                 CASE WHEN $20::uuid IS NOT NULL THEN now() END,$21,$22)",
    )
    .bind(o.id)
    .bind(s.org_id)
    .bind(o.order_no)
    .bind(o.channel.as_str())
    .bind(o.customer.id)
    .bind(o.warehouse.id)
    .bind(o.status.as_str())
    .bind(&p.place_of_supply)
    .bind(t.subtotal)
    .bind(t.discount_total)
    .bind(t.taxable_total)
    .bind(t.cgst_total)
    .bind(t.sgst_total)
    .bind(t.igst_total)
    .bind(t.round_off)
    .bind(t.grand_total)
    .bind(o.notes)
    .bind(o.external_ref)
    .bind(o.ordered_at)
    .bind(approved)
    .bind(s.user_id)
    .bind(o.warehouse.charges_gst())
    .execute(&mut **tx)
    .await?;
    let ids: Vec<Uuid> = p.lines.iter().map(|_| Uuid::now_v7()).collect();
    let mut q = QueryBuilder::new(
        "INSERT INTO sales_order_items (id, organization_id, order_id, line_no, variant_id, description, hsn_code, quantity,
           unit_price, price_includes_tax, discount_percent, gst_rate, discount, taxable, cgst, sgst, igst, line_total) ",
    );
    q.push_values(p.lines.iter().zip(&ids).enumerate(), |mut b, (n, (l, id))| {
        b.push_bind(*id)
            .push_bind(s.org_id)
            .push_bind(o.id)
            .push_bind(n as i32 + 1)
            .push_bind(l.variant_id)
            .push_bind(&l.description)
            .push_bind(&l.hsn_code)
            .push_bind(l.input.quantity)
            .push_bind(l.input.unit_price)
            .push_bind(l.input.price_includes_tax)
            .push_bind(l.input.discount_percent)
            .push_bind(l.input.gst_rate)
            .push_bind(l.amounts.discount)
            .push_bind(l.amounts.taxable)
            .push_bind(l.amounts.cgst)
            .push_bind(l.amounts.sgst)
            .push_bind(l.amounts.igst)
            .push_bind(l.amounts.total);
    });
    q.build().execute(&mut **tx).await?;
    Ok(ids)
}

pub(crate) async fn create(tx: &mut Tx, s: &Session, input: &OrderInput) -> ApiResult<Order> {
    s.require("orders.create")?;
    if input.channel == Channel::Pos {
        return Err(ApiError::field("channel", "counter sales go through /pos/sales"));
    }
    let (notes, external_ref) = (clean(input.notes.clone()), clean(input.external_ref.clone()));
    let mut v = Validator::new();
    check_optional(&mut v, "notes", notes.as_deref(), 2000);
    check_optional(&mut v, "external_ref", external_ref.as_deref(), 100);
    v.finish()?;
    let ordered_at = input.ordered_at.unwrap_or_else(Utc::now);
    check_instant("ordered_at", ordered_at)?;

    let customer = Customer::load(tx, input.customer_id).await?;
    let warehouse = load_warehouse(tx, input.warehouse_id).await?;
    let priced = price_lines(tx, s, input.channel, &customer, &warehouse, &input.items, Trust::Order).await?;
    let id = input.id.unwrap_or_else(Uuid::now_v7);
    let date = local_date(tx, ordered_at).await?;
    let order_no = numbering::next(tx, s.org_id, "ORD", date).await?;
    let new = NewOrder {
        id,
        order_no: &order_no,
        channel: input.channel,
        customer: &customer,
        warehouse: &warehouse,
        status: OrderStatus::PendingApproval,
        notes,
        external_ref,
        ordered_at,
    };
    insert(tx, s, new, &priced).await?;
    let details = json!({"order_no": order_no, "grand_total": priced.totals.grand_total});
    audit::record(tx, s, "order.created", "order", id, details).await?;
    query::load(tx, id).await
}

#[derive(sqlx::FromRow)]
pub(crate) struct Locked {
    pub order_no: String,
    pub customer_id: Uuid,
    pub warehouse_id: Uuid,
    pub created_by: Uuid,
    pub grand_total: Decimal,
    status: String,
    seller_registered: bool,
}

impl Locked {
    /// The order still has the right tax: the seller has not got or lost its GSTIN since.
    pub fn require_same_registration(&self, warehouse: &Warehouse) -> ApiResult<()> {
        warehouse.require_registered()?;
        if self.seller_registered == warehouse.charges_gst() {
            return Ok(());
        }
        let (now, then) =
            if self.seller_registered { ("no longer has", "with") } else { ("now has", "without") };
        Err(ApiError::conflict(
            "INVALID_STATE",
            format!(
                "{} {now} a GSTIN but order {} was priced {then} GST; cancel it and enter it again",
                warehouse.name, self.order_no
            ),
        ))
    }

    pub fn status(&self) -> ApiResult<OrderStatus> {
        text_enum(&self.status)
    }

    pub fn require_status(&self, needed: OrderStatus, action: &str) -> ApiResult<()> {
        if self.status()? == needed { Ok(()) } else { Err(self.refuse(action)) }
    }

    pub fn refuse(&self, action: &str) -> ApiError {
        let status = self.status.replace('_', " ");
        ApiError::conflict(
            "INVALID_STATE",
            format!("order {} is {status} and cannot be {action}", self.order_no),
        )
    }
}

/// Locks an order the caller may see.
pub(crate) async fn lock(tx: &mut Tx, s: &Session, id: Uuid) -> ApiResult<Locked> {
    sqlx::query_as::<_, Locked>(
        "SELECT order_no, customer_id, warehouse_id, created_by, grand_total, status, seller_registered FROM sales_orders WHERE id = $1 FOR UPDATE",
    )
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?
    .filter(|o| o.created_by == s.user_id || s.can("orders.read_all"))
    .ok_or(ApiError::NotFound("order"))
}

pub(crate) async fn set_status(tx: &mut Tx, id: Uuid, status: OrderStatus) -> ApiResult<()> {
    sqlx::query("UPDATE sales_orders SET status = $2 WHERE id = $1")
        .bind(id)
        .bind(status.as_str())
        .execute(&mut **tx)
        .await?;
    Ok(())
}

pub(crate) async fn approve(
    tx: &mut Tx,
    s: &Session,
    id: Uuid,
    req: &ApproveOrderRequest,
) -> ApiResult<Order> {
    s.require("orders.approve")?;
    if req.override_credit {
        s.require("orders.override_credit")?;
    }
    let order = lock(tx, s, id).await?;
    order.require_status(OrderStatus::PendingApproval, "approved")?;
    let customer = Customer::lock(tx, order.customer_id).await?;
    customer.require_approved()?;
    let inactive: Option<String> = sqlx::query_scalar(
        "SELECT i.description FROM sales_order_items i
         JOIN product_variants v ON v.organization_id = i.organization_id AND v.id = i.variant_id
         JOIN products p ON p.organization_id = v.organization_id AND p.id = v.product_id
         WHERE i.order_id = $1 AND NOT (v.is_active AND p.is_active)
         UNION ALL SELECT name FROM warehouses WHERE id = $2 AND NOT is_active LIMIT 1",
    )
    .bind(id)
    .bind(order.warehouse_id)
    .fetch_optional(&mut **tx)
    .await?;
    if let Some(name) = inactive {
        return Err(ApiError::conflict("INVALID_STATE", format!("{name} is no longer active")));
    }
    order.require_same_registration(&load_warehouse(tx, Some(order.warehouse_id)).await?)?;
    if !req.override_credit {
        customer.require_credit(tx, order.grand_total).await?;
    }
    sqlx::query(
        "UPDATE sales_orders SET status = 'approved', approved_by = $2, approved_at = now() WHERE id = $1",
    )
    .bind(id)
    .bind(s.user_id)
    .execute(&mut **tx)
    .await?;
    let date = today(tx).await?;
    stock::reserve_order(tx, s, id, date).await?;
    let details = json!({"order_no": order.order_no, "override_credit": req.override_credit});
    audit::record(tx, s, "order.approved", "order", id, details).await?;
    query::load(tx, id).await
}

pub(crate) async fn cancel(tx: &mut Tx, s: &Session, id: Uuid, req: &CancelOrderRequest) -> ApiResult<Order> {
    Validator::new().text("reason", &req.reason, 500).finish()?;
    let order = lock(tx, s, id).await?;
    let status = order.status()?;
    if !(status == OrderStatus::PendingApproval && order.created_by == s.user_id) {
        s.require("orders.approve")?;
    }
    match status {
        OrderStatus::PendingApproval => {}
        OrderStatus::Approved => stock::release_order(tx, id).await?,
        _ => return Err(order.refuse("cancelled")),
    }
    sqlx::query("UPDATE sales_orders SET status = 'cancelled', cancel_reason = $2 WHERE id = $1")
        .bind(id)
        .bind(req.reason.trim())
        .execute(&mut **tx)
        .await?;
    let details = json!({"order_no": order.order_no, "reason": req.reason.trim(), "was": status.as_str()});
    audit::record(tx, s, "order.cancelled", "order", id, details).await?;
    query::load(tx, id).await
}

pub(crate) async fn dispatch(tx: &mut Tx, s: &Session, id: Uuid, req: &DispatchRequest) -> ApiResult<Order> {
    s.require("orders.fulfil")?;
    let tracking = clean(req.tracking_no.clone());
    let mut v = Validator::new();
    v.text("carrier", &req.carrier, 200);
    check_optional(&mut v, "tracking_no", tracking.as_deref(), 200);
    v.finish()?;
    let order = lock(tx, s, id).await?;
    order.require_status(OrderStatus::Invoiced, "dispatched")?;
    let goods_left: bool = sqlx::query_scalar(
        "SELECT (SELECT sum(t.quantity) FROM invoices i JOIN invoice_items t ON t.organization_id = i.organization_id AND t.invoice_id = i.id
                 WHERE i.order_id = $1)
              > (SELECT coalesce(sum(c.quantity), 0) FROM invoices i
                 JOIN invoice_items t ON t.organization_id = i.organization_id AND t.invoice_id = i.id
                 JOIN credit_note_items c ON c.organization_id = t.organization_id AND c.invoice_item_id = t.id
                 WHERE i.order_id = $1)",
    )
    .bind(id)
    .fetch_one(&mut **tx)
    .await?;
    if !goods_left {
        return Err(ApiError::conflict(
            "INVALID_STATE",
            format!("order {} was returned in full", order.order_no),
        ));
    }
    sqlx::query(
        "INSERT INTO shipments (id, organization_id, order_id, carrier, tracking_no, created_by) VALUES ($1,$2,$3,$4,$5,$6)",
    )
    .bind(Uuid::now_v7())
    .bind(s.org_id)
    .bind(id)
    .bind(req.carrier.trim())
    .bind(&tracking)
    .bind(s.user_id)
    .execute(&mut **tx)
    .await?;
    set_status(tx, id, OrderStatus::Dispatched).await?;
    let details = json!({"order_no": order.order_no, "carrier": req.carrier.trim(), "tracking_no": tracking});
    audit::record(tx, s, "order.dispatched", "order", id, details).await?;
    query::load(tx, id).await
}

pub(crate) async fn deliver(tx: &mut Tx, s: &Session, id: Uuid) -> ApiResult<Order> {
    s.require("orders.fulfil")?;
    let order = lock(tx, s, id).await?;
    order.require_status(OrderStatus::Dispatched, "delivered")?;
    sqlx::query("UPDATE shipments SET delivered_at = now() WHERE order_id = $1")
        .bind(id)
        .execute(&mut **tx)
        .await?;
    set_status(tx, id, OrderStatus::Delivered).await?;
    audit::record(tx, s, "order.delivered", "order", id, json!({"order_no": order.order_no})).await?;
    query::load(tx, id).await
}
