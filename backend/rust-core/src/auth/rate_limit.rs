use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};

use crate::error::{ApiError, ApiResult};

const WINDOW: Duration = Duration::from_secs(15 * 60);

/// Fixed-window counter of login attempts. An attempt counts before its password is checked, so parallel guesses
/// share the limit; a successful login gives it back. In memory: correct for the single-process modular
/// monolith; move to Redis if the API is ever run as several replicas.
#[derive(Default)]
pub struct RateLimiter(Mutex<HashMap<String, (u32, Instant)>>);

impl RateLimiter {
    pub fn take(&self, key: &str, limit: u32) -> ApiResult<()> {
        let mut map = self.0.lock().expect("rate limiter lock");
        if map.len() > 10_000 {
            map.retain(|_, (_, since)| since.elapsed() < WINDOW);
        }
        let e = map.entry(key.to_owned()).or_insert((0, Instant::now()));
        if e.1.elapsed() >= WINDOW {
            *e = (0, Instant::now());
        }
        if e.0 >= limit {
            return Err(ApiError::RateLimited);
        }
        e.0 += 1;
        Ok(())
    }

    pub fn give_back(&self, key: &str) {
        if let Some(e) = self.0.lock().expect("rate limiter lock").get_mut(key) {
            e.0 = e.0.saturating_sub(1);
        }
    }

    pub fn clear(&self, key: &str) {
        self.0.lock().expect("rate limiter lock").remove(key);
    }
}
