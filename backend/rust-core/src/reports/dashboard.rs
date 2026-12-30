use axum::extract::State;
use businessos_contracts::reports::{DashboardSummary, SalesByChannel, SalesByProduct, SalesPoint};
use chrono::{Days, NaiveDate};

use super::period;
use crate::{
    kernel::today,
    organizations::support::{DateRange, enum_col, from_row},
    prelude::*,
};

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(get_dashboard))
}

const EXPIRY_WARNING_DAYS: Days = Days::new(90);

/// Net sales per day, days without sales included.
async fn sales_by_day(tx: &mut Tx, from: NaiveDate, to: NaiveDate) -> ApiResult<Vec<SalesPoint>> {
    Ok(sqlx::query(
        "WITH o AS (SELECT timezone FROM organizations WHERE id = app_current_org()),
         days AS (SELECT $1::date + n AS d FROM generate_series(0, $2::date - $1::date) n),
         inv AS (SELECT invoice_date AS d, sum(taxable_total) AS amount, count(*) AS n FROM invoices
                 WHERE invoice_date BETWEEN $1 AND $2 GROUP BY 1),
         ret AS (SELECT (c.created_at AT TIME ZONE o.timezone)::date AS d, sum(c.taxable_total) AS amount
                 FROM credit_notes c CROSS JOIN o
                 WHERE c.created_at >= $1::date::timestamp AT TIME ZONE o.timezone
                   AND c.created_at < ($2::date + 1)::timestamp AT TIME ZONE o.timezone GROUP BY 1)
         SELECT days.d AS date, coalesce(inv.amount, 0) - coalesce(ret.amount, 0) AS net_sales,
                coalesce(inv.n, 0) AS invoice_count
         FROM days LEFT JOIN inv ON inv.d = days.d LEFT JOIN ret ON ret.d = days.d ORDER BY days.d",
    )
    .bind(from)
    .bind(to)
    .try_map(|r| from_row!(r => SalesPoint { date, net_sales, invoice_count }))
    .fetch_all(&mut **tx)
    .await?)
}

async fn sales_by_channel(tx: &mut Tx, from: NaiveDate, to: NaiveDate) -> ApiResult<Vec<SalesByChannel>> {
    Ok(sqlx::query(
        "SELECT o.channel, sum(x.amount) AS net_sales, sum(x.n)::bigint AS invoice_count FROM (
           SELECT organization_id, order_id, taxable_total AS amount, 1 AS n FROM invoices
           WHERE invoice_date BETWEEN $1 AND $2
           UNION ALL
           SELECT i.organization_id, i.order_id, -c.taxable_total, 0 FROM credit_notes c
           JOIN organizations g ON g.id = c.organization_id
           JOIN invoices i ON i.organization_id = c.organization_id AND i.id = c.invoice_id
           WHERE c.created_at >= $1::date::timestamp AT TIME ZONE g.timezone
             AND c.created_at < ($2::date + 1)::timestamp AT TIME ZONE g.timezone) x
         JOIN sales_orders o ON o.organization_id = x.organization_id AND o.id = x.order_id
         GROUP BY o.channel ORDER BY net_sales DESC, o.channel",
    )
    .bind(from)
    .bind(to)
    .try_map(|r| {
        let channel = enum_col(&r, "channel")?;
        from_row!(r => SalesByChannel { net_sales, invoice_count } with { channel: channel })
    })
    .fetch_all(&mut **tx)
    .await?)
}

/// Cost as in the journal: goods that came back unsellable stay in it, and the real cost of goods sold before they
/// arrived counts when they arrive.
async fn top_products(tx: &mut Tx, from: NaiveDate, to: NaiveDate) -> ApiResult<Vec<SalesByProduct>> {
    Ok(sqlx::query(
        "SELECT x.variant_id, v.sku, trim(p.name || ' ' || v.name) AS name, x.quantity, x.net_sales, x.gross_profit FROM (
           SELECT y.organization_id, y.variant_id, sum(y.quantity) AS quantity, sum(y.sales) AS net_sales,
                  sum(y.sales - y.cost) AS gross_profit
           FROM (
             SELECT t.organization_id, t.variant_id, t.quantity, t.taxable AS sales,
                    t.cost
             FROM invoices i JOIN invoice_items t ON t.organization_id = i.organization_id AND t.invoice_id = i.id
             WHERE i.invoice_date BETWEEN $1 AND $2
             UNION ALL
             SELECT t.organization_id, t.variant_id, -r.quantity, -r.taxable,
                    -r.cost
             FROM credit_notes c JOIN organizations g ON g.id = c.organization_id
             JOIN credit_note_items r ON r.organization_id = c.organization_id AND r.credit_note_id = c.id
             JOIN invoice_items t ON t.organization_id = r.organization_id AND t.id = r.invoice_item_id
             WHERE c.created_at >= $1::date::timestamp AT TIME ZONE g.timezone
               AND c.created_at < ($2::date + 1)::timestamp AT TIME ZONE g.timezone
             UNION ALL
             SELECT k.organization_id, k.variant_id, 0, 0, k.amount
             FROM stock_cost_corrections k JOIN organizations g ON g.id = k.organization_id
             WHERE k.created_at >= $1::date::timestamp AT TIME ZONE g.timezone
               AND k.created_at < ($2::date + 1)::timestamp AT TIME ZONE g.timezone) y
           GROUP BY y.organization_id, y.variant_id
           ORDER BY net_sales DESC, y.variant_id LIMIT 10) x
         JOIN product_variants v ON v.organization_id = x.organization_id AND v.id = x.variant_id
         JOIN products p ON p.organization_id = v.organization_id AND p.id = v.product_id
         ORDER BY x.net_sales DESC, x.variant_id",
    )
    .bind(from)
    .bind(to)
    .try_map(|r| from_row!(r => SalesByProduct { variant_id, sku, name, quantity, net_sales, gross_profit }))
    .fetch_all(&mut **tx)
    .await?)
}

