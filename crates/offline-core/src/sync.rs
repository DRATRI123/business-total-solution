use std::{
    future::Future,
    sync::{Arc, Mutex},
    time::Duration,
};

use businessos_contracts::{auth::Me, sync::PushRequest};
use chrono::{DateTime, Utc};
use serde::Serialize;
use tokio::sync::{Notify, watch};

use crate::{
    error::{Error, Result, TransportError},
    store::Store,
    transport::Transport,
};

#[derive(Debug, Clone)]
pub struct SyncConfig {
    pub page_size: u32,
    /// Pause between successful runs.
    pub interval: Duration,
    /// First retry delay; doubles with every failure up to `max_backoff`, with 50% jitter.
    pub min_backoff: Duration,
    pub max_backoff: Duration,
}
impl Default for SyncConfig {
    fn default() -> Self {
        Self {
            page_size: 500,
            interval: Duration::from_secs(60),
            min_backoff: Duration::from_secs(5),
            max_backoff: Duration::from_secs(300),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncState {
    /// Nothing wrong; see `last_success` for how fresh the data is.
    Idle,
    Syncing,
    Offline,
    /// The user has to sign in again. Local work continues.
    Unauthorized,
    ServerError,
    /// Retrying alone will probably not help; see `last_error`.
    Failed,
}

#[derive(Debug, Clone, Serialize)]
pub struct SyncStatus {
    pub state: SyncState,
    /// Records not yet decided by the server.
    pub pending: i64,
    /// Records the server refused and nobody has dealt with.
    pub rejected: i64,
    /// Open records that depend on a rejected or discarded one.
    pub affected: i64,
    pub last_success: Option<DateTime<Utc>>,
    pub last_error: Option<Error>,
    pub next_attempt: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct SyncReport {
    pub applied: usize,
    pub rejected: usize,
    /// Master data changes received.
    pub pulled: usize,
    /// The server asked for a full resync.
    pub reset: bool,
}

#[derive(Default)]
struct Runs {
    started: u64,
    last: Option<(u64, Result<SyncReport>)>,
}

pub struct SyncEngine {
    store: Arc<Store>,
    transport: Arc<dyn Transport>,
    config: SyncConfig,
    running: tokio::sync::Mutex<()>,
    runs: Mutex<Runs>,
    status: watch::Sender<SyncStatus>,
}

fn state_of(e: &Error) -> SyncState {
    match e {
        Error::Sync(TransportError::Offline { .. }) => SyncState::Offline,
        Error::Sync(TransportError::Unauthorized) => SyncState::Unauthorized,
        Error::Sync(TransportError::Server { .. }) => SyncState::ServerError,
        _ => SyncState::Failed,
    }
}

/// Puts the status back if a run is dropped halfway.
struct Restore<'a>(&'a SyncEngine, SyncState);
impl Drop for Restore<'_> {
    fn drop(&mut self) {
        let before = self.1;
        self.0.status.send_if_modified(|s| {
            let hanging = s.state == SyncState::Syncing;
            if hanging {
                s.state = before;
            }
            hanging
        });
    }
}

impl SyncEngine {
    pub fn new(store: Arc<Store>, transport: Arc<dyn Transport>, config: SyncConfig) -> Result<Self> {
        let (last_success, last_error) = store.last_sync()?;
        let engine = Self {
            store,
            transport,
            config,
            running: tokio::sync::Mutex::default(),
            runs: Mutex::default(),
            status: watch::Sender::new(SyncStatus {
                state: last_error.as_ref().map_or(SyncState::Idle, state_of),
                pending: 0,
                rejected: 0,
                affected: 0,
                last_success,
                last_error,
                next_attempt: None,
            }),
        };
        engine.refresh_counts()?;
        Ok(engine)
    }

    pub fn store(&self) -> &Arc<Store> {
        &self.store
    }

    /// The current status with up-to-date counts.
    pub fn status(&self) -> Result<SyncStatus> {
        self.refresh_counts()?;
        Ok(self.status.borrow().clone())
    }

    /// Notified on every status change. Counts follow local changes while [`Self::run`] is active.
    pub fn subscribe(&self) -> watch::Receiver<SyncStatus> {
        self.status.subscribe()
    }

    fn refresh_counts(&self) -> Result<()> {
        let c = self.store.counts()?;
        self.status.send_if_modified(|s| {
            let changed = (s.pending, s.rejected, s.affected) != (c.pending, c.rejected, c.affected);
            (s.pending, s.rejected, s.affected) = (c.pending, c.rejected, c.affected);
            changed
        });
        Ok(())
    }

    /// Syncs until interrupted: at once, then after `interval`, when a record is created here, or when
    /// `wake` is notified (connection back, app resumed, signed in, "sync now"). After a failure it
    /// backs off and only `wake` shortens the wait; when signed out it waits for `wake` alone.
    /// Dropping the future at any point is safe.
    pub async fn run(&self, shutdown: impl Future<Output = ()>, wake: Arc<Notify>) {
        tokio::pin!(shutdown);
        let mut queued = self.store.subscribe();
        let mut failures = 0u32;
        loop {
            queued.borrow_and_update();
            let result = tokio::select! {
                _ = &mut shutdown => return,
                r = self.sync_now() => r,
            };
            let wait = match &result {
                Err(Error::Closed) => return,
                Ok(_) => {
                    failures = 0;
                    Some(self.config.interval)
                }
                Err(Error::Sync(TransportError::Unauthorized) | Error::WrongIdentity) => None,
                Err(_) => {
                    let d = self.config.min_backoff.saturating_mul(1 << failures.min(16));
                    failures += 1;
                    Some(d.min(self.config.max_backoff).mul_f64(rand::random_range(0.5..=1.0)))
                }
            };
            self.status.send_modify(|s| {
                s.next_attempt = wait
                    .and_then(|w| chrono::Duration::from_std(w).ok())
                    .and_then(|w| Utc::now().checked_add_signed(w))
            });
            let sleep = async {
                match wait {
                    Some(w) => tokio::time::sleep(w).await,
                    None => std::future::pending().await,
                }
            };
            tokio::pin!(sleep);
            loop {
                tokio::select! {
                    _ = &mut shutdown => return,
                    _ = wake.notified() => {
                        failures = 0;
                        break;
                    }
                    _ = &mut sleep => break,
                    // The store owns the sender and outlives this loop.
                    _ = queued.changed() => {
                        let _ = self.refresh_counts();
                        if result.is_ok() {
                            break;
                        }
                    }
                }
            }
        }
    }

    /// One complete sync: push, pull, stock, till. Only one runs at a time; callers that arrive while
    /// one is running share the result of a single following run.
    pub async fn sync_now(&self) -> Result<SyncReport> {
        let arrived = self.runs().started;
        let _single = self.running.lock().await;
        let run = {
            let mut runs = self.runs();
            if let Some((n, result)) = &runs.last
                && *n > arrived
            {
                return result.clone();
            }
            runs.started += 1;
            runs.started
        };
        let restore = Restore(self, self.status.borrow().state);
        self.status.send_modify(|s| {
            s.state = SyncState::Syncing;
            s.next_attempt = None;
        });
        let result = self.sync_once().await;
        let error = result.as_ref().err().cloned();
        let saved = self.blocking(move |s| s.sync_finished(error.as_ref())).await;
        let result = result.and_then(|r| saved.map(|_| r));
        let counts = self.store.counts().unwrap_or_default();
        self.status.send_modify(|s| {
            (s.pending, s.rejected, s.affected) = (counts.pending, counts.rejected, counts.affected);
            s.state = result.as_ref().err().map_or(SyncState::Idle, state_of);
            s.last_error = result.as_ref().err().cloned();
            if result.is_ok() {
                s.last_success = Some(self.store.now());
            }
        });
        drop(restore);
        self.runs().last = Some((run, result.clone()));
        result
    }

    fn runs(&self) -> std::sync::MutexGuard<'_, Runs> {
        self.runs.lock().unwrap_or_else(|e| e.into_inner())
    }

    async fn blocking<T: Send + 'static>(
        &self,
        f: impl FnOnce(&Store) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let store = self.store.clone();
        tokio::task::spawn_blocking(move || f(&store))
            .await
            .map_err(|e| Error::Storage(format!("task failed: {e}")))?
    }

