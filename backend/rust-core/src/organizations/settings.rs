//! Organization profile, territories and the audit trail.
use axum::{extract::State, http::StatusCode};
use businessos_contracts::auth::{AuditEntry, Organization, OrganizationInput, Territory, TerritoryInput};
use serde::Deserialize;
use serde_json::json;
use utoipa::IntoParams;

use super::support::{duplicate, from_row, must_exist, paged};
use crate::{kernel::validate::clean, prelude::*};

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(get_organization, update_organization))
        .routes(routes!(list_territories, create_territory))
        .routes(routes!(list_audit_log))
}

async fn load(tx: &mut Tx) -> ApiResult<Organization> {
    Ok(sqlx::query(
        "SELECT id, name, legal_name, gstin, state_code, address, phone, email, currency, timezone
         FROM organizations WHERE id = app_current_org()",
    )
    .try_map(|r| {
        from_row!(r => Organization {
            id, name, legal_name, gstin, state_code, address, phone, email, currency, timezone
        })
    })
    .fetch_one(&mut **tx)
    .await?)
}

#[utoipa::path(get, path = "/organization", tag = "organization",
    responses((status = 200, body = Organization), (status = "4XX", body = ErrorBody)))]
async fn get_organization(State(state): State<AppState>, s: Session) -> ApiResult<Json<Organization>> {
    Ok(Json(load(&mut s.tx(&state).await?).await?))
}

#[utoipa::path(put, path = "/organization", tag = "organization", request_body = OrganizationInput,
    responses((status = 200, body = Organization), (status = "4XX", body = ErrorBody)))]
async fn update_organization(
    State(state): State<AppState>,
    s: Session,
    Json(b): Json<OrganizationInput>,
) -> ApiResult<Json<Organization>> {
    s.require("org.manage")?;
    let gstin = clean(b.gstin).map(|g| g.to_uppercase());
    let (email, phone) = (clean(b.email), clean(b.phone));
    let (legal_name, address) = (clean(b.legal_name), clean(b.address));
    Validator::new()
        .text("name", &b.name, 200)
        .state_code("state_code", &b.state_code)
        .gstin("gstin", gstin.as_deref(), &b.state_code)
        .email("email", email.as_deref())
        .phone("phone", phone.as_deref())
        .check(legal_name.as_ref().is_none_or(|v| v.chars().count() <= 200), "legal_name", "is too long")
        .check(address.as_ref().is_none_or(|v| v.chars().count() <= 1000), "address", "is too long")
        .finish()?;
    let mut tx = s.tx(&state).await?;
    let before = load(&mut tx).await?;
    sqlx::query(
        "UPDATE organizations SET name=$1, legal_name=$2, gstin=$3, state_code=$4, address=$5, phone=$6, email=$7
         WHERE id = app_current_org()",
    )
    .bind(b.name.trim())
    .bind(legal_name)
    .bind(gstin)
    .bind(&b.state_code)
    .bind(address)
    .bind(phone)
    .bind(email)
    .execute(&mut *tx)
    .await?;
    let out = load(&mut tx).await?;
    audit::record(
        &mut tx,
        &s,
        "organization.updated",
        "organization",
        s.org_id,
        json!({"before": before, "after": out}),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(out))
}

/// All territories by name.
#[utoipa::path(get, path = "/territories", tag = "organization",
    responses((status = 200, body = Vec<Territory>), (status = "4XX", body = ErrorBody)))]
async fn list_territories(State(state): State<AppState>, s: Session) -> ApiResult<Json<Vec<Territory>>> {
    let mut tx = s.tx(&state).await?;
    let rows = sqlx::query("SELECT id, name, parent_id FROM territories ORDER BY lower(name), id")
        .try_map(|r| from_row!(r => Territory { id, name, parent_id }))
        .fetch_all(&mut *tx)
        .await?;
    Ok(Json(rows))
}

#[utoipa::path(post, path = "/territories", tag = "organization", request_body = TerritoryInput,
    responses((status = 201, body = Territory), (status = "4XX", body = ErrorBody)))]
async fn create_territory(
    State(state): State<AppState>,
    s: Session,
    Json(b): Json<TerritoryInput>,
) -> ApiResult<(StatusCode, Json<Territory>)> {
    s.require("users.manage")?;
    Validator::new().text("name", &b.name, 100).finish()?;
    let mut tx = s.tx(&state).await?;
    must_exist(&mut tx, "SELECT 1 FROM territories WHERE id = $1", b.parent_id, "parent territory").await?;
    let t = Territory { id: Uuid::now_v7(), name: b.name.trim().into(), parent_id: b.parent_id };
    sqlx::query("INSERT INTO territories (id, organization_id, name, parent_id) VALUES ($1,$2,$3,$4)")
        .bind(t.id)
        .bind(s.org_id)
        .bind(&t.name)
        .bind(t.parent_id)
        .execute(&mut *tx)
        .await
        .map_err(duplicate(&[("name", "a territory with this name already exists")]))?;
    audit::record(&mut tx, &s, "territory.created", "territory", t.id, json!({"name": t.name})).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(t)))
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct AuditFilter {
    entity: Option<String>,
    entity_id: Option<Uuid>,
}

/// Newest first; `q` matches the action or the user's name.
#[utoipa::path(get, path = "/audit-log", tag = "organization", params(ListQuery, AuditFilter),
    responses((status = 200, body = Page<AuditEntry>), (status = "4XX", body = ErrorBody)))]
async fn list_audit_log(
    State(state): State<AppState>,
    s: Session,
    Query(l): Query<ListQuery>,
    Query(f): Query<AuditFilter>,
) -> ApiResult<Json<Page<AuditEntry>>> {
    s.require("audit.read")?;
    let mut tx = s.tx(&state).await?;
    let pattern = l.pattern();
    let page = paged!(
        tx,
        l,
        "SELECT a.id, a.user_id, u.full_name AS user_name, a.action, a.entity, a.entity_id, a.details, a.created_at",
        "FROM audit_log a LEFT JOIN users u ON u.organization_id = a.organization_id AND u.id = a.user_id
         WHERE ($1::text IS NULL OR a.entity = $1) AND ($2::uuid IS NULL OR a.entity_id = $2)
           AND (a.action ILIKE $3 OR u.full_name ILIKE $3)",
        "ORDER BY a.created_at DESC, a.id DESC LIMIT $4 OFFSET $5",
        [&f.entity, f.entity_id, &pattern],
        |r| from_row!(r => AuditEntry { id, user_id, user_name, action, entity, entity_id, details, created_at })
    );
    Ok(Json(page))
}
