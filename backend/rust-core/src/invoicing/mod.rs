use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
};
use businessos_contracts::sales::{
    CreditNote, Invoice, InvoiceSummary, PosSaleInput, PosSaleResult, ReturnRequest,
};

use crate::prelude::*;

mod issue;
pub(crate) mod pos;
mod query;
mod returns;

use query::InvoiceFilter;

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(invoice_order))
        .routes(routes!(list_invoices))
        .routes(routes!(get_invoice))
        .routes(routes!(return_invoice_items))
        .routes(routes!(list_credit_notes))
        .routes(routes!(create_pos_sale))
}

/// Issues the tax invoice of an approved order. Needs an `Idempotency-Key` header.
#[utoipa::path(post, path = "/orders/{id}/invoice", tag = "sales", params(("id" = Uuid, Path)),
    responses((status = 201, body = Invoice), (status = "4XX", body = ErrorBody)))]
async fn invoice_order(
    State(state): State<AppState>,
    s: Session,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> ApiResult<(StatusCode, Json<Invoice>)> {
    s.require("invoices.create")?;
    let key = idempotency::key(&headers, None)?;
    let mut tx = s.tx(&state).await?;
    if let Some(done) = idempotency::replay(&mut tx, &s, "orders.invoice", &key, &id).await? {
        return Ok((StatusCode::CREATED, Json(done)));
    }
    let out = issue::invoice_order(&mut tx, &s, id).await?;
    idempotency::store(&mut tx, &s, "orders.invoice", &key, &id, &out).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(out)))
}

/// Newest first. Callers with only `pos.sell` see the counter bills they made.
#[utoipa::path(get, path = "/invoices", tag = "sales", params(ListQuery, InvoiceFilter),
    responses((status = 200, body = Page<InvoiceSummary>), (status = "4XX", body = ErrorBody)))]
async fn list_invoices(
    State(state): State<AppState>,
    s: Session,
    Query(l): Query<ListQuery>,
    Query(f): Query<InvoiceFilter>,
) -> ApiResult<Json<Page<InvoiceSummary>>> {
    let mut tx = s.tx(&state).await?;
    Ok(Json(query::list(&mut tx, &s, &l, &f).await?))
}

#[utoipa::path(get, path = "/invoices/{id}", tag = "sales", params(("id" = Uuid, Path)),
    responses((status = 200, body = Invoice), (status = "4XX", body = ErrorBody)))]
async fn get_invoice(
    State(state): State<AppState>,
    s: Session,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Invoice>> {
    let mut tx = s.tx(&state).await?;
    Ok(Json(query::get(&mut tx, &s, id).await?))
}

/// Takes goods back and issues a credit note. Needs an `Idempotency-Key` header.
#[utoipa::path(post, path = "/invoices/{id}/returns", tag = "sales", params(("id" = Uuid, Path)), request_body = ReturnRequest,
    responses((status = 201, body = CreditNote), (status = "4XX", body = ErrorBody)))]
async fn return_invoice_items(
    State(state): State<AppState>,
    s: Session,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(b): Json<ReturnRequest>,
) -> ApiResult<(StatusCode, Json<CreditNote>)> {
    s.require("returns.create")?;
    let key = idempotency::key(&headers, None)?;
    let request = (id, &b);
    let mut tx = s.tx(&state).await?;
    if let Some(done) = idempotency::replay(&mut tx, &s, "returns.create", &key, &request).await? {
        return Ok((StatusCode::CREATED, Json(done)));
    }
    let out = returns::create(&mut tx, &s, id, &b).await?;
    idempotency::store(&mut tx, &s, "returns.create", &key, &request, &out).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(out)))
}

/// Newest first.
#[utoipa::path(get, path = "/credit-notes", tag = "sales", params(ListQuery),
    responses((status = 200, body = Page<CreditNote>), (status = "4XX", body = ErrorBody)))]
async fn list_credit_notes(
    State(state): State<AppState>,
    s: Session,
    Query(l): Query<ListQuery>,
) -> ApiResult<Json<Page<CreditNote>>> {
    let mut tx = s.tx(&state).await?;
    Ok(Json(query::list_credit_notes(&mut tx, &s, &l).await?))
}

/// Counter sale: order, invoice, stock issue and payment together. Idempotent by body `id`.
#[utoipa::path(post, path = "/pos/sales", tag = "sales", request_body = PosSaleInput,
    responses((status = 201, body = PosSaleResult), (status = "4XX", body = ErrorBody)))]
async fn create_pos_sale(
    State(state): State<AppState>,
    s: Session,
    Json(b): Json<PosSaleInput>,
) -> ApiResult<(StatusCode, Json<PosSaleResult>)> {
    s.require("pos.sell")?;
    let key = b.id.to_string();
    let mut tx = s.tx(&state).await?;
    if let Some(done) = idempotency::replay(&mut tx, &s, "pos.sale", &key, &b).await? {
        return Ok((StatusCode::CREATED, Json(done)));
    }
    let out = pos::sell(&mut tx, &s, &b).await?;
    idempotency::store(&mut tx, &s, "pos.sale", &key, &b, &out).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(out)))
}
