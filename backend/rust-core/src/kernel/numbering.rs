use businessos_domain::numbering as domain;
use chrono::NaiveDate;
use uuid::Uuid;

use crate::{db::Tx, error::ApiResult};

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

/// Records a serial issued by an offline device so `last_invoice_serial` stays current.
pub async fn observe(tx: &mut Tx, org: Uuid, series: &str, date: NaiveDate, serial: i64) -> ApiResult<()> {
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
    Ok(())
}
