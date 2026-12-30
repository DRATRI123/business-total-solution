use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};

use crate::error::{ApiError, ApiResult};

const WINDOW: Duration = Duration::from_secs(15 * 60);
const PURGE_EVERY: Duration = Duration::from_secs(60);
/// About 20 MB with the longest keys that callers use.
const MAX_KEYS: usize = 50_000;

/// Fixed-window counter of login attempts. An attempt counts before its password is checked, so parallel guesses
/// share the limit; a successful login gives it back. In memory: correct for the single-process modular
/// monolith; move to Redis if the API is ever run as several replicas. Callers must limit the length of their keys.
pub struct RateLimiter(Mutex<State>);

struct State {
    attempts: HashMap<String, (u32, Instant)>,
    purged: Instant,
}

impl Default for RateLimiter {
    fn default() -> Self {
        Self(Mutex::new(State { attempts: HashMap::new(), purged: Instant::now() }))
    }
}

impl State {
    fn purge(&mut self) {
        if self.purged.elapsed() >= PURGE_EVERY {
            self.attempts.retain(|_, (_, since)| since.elapsed() < WINDOW);
            self.attempts.shrink_to_fit();
            self.purged = Instant::now();
        }
        if self.attempts.len() >= MAX_KEYS {
            // A flood from very many addresses. Forgetting the oldest keeps logins working for everyone else.
            let mut ages: Vec<Instant> = self.attempts.values().map(|a| a.1).collect();
            let (_, cut, _) = ages.select_nth_unstable(MAX_KEYS / 10);
            let cut = *cut;
            self.attempts.retain(|_, (_, since)| *since > cut);
        }
    }
}

impl RateLimiter {
    pub fn take(&self, key: &str, limit: u32) -> ApiResult<()> {
        let mut state = self.0.lock().expect("rate limiter lock");
        state.purge();
        let e = state.attempts.entry(key.to_owned()).or_insert((0, Instant::now()));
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
        if let Some(e) = self.0.lock().expect("rate limiter lock").attempts.get_mut(key) {
            e.0 = e.0.saturating_sub(1);
        }
    }

    pub fn clear(&self, key: &str) {
        self.0.lock().expect("rate limiter lock").attempts.remove(key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_flood_of_keys_stays_bounded() {
        let l = RateLimiter::default();
        for n in 0..MAX_KEYS + 1000 {
            l.take(&n.to_string(), 1).unwrap();
        }
        assert!(l.0.lock().unwrap().attempts.len() <= MAX_KEYS);
        let last = (MAX_KEYS + 999).to_string();
        assert!(l.take(&last, 1).is_err(), "recent keys are kept");
    }
}
