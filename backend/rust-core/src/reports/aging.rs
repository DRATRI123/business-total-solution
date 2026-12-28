use axum::extract::State;
use businessos_contracts::reports::ReceivableAgingRow;

use crate::{kernel::today, organizations::support::from_row, prelude::*};

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(get_receivables_aging))
}

/// Unsettled invoices by days past due, largest debtor first. Advances that have not been
/// allocated to an invoice are not deducted.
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
           FROM (SELECT customer_id, organization_id, grand_total - amount_settled AS due, $1::date - due_date AS late
                 FROM invoices WHERE amount_settled < grand_total) i
           JOIN parties p ON p.organization_id = i.organization_id AND p.id = i.customer_id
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