/// Sales and collections cover the period, everything else is the position right now. The period
/// defaults to the current month up to today and is compared with the equally long one before it.
#[utoipa::path(get, path = "/reports/dashboard", tag = "reports", params(DateRange),
    responses((status = 200, body = DashboardSummary), (status = "4XX", body = ErrorBody)))]
async fn get_dashboard(
    State(state): State<AppState>,
    s: Session,
    Query(range): Query<DateRange>,
) -> ApiResult<Json<DashboardSummary>> {
    #[derive(sqlx::FromRow)]
    struct Position {
        orders_pending_approval: i64,
        receivables: Decimal,
        overdue_receivables: Decimal,
        payables: Decimal,
        collections: Decimal,
        low_stock_count: i64,
        expiring_batch_count: i64,
    }
    s.require("reports.read")?;
    let mut tx = s.tx(&state).await?;
    let date = today(&mut tx).await?;
    let (from, to) = period(&mut tx, range).await?;
    let sales_by_day = sales_by_day(&mut tx, from, to).await?;
    let length = Days::new((to - from).num_days() as u64);
    let previous_to = from - Days::new(1);
    let previous = self::sales_by_day(&mut tx, previous_to - length, previous_to).await?;
    let sales_by_channel = sales_by_channel(&mut tx, from, to).await?;
    let mut top_products = top_products(&mut tx, from, to).await?;
    if !s.can("purchases.read") {
        top_products.iter_mut().for_each(|p| p.gross_profit = Decimal::ZERO);
    }
    let p: Position = sqlx::query_as(
        "WITH balances AS (
           SELECT a.code, sum(l.debit - l.credit) AS net FROM journal_lines l
           JOIN accounts a ON a.organization_id = l.organization_id AND a.id = l.account_id
           WHERE a.code IN ($1, $2) GROUP BY a.code)
         SELECT
           (SELECT count(*) FROM sales_orders WHERE status = 'pending_approval') AS orders_pending_approval,
           coalesce((SELECT net FROM balances WHERE code = $1), 0) AS receivables,
           coalesce((SELECT -net FROM balances WHERE code = $2), 0) AS payables,
           (SELECT coalesce(sum(grand_total - amount_settled), 0) FROM invoices
             WHERE amount_settled < grand_total AND due_date < $3) AS overdue_receivables,
           (SELECT coalesce(sum(y.amount), 0) FROM payments y JOIN organizations g ON g.id = y.organization_id
             WHERE y.direction = 'in' AND y.paid_at >= $4::date::timestamp AT TIME ZONE g.timezone
               AND y.paid_at < ($5::date + 1)::timestamp AT TIME ZONE g.timezone) AS collections,
           (SELECT count(*) FROM product_variants v
             JOIN products p ON p.organization_id = v.organization_id AND p.id = v.product_id
             WHERE v.is_active AND p.is_active AND v.reorder_level > 0 AND v.reorder_level >=
               (SELECT coalesce(sum(b.on_hand - b.reserved), 0) FROM stock_balances b
                WHERE b.organization_id = v.organization_id AND b.variant_id = v.id)) AS low_stock_count,
           (SELECT count(*) FROM batches b WHERE b.expiry_date <= $6 AND EXISTS (SELECT 1 FROM stock_balances k
             WHERE k.organization_id = b.organization_id AND k.batch_id = b.id AND k.on_hand > 0)) AS expiring_batch_count",
    )
    .bind(ledger::Account::Receivable.code())
    .bind(ledger::Account::Payable.code())
    .bind(date)
    .bind(from)
    .bind(to)
    .bind(date + EXPIRY_WARNING_DAYS)
    .fetch_one(&mut *tx)
    .await?;
    Ok(Json(DashboardSummary {
        from,
        to,
        net_sales: sales_by_day.iter().map(|d| d.net_sales).sum(),
        previous_net_sales: previous.iter().map(|d| d.net_sales).sum(),
        invoice_count: sales_by_day.iter().map(|d| d.invoice_count).sum(),
        orders_pending_approval: p.orders_pending_approval,
        receivables: p.receivables,
        overdue_receivables: p.overdue_receivables,
        payables: p.payables,
        collections: p.collections,
        low_stock_count: p.low_stock_count,
        expiring_batch_count: p.expiring_batch_count,
        sales_by_day,
        sales_by_channel,
        top_products,
    }))
}
