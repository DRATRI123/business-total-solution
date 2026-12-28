//! Counter sales: what the till shows while billing, and the receipt.

use std::collections::BTreeMap;

use businessos_domain::{credit::CreditPosition, gst::registration};
use businessos_offline_core::{
    CatalogHit, Draft, Error, LocalCustomer, LocalDocument, Priced, PricedLine, Store,
    contracts::{
        finance::PaymentMethod,
        sales::{OrderInput, OrderItemInput, PosSaleInput, PosTender, Quote, QuoteLine, Totals},
    },
};
use chrono::{DateTime, Utc};
use rust_decimal::{Decimal, RoundingStrategy, dec};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::{Failure, Result};

/// One payment line as typed. For cash, what the customer handed over.
#[derive(Debug, Clone, Deserialize)]
pub struct TenderEntry {
    pub method: PaymentMethod,
    pub amount: Option<Decimal>,
    pub reference: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TenderProblem {
    /// Not an amount of money.
    Invalid,
    /// UPI, card or bank above the bill: a typing mistake, as only cash gives change.
    TooMuch,
    NotPaid,
    CreditExceeded,
}

#[derive(Debug, Clone, Serialize)]
pub struct Settlement {
    pub tenders: Vec<PosTender>,
    pub change: Decimal,
    /// Goes on the customer's credit.
    pub balance: Decimal,
    pub problem: Option<TenderProblem>,
    pub credit_available: Option<Decimal>,
    /// What the last payment line would have to cover.
    pub rest: Decimal,
    /// Round amounts a customer is likely to hand over, the exact one first.
    pub quick_cash: Vec<Decimal>,
}

/// `credit` is what may still be owed: zero for a walk-in, None when no limit is enforced.
pub fn settle(total: Decimal, entries: &[TenderEntry], credit: Option<Decimal>) -> Settlement {
    let amount = |e: &TenderEntry| e.amount.unwrap_or_default();
    let is_cash = |e: &&TenderEntry| e.method == PaymentMethod::Cash;
    let bad = |v: Decimal| v < Decimal::ZERO || v.normalize().scale() > 2 || v >= dec!(10_000_000_000);
    let mut out = Settlement {
        tenders: vec![],
        change: Decimal::ZERO,
        balance: total,
        problem: None,
        credit_available: credit,
        rest: Decimal::ZERO,
        quick_cash: quick_cash(total),
    };
    if entries.iter().any(|e| bad(amount(e))) {
        out.problem = Some(TenderProblem::Invalid);
        return out;
    }
    let before_last: Decimal = entries.iter().rev().skip(1).map(amount).sum();
    out.rest = (total - before_last).max(Decimal::ZERO);
    let other: Decimal = entries.iter().filter(|e| !is_cash(e)).map(amount).sum();
    if other > total {
        out.problem = Some(TenderProblem::TooMuch);
        return out;
    }
    let received: Decimal = entries.iter().filter(is_cash).map(amount).sum();
    let cash = received.min(total - other);
    out.change = received - cash;
    out.balance = total - other - cash;
    if cash > Decimal::ZERO {
        out.tenders.push(PosTender { method: PaymentMethod::Cash, amount: cash, reference: None });
    }
    for e in entries.iter().filter(|e| !is_cash(e) && amount(e) > Decimal::ZERO) {
        let reference = e.reference.as_deref().map(str::trim).filter(|r| !r.is_empty()).map(str::to_owned);
        out.tenders.push(PosTender { method: e.method, amount: amount(e), reference });
    }
    if out.balance > Decimal::ZERO && credit.is_some_and(|c| out.balance > c) {
        let some_credit = credit.is_some_and(|c| c > Decimal::ZERO);
        out.problem = Some(if some_credit { TenderProblem::CreditExceeded } else { TenderProblem::NotPaid });
    }
    out
}

fn quick_cash(total: Decimal) -> Vec<Decimal> {
    if total <= Decimal::ZERO {
        return vec![];
    }
    let up =
        |step: Decimal| (total / step).round_dp_with_strategy(0, RoundingStrategy::ToPositiveInfinity) * step;
    let mut v = vec![total, up(dec!(10)), up(dec!(50)), up(dec!(100)), up(dec!(500)), up(dec!(2000))];
    v.dedup();
    v.truncate(5);
    v
}

/// A customer with the credit that is left, by this device's figures.
#[derive(Debug, Serialize)]
pub struct CustomerView {
    #[serde(flatten)]
    pub customer: LocalCustomer,
    /// None when no limit is enforced.
    pub credit_available: Option<Decimal>,
}
impl From<LocalCustomer> for CustomerView {
    fn from(c: LocalCustomer) -> Self {
        let credit_available = CreditPosition {
            limit: c.customer.credit_limit,
            outstanding: c.estimated_outstanding,
            committed: c.pending_orders,
        }
        .available();
        Self { customer: c, credit_available }
    }
}

/// Products a scanned code or typed text stands for. One hit can go straight on the bill.
pub fn scan(store: &Store, code: &str) -> Result<Vec<CatalogHit>> {
    let warehouse = store.device()?.and_then(|d| d.warehouse_id);
    let hits = store.find_barcode(code, warehouse)?;
    if !hits.is_empty() {
        return Ok(hits);
    }
    let mut hits = store.search_catalog(code, warehouse, 8)?;
    if hits.iter().filter(|h| h.item.sku.eq_ignore_ascii_case(code.trim())).count() == 1 {
        hits.retain(|h| h.item.sku.eq_ignore_ascii_case(code.trim()));
    }
    Ok(hits)
}

/// Products of which more is wanted than this device believes to be in stock.
fn short_of<'a>(lines: impl Iterator<Item = &'a QuoteLine>) -> Vec<Uuid> {
    let mut wanted: BTreeMap<Uuid, (Decimal, Decimal)> = BTreeMap::new();
    for l in lines {
        wanted.entry(l.variant_id).or_insert((Decimal::ZERO, l.available)).0 += l.quantity;
    }
    wanted.into_iter().filter(|(_, (quantity, available))| quantity > available).map(|(id, _)| id).collect()
}

