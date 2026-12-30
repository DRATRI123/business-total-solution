use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
};
use businessos_contracts::sync::{Visit, VisitInput};
use chrono::{DateTime, NaiveDate, Utc};
use serde::Deserialize;
use serde_json::json;
use utoipa::IntoParams;

use crate::{
    kernel::validate::clean,
    prelude::*,
    sales::support::{check_dates, check_instant, check_optional},
};

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(list_visits, create_visit))
}

#[derive(Debug, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct VisitFilter {
    user_id: Option<Uuid>,
    customer_id: Option<Uuid>,
    from: Option<NaiveDate>,
    /// Inclusive.
    to: Option<NaiveDate>,
}

#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    user_id: Uuid,
    user_name: String,
    customer_id: Uuid,
    customer_name: String,
    visited_at: DateTime<Utc>,
    latitude: Option<Decimal>,
    longitude: Option<Decimal>,
    purpose: String,
    outcome: Option<String>,
    notes: Option<String>,
    next_visit_date: Option<NaiveDate>,
    order_id: Option<Uuid>,
}

impl From<Row> for Visit {
    fn from(r: Row) -> Self {
        Self {
            id: r.id,
            user_id: r.user_id,
            user_name: r.user_name,
            customer_id: r.customer_id,
            customer_name: r.customer_name,
            visited_at: r.visited_at,
            latitude: r.latitude,
            longitude: r.longitude,
            purpose: r.purpose,
            outcome: r.outcome,
            notes: r.notes,
            next_visit_date: r.next_visit_date,
            order_id: r.order_id,
        }
    }
}

macro_rules! visit_sql {
    ($select:literal, $tail:literal) => {
        concat!(
            "SELECT ",
            $select,
            " FROM visits v JOIN users u ON u.organization_id = v.organization_id AND u.id = v.user_id
              JOIN parties c ON c.organization_id = v.organization_id AND c.id = v.customer_id ",
            $tail
        )
    };
}
macro_rules! columns {
    ($tail:literal) => {
        visit_sql!(
            "v.id, v.user_id, u.full_name AS user_name, v.customer_id, c.name AS customer_name, v.visited_at, v.latitude, v.longitude,
             v.purpose, v.outcome, v.notes, v.next_visit_date, v.order_id",
            $tail
        )
    };
}

pub(crate) async fn create(tx: &mut Tx, s: &Session, input: &VisitInput) -> ApiResult<Visit> {
    s.require("visits.create")?;
    let (outcome, notes) = (clean(input.outcome.clone()), clean(input.notes.clone()));
    let limit = |v: Option<Decimal>, max: i64| v.is_none_or(|v| v.abs() <= Decimal::from(max));
    let mut v = Validator::new();
    v.text("purpose", &input.purpose, 200)
        .check(limit(input.latitude, 90), "latitude", "must be between -90 and 90")
        .check(limit(input.longitude, 180), "longitude", "must be between -180 and 180")
        .check(
            input.latitude.is_some() == input.longitude.is_some(),
            "longitude",
            "goes together with latitude",
        );
    check_optional(&mut v, "outcome", outcome.as_deref(), 500);
    check_optional(&mut v, "notes", notes.as_deref(), 2000);
    v.finish()?;
    check_instant("visited_at", input.visited_at)?;
    check_dates(&[("next_visit_date", input.next_visit_date)])?;
    sqlx::query_scalar::<_, Uuid>("SELECT id FROM parties WHERE kind = 'customer' AND id = $1")
        .bind(input.customer_id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or(ApiError::NotFound("customer"))?;
    if let Some(order) = input.order_id {
        crate::sales::query::require_visible(tx, s, order).await?;
        let same: bool = sqlx::query_scalar("SELECT customer_id = $2 FROM sales_orders WHERE id = $1")
            .bind(order)
            .bind(input.customer_id)
            .fetch_one(&mut **tx)
            .await?;
        if !same {
            return Err(ApiError::field("order_id", "belongs to another customer"));
        }
    }
    let id = input.id.unwrap_or_else(Uuid::now_v7);
    sqlx::query(
        "INSERT INTO visits (id, organization_id, user_id, customer_id, visited_at, latitude, longitude, purpose, outcome, notes, next_visit_date, order_id)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12)",
    )
    .bind(id)
    .bind(s.org_id)
    .bind(s.user_id)
    .bind(input.customer_id)
    .bind(input.visited_at)
    .bind(input.latitude.map(|v| v.round_dp(6)))
    .bind(input.longitude.map(|v| v.round_dp(6)))
    .bind(input.purpose.trim())
    .bind(outcome)
    .bind(notes)
    .bind(input.next_visit_date)
    .bind(input.order_id)
    .execute(&mut **tx)
    .await?;
    audit::record(tx, s, "visit.created", "visit", id, json!({"customer_id": input.customer_id})).await?;
    let row: Row = sqlx::query_as(columns!("WHERE v.id = $1")).bind(id).fetch_one(&mut **tx).await?;
    Ok(row.into())
}

/// Newest first. Callers without `visits.read_all` see their own visits.
#[utoipa::path(get, path = "/visits", tag = "field", params(ListQuery, VisitFilter),
    responses((status = 200, body = Page<Visit>), (status = "4XX", body = ErrorBody)))]
