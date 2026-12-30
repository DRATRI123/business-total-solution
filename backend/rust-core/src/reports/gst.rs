use axum::extract::State;
use businessos_contracts::reports::{GstSummary, GstSummaryRow};

use super::period;
use crate::{
    organizations::support::{DateRange, from_row},
    prelude::*,
};

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(get_gst_summary))
}

/// Output tax by invoice and credit note date, input tax claimed (as booked) by the date goods were received.
/// Defaults to the current month.
#[utoipa::path(get, path = "/reports/gst-summary", tag = "reports", params(DateRange),
    responses((status = 200, body = GstSummary), (status = "4XX", body = ErrorBody)))]
async fn get_gst_summary(
    State(state): State<AppState>,
    s: Session,
    Query(range): Query<DateRange>,
) -> ApiResult<Json<GstSummary>> {
    s.require("reports.read")?;
    let mut tx = s.tx(&state).await?;
    let (from, to) = period(&mut tx, range).await?;
    let outward: Vec<GstSummaryRow> = sqlx::query(
        "WITH bounds AS (SELECT $1::date::timestamp AT TIME ZONE timezone AS since, ($2::date + 1)::timestamp AT TIME ZONE timezone AS until
                         FROM organizations WHERE id = app_current_org()),
         x AS (
           SELECT t.hsn_code, t.gst_rate, t.quantity, t.taxable, t.cgst, t.sgst, t.igst
           FROM invoices i JOIN invoice_items t ON t.organization_id = i.organization_id AND t.invoice_id = i.id
           WHERE i.invoice_date BETWEEN $1 AND $2
           UNION ALL
           SELECT t.hsn_code, t.gst_rate, -r.quantity, -r.taxable, -r.cgst, -r.sgst, -r.igst
           FROM credit_notes n JOIN bounds ON n.created_at >= since AND n.created_at < until
           JOIN credit_note_items r ON r.organization_id = n.organization_id AND r.credit_note_id = n.id
           JOIN invoice_items t ON t.organization_id = r.organization_id AND t.id = r.invoice_item_id)
         SELECT hsn_code, gst_rate, sum(quantity) AS quantity, sum(taxable) AS taxable, sum(cgst) AS cgst,
                sum(sgst) AS sgst, sum(igst) AS igst
         FROM x GROUP BY hsn_code, gst_rate ORDER BY hsn_code NULLS LAST, gst_rate",
    )
    .bind(from)
    .bind(to)
    .try_map(|r| from_row!(r => GstSummaryRow { hsn_code, gst_rate, quantity, taxable, cgst, sgst, igst }))
    .fetch_all(&mut *tx)
    .await?;
    let input_tax: Decimal = sqlx::query_scalar(
        "SELECT coalesce(sum(l.debit - l.credit), 0)
         FROM journal_lines l JOIN journal_entries e ON e.organization_id = l.organization_id AND e.id = l.entry_id
         JOIN accounts a ON a.organization_id = l.organization_id AND a.id = l.account_id
         WHERE a.code IN ('1300', '1301', '1302') AND e.ref_type = 'goods_receipt' AND e.entry_date BETWEEN $1 AND $2",
    )
    .bind(from)
    .bind(to)
    .fetch_one(&mut *tx)
    .await?;
    let output_tax: Decimal = outward.iter().map(|r| r.cgst + r.sgst + r.igst).sum();
    Ok(Json(GstSummary { from, to, outward, output_tax, input_tax, net_payable: output_tax - input_tax }))
}
