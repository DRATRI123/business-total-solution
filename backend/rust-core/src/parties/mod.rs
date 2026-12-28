mod customers;
mod ledgers;
mod suppliers;

pub use customers::create_customer_record;

use crate::prelude::*;

pub fn router() -> OpenApiRouter<AppState> {
    customers::router().merge(suppliers::router()).merge(ledgers::router())
}

const DUPLICATE: &[(&str, &str)] =
    &[("code", "this code is already in use"), ("pkey", "this record already exists")];

/// Generated codes run on across fiscal years, so they are drawn from the sequence of one fixed year.
async fn next_code(tx: &mut Tx, s: &Session, prefix: &str, exists: &'static str) -> ApiResult<String> {
    loop {
        let no = numbering::next(tx, s.org_id, prefix, chrono::NaiveDate::default()).await?;
        let serial: i64 = no.rsplit('/').next().and_then(|n| n.parse().ok()).unwrap_or_default();
        let code = format!("{prefix}{serial:05}");
        // Someone may have typed this code by hand.
        if sqlx::query(exists).bind(&code).fetch_optional(&mut **tx).await?.is_none() {
            return Ok(code);
        }
    }
}

fn fits(v: &Option<String>, max: usize) -> bool {
    v.as_ref().is_none_or(|v| v.chars().count() <= max)
}
