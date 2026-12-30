//! Issuing tax invoices: one invoice line per batch, sales and cost of goods postings.
use std::collections::HashMap;

use businessos_contracts::{
    inventory::MovementKind,
    sales::{Invoice, InvoiceParty, OrderStatus, Totals},
};
use businessos_domain::gst::{LineAmounts, LineInput, round2, split_line};
use chrono::{Days, NaiveDate};
use rust_decimal::RoundingStrategy;
use serde_json::json;
use sqlx::QueryBuilder;

use super::query;
use crate::{
    kernel::{
        ledger::{Account, credit, debit},
        stock::Issued,
        today,
    },
    prelude::*,
    sales::{
        self,
        pricing::{Customer, Warehouse, load_warehouse},
        service,
    },
};

pub(super) struct SoldLine {
    pub variant_id: Uuid,
    pub description: String,
    pub hsn_code: Option<String>,
    pub input: LineInput,
    pub amounts: LineAmounts,
    pub issued: Vec<Issued>,
}

pub(super) struct NewInvoice<'a> {
    pub id: Uuid,
    pub invoice_no: &'a str,
    pub order_id: Uuid,
    pub customer: &'a Customer,
    pub warehouse: &'a Warehouse,
    pub device_id: Option<Uuid>,
    pub date: NaiveDate,
    pub place_of_supply: &'a str,
    pub totals: &'a Totals,
}

/// Saves and posts an invoice whose stock has already been issued.
pub(super) async fn insert(tx: &mut Tx, s: &Session, i: NewInvoice<'_>, sold: &[SoldLine]) -> ApiResult<()> {
    let (name, phone, email) = sqlx::query_as(
        "SELECT coalesce(nullif(trim(legal_name), ''), name), phone, email FROM organizations WHERE id = $1",
    )
    .bind(s.org_id)
    .fetch_one(&mut **tx)
    .await?;
    let w = i.warehouse.clone();
    let seller = InvoiceParty {
        name,
        gstin: w.gstin,
        state_code: w.state_code,
        address: w.address,
        phone,
        email,
        drug_license_no: None,
    };
    let c = i.customer.clone();
    let buyer = InvoiceParty {
        name: c.name,
        gstin: c.gstin,
        state_code: c.state_code,
        address: c.billing_address,
        phone: c.phone,
        email: c.email,
        drug_license_no: c.drug_license_no,
    };
    let due = i.date.checked_add_days(Days::new(c.credit_days.max(0) as u64)).unwrap_or(i.date);
    let t = i.totals;
    sqlx::query(
        "INSERT INTO invoices (id, organization_id, invoice_no, order_id, customer_id, warehouse_id, device_id, invoice_date, due_date,
           place_of_supply, seller, buyer, subtotal, discount_total, taxable_total, cgst_total, sgst_total, igst_total,
           round_off, grand_total, created_by)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,$19,$20,$21)",
    )
    .bind(i.id)
    .bind(s.org_id)
    .bind(i.invoice_no)
    .bind(i.order_id)
    .bind(i.customer.id)
    .bind(i.warehouse.id)
    .bind(i.device_id)
    .bind(i.date)
    .bind(due)
    .bind(i.place_of_supply)
    .bind(sqlx::types::Json(seller))
    .bind(sqlx::types::Json(buyer))
    .bind(t.subtotal)
    .bind(t.discount_total)
    .bind(t.taxable_total)
    .bind(t.cgst_total)
    .bind(t.sgst_total)
    .bind(t.igst_total)
    .bind(t.round_off)
    .bind(t.grand_total)
    .bind(s.user_id)
    .execute(&mut **tx)
    .await?;

    let batch_ids: Vec<Uuid> = sold.iter().flat_map(|l| l.issued.iter().filter_map(|x| x.batch_id)).collect();
    let batches: HashMap<Uuid, (String, Option<NaiveDate>)> =
        sqlx::query_as::<_, (Uuid, String, Option<NaiveDate>)>(
            "SELECT id, batch_no, expiry_date FROM batches WHERE id = ANY($1)",
        )
        .bind(&batch_ids)
        .fetch_all(&mut **tx)
        .await?
        .into_iter()
        .map(|(id, no, expiry)| (id, (no, expiry)))
        .collect();
    let mut rows = Vec::new();
    let mut cost = Decimal::ZERO;
    for l in sold {
        let mut done = Decimal::ZERO;
        for part in &l.issued {
            rows.push((l, part, split_line(&l.amounts, l.input.quantity, done, part.quantity)));
            done += part.quantity;
            cost += part.cost;
        }
        if done != l.input.quantity {
            return Err(anyhow::anyhow!("issued {done} of {} for {}", l.input.quantity, l.description).into());
        }
    }
    for (c, chunk) in rows.chunks(1000).enumerate() {
        let mut q = QueryBuilder::new(
            "INSERT INTO invoice_items (id, organization_id, invoice_id, line_no, variant_id, batch_id, description, hsn_code,
               batch_no, expiry_date, quantity, unit_price, price_includes_tax, discount_percent, gst_rate,
               discount, taxable, cgst, sgst, igst, line_total, unit_cost, cost, sold_short, shortfall_id) ",
        );
        q.push_values(chunk.iter().enumerate(), |mut b, (n, (l, part, a))| {
            let batch = part.batch_id.and_then(|id| batches.get(&id));
            b.push_bind(Uuid::now_v7())
                .push_bind(s.org_id)
                .push_bind(i.id)
                .push_bind((c * 1000 + n) as i32 + 1)
                .push_bind(l.variant_id)
                .push_bind(part.batch_id)
                .push_bind(&l.description)
                .push_bind(&l.hsn_code)
                .push_bind(batch.map(|b| &b.0))
                .push_bind(batch.and_then(|b| b.1))
                .push_bind(part.quantity)
                .push_bind(l.input.unit_price)
                .push_bind(l.input.price_includes_tax)
                .push_bind(l.input.discount_percent)
                .push_bind(l.input.gst_rate)
                .push_bind(a.discount)
                .push_bind(a.taxable)
                .push_bind(a.cgst)
                .push_bind(a.sgst)
                .push_bind(a.igst)
                .push_bind(a.total)
                .push_bind(
                    (part.cost / part.quantity)
                        .round_dp_with_strategy(4, RoundingStrategy::MidpointAwayFromZero),
                )
                .push_bind(part.cost)
                .push_bind(part.shortfall.is_some())
                .push_bind(part.shortfall);
        });
        q.build().execute(&mut **tx).await?;
    }

    let sales = ledger::Entry {
        date: i.date,
        ref_type: "invoice",
        ref_id: i.id,
        narration: format!("Invoice {}", i.invoice_no),
        lines: vec![
            debit(Account::Receivable, t.grand_total).party(i.customer.id),
            credit(Account::Sales, t.taxable_total),
            credit(Account::OutputCgst, t.cgst_total),
            credit(Account::OutputSgst, t.sgst_total),
            credit(Account::OutputIgst, t.igst_total),
            credit(Account::RoundOff, t.round_off),
        ],
    };
    ledger::post(tx, s, sales).await?;
    let cogs = ledger::Entry {
        date: i.date,
        ref_type: "invoice_cogs",
        ref_id: i.id,
        narration: format!("Cost of goods, invoice {}", i.invoice_no),
        lines: vec![debit(Account::CostOfGoods, cost), credit(Account::Inventory, cost)],
    };
    ledger::post(tx, s, cogs).await?;
    let details = json!({"invoice_no": i.invoice_no, "order_id": i.order_id, "grand_total": t.grand_total});
    audit::record(tx, s, "invoice.created", "invoice", i.id, details).await
}

