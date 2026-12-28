mod aging;
mod dashboard;
mod gst;

use chrono::{Datelike, NaiveDate};

use crate::{kernel::today, organizations::support::DateRange, prelude::*};

pub fn router() -> OpenApiRouter<AppState> {
    dashboard::router().merge(gst::router()).merge(aging::router())
}

/// Longest reportable period; also keeps date arithmetic on client input in bounds.
const MAX_DAYS: i64 = 1100;

/// Defaults to the current month up to today.
async fn period(tx: &mut Tx, r: DateRange) -> ApiResult<(NaiveDate, NaiveDate)> {
    let to = match r.to {
        Some(d) => d,
        None => today(tx).await?,
    };
    let from = r.from.or(to.with_day(1)).unwrap_or(to);
    Validator::new()
        .check(from <= to, "from", "must not be after to")
        .check((to - from).num_days() < MAX_DAYS, "from", "is more than three years before to")
        .check(
            (1900..=2999).contains(&from.year()) && (1900..=2999).contains(&to.year()),
            "to",
            "is out of range",
        )
        .finish()?;
    Ok((from, to))
}
