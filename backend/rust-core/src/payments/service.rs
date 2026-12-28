use businessos_contracts::finance::{
    AllocationInput, Payment, PaymentDirection, PaymentInput, PaymentMethod,
};
use chrono::{DateTime, NaiveDate, Utc};
use serde_json::json;
use sqlx::QueryBuilder;

use super::query;
use crate::{
    kernel::{ledger::Account, local_date, validate::clean},
    prelude::*,
    sales::{
        pricing::Customer,
        support::{MAX_LINES, check_instant, check_optional},
    },
};

pub(crate) struct NewPayment<'a> {
    pub id: Uuid,
    pub direction: PaymentDirection,
    pub party_id: Uuid,
    pub method: PaymentMethod,
    pub amount: Decimal,
    pub reference: Option<String>,
    pub notes: Option<String>,
    pub paid_at: DateTime<Utc>,
    pub date: NaiveDate,
    /// (invoice, amount). The invoices must be locked and have at least this much due.
    pub allocations: &'a [(Uuid, Decimal)],
}

/// Numbers, saves and posts a payment. Shared by receipts, supplier payments and POS tenders.
pub(crate) async fn record(tx: &mut Tx, s: &Session, p: NewPayment<'_>) -> ApiResult<()> {
    for (invoice, amount) in p.allocations {
        sqlx::query("UPDATE invoices SET amount_settled = amount_settled + $2 WHERE id = $1")
            .bind(invoice)
            .bind(amount)
            .execute(&mut **tx)
            .await?;
    }
    let series = match p.direction {
        PaymentDirection::In => "RCT",
        PaymentDirection::Out => "PAY",
    };
    let no = numbering::next(tx, s.org_id, series, p.date).await?;
    sqlx::query(
        "INSERT INTO payments (id, organization_id, payment_no, direction, party_id, method, amount, reference, notes, paid_at, created_by)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11)",
    )
    .bind(p.id)
    .bind(s.org_id)
    .bind(&no)
    .bind(p.direction.as_str())
    .bind(p.party_id)
    .bind(p.method.as_str())
    .bind(p.amount)
    .bind(p.reference)
    .bind(p.notes)
    .bind(p.paid_at)
    .bind(s.user_id)
    .execute(&mut **tx)
    .await?;
    for chunk in p.allocations.chunks(5000) {
        let mut q = QueryBuilder::new(
            "INSERT INTO payment_allocations (id, organization_id, payment_id, invoice_id, amount) ",
        );
        q.push_values(chunk, |mut b, (invoice, amount)| {
            b.push_bind(Uuid::now_v7())
                .push_bind(s.org_id)
                .push_bind(p.id)
                .push_bind(*invoice)
                .push_bind(*amount);
        });
        q.build().execute(&mut **tx).await?;
    }
    let money = if p.method == PaymentMethod::Cash { Account::Cash } else { Account::Bank };
    let (narration, lines) = match p.direction {
        PaymentDirection::In => (
            format!("Receipt {no}"),
            vec![
                ledger::debit(money, p.amount),
                ledger::credit(Account::Receivable, p.amount).party(p.party_id),
            ],
        ),
        PaymentDirection::Out => (
            format!("Payment {no}"),
            vec![
                ledger::debit(Account::Payable, p.amount).party(p.party_id),
                ledger::credit(money, p.amount),
            ],
        ),
    };
    ledger::post(tx, s, ledger::Entry { date: p.date, ref_type: "payment", ref_id: p.id, narration, lines })
        .await?;
    let details = json!({"payment_no": no, "direction": p.direction, "method": p.method, "amount": p.amount});
    audit::record(tx, s, "payment.created", "payment", p.id, details).await
}