pub(crate) async fn invoice_order(tx: &mut Tx, s: &Session, order_id: Uuid) -> ApiResult<Invoice> {
    s.require("invoices.create")?;
    let order = service::lock(tx, s, order_id).await?;
    order.require_status(OrderStatus::Approved, "invoiced")?;
    // Moves the amount from "committed" to "outstanding": must not happen in the middle of a credit check.
    let customer = Customer::lock(tx, order.customer_id).await?;
    let warehouse = load_warehouse(tx, Some(order.warehouse_id)).await?;
    order.require_same_registration(&warehouse)?;
    let date = today(tx).await?;
    let expired: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM stock_reservations r JOIN batches b ON b.organization_id = r.organization_id AND b.id = r.batch_id
         WHERE r.order_id = $1 AND r.status = 'active' AND b.expiry_date < $2)",
    )
    .bind(order_id)
    .bind(date)
    .fetch_one(&mut **tx)
    .await?;
    if expired {
        stock::release_order(tx, order_id).await?;
        stock::reserve_order(tx, s, order_id, date).await?;
    }
    let id = Uuid::now_v7();
    let source = stock::Source { kind: MovementKind::Sale, ref_type: "invoice", ref_id: id, reason: None };
    let mut issued: HashMap<Uuid, Vec<Issued>> = HashMap::new();
    for (item, i) in stock::consume_order(tx, s, order_id, source).await? {
        issued.entry(item).or_default().push(i);
    }
    let detail = sales::query::load(tx, order_id).await?;
    let sold: Vec<SoldLine> = detail
        .items
        .into_iter()
        .map(|l| SoldLine {
            variant_id: l.variant_id,
            description: l.description,
            hsn_code: l.hsn_code,
            input: LineInput {
                quantity: l.quantity,
                unit_price: l.unit_price,
                price_includes_tax: l.price_includes_tax,
                discount_percent: l.discount_percent,
                gst_rate: l.gst_rate,
            },
            amounts: LineAmounts {
                gross: round2(l.quantity * l.unit_price),
                discount: l.discount,
                taxable: l.taxable,
                cgst: l.cgst,
                sgst: l.sgst,
                igst: l.igst,
                total: l.line_total,
            },
            issued: issued.remove(&l.id).unwrap_or_default(),
        })
        .collect();
    let invoice_no = numbering::next(tx, s.org_id, "INV", date).await?;
    let new = NewInvoice {
        id,
        invoice_no: &invoice_no,
        order_id,
        customer: &customer,
        warehouse: &warehouse,
        device_id: None,
        date,
        place_of_supply: &detail.place_of_supply,
        totals: &detail.totals,
    };
    insert(tx, s, new, &sold).await?;
    service::set_status(tx, order_id, OrderStatus::Invoiced).await?;
    query::load(tx, id).await
}
