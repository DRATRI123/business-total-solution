//! Session tokens and database keys live in the operating system's key store, never in a file of ours.

use std::sync::{Arc, Mutex};

use businessos_offline_core::{Identity, Store, StoreKey, TokenStore, Tokens};
use keyring_core::{CredentialStore, Entry, Error as KeyringError};
use zeroize::Zeroizing;

use crate::error::{Failure, Result};

const SERVICE: &str = "app.businessos.field";

/// Errors are texts for the user; they never contain a secret.
pub trait Keystore: Send + Sync {
    fn get(&self, name: &str) -> Result<Option<Zeroizing<Vec<u8>>>, String>;
    fn set(&self, name: &str, secret: &[u8]) -> Result<(), String>;
    fn delete(&self, name: &str) -> Result<(), String>;
}

/// Secret Service (GNOME Keyring, KWallet) on Linux, Credential Manager on Windows, Keystore on Android.
#[derive(Default)]
pub struct OsKeystore(Mutex<Option<Arc<CredentialStore>>>);

impl OsKeystore {
    fn connect() -> keyring_core::Result<Arc<CredentialStore>> {
        #[cfg(target_os = "linux")]
        return Ok(dbus_secret_service_keyring_store::Store::new()?);
        #[cfg(windows)]
        return Ok(windows_native_keyring_store::Store::new()?);
        #[cfg(target_os = "android")]
        return Ok(android_native_keyring_store::Store::new()?);
        #[cfg(not(any(target_os = "linux", windows, target_os = "android")))]
        compile_error!("choose a key store for this platform; secrets are never kept in plain files");
    }

    fn with<T>(&self, name: &str, f: impl FnOnce(&Entry) -> keyring_core::Result<T>) -> Result<T, String> {
        let mut cached = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let result = (|| {
            let store = match &*cached {
                Some(s) => s.clone(),
                None => cached.insert(Self::connect()?).clone(),
            };
            f(&Entry::new_in_store(&store, SERVICE, name)?)
        })();
        result.map_err(|e| {
            // The key store service may have been restarted: connect afresh next time.
            *cached = None;
            match e {
                // These carry the stored bytes.
                KeyringError::BadEncoding(_) | KeyringError::BadDataFormat(..) => "damaged entry".into(),
                e => e.to_string(),
            }
        })
    }
}

impl Keystore for OsKeystore {
    fn get(&self, name: &str) -> Result<Option<Zeroizing<Vec<u8>>>, String> {
        self.with(name, |e| match e.get_secret() {
            Ok(s) => Ok(Some(Zeroizing::new(s))),
            Err(KeyringError::NoEntry) => Ok(None),
            Err(e) => Err(e),
        })
    }
    fn set(&self, name: &str, secret: &[u8]) -> Result<(), String> {
        self.with(name, |e| e.set_secret(secret))
    }
    fn delete(&self, name: &str) -> Result<(), String> {
        self.with(name, |e| match e.delete_credential() {
            Err(KeyringError::NoEntry) => Ok(()),
            r => r,
        })
    }
}

/// The key of one local database, created with it.
pub fn store_key(keystore: &dyn Keystore, dir: &std::path::Path, identity: &Identity) -> Result<StoreKey> {
    let name = format!("key {}", identity.file_name());
    let read = || keystore.get(&name).map_err(Failure::keystore);
    let parse = |s: &[u8]| <[u8; 32]>::try_from(s).map(StoreKey::new);
    if let Some(saved) = read()? {
        return parse(&saved).map_err(|_| Failure::keystore("the saved database key is damaged"));
    }
    if Store::exists(dir, identity) {
        // A new key could not open the file, and saving one would hide that.
        return Err(Failure::app(
            "KEY_MISSING",
            "This device has saved data for this account, but its key is gone from the system key store. \
             Restore the key store, or see the BusinessOS manual before you remove the old data.",
        ));
    }
    let key = StoreKey::generate();
    keystore.set(&name, key.as_bytes()).map_err(Failure::keystore)?;
    match read()? {
        Some(saved) if saved[..] == key.as_bytes()[..] => Ok(key),
        _ => Err(Failure::keystore("it did not keep the key")),
    }
}

/// Keeps the session of each account apart, so signing in as someone else cannot mix them up.
pub struct SavedTokens {
    keystore: Arc<dyn Keystore>,
    server: String,
    entry: Mutex<Option<String>>,
}

impl SavedTokens {
    pub fn new(keystore: Arc<dyn Keystore>, server: &str, identity: Option<&Identity>) -> Self {
        let entry = Mutex::new(identity.map(Self::entry_name));
        Self { keystore, server: server.into(), entry }
    }
    fn entry_name(identity: &Identity) -> String {
        format!("session {}", identity.file_name())
    }
    fn current(&self) -> std::sync::MutexGuard<'_, Option<String>> {
        self.entry.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl TokenStore for SavedTokens {
    fn load(&self) -> Result<Option<Tokens>, String> {
        let Some(name) = self.current().clone() else { return Ok(None) };
        // An unreadable entry only means signing in again.
        Ok(self.keystore.get(&name)?.and_then(|s| serde_json::from_slice(&s).ok()))
    }
    fn save(&self, tokens: &Tokens) -> Result<(), String> {
        let identity =
            Identity::new(&self.server, tokens.organization_id, tokens.user_id).map_err(|e| e.to_string())?;
        let name = Self::entry_name(&identity);
        let secret = Zeroizing::new(serde_json::to_vec(tokens).map_err(|_| "unreadable session")?);
        self.keystore.set(&name, &secret)?;
        *self.current() = Some(name);
        Ok(())
    }
    fn clear(&self) -> Result<(), String> {
        self.current().clone().map_or(Ok(()), |name| self.keystore.delete(&name))
    }
}