#[derive(Debug, Serialize)]
pub struct OrderQuote {
    #[serde(flatten)]
    pub quote: Quote,
    pub short: Vec<Uuid>,
    pub over_credit: bool,
}

pub fn quote_order(store: &Store, order: &OrderInput) -> Result<OrderQuote> {
    let quote = store.quote(order)?;
    let over_credit = quote.credit_available.is_some_and(|c| quote.totals.grand_total > c);
    Ok(OrderQuote { short: short_of(quote.lines.iter()), over_credit, quote })
}

#[derive(Debug, Serialize)]
pub struct SaleQuote {
    #[serde(flatten)]
    pub priced: Priced,
    pub short: Vec<Uuid>,
    pub settlement: Settlement,
}

fn credit_of(store: &Store, customer: Option<Uuid>) -> Result<Option<Decimal>> {
    match customer {
        None => Ok(Some(Decimal::ZERO)),
        Some(id) => Ok(CustomerView::from(store.customer(id)?).credit_available),
    }
}

pub fn quote_sale(
    store: &Store,
    customer_id: Option<Uuid>,
    items: &[OrderItemInput],
    tenders: &[TenderEntry],
) -> Result<SaleQuote> {
    let priced = store.quote_pos(customer_id, None, items)?;
    let settlement = settle(priced.totals.grand_total, tenders, credit_of(store, customer_id)?);
    Ok(SaleQuote { short: short_of(priced.lines.iter().map(|l| &l.line)), priced, settlement })
}

