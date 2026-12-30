//! Exactly-once writes. Usage inside a handler:
//! ```ignore
//! let key = idempotency::key(&headers, body.id)?;
//! let mut tx = s.tx(&state).await?;
//! if let Some(done) = idempotency::replay(&mut tx, &s, "payments.create", &key, &body).await? {
//!     return Ok(Json(done));
//! }
//! ... do the work, build `out` ...
//! idempotency::store(&mut tx, &s, "payments.create", &key, &body, &out).await?;
//! tx.commit().await?;
//! ```
use axum::http::HeaderMap;
use serde::{Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::{
    auth::Session,
    db::Tx,
    error::{ApiError, ApiResult},
};

/// The client's record id when there is one, else the mandatory `Idempotency-Key` header.
pub fn key(headers: &HeaderMap, id: Option<Uuid>) -> ApiResult<String> {
    if let Some(id) = id {
        return Ok(id.to_string());
    }
    let k = headers
        .get("idempotency-key")
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| ApiError::invalid("send an Idempotency-Key header (or an id in the body)"))?;
    if !(8..=200).contains(&k.len()) {
        return Err(ApiError::invalid("Idempotency-Key must be 8 to 200 characters"));
    }
    Ok(k.to_owned())
}

fn hash<B: Serialize>(body: &B) -> ApiResult<Vec<u8>> {
    let bytes = serde_json::to_vec(body).map_err(anyhow::Error::from)?;
    Ok(Sha256::digest(bytes).to_vec())
}

/// Serializes concurrent requests with the same key and returns the stored response, if any.
pub async fn replay<B: Serialize, R: DeserializeOwned>(
    tx: &mut Tx,
    s: &Session,
    scope: &str,
    key: &str,
    body: &B,
) -> ApiResult<Option<R>> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(format!("{}:{scope}:{key}", s.org_id))
        .execute(&mut **tx)
        .await?;
    let row: Option<(Uuid, Vec<u8>, serde_json::Value)> = sqlx::query_as(
        "SELECT user_id, request_hash, response FROM idempotency_keys WHERE organization_id=$1 AND scope=$2 AND key=$3",
    )
    .bind(s.org_id)
    .bind(scope)
    .bind(key)
    .fetch_optional(&mut **tx)
    .await?;
    let Some((user, stored, response)) = row else { return Ok(None) };
    if user != s.user_id || stored != hash(body)? {
        return Err(ApiError::conflict(
            "IDEMPOTENCY_MISMATCH",
            "this key was already used for a different request",
        ));
    }
    Ok(Some(serde_json::from_value(response).map_err(anyhow::Error::from)?))
}

pub async fn store<B: Serialize, R: Serialize>(
    tx: &mut Tx,
    s: &Session,
    scope: &str,
    key: &str,
    body: &B,
    response: &R,
) -> ApiResult<()> {
    sqlx::query(
        "INSERT INTO idempotency_keys (organization_id, key, scope, user_id, request_hash, response) VALUES ($1,$2,$3,$4,$5,$6)",
    )
    .bind(s.org_id)
    .bind(key)
    .bind(scope)
    .bind(s.user_id)
    .bind(hash(body)?)
    .bind(serde_json::to_value(response).map_err(anyhow::Error::from)?)
    .execute(&mut **tx)
    .await?;
    Ok(())
}
