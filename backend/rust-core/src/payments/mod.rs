use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
};
use businessos_contracts::finance::{Payment, PaymentInput};

use crate::prelude::*;

mod query;
pub(crate) mod service;

use query::PaymentFilter;

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(list_payments, create_payment))
}

/// Newest first.
#[utoipa::path(get, path = "/payments", tag = "finance", params(ListQuery, PaymentFilter),
    responses((status = 200, body = Page<Payment>), (status = "4XX", body = ErrorBody)))]
async fn list_payments(
    State(state): State<AppState>,
    s: Session,
    Query(l): Query<ListQuery>,
    Query(f): Query<PaymentFilter>,
) -> ApiResult<Json<Page<Payment>>> {
    let mut tx = s.tx(&state).await?;
    Ok(Json(query::list(&mut tx, &s, &l, &f).await?))
}

/// Customer receipt or supplier payment. Idempotent by body `id`, else by the `Idempotency-Key` header.
#[utoipa::path(post, path = "/payments", tag = "finance", request_body = PaymentInput,
    responses((status = 201, body = Payment), (status = "4XX", body = ErrorBody)))]
async fn create_payment(
    State(state): State<AppState>,
    s: Session,
    headers: HeaderMap,
    Json(b): Json<PaymentInput>,
) -> ApiResult<(StatusCode, Json<Payment>)> {
    service::require_create(&s, b.direction)?;
    let key = idempotency::key(&headers, b.id)?;
    let mut tx = s.tx(&state).await?;
    if let Some(done) = idempotency::replay(&mut tx, &s, "payments.create", &key, &b).await? {
        return Ok((StatusCode::CREATED, Json(done)));
    }
    let out = service::create(&mut tx, &s, &b).await?;
    idempotency::store(&mut tx, &s, "payments.create", &key, &b, &out).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(out)))
}
