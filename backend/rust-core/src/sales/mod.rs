use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
};
use businessos_contracts::sales::{
    ApproveOrderRequest, CancelOrderRequest, DispatchRequest, Order, OrderInput, OrderSummary, Quote,
};

use crate::prelude::*;

pub(crate) mod pricing;
pub(crate) mod query;
pub(crate) mod service;
pub(crate) mod support;

use query::OrderFilter;

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(quote_order))
        .routes(routes!(list_orders, create_order))
        .routes(routes!(get_order))
        .routes(routes!(approve_order))
        .routes(routes!(cancel_order))
        .routes(routes!(dispatch_order))
        .routes(routes!(deliver_order))
}

/// Prices an order without saving it.
#[utoipa::path(post, path = "/orders/quote", tag = "sales", request_body = OrderInput,
    responses((status = 200, body = Quote), (status = "4XX", body = ErrorBody)))]
async fn quote_order(
    State(state): State<AppState>,
    s: Session,
    Json(b): Json<OrderInput>,
) -> ApiResult<Json<Quote>> {
    let mut tx = s.tx(&state).await?;
    Ok(Json(pricing::quote(&mut tx, &s, &b).await?))
}

/// Newest first. Callers without `orders.read_all` see their own orders.
#[utoipa::path(get, path = "/orders", tag = "sales", params(ListQuery, OrderFilter),
    responses((status = 200, body = Page<OrderSummary>), (status = "4XX", body = ErrorBody)))]
async fn list_orders(
    State(state): State<AppState>,
    s: Session,
    Query(l): Query<ListQuery>,
    Query(f): Query<OrderFilter>,
) -> ApiResult<Json<Page<OrderSummary>>> {
    let mut tx = s.tx(&state).await?;
    Ok(Json(query::list(&mut tx, &s, &l, &f).await?))
}

#[utoipa::path(get, path = "/orders/{id}", tag = "sales", params(("id" = Uuid, Path)),
    responses((status = 200, body = Order), (status = "4XX", body = ErrorBody)))]
async fn get_order(
    State(state): State<AppState>,
    s: Session,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Order>> {
    let mut tx = s.tx(&state).await?;
    Ok(Json(query::get(&mut tx, &s, id).await?))
}

/// Idempotent by body `id`, else by the `Idempotency-Key` header.
#[utoipa::path(post, path = "/orders", tag = "sales", request_body = OrderInput,
    responses((status = 201, body = Order), (status = "4XX", body = ErrorBody)))]
async fn create_order(
    State(state): State<AppState>,
    s: Session,
    headers: HeaderMap,
    Json(b): Json<OrderInput>,
) -> ApiResult<(StatusCode, Json<Order>)> {
    s.require("orders.create")?;
    let key = idempotency::key(&headers, b.id)?;
    let mut tx = s.tx(&state).await?;
    if let Some(done) = idempotency::replay(&mut tx, &s, "orders.create", &key, &b).await? {
        return Ok((StatusCode::CREATED, Json(done)));
    }
    let out = service::create(&mut tx, &s, &b).await?;
    idempotency::store(&mut tx, &s, "orders.create", &key, &b, &out).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(out)))
}

/// Checks the customer's credit and reserves stock.
#[utoipa::path(post, path = "/orders/{id}/approve", tag = "sales", params(("id" = Uuid, Path)), request_body = ApproveOrderRequest,
    responses((status = 200, body = Order), (status = "4XX", body = ErrorBody)))]
async fn approve_order(
    State(state): State<AppState>,
    s: Session,
    Path(id): Path<Uuid>,
    Json(b): Json<ApproveOrderRequest>,
) -> ApiResult<Json<Order>> {
    let mut tx = s.tx(&state).await?;
    let out = service::approve(&mut tx, &s, id, &b).await?;
    tx.commit().await?;
    Ok(Json(out))
}

/// Releases reserved stock. Invoiced orders need a return instead.
#[utoipa::path(post, path = "/orders/{id}/cancel", tag = "sales", params(("id" = Uuid, Path)), request_body = CancelOrderRequest,
    responses((status = 200, body = Order), (status = "4XX", body = ErrorBody)))]
async fn cancel_order(
    State(state): State<AppState>,
    s: Session,
    Path(id): Path<Uuid>,
    Json(b): Json<CancelOrderRequest>,
) -> ApiResult<Json<Order>> {
    let mut tx = s.tx(&state).await?;
    let out = service::cancel(&mut tx, &s, id, &b).await?;
    tx.commit().await?;
    Ok(Json(out))
}

#[utoipa::path(post, path = "/orders/{id}/dispatch", tag = "sales", params(("id" = Uuid, Path)), request_body = DispatchRequest,
    responses((status = 200, body = Order), (status = "4XX", body = ErrorBody)))]
async fn dispatch_order(
    State(state): State<AppState>,
    s: Session,
    Path(id): Path<Uuid>,
    Json(b): Json<DispatchRequest>,
) -> ApiResult<Json<Order>> {
    let mut tx = s.tx(&state).await?;
    let out = service::dispatch(&mut tx, &s, id, &b).await?;
    tx.commit().await?;
    Ok(Json(out))
}

/// Marks a dispatched order as delivered. No request body.
#[utoipa::path(post, path = "/orders/{id}/deliver", tag = "sales", params(("id" = Uuid, Path)),
    responses((status = 200, body = Order), (status = "4XX", body = ErrorBody)))]
async fn deliver_order(
    State(state): State<AppState>,
    s: Session,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Order>> {
    let mut tx = s.tx(&state).await?;
    let out = service::deliver(&mut tx, &s, id).await?;
    tx.commit().await?;
    Ok(Json(out))
}
