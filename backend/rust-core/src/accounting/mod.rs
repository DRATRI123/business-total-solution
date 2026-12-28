use axum::extract::State;
use businessos_contracts::finance::{ClosedPeriod, TrialBalance, TrialBalanceRow};
use chrono::NaiveDate;
use serde::Deserialize;
use serde_json::json;
use utoipa::IntoParams;

use crate::{kernel::today, organizations::support::from_row, prelude::*};

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(get_trial_balance)).routes(routes!(get_closed_period, close_period))
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct AsOf {
    /// Defaults to today.
    as_of: Option<NaiveDate>,
}

/// Net balance of every account at the end of the day, on its debit or credit side.
#[utoipa::path(get, path = "/accounting/trial-balance", tag = "accounting", params(AsOf),
    responses((status = 200, body = TrialBalance), (status = "4XX", body = ErrorBody)))]
async fn get_trial_balance(
    State(state): State<AppState>,
    s: Session,
    Query(q): Query<AsOf>,
) -> ApiResult<Json<TrialBalance>> {
    s.require("accounting.read")?;
    let mut tx = s.tx(&state).await?;
    let as_of = match q.as_of {
        Some(d) => d,
        None => today(&mut tx).await?,
    };
    let rows = sqlx::query(
        "SELECT a.id AS account_id, a.code, a.name, a.kind,
                greatest(coalesce(t.net, 0), 0) AS debit, greatest(-coalesce(t.net, 0), 0) AS credit
         FROM accounts a LEFT JOIN (
           SELECT l.account_id, sum(l.debit - l.credit) AS net FROM journal_lines l
           JOIN journal_entries e ON e.organization_id = l.organization_id AND e.id = l.entry_id
           WHERE e.entry_date <= $1 GROUP BY l.account_id) t ON t.account_id = a.id
         ORDER BY a.code",
    )
    .bind(as_of)
    .try_map(|r| from_row!(r => TrialBalanceRow { account_id, code, name, kind, debit, credit }))
    .fetch_all(&mut *tx)
    .await?;
    let total_debit = rows.iter().map(|r| r.debit).sum();
    let total_credit = rows.iter().map(|r| r.credit).sum();
    Ok(Json(TrialBalance { as_of, rows, total_debit, total_credit }))
}

async fn closed_until(tx: &mut Tx) -> ApiResult<Option<NaiveDate>> {
    Ok(sqlx::query_scalar("SELECT books_closed_until FROM organizations WHERE id = app_current_org()")
        .fetch_one(&mut **tx)
        .await?)
}

#[utoipa::path(get, path = "/accounting/closed-period", tag = "accounting",
    responses((status = 200, body = ClosedPeriod), (status = "4XX", body = ErrorBody)))]
async fn get_closed_period(State(state): State<AppState>, s: Session) -> ApiResult<Json<ClosedPeriod>> {
    s.require("accounting.read")?;
    Ok(Json(ClosedPeriod { closed_until: closed_until(&mut s.tx(&state).await?).await? }))
}

/// Closes the books up to a date: later postings into that period get 409 PERIOD_CLOSED. An earlier date or null
/// opens them again. Every change is in the audit log.
#[utoipa::path(put, path = "/accounting/closed-period", tag = "accounting", request_body = ClosedPeriod,
    responses((status = 200, body = ClosedPeriod), (status = "4XX", body = ErrorBody)))]
async fn close_period(
    State(state): State<AppState>,
    s: Session,
    Json(b): Json<ClosedPeriod>,
) -> ApiResult<Json<ClosedPeriod>> {
    s.require("accounting.close")?;
    let mut tx = s.tx(&state).await?;
    let today = today(&mut tx).await?;
    if b.closed_until.is_some_and(|d| d >= today) {
        return Err(ApiError::field("closed_until", "must be before today"));
    }
    let before = closed_until(&mut tx).await?;
    ledger::close_books(&mut tx, s.org_id, b.closed_until).await?;
    let details = json!({"before": before, "after": b.closed_until});
    audit::record(&mut tx, &s, "books.closed", "organization", s.org_id, details).await?;
    tx.commit().await?;
    Ok(Json(b))
}