    fn check_identity(&self) -> Result<()> {
        match self.transport.identity()? {
            None => Err(TransportError::Unauthorized.into()),
            Some(i) if i == *self.store.identity() => Ok(()),
            Some(_) => Err(Error::WrongIdentity),
        }
    }

    async fn call<T, F>(&self, f: impl Fn() -> F) -> Result<T>
    where
        F: Future<Output = Result<T, TransportError>>,
    {
        match f().await {
            Err(TransportError::Unauthorized) => {
                let me: Option<Me> = self.transport.refresh().await?;
                self.check_identity()?;
                if let Some(me) = me {
                    self.blocking(move |s| s.save_profile(&me)).await?;
                }
                Ok(f().await?)
            }
            r => Ok(r?),
        }
    }

    async fn sync_once(&self) -> Result<SyncReport> {
        self.check_identity()?;
        let mut report = SyncReport::default();
        // A server that fails on one mutation can still deliver fresh prices. Stock is then left
        // alone: it may already include sales whose verdict never arrived.
        let push = self.push(&mut report).await;
        match &push {
            Err(Error::Sync(TransportError::Server { .. } | TransportError::Rejected { .. })) | Ok(()) => {}
            Err(e) => return Err(e.clone()),
        }
        self.pull(&mut report).await?;
        push?;
        self.stock().await?;
        Ok(report)
    }

