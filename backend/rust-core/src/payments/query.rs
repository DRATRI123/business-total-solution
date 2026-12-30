use businessos_contracts::finance::{Payment, PaymentDirection, PaymentMethod};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use utoipa::IntoParams;

use crate::{prelude::*, sales::support::text_enum};

#[derive(Debug, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct PaymentFilter {
    pub direction: Option<PaymentDirection>,
    pub party_id: Option<Uuid>,
    pub method: Option<PaymentMethod>,
}

#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    payment_no: String,
    direction: String,
    party_id: Uuid,
    party_name: String,
    method: String,
    amount: Decimal,
    allocated: Decimal,
    reference: Option<String>,
    notes: Option<String>,
    paid_at: DateTime<Utc>,
    created_by_name: String,
}

impl Row {
    fn into_payment(self) -> ApiResult<Payment> {
        Ok(Payment {
            id: self.id,
            payment_no: self.payment_no,
            direction: text_enum(&self.direction)?,
            party_id: self.party_id,
            party_name: self.party_name,
            method: text_enum(&self.method)?,
            amount: self.amount,
            allocated: self.allocated,
            reference: self.reference,
            notes: self.notes,
            paid_at: self.paid_at,
            created_by_name: self.created_by_name,
        })
    }
}

macro_rules! payment_sql {
    ($tail:literal) => {
        concat!(
            "SELECT p.id, p.payment_no, p.direction, p.party_id, c.name AS party_name, p.method, p.amount,
                    (SELECT coalesce(sum(a.amount), 0) FROM payment_allocations a
                     WHERE a.organization_id = p.organization_id AND a.payment_id = p.id)
                    + (SELECT coalesce(sum(u.amount), 0) FROM advance_uses u
                       WHERE u.organization_id = p.organization_id AND u.from_payment_id = p.id) AS allocated,
                    p.reference, p.notes, p.paid_at, u.full_name AS created_by_name
             FROM payments p JOIN parties c ON c.organization_id = p.organization_id AND c.id = p.party_id
             JOIN users u ON u.organization_id = p.organization_id AND u.id = p.created_by ",
            $tail
        )
    };
}
macro_rules! filter_sql {
    () => {
        "WHERE (p.payment_no ILIKE $1 OR c.name ILIKE $1 OR p.reference ILIKE $1)
         AND ($2::text IS NULL OR p.direction = $2) AND ($3::uuid IS NULL OR p.party_id = $3) AND ($4::text IS NULL OR p.method = $4)"
    };
}

pub(crate) async fn load(tx: &mut Tx, id: Uuid) -> ApiResult<Payment> {
    sqlx::query_as::<_, Row>(payment_sql!("WHERE p.id = $1"))
        .bind(id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or(ApiError::NotFound("payment"))?
        .into_payment()
}

pub(crate) async fn list(
    tx: &mut Tx,
    s: &Session,
    l: &ListQuery,
    f: &PaymentFilter,
) -> ApiResult<Page<Payment>> {
    s.require("payments.read")?;
    let (pattern, direction, method) =
        (l.pattern(), f.direction.map(PaymentDirection::as_str), f.method.map(PaymentMethod::as_str));
    let total = sqlx::query_scalar(concat!(
        "SELECT count(*) FROM payments p JOIN parties c ON c.organization_id = p.organization_id AND c.id = p.party_id ",
        filter_sql!()
    ))
    .bind(&pattern)
    .bind(direction)
    .bind(f.party_id)
    .bind(method)
    .fetch_one(&mut **tx)
    .await?;
    let rows: Vec<Row> = sqlx::query_as(concat!(
        payment_sql!(""),
        filter_sql!(),
        " ORDER BY p.paid_at DESC, p.id DESC LIMIT $5 OFFSET $6"
    ))
    .bind(&pattern)
    .bind(direction)
    .bind(f.party_id)
    .bind(method)
    .bind(l.per_page())
    .bind(l.offset())
    .fetch_all(&mut **tx)
    .await?;
    let items = rows.into_iter().map(Row::into_payment).collect::<ApiResult<_>>()?;
    Ok(Page { items, total, page: l.page(), per_page: l.per_page() })
}
