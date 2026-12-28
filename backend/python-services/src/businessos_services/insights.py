import asyncio
from datetime import date, timedelta
from typing import Any
from uuid import UUID

import polars as pl
from psycopg import sql

from .db import Conn, many, one
from .forecast import forecast
from .purchases import CUSTOMERS, METRICS, NET_INVOICES, NET_LINES, TODAY
from .schemas import CustomerScore, DemandForecast, RepeatPurchase

MIN_PURCHASES = 3
HISTORY_WEEKS = 156


async def _today(conn: Conn) -> date:
    row = await one(conn, sql.SQL("WITH {} SELECT today FROM today").format(TODAY))
    today: date = row["today"]
    return today


def _score(column: str, *, descending: bool = False) -> pl.Expr:
    """Fifths by rank. Equal values share the lower score, so identical customers never look special."""
    rank = pl.col(column).rank("min", descending=descending).cast(pl.Int64)
    return (5 * (rank - 1)) // pl.len() + 1


async def customer_scores(conn: Conn, pattern: str) -> list[CustomerScore]:
    rows = await many(
        conn,
        sql.SQL(
            "WITH {} SELECT p.id AS party_id, p.name, p.customer_type, m.last_purchase AS last_purchase_date,"
            " today.today - m.last_purchase AS recency_days, m.order_count AS frequency,"
            " m.total_spent AS monetary, p.name ILIKE %s AS wanted"
            " FROM metrics m JOIN parties p ON p.id = m.customer_id CROSS JOIN today"
            " WHERE m.order_count > 0 AND {} ORDER BY p.id"
        ).format(sql.SQL(",").join([TODAY, NET_LINES, NET_INVOICES, METRICS]), CUSTOMERS),
        (pattern,),
    )
    return await asyncio.to_thread(_rank_customers, rows)


def _rank_customers(rows: list[dict[str, Any]]) -> list[CustomerScore]:
    if len(rows) < 5:
        ranked: list[dict[str, Any]] = [{**r, "r": None, "f": None, "m": None, "group": None} for r in rows]
        ranked.sort(key=lambda r: r["monetary"], reverse=True)
    else:
        frame = pl.DataFrame(
            {
                "row": range(len(rows)),
                "recency": [r["recency_days"] for r in rows],
                "frequency": [r["frequency"] for r in rows],
                # Paise as integers: exact, and unlike floats safe to compare.
                "monetary": [int(r["monetary"] * 100) for r in rows],
            },
            schema_overrides={"monetary": pl.Int128},
        )
        r, f = pl.col("r"), pl.col("f")
        frame = (
            frame.with_columns(
                _score("recency", descending=True).alias("r"),
                _score("frequency").alias("f"),
                _score("monetary").alias("m"),
            )
            .with_columns(
                pl.when((r >= 4) & (f >= 4))
                .then(pl.lit("champion"))
                .when((r >= 3) & (f >= 4))
                .then(pl.lit("loyal"))
                .when((r >= 4) & (pl.col("frequency") == 1))
                .then(pl.lit("new"))
                .when((r <= 2) & (f >= 3))
                .then(pl.lit("at_risk"))
                .when((r <= 2) & (f <= 2))
                .then(pl.lit("lost"))
                .otherwise(pl.lit("regular"))
                .alias("group")
            )
            .sort(
                pl.col("r") + pl.col("f") + pl.col("m"),
                "monetary",
                "row",
                descending=[True, True, False],
            )
        )
        ranked = [
            {**rows[i], "r": rs, "f": fs, "m": ms, "group": g}
            for i, rs, fs, ms, g in frame.select("row", "r", "f", "m", "group").iter_rows()
        ]
    return [CustomerScore.model_validate(r) for r in ranked if r["wanted"]]


async def repeat_purchases(conn: Conn, pattern: str, within_days: int) -> tuple[list[RepeatPurchase], int]:
    """Customers whose usual interval has passed, or will pass within `within_days`."""
    today = await _today(conn)
    rows = await many(
        conn,
        sql.SQL(
            "WITH {} SELECT p.id, p.name, p.customer_type, p.name ILIKE %s AS wanted,"
            " array_agg(DISTINCT i.invoice_date ORDER BY i.invoice_date) AS dates"
            " FROM net_invoices i JOIN parties p ON p.id = i.customer_id"
            " WHERE i.kept AND {} GROUP BY p.id, p.name, p.customer_type"
        ).format(sql.SQL(",").join([NET_LINES, NET_INVOICES]), CUSTOMERS),
        (pattern,),
    )
    return await asyncio.to_thread(_due_customers, rows, today, within_days)


