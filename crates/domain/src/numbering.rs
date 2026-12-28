use chrono::{Datelike, NaiveDate};

/// Indian fiscal year (April–March) as `YY-YY`.
pub fn fiscal_year(date: NaiveDate) -> String {
    let start = if date.month() >= 4 { date.year() } else { date.year() - 1 };
    format!("{:02}-{:02}", start.rem_euclid(100), (start + 1).rem_euclid(100))
}

/// `INV/26-27/000001`. With a 3-character series this is exactly the 16 characters that
/// GST rule 46(b) allows for tax invoices.
pub fn document_no(series: &str, date: NaiveDate, n: i64) -> String {
    format!("{series}/{}/{n:06}", fiscal_year(date))
}

/// Parses a number issued by an offline device back into its serial, verifying series and year.
pub fn parse_document_no(no: &str, series: &str, date: NaiveDate) -> Option<i64> {
    let digits = no.strip_prefix(series)?.strip_prefix('/')?;
    let digits = digits.strip_prefix(&fiscal_year(date))?.strip_prefix('/')?;
    if digits.len() != 6 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok().filter(|n| *n > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fiscal_year_boundary_and_round_trip() {
        let d = |s: &str| s.parse::<NaiveDate>().unwrap();
        assert_eq!(fiscal_year(d("2027-03-31")), "26-27");
        assert_eq!(fiscal_year(d("2027-04-01")), "27-28");
        assert_eq!(fiscal_year(d("2099-05-01")), "99-00");
        let no = document_no("P01", d("2026-12-28"), 42);
        assert_eq!(no, "P01/26-27/000042");
        assert_eq!(no.len(), 16);
        assert_eq!(parse_document_no(&no, "P01", d("2026-12-28")), Some(42));
        assert_eq!(parse_document_no(&no, "P02", d("2026-12-28")), None);
        assert_eq!(parse_document_no(&no, "P01", d("2027-04-28")), None);
        assert_eq!(parse_document_no("P01/26-27/+00042", "P01", d("2026-12-28")), None);
    }
}
