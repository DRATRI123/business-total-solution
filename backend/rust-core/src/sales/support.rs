//! Small helpers shared by the sales, invoicing, payments, visits and sync modules.
use std::str::FromStr;

use businessos_contracts::{Channel, sales::Totals};
use businessos_domain::gst::DocumentTotals;
use chrono::{DateTime, Datelike, Duration, NaiveDate, TimeZone, Utc};

use crate::prelude::*;

pub(crate) const MAX_LINES: usize = 500;

#[derive(Debug, Clone, sqlx::FromRow)]
pub(crate) struct TotalsRow {
    pub subtotal: Decimal,
    pub discount_total: Decimal,
    pub taxable_total: Decimal,
    pub cgst_total: Decimal,
    pub sgst_total: Decimal,
    pub igst_total: Decimal,
    pub round_off: Decimal,
    pub grand_total: Decimal,
}

impl From<TotalsRow> for Totals {
    fn from(t: TotalsRow) -> Self {
        Self {
            subtotal: t.subtotal,
            discount_total: t.discount_total,
            taxable_total: t.taxable_total,
            cgst_total: t.cgst_total,
            sgst_total: t.sgst_total,
            igst_total: t.igst_total,
            round_off: t.round_off,
            grand_total: t.grand_total,
        }
    }
}

pub(crate) fn totals(t: &DocumentTotals) -> Totals {
    Totals {
        subtotal: t.subtotal,
        discount_total: t.discount_total,
        taxable_total: t.taxable_total,
        cgst_total: t.cgst_total,
        sgst_total: t.sgst_total,
        igst_total: t.igst_total,
        round_off: t.round_off,
        grand_total: t.grand_total,
    }
}

/// Parses a text column whose values a CHECK constraint already limits.
pub(crate) fn text_enum<T: FromStr<Err = String>>(v: &str) -> ApiResult<T> {
    Ok(v.parse().map_err(anyhow::Error::msg)?)
}

pub(crate) fn channel(v: &str) -> ApiResult<Channel> {
    Ok(serde_json::from_value(v.into()).map_err(anyhow::Error::from)?)
}

fn earliest() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2000, 1, 1, 0, 0, 0).unwrap()
}

/// Client clocks may be a little ahead. Values beyond that would land in a wrong fiscal year.
pub(crate) fn check_instant(field: &str, at: DateTime<Utc>) -> ApiResult<()> {
    if at < earliest() || at > Utc::now() + Duration::days(1) {
        return Err(ApiError::field(field, "is not a plausible date"));
    }
    Ok(())
}

/// Days a receipt or an offline bill may be dated back without `accounting.read`.
const BACKDATING_DAYS: i64 = 31;

/// Like `check_instant`, for dates that decide the period a document is booked in.
pub(crate) fn check_posting_instant(s: &Session, field: &str, at: DateTime<Utc>) -> ApiResult<()> {
    check_instant(field, at)?;
    if at < Utc::now() - Duration::days(BACKDATING_DAYS) && !s.can("accounting.read") {
        let message =
            format!("is more than {BACKDATING_DAYS} days ago; ask someone with access to the accounts");
        return Err(ApiError::field(field, message));
    }
    Ok(())
}

pub(crate) fn clamp_instant(at: DateTime<Utc>) -> DateTime<Utc> {
    at.clamp(earliest(), Utc::now() + Duration::days(1))
}

/// Keeps filter and input dates inside what PostgreSQL can represent.
pub(crate) fn check_dates(fields: &[(&str, Option<NaiveDate>)]) -> ApiResult<()> {
    for (field, d) in fields {
        if d.is_some_and(|d| !(1900..=2200).contains(&d.year())) {
            return Err(ApiError::field(*field, "is out of range"));
        }
    }
    Ok(())
}

pub(crate) fn check_optional(v: &mut Validator, field: &str, value: Option<&str>, max: usize) {
    v.check(value.is_none_or(|s| s.chars().count() <= max), field, "is too long");
}

/// Units with at most three decimals.
pub(crate) fn valid_quantity(q: Decimal) -> bool {
    q > Decimal::ZERO && q.normalize().scale() <= 3
}