#[derive(Debug, Deserialize)]
pub struct SaleRequest {
    pub id: Uuid,
    pub customer_id: Option<Uuid>,
    pub items: Vec<OrderItemInput>,
    pub tenders: Vec<TenderEntry>,
    /// The total on the screen. A sync may have brought new prices since.
    pub expected_total: Decimal,
}

#[derive(Debug, Serialize)]
pub struct FinishedSale {
    pub record: LocalDocument,
    pub settlement: Settlement,
    pub receipt: Receipt,
}

pub fn complete_sale(store: &Store, sale: SaleRequest) -> Result<FinishedSale> {
    let quote = quote_sale(store, sale.customer_id, &sale.items, &sale.tenders)?;
    if quote.priced.totals.grand_total != sale.expected_total {
        return Err(Failure::app("PRICE_CHANGED", "Prices have just changed. Check the new total."));
    }
    let settlement = quote.settlement;
    if settlement.problem.is_some() {
        return Err(Failure::invalid("tenders", "do not settle the bill"));
    }
    let record = store.create_pos_sale(PosSaleInput {
        id: sale.id,
        customer_id: sale.customer_id,
        warehouse_id: None,
        items: sale.items,
        tenders: settlement.tenders.clone(),
        offline: None,
    })?;
    let receipt = receipt(store, &record, settlement.change)?;
    Ok(FinishedSale { record, settlement, receipt })
}

/// Settles a refused bill anew. Its total stays, because the customer has the printed bill.
pub fn settle_record(
    store: &Store,
    id: Uuid,
    customer_id: Option<Uuid>,
    tenders: &[TenderEntry],
) -> Result<Settlement> {
    let record = store.document(id)?;
    let total = record.grand_total.ok_or_else(|| Error::InvalidState("this record has no total".into()))?;
    let mut credit = credit_of(store, customer_id)?;
    // Its own share of the balance must not count against it.
    if let (Some(c), Draft::PosSale(old)) = (&mut credit, &record.draft)
        && customer_id.is_some()
        && customer_id == record.customer_id
    {
        *c += total - old.tenders.iter().map(|t| t.amount).sum::<Decimal>();
    }
    Ok(settle(total, tenders, credit))
}

#[derive(Debug, Serialize)]
pub struct HsnRow {
    pub hsn_code: Option<String>,
    pub gst_rate: Decimal,
    pub taxable: Decimal,
    pub tax: Decimal,
}

#[derive(Debug, Serialize)]
pub struct Receipt {
    pub seller: String,
    pub seller_address: Option<String>,
    pub seller_phone: Option<String>,
    pub seller_gstin: Option<String>,
    pub bill_no: String,
    pub billed_at: DateTime<Utc>,
    pub customer: Option<String>,
    pub customer_gstin: Option<String>,
    pub lines: Vec<PricedLine>,
    pub totals: Totals,
    pub hsn: Vec<HsnRow>,
    pub quantity: Decimal,
    /// Cash as handed over, so that amounts less `change` add up to what was paid.
    pub paid: Vec<PosTender>,
    pub change: Decimal,
    pub balance_due: Decimal,
}

