use axum::extract::State;
use businessos_contracts::parties::{LedgerLine, PartyLedger};

use crate::{
    organizations::support::{DateRange, from_row},
    prelude::*,
};

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(get_customer_ledger)).routes(routes!(get_supplier_ledger))
}

async fn statement(tx: &mut Tx, id: Uuid, kind: &'static str, range: DateRange) -> ApiResult<PartyLedger> {
    if let (Some(from), Some(to)) = (range.from, range.to)
        && from > to
    {
        return Err(ApiError::field("from", "must not be after to"));
    }
    let party_name: String = sqlx::query_scalar("SELECT name FROM parties WHERE id = $1 AND kind = $2")
        .bind(id)
        .bind(kind)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or(ApiError::NotFound(kind))?;
    let (account, sign) = match kind {
        "customer" => (ledger::Account::Receivable, Decimal::ONE),
        _ => (ledger::Account::Payable, Decimal::NEGATIVE_ONE),
    };
    let before: Decimal = sqlx::query_scalar(
        "SELECT coalesce(sum(l.debit - l.credit), 0) FROM journal_lines l
         JOIN accounts a ON a.organization_id = l.organization_id AND a.id = l.account_id
         JOIN journal_entries e ON e.organization_id = l.organization_id AND e.id = l.entry_id
         WHERE l.party_id = $1 AND a.code = $2 AND e.entry_date < $3",
    )
    .bind(id)
    .bind(account.code())
    .bind(range.from)
    .fetch_one(&mut **tx)
    .await?;
    let mut lines = sqlx::query(
        "SELECT e.id AS entry_id, e.entry_date AS date, e.ref_type, e.ref_id, e.narration, l.debit, l.credit, 0::numeric AS balance
         FROM journal_lines l
         JOIN accounts a ON a.organization_id = l.organization_id AND a.id = l.account_id
         JOIN journal_entries e ON e.organization_id = l.organization_id AND e.id = l.entry_id
         WHERE l.party_id = $1 AND a.code = $2 AND ($3::date IS NULL OR e.entry_date >= $3)
           AND ($4::date IS NULL OR e.entry_date <= $4)
         ORDER BY e.entry_date, e.created_at, e.id, l.id",
    )
    .bind(id)
    .bind(account.code())
    .bind(range.from)
    .bind(range.to)
    .try_map(|r| from_row!(r => LedgerLine { entry_id, date, ref_type, ref_id, narration, debit, credit, balance }))
    .fetch_all(&mut **tx)
    .await?;
    let opening_balance = before * sign;
    let mut balance = opening_balance;
    for l in &mut lines {
        balance += (l.debit - l.credit) * sign;
        l.balance = balance;
    }
    Ok(PartyLedger { party_id: id, party_name, opening_balance, closing_balance: balance, lines })
}

/// Receivable statement, oldest first.
#[utoipa::path(get, path = "/customers/{id}/ledger", tag = "parties", params(("id" = Uuid, Path), DateRange),
    responses((status = 200, body = PartyLedger), (status = "4XX", body = ErrorBody)))]
async fn get_customer_ledger(
    State(state): State<AppState>,
    s: Session,
    Path(id): Path<Uuid>,
    Query(range): Query<DateRange>,
) -> ApiResult<Json<PartyLedger>> {
    s.require("payments.read")?;
    Ok(Json(statement(&mut s.tx(&state).await?, id, "customer", range).await?))
}

/// Payable statement, oldest first.
#[utoipa::path(get, path = "/suppliers/{id}/ledger", tag = "parties", params(("id" = Uuid, Path), DateRange),
    responses((status = 200, body = PartyLedger), (status = "4XX", body = ErrorBody)))]
async fn get_supplier_ledger(
    State(state): State<AppState>,
    s: Session,
    Path(id): Path<Uuid>,
    Query(range): Query<DateRange>,
) -> ApiResult<Json<PartyLedger>> {
    s.require("payments.read")?;
    Ok(Json(statement(&mut s.tx(&state).await?, id, "supplier", range).await?))
}
