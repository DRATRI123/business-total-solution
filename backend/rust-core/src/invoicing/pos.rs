//! Counter sales: order, invoice, stock issue and receipts in one transaction.
use businessos_contracts::{
    Channel,
    finance::PaymentDirection,
    inventory::MovementKind,
    parties::PartyStatus,
    sales::{OfflineBill, OrderStatus, PosSaleInput, PosSaleResult},
};
use businessos_domain::numbering::parse_document_no;
use chrono::{NaiveDate, Utc};
use serde_json::json;

use super::{
    issue::{self, NewInvoice, SoldLine},
    query,
};
use crate::{
    kernel::{local_date, validate::clean},
    payments::service::{NewPayment, record},
    prelude::*,
    sales::{
        pricing::{Customer, Trust, load_warehouse, price_lines},
        service::{self, NewOrder},
        support::{check_optional, check_posting_instant, totals},
    },
};

struct Till {
    code: String,
    warehouse_id: Option<Uuid>,
    serial: i64,
}

async fn verify_bill(tx: &mut Tx, bill: &OfflineBill, date: NaiveDate) -> ApiResult<Till> {
    let (code, warehouse_id, active): (String, Option<Uuid>, bool) =
        sqlx::query_as("SELECT code, warehouse_id, is_active FROM devices WHERE id = $1")
            .bind(bill.device_id)
            .fetch_optional(&mut **tx)
            .await?
            .ok_or(ApiError::NotFound("device"))?;
    if !active {
        return Err(ApiError::conflict("INVALID_STATE", format!("device {code} is deactivated")));
    }
    let serial = parse_document_no(&bill.invoice_no, &code, date).ok_or_else(|| {
        ApiError::field(
            "offline.invoice_no",
            format!("is not a number of device {code} for that fiscal year"),
        )
    })?;
    let taken: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM invoices WHERE invoice_no = $1)")
        .bind(&bill.invoice_no)
        .fetch_one(&mut **tx)
        .await?;
    if taken {
        return Err(ApiError::conflict("DUPLICATE", format!("bill {} already exists", bill.invoice_no)));
    }
    Ok(Till { code, warehouse_id, serial })
}

