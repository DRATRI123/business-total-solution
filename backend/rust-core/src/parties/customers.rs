use axum::{extract::State, http::StatusCode};
use businessos_contracts::parties::{Customer, CustomerInput, CustomerType, PartyStatus};
use serde::Deserialize;
use serde_json::json;
use sqlx::postgres::PgRow;
use utoipa::IntoParams;

use super::{DUPLICATE, fits, next_code};
use crate::{
    kernel::validate::clean,
    organizations::support::{check_version, duplicate, enum_col, from_row, must_exist, paged},
    prelude::*,
};

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(list_customers, create_customer))
        .routes(routes!(get_customer, update_customer))
}

const CREDIT: &str = "orders.override_credit";
/// Created with the organization; the point of sale bills anonymous customers to it.
const WALK_IN: &str = "WALKIN";

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct CustomerFilter {
    customer_type: Option<CustomerType>,
    status: Option<PartyStatus>,
    territory_id: Option<Uuid>,
}

fn customer_row(r: PgRow) -> sqlx::Result<Customer> {
    let (customer_type, status) = (enum_col(&r, "customer_type")?, enum_col(&r, "status")?);
    from_row!(r => Customer {
        id, code, name, contact_person, phone, email, gstin, drug_license_no, state_code, billing_address,
        shipping_address, credit_limit, credit_days, price_list_id, territory_id, email_opt_in, sms_opt_in,
        whatsapp_opt_in, version, outstanding, created_at
    } with { customer_type: customer_type, status: status })
}

async fn load(tx: &mut Tx, id: Uuid) -> ApiResult<Customer> {
    sqlx::query(
        "SELECT p.*, (SELECT coalesce(sum(l.debit - l.credit), 0) FROM journal_lines l
                      JOIN accounts a ON a.organization_id = l.organization_id AND a.id = l.account_id
                      WHERE l.organization_id = p.organization_id AND l.party_id = p.id AND a.code = $2) AS outstanding
         FROM parties p WHERE p.id = $1 AND p.kind = 'customer'",
    )
    .bind(id)
    .bind(ledger::Account::Receivable.code())
    .try_map(customer_row)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(ApiError::NotFound("customer"))
}

/// `q` matches name, code, phone or GSTIN.
#[utoipa::path(get, path = "/customers", tag = "parties", params(ListQuery, CustomerFilter),
    responses((status = 200, body = Page<Customer>), (status = "4XX", body = ErrorBody)))]
async fn list_customers(
    State(state): State<AppState>,
    s: Session,
    Query(l): Query<ListQuery>,
    Query(f): Query<CustomerFilter>,
) -> ApiResult<Json<Page<Customer>>> {
    s.require("customers.read")?;
    let mut tx = s.tx(&state).await?;
    let pattern = l.pattern();
    let page = paged!(
        tx,
        l,
        "SELECT p.*, (SELECT coalesce(sum(l.debit - l.credit), 0) FROM journal_lines l
                      JOIN accounts a ON a.organization_id = l.organization_id AND a.id = l.account_id
                      WHERE l.organization_id = p.organization_id AND l.party_id = p.id AND a.code = '1100') AS outstanding",
        "FROM parties p WHERE p.kind = 'customer' AND ($1::text IS NULL OR p.customer_type = $1)
           AND ($2::text IS NULL OR p.status = $2) AND ($3::uuid IS NULL OR p.territory_id = $3)
           AND (p.name ILIKE $4 OR p.code ILIKE $4 OR p.phone ILIKE $4 OR p.gstin ILIKE $4)",
        "ORDER BY p.created_at DESC, p.id DESC LIMIT $5 OFFSET $6",
        [f.customer_type.map(|t| t.as_str()), f.status.map(|t| t.as_str()), f.territory_id, &pattern],
        customer_row
    );
    Ok(Json(page))
}

#[utoipa::path(get, path = "/customers/{id}", tag = "parties", params(("id" = Uuid, Path)),
    responses((status = 200, body = Customer), (status = "4XX", body = ErrorBody)))]
