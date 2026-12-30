//! Users and roles. Nobody can hand out, or take over an account with, permissions they lack.
use axum::{extract::State, http::StatusCode};
use businessos_contracts::{
    auth::{CreateUserRequest, Role, RoleInput, UpdateUserRequest, User},
    permissions,
};
use serde_json::json;
use sqlx::postgres::PgRow;

use super::support::{duplicate, from_row, must_exist, paged};
use crate::{
    auth::{hash_password, revoke_user_sessions, validate_password},
    kernel::validate::clean,
    prelude::*,
};

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(list_users, create_user))
        .routes(routes!(update_user))
        .routes(routes!(list_roles, create_role))
        .routes(routes!(update_role))
}

fn user_row(r: PgRow) -> sqlx::Result<User> {
    from_row!(r => User { id, email, full_name, phone, role_id, role_name, territory_id, is_active, last_login_at })
}

async fn load_user(tx: &mut Tx, id: Uuid) -> ApiResult<User> {
    sqlx::query(
        "SELECT u.id, u.email, u.full_name, u.phone, u.role_id, r.name AS role_name, u.territory_id, u.is_active, u.last_login_at
         FROM users u JOIN roles r ON r.organization_id = u.organization_id AND r.id = u.role_id WHERE u.id = $1",
    )
    .bind(id)
    .try_map(user_row)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(ApiError::NotFound("user"))
}

fn within_own_rights(s: &Session, permissions: &[String]) -> ApiResult<()> {
    match permissions.iter().find(|p| !s.can(p)) {
        None => Ok(()),
        Some(p) => Err(ApiError::Forbidden { message: format!("you do not hold {p} yourself") }),
    }
}

/// Permissions of a role the caller wants to assign.
async fn assignable_role(tx: &mut Tx, s: &Session, role: Uuid) -> ApiResult<Vec<String>> {
    let permissions: Vec<String> =
        sqlx::query_scalar("SELECT permissions FROM roles WHERE id = $1 FOR SHARE")
            .bind(role)
            .fetch_optional(&mut **tx)
            .await?
            .ok_or(ApiError::NotFound("role"))?;
    within_own_rights(s, &permissions)?;
    Ok(permissions)
}

fn is_owner(permissions: &[String]) -> bool {
    permissions.iter().any(|p| p == "*")
}

const TERRITORY: &str = "SELECT 1 FROM territories WHERE id = $1";

/// `q` matches name or email.
#[utoipa::path(get, path = "/users", tag = "users", params(ListQuery),
    responses((status = 200, body = Page<User>), (status = "4XX", body = ErrorBody)))]
async fn list_users(
    State(state): State<AppState>,
    s: Session,
    Query(l): Query<ListQuery>,
) -> ApiResult<Json<Page<User>>> {
    s.require("users.read")?;
    let mut tx = s.tx(&state).await?;
    let pattern = l.pattern();
    let page = paged!(
        tx,
        l,
        "SELECT u.id, u.email, u.full_name, u.phone, u.role_id, r.name AS role_name, u.territory_id, u.is_active, u.last_login_at",
        "FROM users u JOIN roles r ON r.organization_id = u.organization_id AND r.id = u.role_id
         WHERE u.full_name ILIKE $1 OR u.email ILIKE $1",
        "ORDER BY u.created_at DESC, u.id DESC LIMIT $2 OFFSET $3",
        [&pattern],
        user_row
    );
    Ok(Json(page))
}

#[utoipa::path(post, path = "/users", tag = "users", request_body = CreateUserRequest,
    responses((status = 201, body = User), (status = "4XX", body = ErrorBody)))]
