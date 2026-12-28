use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};

use crate::error::{ApiError, ApiResult};

const WINDOW: Duration = Duration::from_secs(15 * 60);

/// Fixed-window counter of failed logins. In memory: correct for the single-process modular
/// monolith; move to Redis if the API is ever run as several replicas.
#[derive(Default)]
pub struct RateLimiter(Mutex<HashMap<String, (u32, Instant)>>);

impl RateLimiter {
    pub fn check(&self, key: &str, limit: u32) -> ApiResult<()> {
        let map = self.0.lock().expect("rate limiter lock");
        match map.get(key) {
            Some((n, since)) if *n >= limit && since.elapsed() < WINDOW => Err(ApiError::RateLimited),
            _ => Ok(()),
        }
    }

    pub fn fail(&self, key: &str) {
        let mut map = self.0.lock().expect("rate limiter lock");
        if map.len() > 10_000 {
            map.retain(|_, (_, since)| since.elapsed() < WINDOW);
        }
        let e = map.entry(key.to_owned()).or_insert((0, Instant::now()));
        if e.1.elapsed() >= WINDOW {
            *e = (0, Instant::now());
        }
        e.0 += 1;
    }

    pub fn clear(&self, key: &str) {
        self.0.lock().expect("rate limiter lock").remove(key);
    }
}