async fn list_visits(
    State(state): State<AppState>,
    s: Session,
    Query(l): Query<ListQuery>,
    Query(f): Query<VisitFilter>,
) -> ApiResult<Json<Page<Visit>>> {
    let own = (!s.can("visits.read_all")).then_some(s.user_id);
    if own.is_some() {
        s.require("visits.create")?;
    }
    check_dates(&[("from", f.from), ("to", f.to)])?;
    let mut tx = s.tx(&state).await?;
    macro_rules! filter {
        ($select:literal, $tail:literal) => {
            concat!(
                visit_sql!($select, ""),
                "WHERE (c.name ILIKE $1 OR v.purpose ILIKE $1) AND ($2::uuid IS NULL OR v.user_id = $2) AND ($3::uuid IS NULL OR v.user_id = $3)
                 AND ($4::uuid IS NULL OR v.customer_id = $4)
                 AND ($5::date IS NULL OR v.visited_at >= $5::timestamp AT TIME ZONE (SELECT timezone FROM organizations WHERE id = app_current_org()))
                 AND ($6::date IS NULL OR v.visited_at < ($6 + 1)::timestamp AT TIME ZONE (SELECT timezone FROM organizations WHERE id = app_current_org())) ",
                $tail
            )
        };
    }
    let pattern = l.pattern();
    let total = sqlx::query_scalar(filter!("count(*)", ""))
        .bind(&pattern)
        .bind(own)
        .bind(f.user_id)
        .bind(f.customer_id)
        .bind(f.from)
        .bind(f.to)
        .fetch_one(&mut *tx)
        .await?;
    let rows: Vec<Row> = sqlx::query_as(filter!(
        "v.id, v.user_id, u.full_name AS user_name, v.customer_id, c.name AS customer_name, v.visited_at, v.latitude, v.longitude,
         v.purpose, v.outcome, v.notes, v.next_visit_date, v.order_id",
        "ORDER BY v.visited_at DESC, v.id DESC LIMIT $7 OFFSET $8"
    ))
    .bind(&pattern)
    .bind(own)
    .bind(f.user_id)
    .bind(f.customer_id)
    .bind(f.from)
    .bind(f.to)
    .bind(l.per_page())
    .bind(l.offset())
    .fetch_all(&mut *tx)
    .await?;
    let items = rows.into_iter().map(Into::into).collect();
    Ok(Json(Page { items, total, page: l.page(), per_page: l.per_page() }))
}

/// Idempotent by body `id`, else by the `Idempotency-Key` header.
#[utoipa::path(post, path = "/visits", tag = "field", request_body = VisitInput,
    responses((status = 201, body = Visit), (status = "4XX", body = ErrorBody)))]
async fn create_visit(
    State(state): State<AppState>,
    s: Session,
    headers: HeaderMap,
    Json(b): Json<VisitInput>,
) -> ApiResult<(StatusCode, Json<Visit>)> {
    s.require("visits.create")?;
    let key = idempotency::key(&headers, b.id)?;
    let mut tx = s.tx(&state).await?;
    if let Some(done) = idempotency::replay(&mut tx, &s, "visits.create", &key, &b).await? {
        return Ok((StatusCode::CREATED, Json(done)));
    }
    let out = create(&mut tx, &s, &b).await?;
    idempotency::store(&mut tx, &s, "visits.create", &key, &b, &out).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(out)))
}