async fn get_customer(
    State(state): State<AppState>,
    s: Session,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Customer>> {
    s.require("customers.read")?;
    Ok(Json(load(&mut s.tx(&state).await?, id).await?))
}

fn validate(mut b: CustomerInput) -> ApiResult<CustomerInput> {
    b.name = b.name.trim().to_owned();
    b.gstin = clean(b.gstin).map(|g| g.to_uppercase());
    for v in [
        &mut b.code,
        &mut b.contact_person,
        &mut b.phone,
        &mut b.email,
        &mut b.drug_license_no,
        &mut b.billing_address,
        &mut b.shipping_address,
    ] {
        *v = clean(v.take());
    }
    Validator::new()
        .text("name", &b.name, 200)
        .check(fits(&b.code, 30), "code", "is too long")
        .check(fits(&b.contact_person, 200), "contact_person", "is too long")
        .check(fits(&b.drug_license_no, 100), "drug_license_no", "is too long")
        .check(fits(&b.billing_address, 1000), "billing_address", "is too long")
        .check(fits(&b.shipping_address, 1000), "shipping_address", "is too long")
        .state_code("state_code", &b.state_code)
        .gstin("gstin", b.gstin.as_deref(), &b.state_code)
        .email("email", b.email.as_deref())
        .phone("phone", b.phone.as_deref())
        .money("credit_limit", b.credit_limit.unwrap_or_default())
        .check((0..=365).contains(&b.credit_days), "credit_days", "must be between 0 and 365")
        .finish()?;
    Ok(b)
}

fn needs_approval(t: CustomerType) -> bool {
    matches!(t, CustomerType::Distributor | CustomerType::Dealer)
}

async fn check_references(tx: &mut Tx, b: &CustomerInput) -> ApiResult<()> {
    must_exist(tx, "SELECT 1 FROM price_lists WHERE id = $1", b.price_list_id, "price list").await?;
    must_exist(tx, "SELECT 1 FROM territories WHERE id = $1", b.territory_id, "territory").await
}

/// Everything behind `POST /customers` except the transaction; also used for customers created offline.
pub async fn create_customer_record(
    tx: &mut Tx,
    s: &Session,
    id: Uuid,
    input: CustomerInput,
) -> ApiResult<Customer> {
    s.require("customers.write")?;
    let mut b = validate(input)?;
    let mut status = b.status.unwrap_or(PartyStatus::Approved);
    if !s.can(CREDIT) {
        b.credit_limit = Some(Decimal::ZERO);
        b.credit_days = 0;
        b.price_list_id = None;
        status = if needs_approval(b.customer_type) { PartyStatus::Pending } else { PartyStatus::Approved };
    }
    check_references(tx, &b).await?;
    let code = match b.code {
        Some(c) => c,
        None => next_code(tx, s, "C", "SELECT 1 FROM parties WHERE kind = 'customer' AND code = $1").await?,
    };
    sqlx::query(
        "INSERT INTO parties (id, organization_id, kind, customer_type, code, name, contact_person, phone, email, gstin,
           drug_license_no, state_code, billing_address, shipping_address, credit_limit, credit_days, price_list_id,
           territory_id, status, email_opt_in, sms_opt_in, whatsapp_opt_in, created_by)
         VALUES ($1,$2,'customer',$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,$19,$20,$21,$22)",
    )
    .bind(id)
    .bind(s.org_id)
    .bind(b.customer_type.as_str())
    .bind(&code)
    .bind(&b.name)
    .bind(&b.contact_person)
    .bind(&b.phone)
    .bind(&b.email)
    .bind(&b.gstin)
    .bind(&b.drug_license_no)
    .bind(&b.state_code)
    .bind(&b.billing_address)
    .bind(&b.shipping_address)
    .bind(b.credit_limit)
    .bind(b.credit_days)
    .bind(b.price_list_id)
    .bind(b.territory_id)
    .bind(status.as_str())
    .bind(b.email_opt_in)
    .bind(b.sms_opt_in)
    .bind(b.whatsapp_opt_in)
    .bind(s.user_id)
    .execute(&mut **tx)
    .await
    .map_err(duplicate(DUPLICATE))?;
    audit::record(
        tx,
        s,
        "customer.created",
        "customer",
        id,
        json!({"code": code, "name": b.name, "status": status}),
    )
    .await?;
    load(tx, id).await
}

