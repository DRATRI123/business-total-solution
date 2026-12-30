use businessos_contracts::sales::{
    CreditNote, Invoice, InvoiceItem, InvoiceParty, InvoicePaymentStatus, InvoiceSummary,
};
use chrono::{DateTime, NaiveDate, Utc};
use serde::Deserialize;
use sqlx::types::Json as Jsonb;
use utoipa::IntoParams;

use crate::{
    kernel::today,
    prelude::*,
    sales::support::{TotalsRow, check_dates, text_enum},
};

#[derive(Debug, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct InvoiceFilter {
    pub customer_id: Option<Uuid>,
    pub payment_status: Option<InvoicePaymentStatus>,
    pub from: Option<NaiveDate>,
    /// Inclusive.
    pub to: Option<NaiveDate>,
}

/// `$1` is today's date.
macro_rules! payment_status_sql {
    () => {
        "CASE WHEN i.amount_settled >= i.grand_total THEN 'paid' WHEN i.due_date < $1 THEN 'overdue'
              WHEN i.amount_settled > 0 THEN 'partial' ELSE 'unpaid' END"
    };
}

macro_rules! credit_note_sql {
    ($tail:literal) => {
        concat!(
            "SELECT n.id, n.credit_note_no, n.invoice_id, i.invoice_no, n.customer_id, c.name AS customer_name, n.reason,
                    n.taxable_total, n.cgst_total, n.sgst_total, n.igst_total, n.round_off, n.grand_total,
                    n.settled_on_invoice, n.created_at
             FROM credit_notes n JOIN invoices i ON i.organization_id = n.organization_id AND i.id = n.invoice_id
             JOIN parties c ON c.organization_id = n.organization_id AND c.id = n.customer_id ",
            $tail
        )
    };
}

#[derive(sqlx::FromRow)]
struct InvoiceRow {
    invoice_no: String,
    order_id: Uuid,
    customer_id: Uuid,
    invoice_date: NaiveDate,
    due_date: NaiveDate,
    place_of_supply: String,
    seller: Jsonb<InvoiceParty>,
    buyer: Jsonb<InvoiceParty>,
    #[sqlx(flatten)]
    totals: TotalsRow,
    amount_settled: Decimal,
    payment_status: String,
    created_at: DateTime<Utc>,
}

