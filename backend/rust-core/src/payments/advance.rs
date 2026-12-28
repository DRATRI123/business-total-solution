//! Customer money not tied to an invoice: receipts on account and credit-note remainders.
use std::collections::VecDeque;

use axum::{extract::State, http::HeaderMap};
use businessos_contracts::finance::{ApplyAdvanceRequest, ApplyAdvanceResult, CustomerAdvance};
use serde_json::json;
use sqlx::QueryBuilder;

use super::service::{allocate, settle};
use crate::{
    prelude::*,
    sales::{pricing::Customer, support::MAX_LINES},
};

#[derive(sqlx::FromRow)]
pub(super) struct Source {
    payment_id: Option<Uuid>,
    credit_note_id: Option<Uuid>,
    left: Decimal,
}

#[derive(Clone, Copy)]
pub(super) enum Target {
    Invoice(Uuid),
    Refund(Uuid),
}

/// What is left of each receipt and credit note, oldest first. Lock the customer before using it up.
pub(super) async fn sources(tx: &mut Tx, customer: Uuid) -> ApiResult<Vec<Source>> {
    Ok(sqlx::query_as(
        r#"SELECT payment_id, credit_note_id, "left" FROM (
             SELECT p.id AS payment_id, NULL::uuid AS credit_note_id, p.paid_at AS since, p.id,
                    p.amount
                    - (SELECT coalesce(sum(a.amount), 0) FROM payment_allocations a
                       WHERE a.organization_id = p.organization_id AND a.payment_id = p.id)
                    - (SELECT coalesce(sum(u.amount), 0) FROM advance_uses u
                       WHERE u.organization_id = p.organization_id AND u.from_payment_id = p.id) AS "left"
             FROM payments p WHERE p.party_id = $1 AND p.direction = 'in'
             UNION ALL
             SELECT NULL, n.id, n.created_at, n.id,
                    n.grand_total - n.settled_on_invoice
                    - (SELECT coalesce(sum(u.amount), 0) FROM advance_uses u
                       WHERE u.organization_id = n.organization_id AND u.from_credit_note_id = n.id)
             FROM credit_notes n WHERE n.customer_id = $1 AND n.grand_total > n.settled_on_invoice
           ) x WHERE "left" > 0 ORDER BY since, id"#,
    )
    .bind(customer)
    .fetch_all(&mut **tx)
    .await?)
}

pub(super) fn total(sources: &[Source]) -> Decimal {
    sources.iter().map(|x| x.left).sum()
}

/// Records what the money is used for. The targets must not add up to more than the sources.
pub(super) async fn consume(
    tx: &mut Tx,
    s: &Session,
    sources: Vec<Source>,
    targets: &[(Target, Decimal)],
) -> ApiResult<()> {
    let mut sources = VecDeque::from(sources);
    let mut uses = Vec::new();
    for &(target, amount) in targets {
        let mut open = amount;
        while open > Decimal::ZERO {
            let source =
                sources.front_mut().ok_or_else(|| anyhow::anyhow!("advance used beyond its amount"))?;
            let part = open.min(source.left);
            uses.push((source.payment_id, source.credit_note_id, target, part));
            open -= part;
            source.left -= part;
            if source.left.is_zero() {
                sources.pop_front();
            }
        }
    }
    for chunk in uses.chunks(5000) {
        let mut q = QueryBuilder::new(
            "INSERT INTO advance_uses (id, organization_id, from_payment_id, from_credit_note_id, invoice_id, refund_payment_id, amount, created_by) ",
        );
        q.push_values(chunk, |mut b, (payment, note, target, amount)| {
            let (invoice, refund) = match *target {
                Target::Invoice(id) => (Some(id), None),
                Target::Refund(id) => (None, Some(id)),
            };
            b.push_bind(Uuid::now_v7())
                .push_bind(s.org_id)
                .push_bind(*payment)
                .push_bind(*note)
                .push_bind(invoice)
                .push_bind(refund)
                .push_bind(*amount)
                .push_bind(s.user_id);
        });
        q.build().execute(&mut **tx).await?;
    }
    Ok(())
}

/// Receipts and credit notes of this customer that are not used yet.
#[utoipa::path(get, path = "/customers/{id}/advance", tag = "finance", params(("id" = Uuid, Path)),
    responses((status = 200, body = CustomerAdvance), (status = "4XX", body = ErrorBody)))]
pub(super) async fn get_customer_advance(
    State(state): State<AppState>,
    s: Session,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<CustomerAdvance>> {
    s.require("payments.read")?;
    let mut tx = s.tx(&state).await?;
    Customer::load(&mut tx, id).await?;
    Ok(Json(CustomerAdvance { customer_id: id, available: total(&sources(&mut tx, id).await?) }))
}

/// Settles open invoices with the customer's advance. Nothing is posted: both sides are Receivable.
/// Needs an `Idempotency-Key`.
#[utoipa::path(post, path = "/customers/{id}/apply-advance", tag = "finance",
    params(("id" = Uuid, Path), ("Idempotency-Key" = String, Header)), request_body = ApplyAdvanceRequest,
    responses((status = 200, body = ApplyAdvanceResult), (status = "4XX", body = ErrorBody)))]
pub(super) async fn apply_customer_advance(
    State(state): State<AppState>,
    s: Session,
    Path(id): Path<Uuid>,
    headers: HeaderMap,
    Json(b): Json<ApplyAdvanceRequest>,
) -> ApiResult<Json<ApplyAdvanceResult>> {
    const SCOPE: &str = "customers.apply_advance";
    s.require("payments.create")?;
    Validator::new()
        .check(
            b.allocations.as_ref().is_none_or(|a| a.len() <= MAX_LINES),
            "allocations",
            "has too many lines",
        )
        .finish()?;
    let key = idempotency::key(&headers, None)?;
    let request = (id, &b);
    let mut tx = s.tx(&state).await?;
    if let Some(done) = idempotency::replay(&mut tx, &s, SCOPE, &key, &request).await? {
        return Ok(Json(done));
    }
    Customer::lock(&mut tx, id).await?;
    let sources = sources(&mut tx, id).await?;
    let available = total(&sources);
    let parts = allocate(&mut tx, id, available, b.allocations.as_deref()).await?;
    let applied = parts.iter().map(|p| p.1).sum();
    if !parts.is_empty() {
        settle(&mut tx, &parts).await?;
        let targets: Vec<_> =
            parts.iter().map(|&(invoice, amount)| (Target::Invoice(invoice), amount)).collect();
        consume(&mut tx, &s, sources, &targets).await?;
        let details = json!({"applied": applied, "invoices": parts.len()});
        audit::record(&mut tx, &s, "advance.applied", "customer", id, details).await?;
    }
    let out = ApplyAdvanceResult { applied, available: available - applied };
    idempotency::store(&mut tx, &s, SCOPE, &key, &request, &out).await?;
    tx.commit().await?;
    Ok(Json(out))
}