/// Without `orders.override_credit` the credit terms, price list and status sent are ignored: the
/// customer starts with no credit, and distributors and dealers wait for approval.
#[utoipa::path(post, path = "/customers", tag = "parties", request_body = CustomerInput,
    responses((status = 201, body = Customer), (status = "4XX", body = ErrorBody)))]
async fn create_customer(
    State(state): State<AppState>,
    s: Session,
    Json(b): Json<CustomerInput>,
) -> ApiResult<(StatusCode, Json<Customer>)> {
    s.require("customers.write")?;
    let mut tx = s.tx(&state).await?;
    let out = create_customer_record(&mut tx, &s, Uuid::now_v7(), b).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(out)))
}

/// An omitted `code` or `status` stays as it is.
#[utoipa::path(put, path = "/customers/{id}", tag = "parties", params(("id" = Uuid, Path)),
    request_body = CustomerInput,
    responses((status = 200, body = Customer), (status = "4XX", body = ErrorBody)))]
async fn update_customer(
    State(state): State<AppState>,
    s: Session,
    Path(id): Path<Uuid>,
    Json(b): Json<CustomerInput>,
) -> ApiResult<Json<Customer>> {
    s.require("customers.write")?;
    let b = validate(b)?;
    let mut tx = s.tx(&state).await?;
    must_exist(
        &mut tx,
        "SELECT 1 FROM parties WHERE id = $1 AND kind = 'customer' FOR UPDATE",
        Some(id),
        "customer",
    )
    .await?;
    let old = load(&mut tx, id).await?;
    check_version(b.version, old.version)?;
    let code = b.code.clone().unwrap_or_else(|| old.code.clone());
    let mut status = b.status.unwrap_or(old.status);
    if !s.can(CREDIT) {
        let changed = b.credit_limit != old.credit_limit
            || b.credit_days != old.credit_days
            || b.price_list_id != old.price_list_id
            || status != old.status;
        if changed {
            return Err(ApiError::forbidden(CREDIT));
        }
        // Otherwise a retailer could be turned into a distributor without ever being approved.
        if needs_approval(b.customer_type)
            && !needs_approval(old.customer_type)
            && status == PartyStatus::Approved
        {
            status = PartyStatus::Pending;
        }
    }
    if old.code == WALK_IN
        && (code != WALK_IN || status != PartyStatus::Approved || b.credit_limit != Some(Decimal::ZERO))
    {
        return Err(ApiError::conflict(
            "INVALID_STATE",
            "the walk-in customer keeps its code, stays approved and never gets credit",
        ));
    }
    check_references(&mut tx, &b).await?;
    sqlx::query(
        "UPDATE parties SET customer_type=$2, code=$3, name=$4, contact_person=$5, phone=$6, email=$7, gstin=$8,
           drug_license_no=$9, state_code=$10, billing_address=$11, shipping_address=$12, credit_limit=$13,
           credit_days=$14, price_list_id=$15, territory_id=$16, status=$17, email_opt_in=$18, sms_opt_in=$19,
           whatsapp_opt_in=$20, version=version+1 WHERE id=$1",
    )
    .bind(id)
    .bind(b.customer_type.as_str())
    .bind(&code)
    .bind(&b.name)
    .bind(&b.contact_person)
    .bind(&b.phone)
    .bind(&b.email)
    .bind(&b.gstin)
    .bind(&b.drug_license_no)
    .bind(&b.state_code)
    .bind(&b.billing_address)
    .bind(&b.shipping_address)
    .bind(b.credit_limit)
    .bind(b.credit_days)
    .bind(b.price_list_id)
    .bind(b.territory_id)
    .bind(status.as_str())
    .bind(b.email_opt_in)
    .bind(b.sms_opt_in)
    .bind(b.whatsapp_opt_in)
    .execute(&mut *tx)
    .await
    .map_err(duplicate(DUPLICATE))?;
    let new = load(&mut tx, id).await?;
    let terms = |c: &Customer| {
        json!({"status": c.status, "credit_limit": c.credit_limit, "credit_days": c.credit_days,
               "price_list_id": c.price_list_id, "customer_type": c.customer_type})
    };
    let details = json!({"code": new.code, "name": new.name, "before": terms(&old), "after": terms(&new)});
    audit::record(&mut tx, &s, "customer.updated", "customer", id, details).await?;
    tx.commit().await?;
    Ok(Json(new))
}
