//! Who is signed in, the open store and its sync engine.

use std::{
    fs::File,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, RwLock},
    time::Duration,
};

use businessos_offline_core::{
    DocumentFilter, DocumentStatus, Error, HttpOptions, HttpTransport, Identity, Store, SyncConfig,
    SyncEngine, SyncStatus, Transport, TransportError,
    contracts::{auth::Me, sync::Device},
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tokio::{sync::Notify, task::JoinHandle};

use crate::{
    error::{Failure, Result},
    secrets::{Keystore, SavedTokens, store_key},
};

pub type StatusListener = Arc<dyn Fn(SyncStatus) + Send + Sync>;

pub struct Session {
    pub store: Arc<Store>,
    pub http: Arc<HttpTransport>,
    pub engine: Arc<SyncEngine>,
    wake: Arc<Notify>,
    tasks: Mutex<Vec<JoinHandle<()>>>,
}

impl Session {
    /// Starts a sync, now or right after the running one. Also shortens the wait after a failure.
    pub fn sync(&self) {
        self.wake.notify_one();
    }

    async fn stop(&self) {
        let tasks = std::mem::take(&mut *self.tasks.lock().unwrap_or_else(|e| e.into_inner()));
        for t in tasks {
            t.abort();
            let _ = t.await;
        }
    }
}

/// Remembered between starts. Not secret.
#[derive(Default, Serialize, Deserialize)]
struct Remembered {
    server: Option<String>,
    identity: Option<Identity>,
}

#[derive(Debug, Serialize)]
pub struct AppState {
    pub platform: &'static str,
    /// The server used last.
    pub server: Option<String>,
    pub session: Option<SessionState>,
}
#[derive(Debug, Serialize)]
pub struct SessionState {
    pub me: Me,
    pub device: Option<Device>,
}

pub struct App {
    dir: PathBuf,
    keystore: Arc<dyn Keystore>,
    session: RwLock<Option<Arc<Session>>>,
    /// Held while the session changes. Contains the lock file once this is the only running copy.
    changing: tokio::sync::Mutex<Option<File>>,
    on_status: StatusListener,
}

fn normalize(server: &str) -> Result<String> {
    let server = server.trim();
    let url = if server.contains("://") { server.to_owned() } else { format!("https://{server}") };
    Ok(Identity::new(&url, Default::default(), Default::default())?.server().to_owned())
}

/// Age in days of the oldest record the server has not accepted: it refuses bills and receipts that are too old.
pub fn waiting_days(store: &Store, status: &SyncStatus, now: DateTime<Utc>) -> Result<Option<i64>> {
    let mut oldest = None;
    for (status, count) in
        [(DocumentStatus::Pending, status.pending), (DocumentStatus::Rejected, status.rejected)]
    {
        // Newest first, so the oldest is the last one.
        let Some(offset) = u32::try_from(count).ok().and_then(|n| n.checked_sub(1)) else { continue };
        let last = store.documents(&DocumentFilter {
            status: Some(status),
            limit: Some(1),
            offset,
            ..Default::default()
        })?;
        oldest = oldest.into_iter().chain(last.first().map(|d| d.created_at)).min();
    }
    Ok(oldest.map(|at| (now - at).num_days()))
}

impl App {
    pub fn new(dir: &Path, keystore: Arc<dyn Keystore>, on_status: StatusListener) -> Self {
        Self {
            dir: dir.into(),
            keystore,
            session: RwLock::default(),
            changing: tokio::sync::Mutex::default(),
            on_status,
        }
    }

    pub fn session(&self) -> Result<Arc<Session>> {
        let session = self.session.read().unwrap_or_else(|e| e.into_inner()).clone();
        session.ok_or_else(|| Failure::app("SIGNED_OUT", "Sign in first."))
    }
    pub fn store(&self) -> Result<Arc<Store>> {
        Ok(self.session()?.store.clone())
    }
    fn set_session(&self, s: Option<Arc<Session>>) {
        *self.session.write().unwrap_or_else(|e| e.into_inner()) = s;
    }

    fn remembered(&self) -> Remembered {
        // Losing it only means typing the server address again.
        std::fs::read(self.dir.join("app.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }
    fn remember(&self, r: &Remembered) -> Result<()> {
        let tmp = self.dir.join("app.tmp");
        std::fs::write(&tmp, serde_json::to_vec(r).map_err(Error::from)?)?;
        Ok(std::fs::rename(tmp, self.dir.join("app.json"))?)
    }

    fn state(&self) -> Result<AppState> {
        let session = match self.session() {
            Err(_) => None,
            Ok(s) => {
                let me =
                    s.store.profile()?.ok_or_else(|| Error::NotReady("sign in online once first".into()))?;
                Some(SessionState { me, device: s.store.device()? })
            }
        };
        Ok(AppState { platform: std::env::consts::OS, server: self.remembered().server, session })
    }

    /// Reopens the store of the last user, without needing a connection. Safe to repeat.
    pub async fn start(&self) -> Result<AppState> {
        let mut lock = self.changing.lock().await;
        if lock.is_none() {
            std::fs::create_dir_all(&self.dir)?;
            let file = File::create(self.dir.join("app.lock"))?;
            // Two copies would use up each other's single-use refresh tokens.
            if file.try_lock().is_err() {
                return Err(Failure::app("ALREADY_OPEN", "BusinessOS is already open on this device."));
            }
            *lock = Some(file);
        }
        let last = self.remembered();
        if self.session().is_err()
            && let Some(identity) = last.identity
        {
            let tokens = SavedTokens::new(self.keystore.clone(), identity.server(), Some(&identity));
            let http = HttpTransport::new(identity.server(), Arc::new(tokens), HttpOptions::default())?;
            let store = self.open(&identity)?;
            // Without a profile the first sign-in never finished.
            if store.profile()?.is_some() {
                self.activate(store, http)?;
            }
        }
        self.state()
    }

    fn open(&self, identity: &Identity) -> Result<Arc<Store>> {
        let key = store_key(&*self.keystore, &self.dir, identity)?;
        Ok(Arc::new(Store::open(&self.dir, identity.clone(), &key)?))
    }

    fn activate(&self, store: Arc<Store>, http: HttpTransport) -> Result<()> {
        let http = Arc::new(http);
        let engine = Arc::new(SyncEngine::new(store.clone(), http.clone(), SyncConfig::default())?);
        let wake = Arc::new(Notify::new());
        let run = tokio::spawn({
            let (engine, wake) = (engine.clone(), wake.clone());
            async move { engine.run(std::future::pending(), wake).await }
        });
        let forward = tokio::spawn({
            let (mut status, listener) = (engine.subscribe(), self.on_status.clone());
            async move {
                while status.changed().await.is_ok() {
                    let now = status.borrow_and_update().clone();
                    listener(now);
                }
            }
        });
        self.set_session(Some(Arc::new(Session {
            store,
            http,
            engine,
            wake,
            tasks: Mutex::new(vec![run, forward]),
        })));
        Ok(())
    }

    /// Signs in, or renews an expired session. Another user gets a store of their own.
    pub async fn sign_in(&self, server: &str, email: &str, password: &str) -> Result<AppState> {
        let lock = self.changing.lock().await;
        if lock.is_none() {
            return Err(Failure::app("NOT_STARTED", "The app has not started yet."));
        }
        let server = normalize(server)?;
        let tokens = SavedTokens::new(self.keystore.clone(), &server, None);
        let http = HttpTransport::new(&server, Arc::new(tokens), HttpOptions::default())?;
        let me = http.login(email.trim(), password).await?;
        let identity = http.identity()?.ok_or(TransportError::Unauthorized)?;
        let old = self.session().ok();
        let same = old.as_ref().filter(|o| *o.store.identity() == identity);
        let store = same.map_or_else(|| self.open(&identity), |o| Ok(o.store.clone()))?;
        store.save_profile(&me)?;
        self.remember(&Remembered { server: Some(server), identity: Some(identity) })?;
        if let Some(old) = &old {
            old.stop().await;
            if same.is_none() {
                old.store.close();
            }
        }
        self.activate(store, http)?;
        self.state()
    }

    /// Ends the session. The store stays on this device with everything that has not been sent, and
    /// opens again when the same user signs in.
    pub async fn sign_out(&self) -> Result<AppState> {
        let _one = self.changing.lock().await;
        if let Ok(s) = self.session() {
            s.stop().await;
            // The saved session is cleared first; only revoking it needs the server.
            let ended = tokio::time::timeout(Duration::from_secs(5), s.http.logout()).await;
            s.store.close();
            self.set_session(None);
            if let Ok(Err(e)) = ended {
                // Nothing was forgotten, so `start` brings the session back.
                return Err(e.into());
            }
            self.remember(&Remembered { server: Some(s.http.server_url().into()), identity: None })?;
        }
        self.state()
    }
}
