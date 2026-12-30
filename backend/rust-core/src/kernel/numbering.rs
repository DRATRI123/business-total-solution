use businessos_domain::numbering as domain;
use chrono::NaiveDate;
use uuid::Uuid;

use crate::{
    db::Tx,
    error::{ApiError, ApiResult},
};

/// Bills a till may have printed that the server has not seen (refused, or lost with a restore).
const MAX_SERIAL_GAP: i64 = 1_000;
/// A gap this small is a refused bill or two; more is worth a look.
const NOTABLE_GAP: i64 = 20;

/// Next gapless document number for a series ("INV", "CRN", "ORD", ...) in the fiscal year of
/// `date`. Holds the sequence row until commit, so call it as late as possible.
pub async fn next(tx: &mut Tx, org: Uuid, series: &str, date: NaiveDate) -> ApiResult<String> {
    let n: i64 = sqlx::query_scalar(
        "INSERT INTO document_sequences (organization_id, series, fiscal_year, last_no) VALUES ($1,$2,$3,1)
         ON CONFLICT (organization_id, series, fiscal_year) DO UPDATE SET last_no = document_sequences.last_no + 1
         RETURNING last_no",
    )
    .bind(org)
    .bind(series)
    .bind(domain::fiscal_year(date))
    .fetch_one(&mut **tx)
    .await?;
    Ok(domain::document_no(series, date, n))
}

/// Records a serial issued by an offline device so `last_invoice_serial` stays current. An absurd jump is refused:
/// it would leave the till without numbers for the rest of the year. Returns a remark on a jump that is only unusual.
pub async fn observe(
    tx: &mut Tx,
    org: Uuid,
    series: &str,
    date: NaiveDate,
    serial: i64,
) -> ApiResult<Option<String>> {
    let last: Option<i64> =
        sqlx::query_scalar("SELECT last_no FROM document_sequences WHERE series = $1 AND fiscal_year = $2")
            .bind(series)
            .bind(domain::fiscal_year(date))
            .fetch_optional(&mut **tx)
            .await?;
    let last = last.unwrap_or(0);
    if serial > last + MAX_SERIAL_GAP {
        return Err(ApiError::field(
            "offline.invoice_no",
            format!("is far beyond the last bill of {series}, which was number {last}"),
        ));
    }
    sqlx::query(
        "INSERT INTO document_sequences (organization_id, series, fiscal_year, last_no) VALUES ($1,$2,$3,$4)
         ON CONFLICT (organization_id, series, fiscal_year) DO UPDATE SET last_no = greatest(document_sequences.last_no, $4)",
    )
    .bind(org)
    .bind(series)
    .bind(domain::fiscal_year(date))
    .bind(serial)
    .execute(&mut **tx)
    .await?;
    let missing = serial - last - 1;
    Ok((missing > NOTABLE_GAP)
        .then(|| format!("{missing} bill numbers of {series} before this one were not received")))
}
