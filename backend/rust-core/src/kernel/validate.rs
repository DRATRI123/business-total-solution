use std::collections::BTreeMap;

pub use businessos_domain::identity::{is_email, is_gstin, is_phone, is_state_code};
use rust_decimal::Decimal;

use crate::error::{ApiError, ApiResult};

/// Collects field problems so the client gets all of them at once.
#[derive(Default)]
pub struct Validator(BTreeMap<String, String>);

impl Validator {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn check(&mut self, ok: bool, field: impl Into<String>, problem: &str) -> &mut Self {
        if !ok {
            self.0.entry(field.into()).or_insert_with(|| problem.to_owned());
        }
        self
    }
    /// Non-blank and at most `max` characters.
    pub fn text(&mut self, field: impl Into<String>, v: &str, max: usize) -> &mut Self {
        let n = v.trim().chars().count();
        self.check(n >= 1 && n <= max, field, if n == 0 { "is required" } else { "is too long" })
    }
    pub fn money(&mut self, field: impl Into<String>, v: Decimal) -> &mut Self {
        self.check(
            v >= Decimal::ZERO && v.normalize().scale() <= 2 && v < Decimal::from(10_000_000_000_000i64),
            field,
            "must be a non-negative amount with at most 2 decimals",
        )
    }
    pub fn state_code(&mut self, field: impl Into<String>, v: &str) -> &mut Self {
        self.check(is_state_code(v), field, "must be a two-digit GST state code")
    }
    /// Checks format, checksum and that the GSTIN belongs to `state`.
    pub fn gstin(&mut self, field: impl Into<String>, v: Option<&str>, state: &str) -> &mut Self {
        let Some(v) = v else { return self };
        let field = field.into();
        self.check(is_gstin(v), field.clone(), "is not a valid GSTIN");
        self.check(v.starts_with(state), field, "does not match the state code")
    }
    pub fn email(&mut self, field: impl Into<String>, v: Option<&str>) -> &mut Self {
        self.check(v.is_none_or(is_email), field, "is not a valid email address")
    }
    pub fn phone(&mut self, field: impl Into<String>, v: Option<&str>) -> &mut Self {
        self.check(v.is_none_or(is_phone), field, "is not a valid phone number")
    }
    pub fn finish(&mut self) -> ApiResult<()> {
        if self.0.is_empty() {
            return Ok(());
        }
        let fields = std::mem::take(&mut self.0);
        let message = fields.iter().map(|(f, p)| format!("{f} {p}")).collect::<Vec<_>>().join("; ");
        Err(ApiError::Validation { message, fields })
    }
}

/// Trims and turns blank strings into None.
pub fn clean(v: Option<String>) -> Option<String> {
    v.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty())
}
