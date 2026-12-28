//! Cross-module building blocks. Modules never write stock_balances, stock_movements,
//! journal_* or document_sequences themselves; they call these.
pub mod audit;
pub mod idempotency;
pub mod ledger;
pub mod numbering;
pub mod stock;
pub mod validate;

use chrono::NaiveDate;

use crate::{db::Tx, error::ApiResult};

/// Today's date in the organization's timezone.
pub async fn today(tx: &mut Tx) -> ApiResult<NaiveDate> {
    Ok(sqlx::query_scalar(
        "SELECT (now() AT TIME ZONE timezone)::date FROM organizations WHERE id = app_current_org()",
    )
    .fetch_one(&mut **tx)
    .await?)
}

/// Date of an instant in the organization's timezone.
pub async fn local_date(tx: &mut Tx, at: chrono::DateTime<chrono::Utc>) -> ApiResult<NaiveDate> {
    Ok(sqlx::query_scalar(
        "SELECT ($1 AT TIME ZONE timezone)::date FROM organizations WHERE id = app_current_org()",
    )
    .bind(at)
    .fetch_one(&mut **tx)
    .await?)
}
