use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use businessos_contracts::auth::Me;
use chrono::{DateTime, NaiveDate, Utc};
use rusqlite::{Connection, ErrorCode, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use tokio::sync::watch;
use uuid::Uuid;
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::{
    device,
    error::{Error, Result},
};

const MIGRATIONS: &[&str] = &[include_str!("schema_0001.sql"), include_str!("schema_0002.sql")];

/// The 32-byte database key. The app keeps it in the platform key store.
#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct StoreKey([u8; 32]);

impl StoreKey {
    pub fn new(key: [u8; 32]) -> Self {
        Self(key)
    }
    pub fn generate() -> Self {
        Self(rand::random())
    }
    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}
impl std::fmt::Debug for StoreKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("StoreKey(..)")
    }
}

/// Whose data a store holds. Each identity has its own file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Identity {
    server: String,
    pub organization_id: Uuid,
    pub user_id: Uuid,
}

impl Identity {
    /// `server_url` is normalized, so `https://Shop.example:443/` and `https://shop.example` are the same.
    pub fn new(server_url: &str, organization_id: Uuid, user_id: Uuid) -> Result<Self> {
        let url = reqwest::Url::parse(server_url.trim())
            .ok()
            .filter(|u| matches!(u.scheme(), "http" | "https") && u.has_host())
            .ok_or_else(|| Error::invalid("server_url", "is not an http(s) address"))?;
        let server = format!("{}{}", url.origin().ascii_serialization(), url.path().trim_end_matches('/'));
        Ok(Self { server, organization_id, user_id })
    }

    pub fn server(&self) -> &str {
        &self.server
    }

    pub fn file_name(&self) -> String {
        let hash = Sha256::digest(format!("{}\n{}\n{}", self.server, self.organization_id, self.user_id));
        format!("bos-{}.db", hex(&hash[..16]))
    }
}

pub type Clock = Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>;

/// The encrypted local database of one user. All methods are blocking but short.
pub struct Store {
    conn: Mutex<Option<Connection>>,
    path: PathBuf,
    identity: Identity,
    clock: Clock,
    queued: watch::Sender<u64>,
}

impl std::fmt::Debug for Store {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Store").field("path", &self.path).finish_non_exhaustive()
    }
}

impl Store {
    /// Opens (creating if needed) the store of `identity` inside `dir`.
    pub fn open(dir: &Path, identity: Identity, key: &StoreKey) -> Result<Self> {
        Self::open_with_clock(dir, identity, key, Arc::new(Utc::now))
    }

    pub fn open_with_clock(dir: &Path, identity: Identity, key: &StoreKey, clock: Clock) -> Result<Self> {
        std::fs::create_dir_all(dir)?;
        let path = dir.join(identity.file_name());
        let mut conn = Connection::open(&path)?;
        conn.busy_timeout(Duration::from_secs(10))?;
        unlock(&conn, key)?;
        let found: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        let supported = MIGRATIONS.len() as i64;
        if found > supported {
            return Err(Error::SchemaTooNew { found, supported });
        }
        if found > 0 && meta::<Identity>(&conn, "identity")?.as_ref() != Some(&identity) {
            return Err(Error::WrongIdentity);
        }
        // FULL: a bill that was printed must survive a power cut.
        conn.execute_batch(
            "PRAGMA journal_mode = WAL; PRAGMA synchronous = FULL; PRAGMA foreign_keys = ON; PRAGMA temp_store = MEMORY;",
        )?;
        migrate(&mut conn, &identity)?;
        Ok(Self { conn: Mutex::new(Some(conn)), path, identity, clock, queued: watch::Sender::new(0) })
    }

    pub fn exists(dir: &Path, identity: &Identity) -> bool {
        dir.join(identity.file_name()).exists()
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn identity(&self) -> &Identity {
        &self.identity
    }
    pub(crate) fn dir(&self) -> &Path {
        self.path.parent().unwrap_or(Path::new("."))
    }
    pub(crate) fn now(&self) -> DateTime<Utc> {
        (self.clock)()
    }

    /// Changes whenever a mutation is added to the outbox.
    pub(crate) fn subscribe(&self) -> watch::Receiver<u64> {
        self.queued.subscribe()
    }
    pub(crate) fn notify_queued(&self) {
        self.queued.send_modify(|n| *n = n.wrapping_add(1));
    }

    fn guard(&self) -> std::sync::MutexGuard<'_, Option<Connection>> {
        // A panic mid-transaction rolled it back, so the connection is still consistent.
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn read<T>(&self, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        f(self.guard().as_ref().ok_or(Error::Closed)?)
    }

    pub(crate) fn write<T>(&self, f: impl FnOnce(&Transaction) -> Result<T>) -> Result<T> {
        let mut guard = self.guard();
        let conn = guard.as_mut().ok_or(Error::Closed)?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let out = f(&tx)?;
        tx.commit()?;
        Ok(out)
    }

    /// Saves who is signed in. Call after login; sync keeps it current.
    pub fn save_profile(&self, me: &Me) -> Result<()> {
        if me.user.id != self.identity.user_id || me.organization.id != self.identity.organization_id {
            return Err(Error::WrongIdentity);
        }
        self.write(|tx| set_meta(tx, "profile", me))
    }

    /// The last known user, organization and permissions, for starting without a connection.
    pub fn profile(&self) -> Result<Option<Me>> {
        self.read(|c| meta(c, "profile"))
    }

    /// Closes the file. Later calls fail with [`Error::Closed`].
    pub fn close(&self) {
        self.guard().take();
    }

    /// Deletes this store. Refuses while records have not reached the server, unless `force` is set:
    /// those records are then lost. Bill numbers already used are remembered next to the database.
    pub fn wipe(&self, force: bool) -> Result<()> {
        let mut guard = self.guard();
        let conn = guard.as_ref().ok_or(Error::Closed)?;
        let count: i64 = conn.query_row(
            "SELECT count(*) FROM documents WHERE status IN ('pending','rejected')",
            [],
            |r| r.get(0),
        )?;
        if count > 0 && !force {
            return Err(Error::PendingItems { count });
        }
        let release = device::Release::record(conn, self.dir())?;
        guard.take();
        for suffix in ["", "-wal", "-shm"] {
            let mut p = self.path.clone().into_os_string();
            p.push(suffix);
            match std::fs::remove_file(PathBuf::from(p)) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
                _ => {}
            }
        }
        release.map_or(Ok(()), |r| r.finish(self.dir()))
    }
}

