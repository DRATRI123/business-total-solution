use std::net::{IpAddr, Ipv6Addr, SocketAddr};

use axum::{
    extract::{ConnectInfo, FromRequestParts, State},
    http::{HeaderMap, HeaderValue, StatusCode, header, request::Parts},
    response::{AppendHeaders, IntoResponse, Response},
};
use businessos_contracts::{
    auth::{
        LoginRequest, Me, Organization, RefreshRequest, RegisterOrganizationRequest, SessionResponse, User,
    },
    permissions::DEFAULT_ROLES,
};
use serde_json::json;

use super::{hash_password, password::verify_password, tokens, validate_password};
use crate::{kernel::validate::clean, prelude::*};

const COOKIE: &str = "bos_refresh";
const COOKIE_PATH: &str = "/api/v1/auth";

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(register))
        .routes(routes!(login))
        .routes(routes!(refresh))
        .routes(routes!(logout))
        .routes(routes!(me))
}

/// The caller's address for counting attempts. One IPv6 customer has a whole /64, so that counts as one.
struct ClientIp(String);

fn counted(address: &str) -> String {
    match address.parse::<IpAddr>().map(|ip| ip.to_canonical()) {
        Ok(IpAddr::V6(ip)) => format!("{}/64", Ipv6Addr::from(u128::from(ip) >> 64 << 64)),
        Ok(ip) => ip.to_string(),
        Err(_) => "unknown".into(),
    }
}

impl FromRequestParts<AppState> for ClientIp {
    type Rejection = std::convert::Infallible;
    async fn from_request_parts(p: &mut Parts, state: &AppState) -> Result<Self, Self::Rejection> {
        // The right-most entry is the one our own proxy added.
        let forwarded = state.config.trust_proxy.then(|| {
            p.headers.get("x-forwarded-for")?.to_str().ok()?.rsplit(',').next().map(|s| s.trim().to_owned())
        });
        let peer = p.extensions.get::<ConnectInfo<SocketAddr>>().map(|c| c.0.ip().to_string());
        Ok(Self(counted(&forwarded.flatten().or(peer).unwrap_or_default())))
    }
}

pub(crate) async fn load_me(tx: &mut Tx, org: Uuid, user: Uuid) -> ApiResult<Me> {
    #[derive(sqlx::FromRow)]
    struct Row {
        email: String,
        full_name: String,
        phone: Option<String>,
        role_id: Uuid,
        role_name: String,
        territory_id: Option<Uuid>,
        is_active: bool,
        last_login_at: Option<chrono::DateTime<chrono::Utc>>,
        permissions: Vec<String>,
    }
    let u: Row = sqlx::query_as(
        "SELECT u.email, u.full_name, u.phone, u.role_id, r.name AS role_name, u.territory_id, u.is_active, u.last_login_at, r.permissions
         FROM users u JOIN roles r ON r.organization_id = u.organization_id AND r.id = u.role_id WHERE u.id = $1 AND u.is_active",
    )
    .bind(user)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(ApiError::Unauthorized)?;
    Ok(Me {
        user: User {
            id: user,
            email: u.email,
            full_name: u.full_name,
            phone: u.phone,
            role_id: u.role_id,
            role_name: u.role_name,
            territory_id: u.territory_id,
            is_active: u.is_active,
            last_login_at: u.last_login_at,
        },
        organization: load_organization(tx, org).await?,
        permissions: u.permissions,
    })
}

pub(crate) async fn load_organization(tx: &mut Tx, org: Uuid) -> ApiResult<Organization> {
    #[derive(sqlx::FromRow)]
    struct Row {
        name: String,
        legal_name: Option<String>,
        gstin: Option<String>,
        state_code: String,
        address: Option<String>,
        phone: Option<String>,
        email: Option<String>,
        currency: String,
        timezone: String,
    }
    let o: Row = sqlx::query_as(
        "SELECT name, legal_name, gstin, state_code, address, phone, email, currency, timezone FROM organizations WHERE id = $1",
    )
    .bind(org)
    .fetch_one(&mut **tx)
    .await?;
    Ok(Organization {
        id: org,
        name: o.name,
        legal_name: o.legal_name,
        gstin: o.gstin,
        state_code: o.state_code,
        address: o.address,
        phone: o.phone,
        email: o.email,
        currency: o.currency,
        timezone: o.timezone,
    })
}

fn is_native(headers: &HeaderMap) -> bool {
    headers.get("x-client-type").is_some_and(|v| v == "native")
}

fn cookie(state: &AppState, value: &str, max_age: i64) -> HeaderValue {
    let secure = if state.config.secure_cookies { "; Secure" } else { "" };
    format!("{COOKIE}={value}; Path={COOKIE_PATH}; HttpOnly; SameSite=Strict; Max-Age={max_age}{secure}")
        .parse()
        .expect("cookie is ASCII")
}

