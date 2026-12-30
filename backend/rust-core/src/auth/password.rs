use std::sync::{Arc, LazyLock};

use anyhow::anyhow;
use argon2::{
    Argon2,
    password_hash::{PasswordHasher, PasswordVerifier, phc::PasswordHash},
};

use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::error::{ApiError, ApiResult};

/// Each hash takes 19 MiB and a core, so a flood of logins must queue instead of exhausting the server.
static HASHING: LazyLock<Arc<Semaphore>> = LazyLock::new(|| Arc::new(Semaphore::new(4)));
/// How many may wait for that. A longer queue would only end in timeouts.
static QUEUE: LazyLock<Arc<Semaphore>> = LazyLock::new(|| Arc::new(Semaphore::new(100)));

/// Runs `f` on a blocking thread once a slot is free. The slot belongs to the thread, which goes on when the caller
/// hangs up.
async fn hashing<T: Send + 'static>(f: impl FnOnce() -> ApiResult<T> + Send + 'static) -> ApiResult<T> {
    let queued = QUEUE.clone().try_acquire_owned().map_err(|_| ApiError::RateLimited)?;
    let slot: OwnedSemaphorePermit = HASHING.clone().acquire_owned().await.map_err(anyhow::Error::from)?;
    drop(queued);
    tokio::task::spawn_blocking(move || {
        let _slot = slot;
        f()
    })
    .await
    .map_err(anyhow::Error::from)?
}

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
    hashing(move || Ok(hash_blocking(&p)?)).await
}

/// `stored: None` (unknown account) costs the same time as a wrong password.
pub(super) async fn verify_password(p: String, stored: Option<String>) -> ApiResult<bool> {
    static DUMMY: LazyLock<String> = LazyLock::new(|| hash_blocking("not a real password").expect("argon2"));
    hashing(move || {
        let known = stored.is_some();
        let stored = stored.unwrap_or_else(|| DUMMY.clone());
        let hash = PasswordHash::new(&stored).map_err(|e| anyhow!("stored hash: {e}"))?;
        Ok(Argon2::default().verify_password(p.as_bytes(), &hash).is_ok() && known)
    })
    .await
}
