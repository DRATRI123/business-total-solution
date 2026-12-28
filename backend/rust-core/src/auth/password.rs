use std::sync::LazyLock;

use anyhow::anyhow;
use argon2::{
    Argon2,
    password_hash::{PasswordHasher, PasswordVerifier, phc::PasswordHash},
};

use tokio::sync::Semaphore;

use crate::error::{ApiError, ApiResult};

/// Each hash takes 19 MiB and a core, so a flood of logins must queue instead of exhausting the server.
static HASHING: Semaphore = Semaphore::const_new(4);

pub fn validate_password(p: &str) -> ApiResult<()> {
    match p.chars().count() {
        0..10 => Err(ApiError::field("password", "must be at least 10 characters")),
        10..=128 => Ok(()),
        _ => Err(ApiError::field("password", "must be at most 128 characters")),
    }
}

fn hash_blocking(p: &str) -> anyhow::Result<String> {
    Ok(Argon2::default().hash_password(p.as_bytes()).map_err(|e| anyhow!("argon2: {e}"))?.to_string())
}

/// Argon2id with a random salt, off the async threads.
pub async fn hash_password(p: String) -> ApiResult<String> {
    let _slot = HASHING.acquire().await.map_err(anyhow::Error::from)?;
    Ok(tokio::task::spawn_blocking(move || hash_blocking(&p)).await.map_err(anyhow::Error::from)??)
}

/// `stored: None` (unknown account) costs the same time as a wrong password.
pub(super) async fn verify_password(p: String, stored: Option<String>) -> ApiResult<bool> {
    let _slot = HASHING.acquire().await.map_err(anyhow::Error::from)?;
    static DUMMY: LazyLock<String> = LazyLock::new(|| hash_blocking("not a real password").expect("argon2"));
    tokio::task::spawn_blocking(move || {
        let known = stored.is_some();
        let stored = stored.unwrap_or_else(|| DUMMY.clone());
        let hash = PasswordHash::new(&stored).map_err(|e| anyhow!("stored hash: {e}"))?;
        Ok(Argon2::default().verify_password(p.as_bytes(), &hash).is_ok() && known)
    })
    .await
    .map_err(anyhow::Error::from)?
}