fn refresh_cookie(headers: &HeaderMap) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .find_map(|c| {
            c.trim().strip_prefix(COOKIE)?.strip_prefix('=').filter(|v| !v.is_empty()).map(str::to_owned)
        })
}

/// Native apps get the refresh token in the body, browsers only as an HttpOnly cookie.
fn respond(
    state: &AppState,
    headers: &HeaderMap,
    status: StatusCode,
    refresh: String,
    me: Me,
) -> ApiResult<Response> {
    let (access_token, expires_at) =
        tokens::issue_access(&state.config.jwt_secret, me.user.id, me.organization.id)?;
    let native = is_native(headers);
    let set = (!native).then(|| (header::SET_COOKIE, cookie(state, &refresh, tokens::REFRESH_DAYS * 86400)));
    let body = SessionResponse { access_token, expires_at, refresh_token: native.then_some(refresh), me };
    Ok((status, AppendHeaders(set), Json(body)).into_response())
}

/// Creates an organization with its owner, default roles, accounts, warehouse and walk-in customer.
/// Disabled (403) unless the server runs with ALLOW_SIGNUP=true.
#[utoipa::path(post, path = "/auth/register", tag = "auth", security(()), request_body = RegisterOrganizationRequest,
    responses((status = 201, body = SessionResponse), (status = "4XX", body = ErrorBody)))]
async fn register(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(b): Json<RegisterOrganizationRequest>,
) -> ApiResult<Response> {
    if !state.config.allow_signup {
        return Err(ApiError::Forbidden { message: "sign-up is disabled on this server".into() });
    }
    let gstin = clean(b.gstin).map(|g| g.to_uppercase());
    let email = b.email.trim().to_lowercase();
    Validator::new()
        .text("organization_name", &b.organization_name, 200)
        .text("full_name", &b.full_name, 200)
        .state_code("state_code", &b.state_code)
        .gstin("gstin", gstin.as_deref(), &b.state_code)
        .email("email", Some(&email))
        .finish()?;
    validate_password(&b.password)?;
    let password_hash = hash_password(b.password).await?;

    let (org, user) = (Uuid::now_v7(), Uuid::now_v7());
    let mut tx = state.db.tenant(org).await?;
    sqlx::query("INSERT INTO organizations (id, name, gstin, state_code, email) VALUES ($1,$2,$3,$4,$5)")
        .bind(org)
        .bind(b.organization_name.trim())
        .bind(gstin)
        .bind(&b.state_code)
        .bind(&email)
        .execute(&mut *tx)
        .await?;
    let mut owner_role = None;
    for (name, permissions) in DEFAULT_ROLES {
        let id = Uuid::now_v7();
        owner_role.get_or_insert(id);
        sqlx::query(
            "INSERT INTO roles (id, organization_id, name, is_system, permissions) VALUES ($1,$2,$3,true,$4)",
        )
        .bind(id)
        .bind(org)
        .bind(name)
        .bind(permissions.iter().map(|p| p.to_string()).collect::<Vec<_>>())
        .execute(&mut *tx)
        .await?;
    }
    for a in ledger::Account::ALL {
        sqlx::query("INSERT INTO accounts (id, organization_id, code, name, kind) VALUES ($1,$2,$3,$4,$5)")
            .bind(Uuid::now_v7())
            .bind(org)
            .bind(a.code())
            .bind(a.name())
            .bind(a.kind())
            .execute(&mut *tx)
            .await?;
    }
    sqlx::query("INSERT INTO warehouses (id, organization_id, code, name, state_code, is_default) VALUES ($1,$2,'MAIN','Main warehouse',$3,true)")
        .bind(Uuid::now_v7())
        .bind(org)
        .bind(&b.state_code)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO parties (id, organization_id, kind, customer_type, code, name, state_code, credit_limit)
         VALUES ($1,$2,'customer','consumer','WALKIN','Walk-in customer',$3,0)",
    )
    .bind(Uuid::now_v7())
    .bind(org)
    .bind(&b.state_code)
    .execute(&mut *tx)
    .await?;
    sqlx::query("INSERT INTO users (id, organization_id, email, full_name, password_hash, role_id, last_login_at) VALUES ($1,$2,$3,$4,$5,$6,now())")
        .bind(user)
        .bind(org)
        .bind(&email)
        .bind(b.full_name.trim())
        .bind(password_hash)
        .bind(owner_role)
        .execute(&mut *tx)
        .await
        .map_err(|e| match ApiError::from(e) {
            ApiError::Conflict { .. } => ApiError::conflict("DUPLICATE", "an account with this email already exists"),
            e => e,
        })?;
    let refresh = tokens::issue_refresh(&mut tx, org, user, Uuid::now_v7()).await?;
    let me = load_me(&mut tx, org, user).await?;
    let session = Session { org_id: org, user_id: user, territory_id: None, permissions: vec![] };
    audit::record(&mut tx, &session, "organization.created", "organization", org, json!({})).await?;
    tx.commit().await?;
    respond(&state, &headers, StatusCode::CREATED, refresh, me)
}

