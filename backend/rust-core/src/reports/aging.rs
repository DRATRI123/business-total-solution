use axum::extract::State;
use businessos_contracts::reports::ReceivableAgingRow;

use crate::{kernel::today, organizations::support::from_row, prelude::*};

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(get_receivables_aging))
}

/// Unsettled invoices by days past due, largest debtor first. An advance that is not applied yet is
/// deducted from `current` and `total`, which can turn negative, so the totals add up to the
/// Receivable account.
#[utoipa::path(get, path = "/reports/receivables-aging", tag = "reports",
    responses((status = 200, body = Vec<ReceivableAgingRow>), (status = "4XX", body = ErrorBody)))]
async fn get_receivables_aging(
    State(state): State<AppState>,
    s: Session,
) -> ApiResult<Json<Vec<ReceivableAgingRow>>> {
    s.require("reports.read")?;
    let mut tx = s.tx(&state).await?;
    let date = today(&mut tx).await?;
    let rows = sqlx::query(
        r#"SELECT p.id AS customer_id, p.name AS customer_name,
             coalesce(sum(due) FILTER (WHERE late <= 0), 0) AS current,
             coalesce(sum(due) FILTER (WHERE late BETWEEN 1 AND 30), 0) AS days_1_30,
             coalesce(sum(due) FILTER (WHERE late BETWEEN 31 AND 60), 0) AS days_31_60,
             coalesce(sum(due) FILTER (WHERE late BETWEEN 61 AND 90), 0) AS days_61_90,
             coalesce(sum(due) FILTER (WHERE late > 90), 0) AS days_over_90,
             sum(due) AS total
           FROM (SELECT customer_id, grand_total - amount_settled AS due, $1::date - due_date AS late
                 FROM invoices WHERE amount_settled < grand_total
                 UNION ALL
                 SELECT customer_id, -sum(amount), 0 FROM (
                   SELECT party_id AS customer_id, amount FROM payments WHERE direction = 'in'
                   UNION ALL
                   SELECT i.customer_id, -a.amount FROM payment_allocations a
                   JOIN invoices i ON i.organization_id = a.organization_id AND i.id = a.invoice_id
                   UNION ALL
                   SELECT customer_id, grand_total - settled_on_invoice FROM credit_notes
                   UNION ALL
                   SELECT coalesce(r.party_id, n.customer_id), -u.amount FROM advance_uses u
                   LEFT JOIN payments r ON r.organization_id = u.organization_id AND r.id = u.from_payment_id
                   LEFT JOIN credit_notes n ON n.organization_id = u.organization_id AND n.id = u.from_credit_note_id
                 ) a GROUP BY customer_id HAVING sum(amount) <> 0) i
           JOIN parties p ON p.id = i.customer_id
           GROUP BY p.id, p.name ORDER BY total DESC, p.name, p.id"#,
    )
    .bind(date)
    .try_map(|r| {
        from_row!(r => ReceivableAgingRow {
            customer_id, customer_name, current, days_1_30, days_31_60, days_61_90, days_over_90, total
        })
    })
    .fetch_all(&mut *tx)
    .await?;
    Ok(Json(rows))
}