fn unlock(conn: &Connection, key: &StoreKey) -> Result<()> {
    let pragma = Zeroizing::new(format!("PRAGMA key = \"x'{}'\"", hex(&key.0)));
    // The underlying error could quote the statement, so it is not passed on.
    conn.execute_batch(&pragma).map_err(|_| Error::Storage("the database key was refused".into()))?;
    let cipher: Option<String> = conn.query_row("PRAGMA cipher_version", [], |r| r.get(0)).optional()?;
    if cipher.is_none_or(|v| v.is_empty()) {
        return Err(Error::Storage("this build has no database encryption".into()));
    }
    match conn.query_row("SELECT count(*) FROM sqlite_master", [], |r| r.get::<_, i64>(0)) {
        Ok(_) => Ok(()),
        Err(e) if e.sqlite_error_code() == Some(ErrorCode::NotADatabase) => Err(Error::WrongKey),
        Err(e) => Err(e.into()),
    }
}

fn migrate(conn: &mut Connection, identity: &Identity) -> Result<()> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let current: i64 = tx.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    for (i, sql) in MIGRATIONS.iter().enumerate().skip(current.max(0) as usize) {
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", i as i64 + 1)?;
    }
    if current == 0 {
        set_meta(&tx, "identity", identity)?;
    }
    tx.commit()?;
    Ok(())
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub(crate) fn meta<T: DeserializeOwned>(c: &Connection, key: &str) -> Result<Option<T>> {
    let v: Option<String> =
        c.query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0)).optional()?;
    Ok(v.map(|v| serde_json::from_str(&v)).transpose()?)
}

pub(crate) fn set_meta<T: Serialize>(c: &Connection, key: &str, value: &T) -> Result<()> {
    c.execute(
        "INSERT INTO meta VALUES (?1, ?2) ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        params![key, serde_json::to_string(value)?],
    )?;
    Ok(())
}

pub(crate) fn profile(c: &Connection) -> Result<Me> {
    meta(c, "profile")?.ok_or_else(|| Error::NotReady("sign in online once first".into()))
}

/// The organization's calendar date, which decides invoice date and fiscal year.
pub(crate) fn local_date(me: &Me, at: DateTime<Utc>) -> Result<NaiveDate> {
    let tz: chrono_tz::Tz = me.organization.timezone.parse().map_err(|_| {
        Error::NotReady(format!("unknown organization timezone {:?}", me.organization.timezone))
    })?;
    Ok(at.with_timezone(&tz).date_naive())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn older_files_are_upgraded_and_newer_ones_refused() {
        let dir = tempfile::tempdir().unwrap();
        let (key, id) = (StoreKey::generate(), Uuid::from_u128(1));
        let identity = Identity::new("https://erp.example.com", id, id).unwrap();
        let conn = Connection::open(dir.path().join(identity.file_name())).unwrap();
        unlock(&conn, &key).unwrap();
        conn.execute_batch(MIGRATIONS[0]).unwrap();
        set_meta(&conn, "identity", &identity).unwrap();
        conn.execute_batch(
            "INSERT INTO documents (id, kind, mutation_id, status, fingerprint, payload, created_at)
             VALUES ('a', 'k', 'm', 'pending', 'f', '{}', 't');
             INSERT INTO meta VALUES ('device', '{\"id\":\"00000000-0000-0000-0000-000000000001\",\"code\":\"P01\",
               \"name\":\"Till\",\"warehouse_id\":null,\"is_active\":true,\"last_invoice_serial\":4}');
             PRAGMA user_version = 1;",
        )
        .unwrap();
        drop(conn);
        let store = Store::open(dir.path(), identity.clone(), &key).unwrap();
        let seen: i64 = store
            .read(|c| Ok(c.query_row("SELECT balance_seen FROM documents WHERE id = 'a'", [], |r| r.get(0))?))
            .unwrap();
        assert_eq!(seen, 0);
        assert_eq!(store.device().unwrap().unwrap().code, "P01");
        store.write(|tx| Ok(tx.pragma_update(None, "user_version", 99)?)).unwrap();
        store.close();
        let supported = MIGRATIONS.len() as i64;
        let e = Store::open(dir.path(), identity, &key).unwrap_err();
        assert_eq!(e, Error::SchemaTooNew { found: 99, supported });
    }
}