async fn create_user(
    State(state): State<AppState>,
    s: Session,
    Json(b): Json<CreateUserRequest>,
) -> ApiResult<(StatusCode, Json<User>)> {
    s.require("users.manage")?;
    let (email, phone) = (b.email.trim().to_lowercase(), clean(b.phone));
    Validator::new()
        .text("full_name", &b.full_name, 200)
        .email("email", Some(&email))
        .phone("phone", phone.as_deref())
        .finish()?;
    validate_password(&b.password)?;
    let password_hash = hash_password(b.password).await?;
    let mut tx = s.tx(&state).await?;
    assignable_role(&mut tx, &s, b.role_id).await?;
    must_exist(&mut tx, TERRITORY, b.territory_id, "territory").await?;
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO users (id, organization_id, email, full_name, phone, password_hash, role_id, territory_id)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8)",
    )
    .bind(id)
    .bind(s.org_id)
    .bind(&email)
    .bind(b.full_name.trim())
    .bind(phone)
    .bind(password_hash)
    .bind(b.role_id)
    .bind(b.territory_id)
    .execute(&mut *tx)
    .await
    .map_err(duplicate(&[("email", "an account with this email already exists")]))?;
    let out = load_user(&mut tx, id).await?;
    audit::record(&mut tx, &s, "user.created", "user", id, json!({"email": email, "role": out.role_name}))
        .await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(out)))
}

/// Deactivating a user or setting a password signs them out everywhere.
#[utoipa::path(put, path = "/users/{id}", tag = "users", params(("id" = Uuid, Path)), request_body = UpdateUserRequest,
    responses((status = 200, body = User), (status = "4XX", body = ErrorBody)))]
async fn update_user(
    State(state): State<AppState>,
    s: Session,
    Path(id): Path<Uuid>,
    Json(b): Json<UpdateUserRequest>,
) -> ApiResult<Json<User>> {
    s.require("users.manage")?;
    let phone = clean(b.phone);
    Validator::new().text("full_name", &b.full_name, 200).phone("phone", phone.as_deref()).finish()?;
    let password_hash = match b.password {
        Some(p) => {
            validate_password(&p)?;
            Some(hash_password(p).await?)
        }
        None => None,
    };
    let mut tx = s.tx(&state).await?;
    // Serializes changes to who is an owner, so two owners cannot remove each other at once.
    sqlx::query("SELECT id FROM roles WHERE '*' = ANY(permissions) ORDER BY id FOR NO KEY UPDATE")
        .execute(&mut *tx)
        .await?;
    // NO KEY: a token refresh holds the session lock, which this wants later, and only needs the user to exist.
    let before: Option<(bool, Vec<String>)> = sqlx::query_as(
        "SELECT u.is_active, r.permissions FROM users u
         JOIN roles r ON r.organization_id = u.organization_id AND r.id = u.role_id WHERE u.id = $1 FOR NO KEY UPDATE OF u",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    let (was_active, held) = before.ok_or(ApiError::NotFound("user"))?;
    within_own_rights(&s, &held)?;
    let granted = assignable_role(&mut tx, &s, b.role_id).await?;
    must_exist(&mut tx, TERRITORY, b.territory_id, "territory").await?;
    if was_active && is_owner(&held) && !(b.is_active && is_owner(&granted)) {
        let others: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM users u JOIN roles r ON r.organization_id = u.organization_id AND r.id = u.role_id
             WHERE u.is_active AND u.id <> $1 AND '*' = ANY(r.permissions)",
        )
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
        if others == 0 {
            return Err(ApiError::conflict("INVALID_STATE", "the last active owner cannot be removed"));
        }
    }
    sqlx::query(
        "UPDATE users SET full_name=$2, phone=$3, role_id=$4, territory_id=$5, is_active=$6,
         password_hash=coalesce($7, password_hash) WHERE id=$1",
    )
    .bind(id)
    .bind(b.full_name.trim())
    .bind(phone)
    .bind(b.role_id)
    .bind(b.territory_id)
    .bind(b.is_active)
    .bind(&password_hash)
    .execute(&mut *tx)
    .await?;
    if password_hash.is_some() || !b.is_active {
        revoke_user_sessions(&mut tx, id).await?;
    }
    let out = load_user(&mut tx, id).await?;
    let details = json!({"role": out.role_name, "is_active": out.is_active, "password_changed": password_hash.is_some()});
    audit::record(&mut tx, &s, "user.updated", "user", id, details).await?;
    tx.commit().await?;
    Ok(Json(out))
}