/// The active user with this e-mail address and password, their organization and the hash that was checked.
async fn check_login(state: &AppState, email: &str, password: String) -> ApiResult<(Uuid, Uuid, String)> {
    let mut tx = state.db.auth_scope().await?;
    let row: Option<(Uuid, Uuid, String)> = sqlx::query_as(
        "SELECT id, organization_id, password_hash FROM users WHERE lower(email) = $1 AND is_active",
    )
    .bind(email)
    .fetch_optional(&mut *tx)
    .await?;
    drop(tx);
    let hash = row.as_ref().map(|r| r.2.clone());
    let ok = verify_password(password, hash).await?;
    row.filter(|_| ok).ok_or(ApiError::Unauthorized)
}

#[utoipa::path(post, path = "/auth/login", tag = "auth", security(()), request_body = LoginRequest,
    responses((status = 200, body = SessionResponse), (status = "4XX", body = ErrorBody)))]
async fn login(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Json(b): Json<LoginRequest>,
) -> ApiResult<Response> {
    let email = b.email.trim().to_lowercase();
    let (by_email, by_ip) = (format!("e:{email}"), format!("i:{ip}"));
    if b.password.len() > 1024 || email.len() > 254 {
        return Err(ApiError::Unauthorized);
    }
    state.login_limiter.take(&by_ip, 100)?;
    state.login_limiter.take(&by_email, 10)?;
    let checked = check_login(&state, &email, b.password).await;
    match &checked {
        Err(ApiError::Unauthorized) => {}
        Ok(_) => {
            state.login_limiter.clear(&by_email);
            state.login_limiter.give_back(&by_ip);
        }
        // Nothing was learned about the password.
        Err(_) => {
            state.login_limiter.give_back(&by_email);
            state.login_limiter.give_back(&by_ip);
        }
    }
    let (user, org, checked) = checked?;
    let mut tx = state.db.tenant(org).await?;
    // The password may have been changed, or the user deactivated, since it was checked.
    let current = sqlx::query(
        "UPDATE users SET last_login_at = now() WHERE id = $1 AND password_hash = $2 AND is_active",
    )
    .bind(user)
    .bind(checked)
    .execute(&mut *tx)
    .await?;
    if current.rows_affected() == 0 {
        return Err(ApiError::Unauthorized);
    }
    let refresh = tokens::issue_refresh(&mut tx, org, user, Uuid::now_v7()).await?;
    let me = load_me(&mut tx, org, user).await?;
    tx.commit().await?;
    respond(&state, &headers, StatusCode::OK, refresh, me)
}

/// Exchanges a refresh token (cookie, or body for native clients) for a new session.
#[utoipa::path(post, path = "/auth/refresh", tag = "auth", security(()), request_body = RefreshRequest,
    responses((status = 200, body = SessionResponse), (status = "4XX", body = ErrorBody)))]
async fn refresh(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(b): Json<RefreshRequest>,
) -> ApiResult<Response> {
    let presented = if is_native(&headers) { b.refresh_token } else { refresh_cookie(&headers) };
    let mut tx = state.db.auth_scope().await?;
    let rotated = tokens::rotate(&mut tx, &presented.ok_or(ApiError::Unauthorized)?).await?;
    tx.commit().await?;
    let r = rotated.ok_or(ApiError::Unauthorized)?;
    let mut tx = state.db.tenant(r.org).await?;
    let me = load_me(&mut tx, r.org, r.user).await?;
    respond(&state, &headers, StatusCode::OK, r.token, me)
}

#[utoipa::path(post, path = "/auth/logout", tag = "auth", security(()), request_body = RefreshRequest, responses((status = 204)))]
async fn logout(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(b): Json<RefreshRequest>,
) -> ApiResult<Response> {
    let presented = if is_native(&headers) { b.refresh_token } else { refresh_cookie(&headers) };
    if let Some(token) = presented {
        let mut tx = state.db.auth_scope().await?;
        tokens::revoke_by_token(&mut tx, &token).await?;
        tx.commit().await?;
    }
    Ok((StatusCode::NO_CONTENT, AppendHeaders([(header::SET_COOKIE, cookie(&state, "", 0))])).into_response())
}

#[utoipa::path(get, path = "/auth/me", tag = "auth", responses((status = 200, body = Me), (status = "4XX", body = ErrorBody)))]
async fn me(State(state): State<AppState>, s: Session) -> ApiResult<Json<Me>> {
    let mut tx = s.tx(&state).await?;
    Ok(Json(load_me(&mut tx, s.org_id, s.user_id).await?))
}
