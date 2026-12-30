use anyhow::anyhow;
use chrono::{DateTime, Duration, Utc};
use jsonwebtoken::{Algorithm, DecodingKey, EncodingKey, Header, Validation};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::{
    db::Tx,
    error::{ApiError, ApiResult},
};

pub const REFRESH_DAYS: i64 = 30;
const ACCESS_MINUTES: i64 = 15;
/// Two browser tabs may refresh at the same moment, and a phone on a poor network retries when
/// the reply was lost.
const REUSE_GRACE_SECONDS: i64 = 60;

#[derive(Serialize, Deserialize)]
pub struct Claims {
    pub sub: Uuid,
    pub org: Uuid,
    pub exp: i64,
    pub aud: String,
}

pub fn issue_access(secret: &str, user: Uuid, org: Uuid) -> ApiResult<(String, DateTime<Utc>)> {
    let expires = Utc::now() + Duration::minutes(ACCESS_MINUTES);
    let claims = Claims { sub: user, org, exp: expires.timestamp(), aud: "businessos".into() };
    let token = EncodingKey::from_secret(secret.as_bytes())
        .and_then(|key| jsonwebtoken::encode(&Header::default(), &claims, &key))
        .map_err(|e| anyhow!("sign token: {e}"))?;
    Ok((token, expires))
}

pub fn verify_access(secret: &str, token: &str) -> ApiResult<Claims> {
    let mut v = Validation::new(Algorithm::HS256);
    v.set_audience(&["businessos"]);
    v.leeway = 5;
    DecodingKey::from_secret(secret.as_bytes())
        .and_then(|key| jsonwebtoken::decode::<Claims>(token, &key, &v))
        .map(|d| d.claims)
        .map_err(|_| ApiError::Unauthorized)
}

fn digest(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}

pub async fn issue_refresh(tx: &mut Tx, org: Uuid, user: Uuid, family: Uuid) -> ApiResult<String> {
    let bytes: [u8; 32] = rand::random();
    let token: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    sqlx::query(
        "INSERT INTO refresh_tokens (id, organization_id, user_id, family_id, token_hash, expires_at) VALUES ($1,$2,$3,$4,$5,$6)",
    )
    .bind(Uuid::now_v7())
    .bind(org)
    .bind(user)
    .bind(family)
    .bind(digest(&token))
    .bind(Utc::now() + Duration::days(REFRESH_DAYS))
    .execute(&mut **tx)
    .await?;
    Ok(token)
}

#[derive(sqlx::FromRow)]
struct Stored {
    id: Uuid,
    organization_id: Uuid,
    user_id: Uuid,
    family_id: Uuid,
    expires_at: DateTime<Utc>,
    used_at: Option<DateTime<Utc>>,
    revoked_at: Option<DateTime<Utc>>,
}

pub struct Rotated {
    pub org: Uuid,
    pub user: Uuid,
    pub token: String,
}

/// Refreshing, signing out and revoking take turns per user. Otherwise a refresh in progress could add a token
/// that a simultaneous sign-out does not see.
async fn lock_sessions(tx: &mut Tx, user: Uuid) -> ApiResult<()> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(format!("sessions:{user}"))
        .execute(&mut **tx)
        .await?;
    Ok(())
}

async fn lock_owner(tx: &mut Tx, token: &str) -> ApiResult<()> {
    let user: Option<Uuid> = sqlx::query_scalar("SELECT user_id FROM refresh_tokens WHERE token_hash = $1")
        .bind(digest(token))
        .fetch_optional(&mut **tx)
        .await?;
    match user {
        Some(user) => lock_sessions(tx, user).await,
        None => Ok(()),
    }
}

/// Single-use refresh tokens. Presenting a spent token means it was copied, so the whole
/// family is revoked; `Ok(None)` tells the caller to commit that and answer 401.
pub async fn rotate(tx: &mut Tx, token: &str) -> ApiResult<Option<Rotated>> {
    lock_owner(tx, token).await?;
    let row: Option<Stored> = sqlx::query_as(
        "SELECT id, organization_id, user_id, family_id, expires_at, used_at, revoked_at FROM refresh_tokens WHERE token_hash = $1 FOR UPDATE",
    )
    .bind(digest(token))
    .fetch_optional(&mut **tx)
    .await?;
    let Some(t) = row else { return Ok(None) };
    let now = Utc::now();
    if t.revoked_at.is_some() || t.expires_at <= now {
        return Ok(None);
    }
    if t.used_at.is_some_and(|u| now - u > Duration::seconds(REUSE_GRACE_SECONDS)) {
        tracing::warn!(user = %t.user_id, "refresh token reuse, revoking session family");
        revoke_family(tx, t.family_id).await?;
        return Ok(None);
    }
    sqlx::query("UPDATE refresh_tokens SET used_at = coalesce(used_at, now()) WHERE id = $1")
        .bind(t.id)
        .execute(&mut **tx)
        .await?;
    let token = issue_refresh(tx, t.organization_id, t.user_id, t.family_id).await?;
    Ok(Some(Rotated { org: t.organization_id, user: t.user_id, token }))
}

async fn revoke_family(tx: &mut Tx, family: Uuid) -> ApiResult<()> {
    sqlx::query("UPDATE refresh_tokens SET revoked_at = now() WHERE family_id = $1 AND revoked_at IS NULL")
        .bind(family)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

pub async fn revoke_by_token(tx: &mut Tx, token: &str) -> ApiResult<()> {
    lock_owner(tx, token).await?;
    let family: Option<Uuid> =
        sqlx::query_scalar("SELECT family_id FROM refresh_tokens WHERE token_hash = $1")
            .bind(digest(token))
            .fetch_optional(&mut **tx)
            .await?;
    match family {
        Some(f) => revoke_family(tx, f).await,
        None => Ok(()),
    }
}

/// Signs a user out everywhere (password change, deactivation).
pub async fn revoke_user_sessions(tx: &mut Tx, user: Uuid) -> ApiResult<()> {
    lock_sessions(tx, user).await?;
    sqlx::query("UPDATE refresh_tokens SET revoked_at = now() WHERE user_id = $1 AND revoked_at IS NULL")
        .bind(user)
        .execute(&mut **tx)
        .await?;
    Ok(())
}