pub(crate) async fn sell(tx: &mut Tx, s: &Session, input: &PosSaleInput) -> ApiResult<PosSaleResult> {
    s.require("pos.sell")?;
    let mut v = Validator::new();
    v.check(input.tenders.len() <= 20, "tenders", "has too many lines");
    for (n, t) in input.tenders.iter().enumerate() {
        let amount = format!("tenders[{n}].amount");
        v.money(amount.clone(), t.amount).check(t.amount > Decimal::ZERO, amount, "must be above zero");
        check_optional(&mut v, &format!("tenders[{n}].reference"), t.reference.as_deref(), 200);
    }
    v.finish()?;
    let sold_at = input.offline.as_ref().map_or_else(Utc::now, |b| b.billed_at);
    check_posting_instant(s, "offline.billed_at", sold_at)?;
    let date = local_date(tx, sold_at).await?;
    let till = match &input.offline {
        Some(bill) => Some(verify_bill(tx, bill, date).await?),
        None => None,
    };

    let customer_id = match input.customer_id {
        Some(id) => id,
        None => sqlx::query_scalar("SELECT id FROM parties WHERE kind = 'customer' AND code = 'WALKIN'")
            .fetch_optional(&mut **tx)
            .await?
            .ok_or(ApiError::NotFound("walk-in customer"))?,
    };
    let customer = Customer::load(tx, customer_id).await?;
    let mut warnings = Vec::new();
    if till.is_some() && customer.status()? == PartyStatus::Pending {
        warnings.push(format!("{} is awaiting approval", customer.name));
    } else {
        customer.require_approved()?;
    }
    let warehouse_id = input.warehouse_id.or(till.as_ref().and_then(|t| t.warehouse_id));
    let warehouse = load_warehouse(tx, warehouse_id).await?;
    if let Some(t) = till.as_ref().filter(|t| t.warehouse_id.is_some_and(|w| w != warehouse.id)) {
        warnings.push(format!("till {} belongs to another warehouse than {}", t.code, warehouse.name));
    }
    let trust = if till.is_some() { Trust::OfflineBill } else { Trust::Counter };
    let mut priced = price_lines(tx, s, Channel::Pos, &customer, &warehouse, &input.items, trust).await?;
    warnings.append(&mut priced.warnings);

    let total = priced.totals.grand_total;
    if let Some(bill) = input.offline.as_ref().filter(|b| b.grand_total != total) {
        let message = format!("is {} but the lines add up to {total}", bill.grand_total);
        return Err(ApiError::field("offline.grand_total", message));
    }
    let paid: Decimal = input.tenders.iter().map(|t| t.amount).sum();
    if paid > total {
        return Err(ApiError::field("tenders", format!("add up to {paid}, more than the total of {total}")));
    }
    if paid < total {
        // A bill paid in full leaves the balance unchanged, so only credit sales queue for this lock.
        let customer = Customer::lock(tx, customer_id).await?;
        if customer.is_walk_in() || customer.status()? != PartyStatus::Approved {
            let message = format!("{} has no credit; {} is still to be paid", customer.name, total - paid);
            return Err(ApiError::conflict("CREDIT_LIMIT_EXCEEDED", message));
        }
        match customer.require_credit(tx, total - paid).await {
            // The till knew an older balance. The customer has the goods, so the debt has to be in the books.
            Err(ApiError::Conflict { code: "CREDIT_LIMIT_EXCEEDED", message }) if till.is_some() => {
                warnings.push(message)
            }
            r => r?,
        }
    }

    // Order and invoice share the id the till generated.
    let id = input.id;
    let wanted: Vec<(Uuid, Decimal)> =
        priced.lines.iter().map(|l| (l.variant_id, l.input.quantity)).collect();
    let source = stock::Source { kind: MovementKind::Sale, ref_type: "invoice", ref_id: id, reason: None };
    let issued =
        stock::issue_fefo(tx, s, warehouse.id, &wanted, date, till.is_some(), source, &mut warnings).await?;

    let order_no = numbering::next(tx, s.org_id, "ORD", date).await?;
    let order = NewOrder {
        id,
        order_no: &order_no,
        channel: Channel::Pos,
        customer: &customer,
        warehouse: &warehouse,
        status: OrderStatus::Delivered,
        notes: None,
        external_ref: None,
        ordered_at: sold_at,
    };
    service::insert(tx, s, order, &priced).await?;
    let invoice_no = match (&input.offline, &till) {
        (Some(bill), Some(till)) => {
            warnings.extend(numbering::observe(tx, s.org_id, &till.code, date, till.serial).await?);
            bill.invoice_no.clone()
        }
        _ => numbering::next(tx, s.org_id, "POS", date).await?,
    };
    let document = totals(&priced.totals);
    let sold: Vec<SoldLine> = priced
        .lines
        .into_iter()
        .zip(issued)
        .map(|(l, issued)| SoldLine {
            variant_id: l.variant_id,
            description: l.description,
            hsn_code: l.hsn_code,
            input: l.input,
            amounts: l.amounts,
            issued,
        })
        .collect();
    let invoice = NewInvoice {
        id,
        invoice_no: &invoice_no,
        order_id: id,
        customer: &customer,
        warehouse: &warehouse,
        device_id: input.offline.as_ref().map(|b| b.device_id),
        date,
        place_of_supply: &priced.place_of_supply,
        totals: &document,
    };
    issue::insert(tx, s, invoice, &sold).await?;
    for t in &input.tenders {
        let receipt = NewPayment {
            id: Uuid::now_v7(),
            direction: PaymentDirection::In,
            party_id: customer.id,
            method: t.method,
            amount: t.amount,
            reference: clean(t.reference.clone()),
            notes: None,
            paid_at: sold_at,
            date,
            allocations: &[(id, t.amount)],
            refund: false,
        };
        record(tx, s, receipt).await?;
    }
    if let Some(bill) = input.offline.as_ref().filter(|_| !warnings.is_empty()) {
        // The goods are gone, so the bill stands; whoever checks the audit log decides whether it was right.
        let details =
            json!({"invoice_no": bill.invoice_no, "device_id": bill.device_id, "differences": warnings});
        audit::record(tx, s, "offline_bill.accepted_with_differences", "invoice", id, details).await?;
    }
    Ok(PosSaleResult { order_id: id, invoice: query::load(tx, id).await?, warnings })
}
