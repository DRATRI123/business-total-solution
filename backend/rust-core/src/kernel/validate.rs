use std::collections::BTreeMap;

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
        let ok = v.is_none_or(|p| {
            let digits = p.chars().filter(char::is_ascii_digit).count();
            (7..=15).contains(&digits) && p.chars().all(|c| c.is_ascii_digit() || " +-()".contains(c))
        });
        self.check(ok, field, "is not a valid phone number")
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

pub fn is_state_code(v: &str) -> bool {
    v.len() == 2 && v.parse::<u8>().is_ok_and(|n| (1..=38).contains(&n) || n == 97 || n == 96 || n == 99)
}

pub fn is_email(v: &str) -> bool {
    let Some((local, domain)) = v.rsplit_once('@') else { return false };
    !local.is_empty()
        && v.len() <= 254
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && !v.chars().any(|c| c.is_whitespace() || c.is_control() || "<>,;\"".contains(c))
        && !local.contains('@')
}

/// 15 characters, `NN AAAAA NNNN A X Z C`, with the base-36 mod checksum in the last one.
pub fn is_gstin(v: &str) -> bool {
    const ALPHABET: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";
    let b = v.as_bytes();
    if b.len() != 15 || !is_state_code(&v.chars().take(2).collect::<String>()) {
        return false;
    }
    let Some(values) = b.iter().map(|c| ALPHABET.iter().position(|a| a == c)).collect::<Option<Vec<_>>>()
    else {
        return false;
    };
    let sum: usize = values[..14]
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let p = v * (1 + i % 2);
            p / 36 + p % 36
        })
        .sum();
    values[14] == (36 - sum % 36) % 36
}

/// Trims and turns blank strings into None.
pub fn clean(v: Option<String>) -> Option<String> {
    v.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gstin_checksum() {
        assert!(is_gstin("27AAPFU0939F1ZV"));
        assert!(!is_gstin("27AAPFU0939F1ZW"));
        assert!(!is_gstin("27aapfu0939f1zv"));
        assert!(!is_gstin("00AAPFU0939F1ZV"));
        assert!(!is_gstin("é7AAPFU0939F1Z"));
    }

    #[test]
    fn emails() {
        assert!(is_email("a.b@example.co.in"));
        for bad in ["a@b", "@x.com", "a b@x.com", "a@x.com\nBcc: y@z.com", "a@b@c.com"] {
            assert!(!is_email(bad), "{bad}");
        }
    }
}