/// All roles, default ones first.
#[utoipa::path(get, path = "/roles", tag = "users",
    responses((status = 200, body = Vec<Role>), (status = "4XX", body = ErrorBody)))]
async fn list_roles(State(state): State<AppState>, s: Session) -> ApiResult<Json<Vec<Role>>> {
    s.require("users.read")?;
    let mut tx = s.tx(&state).await?;
    let rows = sqlx::query(
        "SELECT id, name, is_system, permissions FROM roles ORDER BY is_system DESC, lower(name)",
    )
    .try_map(|r| from_row!(r => Role { id, name, is_system, permissions }))
    .fetch_all(&mut *tx)
    .await?;
    Ok(Json(rows))
}

fn validate_role(s: &Session, mut b: RoleInput) -> ApiResult<RoleInput> {
    b.name = b.name.trim().to_owned();
    b.permissions.sort();
    b.permissions.dedup();
    let unknown = b.permissions.iter().find(|p| !permissions::ALL.contains(&p.as_str()));
    if let Some(p) = unknown {
        return Err(ApiError::field("permissions", format!("unknown permission {p}")));
    }
    Validator::new().text("name", &b.name, 100).finish()?;
    within_own_rights(s, &b.permissions)?;
    Ok(b)
}

const ROLE_NAME: &[(&str, &str)] = &[("name", "a role with this name already exists")];

#[utoipa::path(post, path = "/roles", tag = "users", request_body = RoleInput,
    responses((status = 201, body = Role), (status = "4XX", body = ErrorBody)))]
async fn create_role(
    State(state): State<AppState>,
    s: Session,
    Json(b): Json<RoleInput>,
) -> ApiResult<(StatusCode, Json<Role>)> {
    s.require("users.manage")?;
    let b = validate_role(&s, b)?;
    let mut tx = s.tx(&state).await?;
    let out = Role { id: Uuid::now_v7(), name: b.name, is_system: false, permissions: b.permissions };
    sqlx::query("INSERT INTO roles (id, organization_id, name, permissions) VALUES ($1,$2,$3,$4)")
        .bind(out.id)
        .bind(s.org_id)
        .bind(&out.name)
        .bind(&out.permissions)
        .execute(&mut *tx)
        .await
        .map_err(duplicate(ROLE_NAME))?;
    let details = json!({"name": out.name, "permissions": out.permissions});
    audit::record(&mut tx, &s, "role.created", "role", out.id, details).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(out)))
}

/// Default roles cannot be edited; create a new one instead.
#[utoipa::path(put, path = "/roles/{id}", tag = "users", params(("id" = Uuid, Path)), request_body = RoleInput,
    responses((status = 200, body = Role), (status = "4XX", body = ErrorBody)))]
async fn update_role(
    State(state): State<AppState>,
    s: Session,
    Path(id): Path<Uuid>,
    Json(b): Json<RoleInput>,
) -> ApiResult<Json<Role>> {
    s.require("users.manage")?;
    let b = validate_role(&s, b)?;
    let mut tx = s.tx(&state).await?;
    let current: Option<(bool, Vec<String>)> =
        sqlx::query_as("SELECT is_system, permissions FROM roles WHERE id = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
    let (is_system, held) = current.ok_or(ApiError::NotFound("role"))?;
    if is_system {
        return Err(ApiError::conflict("INVALID_STATE", "default roles cannot be edited"));
    }
    within_own_rights(&s, &held)?;
    sqlx::query("UPDATE roles SET name=$2, permissions=$3 WHERE id=$1")
        .bind(id)
        .bind(&b.name)
        .bind(&b.permissions)
        .execute(&mut *tx)
        .await
        .map_err(duplicate(ROLE_NAME))?;
    let details = json!({"name": b.name, "before": held, "after": b.permissions});
    audit::record(&mut tx, &s, "role.updated", "role", id, details).await?;
    tx.commit().await?;
    Ok(Json(Role { id, name: b.name, is_system, permissions: b.permissions }))
}
