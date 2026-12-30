use std::collections::HashMap;

use businessos_contracts::{
    inventory::MovementKind,
    sales::{CreditNote, ReturnRequest},
};
use businessos_domain::gst::{LineAmounts, round2, split_line};
use serde_json::json;
use sqlx::QueryBuilder;

use super::query;
use crate::{
    kernel::{
        ledger::{Account, credit, debit},
        stock::{Source, StockKey},
        today,
    },
    prelude::*,
    sales::{
        pricing::Customer,
        support::{MAX_LINES, valid_quantity},
    },
};

#[derive(sqlx::FromRow)]
struct Header {
    invoice_no: String,
    warehouse_id: Uuid,
    grand_total: Decimal,
    amount_settled: Decimal,
}

#[derive(sqlx::FromRow)]
struct Item {
    id: Uuid,
    variant_id: Uuid,
    batch_id: Option<Uuid>,
    description: String,
    quantity: Decimal,
    returned: Decimal,
    discount: Decimal,
    taxable: Decimal,
    cgst: Decimal,
    sgst: Decimal,
    igst: Decimal,
    line_total: Decimal,
    cost: Decimal,
    sold_short: bool,
    shortfall_id: Option<Uuid>,
}

pub(crate) async fn create(
    tx: &mut Tx,
    s: &Session,
    invoice_id: Uuid,
    req: &ReturnRequest,
) -> ApiResult<CreditNote> {
    s.require("returns.create")?;
    Validator::new()
        .text("reason", &req.reason, 500)
        .check((1..=MAX_LINES).contains(&req.items.len()), "items", "must have 1 to 500 lines")
        .finish()?;
    let (order_id, customer_id): (Uuid, Uuid) =
        sqlx::query_as("SELECT order_id, customer_id FROM invoices WHERE id = $1")
            .bind(invoice_id)
            .fetch_optional(&mut **tx)
            .await?
            .ok_or(ApiError::NotFound("invoice"))?;
    sqlx::query("SELECT 1 FROM sales_orders WHERE id = $1 FOR UPDATE")
        .bind(order_id)
        .execute(&mut **tx)
        .await?;
    let customer = Customer::lock(tx, customer_id).await?;
    let invoice: Header = sqlx::query_as(
        "SELECT invoice_no, warehouse_id, grand_total, amount_settled FROM invoices WHERE id = $1 FOR UPDATE",
    )
    .bind(invoice_id)
    .fetch_one(&mut **tx)
    .await?;
    let mut items: Vec<Item> = sqlx::query_as(
        "SELECT t.id, t.variant_id, t.batch_id, t.description, t.quantity, t.discount, t.taxable, t.cgst, t.sgst, t.igst, t.line_total, t.cost, t.sold_short, t.shortfall_id,
                (SELECT coalesce(sum(c.quantity), 0) FROM credit_note_items c
                 WHERE c.organization_id = t.organization_id AND c.invoice_item_id = t.id) AS returned
         FROM invoice_items t WHERE t.invoice_id = $1 ORDER BY t.line_no",
    )
    .bind(invoice_id)
    .fetch_all(&mut **tx)
    .await?;
    let position: HashMap<Uuid, usize> = items.iter().enumerate().map(|(n, i)| (i.id, n)).collect();

    let mut lines = Vec::with_capacity(req.items.len());
    for (n, r) in req.items.iter().enumerate() {
        let at = |f: &str| format!("items[{n}].{f}");
        let &index = position
            .get(&r.invoice_item_id)
            .ok_or_else(|| ApiError::field(at("invoice_item_id"), "is not a line of this invoice"))?;
        if !valid_quantity(r.quantity) {
            return Err(ApiError::field(at("quantity"), "must be positive with at most 3 decimals"));
        }
        let item = &mut items[index];
        let left = item.quantity - item.returned;
        if r.quantity > left {
            let message = format!("{}: only {} can still be returned", item.description, left.normalize());
            return Err(ApiError::field(at("quantity"), message));
        }
        let whole = LineAmounts {
            gross: item.line_total,
            discount: item.discount,
            taxable: item.taxable,
            cgst: item.cgst,
            sgst: item.sgst,
            igst: item.igst,
            total: item.line_total,
        };
        // Shares of the line, so that a complete return gives back exactly what it cost.
        let share = |qty| round2(item.cost * qty / item.quantity);
        let cost = share(item.returned + r.quantity) - share(item.returned);
        lines.push((index, r, split_line(&whole, item.quantity, item.returned, r.quantity), cost));
        item.returned += r.quantity;
    }
    let sum = |f: fn(&LineAmounts) -> Decimal| lines.iter().map(|l| f(&l.2)).sum::<Decimal>();
    let (taxable, cgst, sgst, igst) = (sum(|a| a.taxable), sum(|a| a.cgst), sum(|a| a.sgst), sum(|a| a.igst));
    let exact = taxable + cgst + sgst + igst;
    let credited: Decimal =
        sqlx::query_scalar("SELECT coalesce(sum(grand_total), 0) FROM credit_notes WHERE invoice_id = $1")
            .bind(invoice_id)
            .fetch_one(&mut **tx)
            .await?;
    let remaining = invoice.grand_total - credited;
    let complete = items.iter().all(|i| i.returned == i.quantity);
    // An invoice rounded down is worth less than its lines, hence the cap on partial returns.
    let grand_total = if complete { remaining } else { exact.min(remaining) };
    let round_off = grand_total - exact;

    let settled_on_invoice = grand_total.min(invoice.grand_total - invoice.amount_settled);

    let id = Uuid::now_v7();
    lines.sort_by_key(|l| l.0);
    let variants: Vec<Uuid> = lines.iter().map(|l| items[l.0].variant_id).collect();
    stock::lock(tx, &[invoice.warehouse_id], &variants).await?;
    let (mut cost, mut shortfall) = (Decimal::ZERO, Decimal::ZERO);
    for (index, r, _, line_cost) in lines.iter_mut() {
        if !r.restock {
            *line_cost = Decimal::ZERO;
            continue;
        }
        let i = &items[*index];
        let key =
            StockKey { warehouse_id: invoice.warehouse_id, variant_id: i.variant_id, batch_id: i.batch_id };
        let source = Source {
            kind: MovementKind::SaleReturn,
            ref_type: "credit_note",
            ref_id: id,
            reason: Some(req.reason.trim()),
        };
        if let Some(id) = i.shortfall_id {
            let (known, beyond) = stock::take_back(tx, s, key, id, r.quantity, source).await?;
            *line_cost = known;
            cost += known;
            shortfall += beyond;
            continue;
        }
        if i.sold_short {
            *line_cost = stock::current_cost(tx, s, key, r.quantity).await?;
        }
        shortfall += stock::receive(tx, s, key, r.quantity, *line_cost, source).await?;
        cost += *line_cost;
    }

    let date = today(tx).await?;
    let no = numbering::next(tx, s.org_id, "CRN", date).await?;
    sqlx::query(
        "INSERT INTO credit_notes (id, organization_id, credit_note_no, invoice_id, customer_id, reason, taxable_total, cgst_total,
           sgst_total, igst_total, round_off, grand_total, settled_on_invoice, created_by)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14)",
    )
    .bind(id)
    .bind(s.org_id)
    .bind(&no)
    .bind(invoice_id)
    .bind(customer.id)
    .bind(req.reason.trim())
    .bind(taxable)
    .bind(cgst)
    .bind(sgst)
    .bind(igst)
    .bind(round_off)
    .bind(grand_total)
    .bind(settled_on_invoice)
    .bind(s.user_id)
    .execute(&mut **tx)
    .await?;
    let mut q = QueryBuilder::new(
        "INSERT INTO credit_note_items (id, organization_id, credit_note_id, invoice_item_id, quantity, restock, taxable, cgst, sgst, igst, line_total, cost) ",
    );
    q.push_values(&lines, |mut b, (_, r, a, cost)| {
        b.push_bind(Uuid::now_v7())
            .push_bind(s.org_id)
            .push_bind(id)
            .push_bind(r.invoice_item_id)
            .push_bind(r.quantity)
            .push_bind(r.restock)
            .push_bind(a.taxable)
            .push_bind(a.cgst)
            .push_bind(a.sgst)
            .push_bind(a.igst)
            .push_bind(a.total)
            .push_bind(cost);
    });
    q.build().execute(&mut **tx).await?;
    sqlx::query("UPDATE invoices SET amount_settled = amount_settled + $2 WHERE id = $1")
        .bind(invoice_id)
        .bind(settled_on_invoice)
        .execute(&mut **tx)
        .await?;

    let returned = ledger::Entry {
        date,
        ref_type: "credit_note",
        ref_id: id,
        narration: format!("Credit note {no} for invoice {}", invoice.invoice_no),
        lines: vec![
            debit(Account::SalesReturns, taxable),
            debit(Account::OutputCgst, cgst),
            debit(Account::OutputSgst, sgst),
            debit(Account::OutputIgst, igst),
            debit(Account::RoundOff, round_off),
            credit(Account::Receivable, grand_total).party(customer.id),
        ],
    };
    ledger::post(tx, s, returned).await?;
    let restocked = ledger::Entry {
        date,
        ref_type: "credit_note_cogs",
        ref_id: id,
        narration: format!("Goods returned, credit note {no}"),
        lines: vec![debit(Account::Inventory, cost), credit(Account::CostOfGoods, cost)],
    };
    ledger::post(tx, s, restocked).await?;
    stock::post_shortfall_cost(tx, s, date, (id, &no), shortfall).await?;
    let details = json!({"credit_note_no": no, "invoice_id": invoice_id, "grand_total": grand_total, "reason": req.reason.trim()});
    audit::record(tx, s, "credit_note.created", "credit_note", id, details).await?;
    query::load_credit_note(tx, id).await
}