/// Same seller block as the server puts on the invoice: the registration of the warehouse sold from.
pub fn receipt(store: &Store, record: &LocalDocument, change: Decimal) -> Result<Receipt> {
    let (Draft::PosSale(sale), Some(priced)) = (&record.draft, &record.priced) else {
        return Err(Error::InvalidState("only counter sales have a receipt".into()).into());
    };
    let bill = sale.offline.as_ref().ok_or_else(|| Error::InvalidState("not billed here".into()))?;
    let me = store.profile()?.ok_or_else(|| Error::NotReady("sign in online once first".into()))?;
    let org = me.organization;
    let warehouse = store.warehouses()?.into_iter().find(|w| Some(w.id) == sale.warehouse_id);
    let customer = sale.customer_id.and_then(|id| store.customer(id).ok());

    let mut hsn: BTreeMap<(Option<String>, Decimal), HsnRow> = BTreeMap::new();
    for l in &priced.lines {
        let row = hsn.entry((l.hsn_code.clone(), l.line.gst_rate)).or_insert_with(|| HsnRow {
            hsn_code: l.hsn_code.clone(),
            gst_rate: l.line.gst_rate,
            taxable: Decimal::ZERO,
            tax: Decimal::ZERO,
        });
        row.taxable += l.line.taxable;
        row.tax += l.line.cgst + l.line.sgst + l.line.igst;
    }
    let settled: Decimal = sale.tenders.iter().map(|t| t.amount).sum();
    let mut paid = sale.tenders.clone();
    if let Some(cash) = paid.iter_mut().find(|t| t.method == PaymentMethod::Cash) {
        cash.amount += change;
    }
    let seller_gstin = match &warehouse {
        Some(w) => registration((w.gstin.as_deref(), &w.state_code), (org.gstin.as_deref(), &org.state_code)),
        None => org.gstin.as_deref(),
    }
    .map(str::to_owned);
    let home = warehouse.as_ref().is_none_or(|w| w.state_code == org.state_code);
    Ok(Receipt {
        seller: org.legal_name.filter(|n| !n.trim().is_empty()).unwrap_or(org.name),
        seller_gstin,
        seller_address: warehouse.and_then(|w| w.address).or(if home { org.address } else { None }),
        seller_phone: org.phone,
        bill_no: bill.invoice_no.clone(),
        billed_at: bill.billed_at,
        customer: record.customer_name.clone(),
        customer_gstin: customer.and_then(|c| c.customer.gstin),
        lines: priced.lines.clone(),
        totals: priced.totals.clone(),
        hsn: hsn.into_values().collect(),
        quantity: priced.lines.iter().map(|l| l.line.quantity).sum(),
        paid,
        change,
        balance_due: priced.totals.grand_total - settled,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(method: PaymentMethod, amount: Decimal) -> TenderEntry {
        TenderEntry { method, amount: Some(amount), reference: None }
    }
    use PaymentMethod::{Cash, Upi};

    #[test]
    fn only_cash_gives_change_and_tenders_never_exceed_the_bill() {
        let s = settle(dec!(299), &[entry(Upi, dec!(100)), entry(Cash, dec!(500))], Some(dec!(0)));
        assert_eq!((s.change, s.balance, s.problem), (dec!(301), dec!(0), None));
        assert_eq!(s.tenders.iter().map(|t| t.amount).sum::<Decimal>(), dec!(299));
        assert_eq!(s.rest, dec!(199));
        let s = settle(dec!(299), &[entry(Upi, dec!(300))], None);
        assert_eq!(s.problem, Some(TenderProblem::TooMuch));
        let s = settle(dec!(299), &[entry(Cash, dec!(1.005))], None);
        assert_eq!(s.problem, Some(TenderProblem::Invalid));
        let s = settle(dec!(299), &[entry(Cash, dec!(-1))], None);
        assert_eq!(s.problem, Some(TenderProblem::Invalid));
    }

    #[test]
    fn what_is_left_open_needs_credit() {
        let part = [entry(Cash, dec!(100))];
        assert_eq!(settle(dec!(299), &part, Some(dec!(0))).problem, Some(TenderProblem::NotPaid));
        assert_eq!(settle(dec!(299), &part, Some(dec!(198))).problem, Some(TenderProblem::CreditExceeded));
        assert_eq!(settle(dec!(299), &part, Some(dec!(199))).problem, None);
        assert_eq!(settle(dec!(299), &part, None).balance, dec!(199));
    }

    #[test]
    fn quick_cash_starts_with_the_exact_amount() {
        assert_eq!(quick_cash(dec!(299)), [dec!(299), dec!(300), dec!(500), dec!(2000)]);
        assert_eq!(quick_cash(dec!(0)), []);
    }
}