#[derive(sqlx::FromRow)]
struct ItemRow {
    id: Uuid,
    line_no: i32,
    variant_id: Uuid,
    description: String,
    hsn_code: Option<String>,
    batch_no: Option<String>,
    expiry_date: Option<NaiveDate>,
    quantity: Decimal,
    returned_qty: Decimal,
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

pub(crate) async fn load(tx: &mut Tx, id: Uuid) -> ApiResult<Invoice> {
    let date = today(tx).await?;
    let i: InvoiceRow = sqlx::query_as(concat!(
        "SELECT i.invoice_no, i.order_id, i.customer_id, i.invoice_date, i.due_date, i.place_of_supply, i.seller, i.buyer,
                i.subtotal, i.discount_total, i.taxable_total, i.cgst_total, i.sgst_total, i.igst_total, i.round_off, i.grand_total,
                i.amount_settled, i.created_at, ",
        payment_status_sql!(),
        " AS payment_status FROM invoices i WHERE i.id = $2"
    ))
    .bind(date)
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(ApiError::NotFound("invoice"))?;
    let items: Vec<ItemRow> = sqlx::query_as(
        "SELECT t.id, t.line_no, t.variant_id, t.description, t.hsn_code, t.batch_no, t.expiry_date, t.quantity,
                (SELECT coalesce(sum(c.quantity), 0) FROM credit_note_items c
                 WHERE c.organization_id = t.organization_id AND c.invoice_item_id = t.id) AS returned_qty,
                t.unit_price, t.price_includes_tax, t.discount_percent, t.gst_rate, t.discount, t.taxable, t.cgst, t.sgst, t.igst, t.line_total
         FROM invoice_items t WHERE t.invoice_id = $1 ORDER BY t.line_no",
    )
    .bind(id)
    .fetch_all(&mut **tx)
    .await?;
    let notes: Vec<CreditNoteRow> =
        sqlx::query_as(credit_note_sql!("WHERE n.invoice_id = $1 ORDER BY n.created_at, n.id"))
            .bind(id)
            .fetch_all(&mut **tx)
            .await?;
    Ok(Invoice {
        id,
        invoice_no: i.invoice_no,
        order_id: i.order_id,
        customer_id: i.customer_id,
        invoice_date: i.invoice_date,
        due_date: i.due_date,
        place_of_supply: i.place_of_supply,
        seller: i.seller.0,
        buyer: i.buyer.0,
        amount_due: i.totals.grand_total - i.amount_settled,
        totals: i.totals.into(),
        amount_settled: i.amount_settled,
        payment_status: text_enum(&i.payment_status)?,
        created_at: i.created_at,
        items: items
            .into_iter()
            .map(|r| InvoiceItem {
                id: r.id,
                line_no: r.line_no,
                variant_id: r.variant_id,
                description: r.description,
                hsn_code: r.hsn_code,
                batch_no: r.batch_no,
                expiry_date: r.expiry_date,
                quantity: r.quantity,
                returned_qty: r.returned_qty,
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
            .collect(),
        credit_notes: notes.into_iter().map(Into::into).collect(),
    })
}

/// None: every invoice. Some(user): only counter bills of that user.
fn own_bills_only(s: &Session) -> ApiResult<Option<Uuid>> {
    if s.can("invoices.read") {
        return Ok(None);
    }
    if s.can("pos.sell") {
        return Ok(Some(s.user_id));
    }
    Err(ApiError::forbidden("invoices.read"))
}

pub(crate) async fn get(tx: &mut Tx, s: &Session, id: Uuid) -> ApiResult<Invoice> {
    let own = own_bills_only(s)?;
    let visible: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM invoices i JOIN sales_orders o ON o.organization_id = i.organization_id AND o.id = i.order_id
         WHERE i.id = $1 AND ($2::uuid IS NULL OR (i.created_by = $2 AND o.channel = 'pos')))",
    )
    .bind(id)
    .bind(own)
    .fetch_one(&mut **tx)
    .await?;
    if !visible {
        return Err(ApiError::NotFound("invoice"));
    }
    load(tx, id).await
}

macro_rules! invoice_list {
    ($select:literal, $tail:literal) => {
        concat!(
            "SELECT ",
            $select,
            ", ",
            payment_status_sql!(),
            " AS payment_status FROM invoices i
              JOIN parties c ON c.organization_id = i.organization_id AND c.id = i.customer_id
              JOIN sales_orders o ON o.organization_id = i.organization_id AND o.id = i.order_id
              WHERE (i.invoice_no ILIKE $2 OR c.name ILIKE $2)
              AND ($3::uuid IS NULL OR (i.created_by = $3 AND o.channel = 'pos')) AND ($4::uuid IS NULL OR i.customer_id = $4)
              AND ($5::date IS NULL OR i.invoice_date >= $5) AND ($6::date IS NULL OR i.invoice_date <= $6)
              AND ($7::text IS NULL OR $7 = ",
            payment_status_sql!(),
            ") ",
            $tail
        )
    };
}

#[derive(sqlx::FromRow)]
struct SummaryRow {
    id: Uuid,
    invoice_no: String,
    order_id: Uuid,
    customer_id: Uuid,
    customer_name: String,
    invoice_date: NaiveDate,
    due_date: NaiveDate,
    grand_total: Decimal,
    amount_settled: Decimal,
    payment_status: String,
}

pub(crate) async fn list(
    tx: &mut Tx,
    s: &Session,
    l: &ListQuery,
    f: &InvoiceFilter,
) -> ApiResult<Page<InvoiceSummary>> {
    let own = own_bills_only(s)?;
    check_dates(&[("from", f.from), ("to", f.to)])?;
    let date = today(tx).await?;
    let (pattern, status) = (l.pattern(), f.payment_status.map(InvoicePaymentStatus::as_str));
    let total = sqlx::query_scalar(concat!("SELECT count(*) FROM (", invoice_list!("i.id", ""), ") x"))
        .bind(date)
        .bind(&pattern)
        .bind(own)
        .bind(f.customer_id)
        .bind(f.from)
        .bind(f.to)
        .bind(status)
        .fetch_one(&mut **tx)
        .await?;
    let rows: Vec<SummaryRow> = sqlx::query_as(invoice_list!(
        "i.id, i.invoice_no, i.order_id, i.customer_id, c.name AS customer_name, i.invoice_date, i.due_date, i.grand_total, i.amount_settled",
        "ORDER BY i.invoice_date DESC, i.created_at DESC, i.id DESC LIMIT $8 OFFSET $9"
    ))
    .bind(date)
    .bind(&pattern)
    .bind(own)
    .bind(f.customer_id)
    .bind(f.from)
    .bind(f.to)
    .bind(status)
    .bind(l.per_page())
    .bind(l.offset())
    .fetch_all(&mut **tx)
    .await?;
    let items = rows
        .into_iter()
        .map(|r| {
            Ok(InvoiceSummary {
                id: r.id,
                invoice_no: r.invoice_no,
                order_id: r.order_id,
                customer_id: r.customer_id,
                customer_name: r.customer_name,
                invoice_date: r.invoice_date,
                due_date: r.due_date,
                grand_total: r.grand_total,
                amount_settled: r.amount_settled,
                amount_due: r.grand_total - r.amount_settled,
                payment_status: text_enum(&r.payment_status)?,
            })
        })
        .collect::<ApiResult<_>>()?;
    Ok(Page { items, total, page: l.page(), per_page: l.per_page() })
}

#[derive(sqlx::FromRow)]
pub(super) struct CreditNoteRow {
    id: Uuid,
    credit_note_no: String,
    invoice_id: Uuid,
    invoice_no: String,
    customer_id: Uuid,
    customer_name: String,
    reason: String,
    taxable_total: Decimal,
    cgst_total: Decimal,
    sgst_total: Decimal,
    igst_total: Decimal,
    round_off: Decimal,
    grand_total: Decimal,
    settled_on_invoice: Decimal,
    created_at: DateTime<Utc>,
}

impl From<CreditNoteRow> for CreditNote {
    fn from(r: CreditNoteRow) -> Self {
        Self {
            id: r.id,
            credit_note_no: r.credit_note_no,
            invoice_id: r.invoice_id,
            invoice_no: r.invoice_no,
            customer_id: r.customer_id,
            customer_name: r.customer_name,
            reason: r.reason,
            taxable_total: r.taxable_total,
            cgst_total: r.cgst_total,
            sgst_total: r.sgst_total,
            igst_total: r.igst_total,
            round_off: r.round_off,
            grand_total: r.grand_total,
            settled_on_invoice: r.settled_on_invoice,
            created_at: r.created_at,
        }
    }
}

pub(super) async fn load_credit_note(tx: &mut Tx, id: Uuid) -> ApiResult<CreditNote> {
    let row: CreditNoteRow =
        sqlx::query_as(credit_note_sql!("WHERE n.id = $1")).bind(id).fetch_one(&mut **tx).await?;
    Ok(row.into())
}

pub(crate) async fn list_credit_notes(
    tx: &mut Tx,
    s: &Session,
    l: &ListQuery,
) -> ApiResult<Page<CreditNote>> {
    s.require("invoices.read")?;
    let pattern = l.pattern();
    let total = sqlx::query_scalar(
        "SELECT count(*) FROM credit_notes n JOIN invoices i ON i.organization_id = n.organization_id AND i.id = n.invoice_id
         JOIN parties c ON c.organization_id = n.organization_id AND c.id = n.customer_id
         WHERE n.credit_note_no ILIKE $1 OR i.invoice_no ILIKE $1 OR c.name ILIKE $1",
    )
    .bind(&pattern)
    .fetch_one(&mut **tx)
    .await?;
    let rows: Vec<CreditNoteRow> = sqlx::query_as(credit_note_sql!(
        "WHERE n.credit_note_no ILIKE $1 OR i.invoice_no ILIKE $1 OR c.name ILIKE $1
         ORDER BY n.created_at DESC, n.id DESC LIMIT $2 OFFSET $3"
    ))
    .bind(&pattern)
    .bind(l.per_page())
    .bind(l.offset())
    .fetch_all(&mut **tx)
    .await?;
    Ok(Page {
        items: rows.into_iter().map(Into::into).collect(),
        total,
        page: l.page(),
        per_page: l.per_page(),
    })
}