def _due_customers(
    rows: list[dict[str, Any]], today: date, within_days: int
) -> tuple[list[RepeatPurchase], int]:
    known = [r for r in rows if len(r["dates"]) >= MIN_PURCHASES]
    insufficient = len(rows) - len(known)
    if not known:
        return [], insufficient
    intervals = (
        pl.DataFrame({"row": range(len(known)), "date": [r["dates"] for r in known]})
        .explode("date")
        .with_columns(pl.col("date").diff().over("row").dt.total_days().alias("gap"))
        .group_by("row")
        .agg(pl.col("gap").median().alias("median"), pl.col("date").max().alias("last"), pl.len().alias("n"))
    )
    due = []
    for i, median, last, count in intervals.select("row", "median", "last", "n").iter_rows():
        due_date = last + timedelta(days=round(median))
        overdue = (today - due_date).days
        if overdue >= -within_days and known[i]["wanted"]:
            due.append(
                RepeatPurchase(
                    party_id=known[i]["id"],
                    name=known[i]["name"],
                    customer_type=known[i]["customer_type"],
                    purchase_count=count,
                    last_purchase_date=last,
                    median_interval_days=median,
                    due_date=due_date,
                    overdue_days=overdue,
                    likely_lapsed=(today - last).days > 3 * median,
                )
            )
    due.sort(key=lambda d: (d.likely_lapsed, -d.overdue_days, d.party_id))
    return due, insufficient


async def demand_forecasts(
    conn: Conn, pattern: str, days: int, limit: int, offset: int
) -> tuple[list[DemandForecast], int, date]:
    """Active variants sold in the last three years, by product name."""
    today = await _today(conn)
    since = today - timedelta(weeks=HISTORY_WEEKS)
    variants = await many(
        conn,
        "SELECT v.id AS variant_id, v.sku, pr.name AS product_name, v.name AS variant_name, pr.unit"
        " FROM product_variants v JOIN products pr ON pr.id = v.product_id"
        " WHERE v.is_active AND pr.is_active AND (pr.name ILIKE %(q)s OR v.name ILIKE %(q)s OR v.sku ILIKE %(q)s)"
        " AND v.id IN (SELECT ii.variant_id FROM invoice_items ii JOIN invoices i ON i.id = ii.invoice_id"
        "   WHERE i.invoice_date >= %(since)s AND i.invoice_date < %(today)s)"
        " ORDER BY lower(pr.name), v.sku, v.id",
        {"q": pattern, "since": since, "today": today},
    )
    total = len(variants)
    variants = variants[offset : offset + limit]
    sales = await many(
        conn,
        sql.SQL(
            "WITH {} SELECT l.variant_id::text AS variant, i.invoice_date AS date, sum(l.quantity)::float8 AS quantity"
            " FROM net_lines l JOIN invoices i ON i.id = l.invoice_id"
            " WHERE l.variant_id = ANY(%s) AND i.invoice_date >= %s AND i.invoice_date < %s GROUP BY 1, 2"
        ).format(NET_LINES),
        ([v["variant_id"] for v in variants], since, today),
    )
    return await asyncio.to_thread(_forecast_variants, variants, sales, today, days), total, today


def weekly_history(sales: list[dict[str, Any]], today: date) -> dict[UUID, list[float]]:
    """Seven-day buckets that end yesterday, from each variant's first sale on. The oldest is dropped
    unless it is a full week, because its first days say nothing about demand."""
    frame = (
        pl.DataFrame(sales, schema={"variant": pl.String, "date": pl.Date, "quantity": pl.Float64})
        .with_columns(((pl.lit(today) - pl.col("date")).dt.total_days() - 1).alias("age"))
        .with_columns((pl.col("age") // 7).alias("week"))
    )
    result: dict[UUID, list[float]] = {}
    for (variant,), group in frame.group_by("variant"):
        complete = (int(group["age"].max()) + 1) // 7  # type: ignore[arg-type]
        weeks = [0.0] * complete
        for week, quantity in group.group_by("week").agg(pl.col("quantity").sum()).iter_rows():
            if week < complete:
                weeks[complete - 1 - week] = quantity
        result[UUID(str(variant))] = weeks
    return result


def _forecast_variants(
    variants: list[dict[str, Any]], sales: list[dict[str, Any]], today: date, days: int
) -> list[DemandForecast]:
    history = weekly_history(sales, today)
    result = []
    for v in variants:
        weeks = history.get(v["variant_id"], [])
        f = forecast(weeks, days)
        result.append(
            DemandForecast(
                variant_id=v["variant_id"],
                sku=v["sku"],
                product_name=v["product_name"],
                variant_name=v["variant_name"],
                unit=v["unit"],
                forecast_quantity=f.quantity,
                method=f.method,
                backtest_error_percent=f.error_percent,
                backtest_periods=f.backtests,
                history_weeks=len(weeks),
                insufficient_data=f.quantity is None,
                reason=f.reason,
            )
        )
    return result