    async fn push(&self, report: &mut SyncReport) -> Result<()> {
        loop {
            let (mutations, device_id) =
                self.blocking(|s| Ok((s.next_batch()?, s.device()?.map(|d| d.id)))).await?;
            if mutations.is_empty() {
                return Ok(());
            }
            let request = PushRequest { device_id, mutations };
            let response = self.call(|| self.transport.push(&request)).await?;
            let (applied, rejected) =
                self.blocking(move |s| s.settle(&request.mutations, &response.results)).await?;
            report.applied += applied;
            report.rejected += rejected;
            self.refresh_counts()?;
            if applied + rejected == 0 {
                return Err(TransportError::Server {
                    status: 200,
                    error_code: "RETRY".into(),
                    message: "the server could not process the next record yet".into(),
                }
                .into());
            }
        }
    }

    async fn pull(&self, report: &mut SyncReport) -> Result<()> {
        loop {
            let cursor = self.blocking(|s| s.cursor()).await?;
            let limit = self.config.page_size;
            let page = match self.call(|| self.transport.pull(cursor.as_deref(), limit)).await {
                Err(Error::Sync(TransportError::Rejected { error_code, .. }))
                    if error_code == "SYNC_RESET" && !report.reset =>
                {
                    report.reset = true;
                    self.blocking(|s| s.request_full_resync()).await?;
                    continue;
                }
                r => r?,
            };
            if page.has_more && cursor.as_ref() == Some(&page.cursor) {
                return Err(TransportError::protocol("the pull cursor does not advance").into());
            }
            report.pulled += page.changes.len();
            let more = page.has_more;
            self.blocking(move |s| s.apply_page(&page)).await?;
            if !more {
                return Ok(());
            }
        }
    }

    async fn stock(&self) -> Result<()> {
        // Not every role may see stock.
        fn optional<T>(r: Result<T>) -> Result<Option<T>> {
            match r {
                Err(Error::Sync(TransportError::Rejected { status: 403, .. })) => Ok(None),
                r => r.map(Some),
            }
        }
        let device = self.blocking(|s| s.device()).await?;
        let scope = device.as_ref().and_then(|d| d.warehouse_id);
        match optional(self.call(|| self.transport.stock(scope)).await)? {
            Some(levels) => self.blocking(move |s| s.apply_stock(scope, &levels)).await?,
            // Levels from when the role could still see them.
            None => self.blocking(|s| s.apply_stock(None, &[])).await?,
        }
        if device.is_some()
            && let Some(devices) = optional(self.call(|| self.transport.devices()).await)?
        {
            self.blocking(move |s| s.refresh_device(&devices)).await?;
        }
        Ok(())
    }
}
