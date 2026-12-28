use axum::{extract::State, http::StatusCode};
use businessos_contracts::parties::{PartyStatus, Supplier, SupplierInput};
use serde_json::json;
use sqlx::postgres::PgRow;

use super::{DUPLICATE, fits, next_code};
use crate::{
    kernel::validate::clean,
    organizations::support::{check_version, duplicate, enum_col, from_row, must_exist, paged},
    prelude::*,
};

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(list_suppliers, create_supplier))
        .routes(routes!(get_supplier, update_supplier))
}

fn supplier_row(r: PgRow) -> sqlx::Result<Supplier> {
    let status = enum_col(&r, "status")?;
    from_row!(r => Supplier {
        id, code, name, contact_person, phone, email, gstin, state_code, billing_address, credit_days, version,
        outstanding, created_at
    } with { status: status })
}

async fn load(tx: &mut Tx, id: Uuid) -> ApiResult<Supplier> {
    sqlx::query(
        "SELECT p.*, (SELECT coalesce(sum(l.credit - l.debit), 0) FROM journal_lines l
                      JOIN accounts a ON a.organization_id = l.organization_id AND a.id = l.account_id
                      WHERE l.organization_id = p.organization_id AND l.party_id = p.id AND a.code = $2) AS outstanding
         FROM parties p WHERE p.id = $1 AND p.kind = 'supplier'",
    )
    .bind(id)
    .bind(ledger::Account::Payable.code())
    .try_map(supplier_row)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(ApiError::NotFound("supplier"))
}

/// `q` matches name, code, phone or GSTIN.
#[utoipa::path(get, path = "/suppliers", tag = "parties", params(ListQuery),
    responses((status = 200, body = Page<Supplier>), (status = "4XX", body = ErrorBody)))]
async fn list_suppliers(
    State(state): State<AppState>,
    s: Session,
    Query(l): Query<ListQuery>,
) -> ApiResult<Json<Page<Supplier>>> {
    s.require("suppliers.read")?;
    let mut tx = s.tx(&state).await?;
    let pattern = l.pattern();
    let page = paged!(
        tx,
        l,
        "SELECT p.*, (SELECT coalesce(sum(l.credit - l.debit), 0) FROM journal_lines l
                      JOIN accounts a ON a.organization_id = l.organization_id AND a.id = l.account_id
                      WHERE l.organization_id = p.organization_id AND l.party_id = p.id AND a.code = '2000') AS outstanding",
        "FROM parties p WHERE p.kind = 'supplier'
           AND (p.name ILIKE $1 OR p.code ILIKE $1 OR p.phone ILIKE $1 OR p.gstin ILIKE $1)",
        "ORDER BY p.created_at DESC, p.id DESC LIMIT $2 OFFSET $3",
        [&pattern],
        supplier_row
    );
    Ok(Json(page))
}

#[utoipa::path(get, path = "/suppliers/{id}", tag = "parties", params(("id" = Uuid, Path)),
    responses((status = 200, body = Supplier), (status = "4XX", body = ErrorBody)))]
async fn get_supplier(
    State(state): State<AppState>,
    s: Session,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Supplier>> {
    s.require("suppliers.read")?;
    Ok(Json(load(&mut s.tx(&state).await?, id).await?))
}

fn validate(mut b: SupplierInput) -> ApiResult<SupplierInput> {
    b.name = b.name.trim().to_owned();
    b.gstin = clean(b.gstin).map(|g| g.to_uppercase());
    for v in [&mut b.code, &mut b.contact_person, &mut b.phone, &mut b.email, &mut b.billing_address] {
        *v = clean(v.take());
    }
    Validator::new()
        .text("name", &b.name, 200)
        .check(fits(&b.code, 30), "code", "is too long")
        .check(fits(&b.contact_person, 200), "contact_person", "is too long")
        .check(fits(&b.billing_address, 1000), "billing_address", "is too long")
        .state_code("state_code", &b.state_code)
        .gstin("gstin", b.gstin.as_deref(), &b.state_code)
        .email("email", b.email.as_deref())
        .phone("phone", b.phone.as_deref())
        .check((0..=365).contains(&b.credit_days), "credit_days", "must be between 0 and 365")
        .finish()?;
    Ok(b)
}

#[utoipa::path(post, path = "/suppliers", tag = "parties", request_body = SupplierInput,
    responses((status = 201, body = Supplier), (status = "4XX", body = ErrorBody)))]
