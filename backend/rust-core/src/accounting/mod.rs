use axum::extract::State;
use businessos_contracts::finance::{TrialBalance, TrialBalanceRow};
use chrono::NaiveDate;
use serde::Deserialize;
use utoipa::IntoParams;

use crate::{kernel::today, organizations::support::from_row, prelude::*};

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(get_trial_balance))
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