/// Splits a receipt over the customer's open invoices, which stay locked until commit.
async fn allocate(
    tx: &mut Tx,
    customer: Uuid,
    amount: Decimal,
    requested: Option<&[AllocationInput]>,
) -> ApiResult<Vec<(Uuid, Decimal)>> {
    if requested.is_some_and(|r| r.is_empty()) {
        return Ok(vec![]);
    }
    let wanted: Option<Vec<Uuid>> = requested.map(|r| r.iter().map(|a| a.invoice_id).collect());
    let open: Vec<(Uuid, Decimal)> = sqlx::query_as(
        "SELECT id, grand_total - amount_settled FROM invoices
         WHERE customer_id = $1 AND amount_settled < grand_total AND ($2::uuid[] IS NULL OR id = ANY($2))
         ORDER BY invoice_date, created_at, id FOR UPDATE",
    )
    .bind(customer)
    .bind(wanted)
    .fetch_all(&mut **tx)
    .await?;
    let Some(requested) = requested else {
        let mut left = amount;
        return Ok(open
            .into_iter()
            .map_while(|(id, due)| {
                let part = due.min(left);
                left -= part;
                (part > Decimal::ZERO).then_some((id, part))
            })
            .collect());
    };
    let mut out: Vec<(Uuid, Decimal)> = Vec::with_capacity(requested.len());
    let mut sum = Decimal::ZERO;
    for (n, a) in requested.iter().enumerate() {
        let field = |f: &str| format!("allocations[{n}].{f}");
        Validator::new()
            .money(field("amount"), a.amount)
            .check(a.amount > Decimal::ZERO, field("amount"), "must be above zero")
            .check(out.iter().all(|o| o.0 != a.invoice_id), field("invoice_id"), "is listed twice")
            .finish()?;
        let due =
            open.iter().find(|o| o.0 == a.invoice_id).map(|o| o.1).ok_or_else(|| {
                ApiError::field(field("invoice_id"), "is not an open invoice of this customer")
            })?;
        if a.amount > due {
            return Err(ApiError::field(field("amount"), format!("is more than the {due} still due")));
        }
        sum += a.amount;
        out.push((a.invoice_id, a.amount));
    }
    if sum > amount {
        return Err(ApiError::field("allocations", "add up to more than the payment"));
    }
    Ok(out)
}

pub(crate) async fn create(tx: &mut Tx, s: &Session, input: &PaymentInput) -> ApiResult<Payment> {
    require_create(s, input.direction)?;
    let (reference, notes) = (clean(input.reference.clone()), clean(input.notes.clone()));
    let mut v = Validator::new();
    v.money("amount", input.amount).check(input.amount > Decimal::ZERO, "amount", "must be above zero");
    check_optional(&mut v, "reference", reference.as_deref(), 200);
    check_optional(&mut v, "notes", notes.as_deref(), 2000);
    v.check(
        input.allocations.as_ref().is_none_or(|a| a.len() <= MAX_LINES),
        "allocations",
        "has too many lines",
    );
    v.finish()?;
    let paid_at = input.paid_at.unwrap_or_else(Utc::now);
    check_instant("paid_at", paid_at)?;
    let allocations = match input.direction {
        PaymentDirection::In => {
            let customer = Customer::lock(tx, input.party_id).await?;
            allocate(tx, customer.id, input.amount, input.allocations.as_deref()).await?
        }
        PaymentDirection::Out => {
            if input.allocations.as_ref().is_some_and(|a| !a.is_empty()) {
                return Err(ApiError::field("allocations", "only apply to customer receipts"));
            }
            sqlx::query_scalar::<_, Uuid>("SELECT id FROM parties WHERE kind = 'supplier' AND id = $1")
                .bind(input.party_id)
                .fetch_optional(&mut **tx)
                .await?
                .ok_or(ApiError::NotFound("supplier"))?;
            vec![]
        }
    };
    let id = input.id.unwrap_or_else(Uuid::now_v7);
    let new = NewPayment {
        id,
        direction: input.direction,
        party_id: input.party_id,
        method: input.method,
        amount: input.amount,
        reference,
        notes,
        paid_at,
        date: local_date(tx, paid_at).await?,
        allocations: &allocations,
    };
    record(tx, s, new).await?;
    query::load(tx, id).await
}

pub(crate) fn require_create(s: &Session, direction: PaymentDirection) -> ApiResult<()> {
    s.require("payments.create")?;
    if direction == PaymentDirection::Out && !s.can("accounting.read") {
        s.require("purchases.write")?;
    }
    Ok(())
}