async fn create_supplier(
    State(state): State<AppState>,
    s: Session,
    Json(b): Json<SupplierInput>,
) -> ApiResult<(StatusCode, Json<Supplier>)> {
    s.require("suppliers.write")?;
    let b = validate(b)?;
    let id = Uuid::now_v7();
    let mut tx = s.tx(&state).await?;
    let code = match b.code {
        Some(c) => c,
        None => {
            next_code(&mut tx, &s, "S", "SELECT 1 FROM parties WHERE kind = 'supplier' AND code = $1").await?
        }
    };
    sqlx::query(
        "INSERT INTO parties (id, organization_id, kind, code, name, contact_person, phone, email, gstin, state_code,
           billing_address, credit_days, status, created_by)
         VALUES ($1,$2,'supplier',$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13)",
    )
    .bind(id)
    .bind(s.org_id)
    .bind(&code)
    .bind(&b.name)
    .bind(&b.contact_person)
    .bind(&b.phone)
    .bind(&b.email)
    .bind(&b.gstin)
    .bind(&b.state_code)
    .bind(&b.billing_address)
    .bind(b.credit_days)
    .bind(b.status.unwrap_or(PartyStatus::Approved).as_str())
    .bind(s.user_id)
    .execute(&mut *tx)
    .await
    .map_err(duplicate(DUPLICATE))?;
    let out = load(&mut tx, id).await?;
    audit::record(&mut tx, &s, "supplier.created", "supplier", id, json!({"code": code, "name": out.name}))
        .await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(out)))
}

/// An omitted `code` or `status` stays as it is.
#[utoipa::path(put, path = "/suppliers/{id}", tag = "parties", params(("id" = Uuid, Path)),
    request_body = SupplierInput,
    responses((status = 200, body = Supplier), (status = "4XX", body = ErrorBody)))]
async fn update_supplier(
    State(state): State<AppState>,
    s: Session,
    Path(id): Path<Uuid>,
    Json(b): Json<SupplierInput>,
) -> ApiResult<Json<Supplier>> {
    s.require("suppliers.write")?;
    let b = validate(b)?;
    let mut tx = s.tx(&state).await?;
    must_exist(
        &mut tx,
        "SELECT 1 FROM parties WHERE id = $1 AND kind = 'supplier' FOR UPDATE",
        Some(id),
        "supplier",
    )
    .await?;
    let old = load(&mut tx, id).await?;
    check_version(b.version, old.version)?;
    sqlx::query(
        "UPDATE parties SET code=coalesce($2, code), name=$3, contact_person=$4, phone=$5, email=$6, gstin=$7,
           state_code=$8, billing_address=$9, credit_days=$10, status=$11, version=version+1 WHERE id=$1",
    )
    .bind(id)
    .bind(&b.code)
    .bind(&b.name)
    .bind(&b.contact_person)
    .bind(&b.phone)
    .bind(&b.email)
    .bind(&b.gstin)
    .bind(&b.state_code)
    .bind(&b.billing_address)
    .bind(b.credit_days)
    .bind(b.status.unwrap_or(old.status).as_str())
    .execute(&mut *tx)
    .await
    .map_err(duplicate(DUPLICATE))?;
    let out = load(&mut tx, id).await?;
    let details = json!({"code": out.code, "name": out.name, "before": {"status": old.status, "gstin": old.gstin},
        "after": {"status": out.status, "gstin": out.gstin}});
    audit::record(&mut tx, &s, "supplier.updated", "supplier", id, details).await?;
    tx.commit().await?;
    Ok(Json(out))
}
