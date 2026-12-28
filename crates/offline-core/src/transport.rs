use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use async_trait::async_trait;
use businessos_contracts::{
    auth::{LoginRequest, Me, RefreshRequest, SessionResponse},
    common::ErrorBody,
    sync::{Device, DeviceInput, PullResponse, PushRequest, PushResponse, StockLevel, SyncEntity},
};
use reqwest::{Method, StatusCode, Url};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use uuid::Uuid;

use crate::{
    error::{Error, Result, TransportError},
    store::Identity,
};

type Answer<T> = Result<T, TransportError>;

/// What the sync engine needs from the server. Implementations answer [`TransportError::Unauthorized`]
/// without refreshing themselves; the engine then calls `refresh` once and repeats the request.
#[async_trait]
pub trait Transport: Send + Sync {
    /// Whose session this is; None when signed out.
    fn identity(&self) -> Answer<Option<Identity>>;
    async fn push(&self, request: &PushRequest) -> Answer<PushResponse>;
    async fn pull(&self, cursor: Option<&str>, limit: u32) -> Answer<PullResponse>;
    async fn stock(&self, warehouse_id: Option<Uuid>) -> Answer<Vec<StockLevel>>;
    async fn devices(&self) -> Answer<Vec<Device>>;
    /// Renews the session and saves the rotated token. Returns the profile, or None if another
    /// caller had already renewed it.
    async fn refresh(&self) -> Answer<Option<Me>>;
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tokens {
    pub access_token: String,
    pub refresh_token: String,
    pub organization_id: Uuid,
    pub user_id: Uuid,
}
impl std::fmt::Debug for Tokens {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tokens").field("user_id", &self.user_id).finish_non_exhaustive()
    }
}

/// Keeps the session across restarts, normally in the platform key store.
pub trait TokenStore: Send + Sync {
    fn load(&self) -> Result<Option<Tokens>, String>;
    fn save(&self, tokens: &Tokens) -> Result<(), String>;
    fn clear(&self) -> Result<(), String>;
}

/// Forgets the session when the process ends.
#[derive(Default)]
pub struct MemoryTokenStore(Mutex<Option<Tokens>>);
impl TokenStore for MemoryTokenStore {
    fn load(&self) -> Result<Option<Tokens>, String> {
        Ok(lock(&self.0).clone())
    }
    fn save(&self, tokens: &Tokens) -> Result<(), String> {
        *lock(&self.0) = Some(tokens.clone());
        Ok(())
    }
    fn clear(&self) -> Result<(), String> {
        *lock(&self.0) = None;
        Ok(())
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Debug, Clone)]
pub struct HttpOptions {
    pub connect_timeout: Duration,
    pub timeout: Duration,
    /// Plain http is only accepted for loopback addresses unless this is set.
    pub allow_http: bool,
    /// Extra trusted CA (PEM), for a server with a private certificate.
    pub extra_ca_pem: Option<Vec<u8>>,
}
impl Default for HttpOptions {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_secs(10),
            timeout: Duration::from_secs(60),
            allow_http: false,
            extra_ca_pem: None,
        }
    }
}

/// The server's `/api/v1` over HTTPS. Share one instance (in an `Arc`) between the sync engine and the
/// app's own online calls: two instances would use up each other's single-use refresh tokens.
pub struct HttpTransport {
    client: reqwest::Client,
    server_url: String,
    store: Arc<dyn TokenStore>,
    /// Newer than `store` only when saving failed.
    tokens: Mutex<Option<Tokens>>,
    /// The access token that last got a 401.
    refused: Mutex<Option<String>>,
    refreshing: tokio::sync::Mutex<()>,
}

impl HttpTransport {
    /// `server_url` is the origin, e.g. `https://erp.example.com`.
    pub fn new(server_url: &str, store: Arc<dyn TokenStore>, options: HttpOptions) -> Result<Self> {
        let server_url = Identity::new(server_url, Uuid::nil(), Uuid::nil())?.server().to_owned();
        let url = Url::parse(&server_url).map_err(|_| Error::invalid("server_url", "is not an address"))?;
        let loopback = match url.host_str() {
            Some("localhost") => true,
            Some(h) => {
                h.trim_matches(['[', ']']).parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback())
            }
            None => false,
        };
        if url.scheme() != "https" && !loopback && !options.allow_http {
            return Err(Error::invalid("server_url", "must use https"));
        }
        // No redirects: they would turn a push into a GET.
        let mut b = reqwest::Client::builder()
            .connect_timeout(options.connect_timeout)
            .timeout(options.timeout)
            .redirect(reqwest::redirect::Policy::none());
        let failed = |e: reqwest::Error| Error::invalid("extra_ca_pem", e.to_string());
        let mut roots = vec![];
        if let Some(pem) = &options.extra_ca_pem {
            roots = reqwest::Certificate::from_pem_bundle(pem).map_err(failed)?;
        }
        // The platform verifier needs JNI set up by the app on Android; bundled roots do not.
        #[cfg(target_os = "android")]
        {
            for der in webpki_root_certs::TLS_SERVER_ROOT_CERTS {
                roots.push(reqwest::Certificate::from_der(der).map_err(failed)?);
            }
            b = b.tls_certs_only(roots);
        }
        #[cfg(not(target_os = "android"))]
        if !roots.is_empty() {
            b = b.tls_certs_merge(roots);
        }
        Ok(Self {
            client: b.build().map_err(|e| Error::NotReady(format!("network: {e}")))?,
            server_url,
            tokens: Mutex::new(store.load().map_err(|message| TransportError::TokenStore { message })?),
            store,
            refused: Mutex::default(),
            refreshing: tokio::sync::Mutex::default(),
        })
    }

    pub fn server_url(&self) -> &str {
        &self.server_url
    }

    /// Signs in and saves the session. Then open the store with [`Transport::identity`] and call
    /// [`crate::Store::save_profile`].
    pub async fn login(&self, email: &str, password: &str) -> Answer<Me> {
        let body = LoginRequest { email: email.into(), password: password.into() };
        let session: SessionResponse =
            self.request(Method::POST, "/auth/login", &[], Some(&body), None).await?;
        self.accept(session)
    }

    /// Forgets the session, and revokes it on the server if reachable. Local data stays.
    pub async fn logout(&self) -> Answer<()> {
        let _renewing = self.refreshing.lock().await;
        let old = lock(&self.tokens).take();
        self.store.clear().map_err(|message| TransportError::TokenStore { message })?;
        if let Some(t) = old {
            let body = RefreshRequest { refresh_token: Some(t.refresh_token) };
            let _ = self.send(Method::POST, "/auth/logout", &[], Some(&body), None).await;
        }
        Ok(())
    }

    /// Any other online call, e.g. `call(Method::GET, "/orders", &[("page", "2".into())], None::<&()>)`.
    /// Renews the session once if it has expired.
    pub async fn call<B: Serialize + Sync, T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, String)],
        body: Option<&B>,
    ) -> Answer<T> {
        match self.authorized(method.clone(), path, query, body).await {
            Err(TransportError::Unauthorized) => {
                self.refresh().await?;
                self.authorized(method, path, query, body).await
            }
            r => r,
        }
    }

    fn accept(&self, s: SessionResponse) -> Answer<Me> {
        let refresh_token = s.refresh_token.ok_or_else(|| TransportError::protocol("no refresh token"))?;
        let tokens = Tokens {
            access_token: s.access_token,
            refresh_token,
            organization_id: s.me.organization.id,
            user_id: s.me.user.id,
        };
        // The old refresh token is spent, so keep the new one even if saving fails.
        *lock(&self.tokens) = Some(tokens.clone());
        self.store.save(&tokens).map_err(|message| TransportError::TokenStore { message })?;
        Ok(s.me)
    }

    async fn authorized<B: Serialize + Sync, T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, String)],
        body: Option<&B>,
    ) -> Answer<T> {
        let access = lock(&self.tokens)
            .as_ref()
            .map(|t| t.access_token.clone())
            .ok_or(TransportError::Unauthorized)?;
        let r = self.request(method, path, query, body, Some(&access)).await;
        if matches!(r, Err(TransportError::Unauthorized)) {
            *lock(&self.refused) = Some(access);
        }
        r
    }

    async fn request<B: Serialize + Sync, T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, String)],
        body: Option<&B>,
        access: Option<&str>,
    ) -> Answer<T> {
        let mut bytes = self.send(method, path, query, body, access).await?;
        if bytes.is_empty() {
            bytes = b"null".to_vec();
        }
        serde_json::from_slice(&bytes).map_err(|e| TransportError::protocol(format!("{path}: {e}")))
    }

    async fn send<B: Serialize + Sync>(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, String)],
        body: Option<&B>,
        access: Option<&str>,
    ) -> Answer<Vec<u8>> {
        let mut req = self
            .client
            .request(method, format!("{}/api/v1{path}", self.server_url))
            .header("X-Client-Type", "native");
        if !query.is_empty() {
            req = req.query(query);
        }
        if let Some(b) = body {
            req = req.json(b);
        }
        if let Some(a) = access {
            req = req.bearer_auth(a);
        }
        let offline = |e: reqwest::Error| TransportError::Offline { message: e.without_url().to_string() };
        let res = req.send().await.map_err(offline)?;
        let status = res.status();
        let bytes = res.bytes().await.map_err(offline)?;
        if status.is_success() { Ok(bytes.into()) } else { Err(failure(status, &bytes)) }
    }
}

fn failure(status: StatusCode, body: &[u8]) -> TransportError {
    if status == StatusCode::UNAUTHORIZED {
        return TransportError::Unauthorized;
    }
    let (error_code, message, fields) = match serde_json::from_slice::<ErrorBody>(body) {
        Ok(b) => (b.error.code, b.error.message, b.error.fields),
        Err(_) => (String::new(), status.to_string(), Default::default()),
    };
    let code = status.as_u16();
    if status.is_server_error() || matches!(code, 408 | 429) || error_code == "RETRY" {
        TransportError::Server { status: code, error_code, message }
    } else {
        TransportError::Rejected { status: code, error_code, message, fields }
    }
}

/// If only the answer to a refresh is lost, the token is spent, but the server accepts it again for
/// 60 seconds. All attempts together stay within that.
const REFRESH_ATTEMPTS: u32 = 3;
const REFRESH_TIMEOUT: Duration = Duration::from_secs(18);

const NO_BODY: Option<&()> = None;

#[async_trait]
impl Transport for HttpTransport {
    fn identity(&self) -> Answer<Option<Identity>> {
        let Some(t) = lock(&self.tokens).clone() else { return Ok(None) };
        Identity::new(&self.server_url, t.organization_id, t.user_id)
            .map(Some)
            .map_err(|e| TransportError::protocol(e.to_string()))
    }

    async fn push(&self, request: &PushRequest) -> Answer<PushResponse> {
        self.authorized(Method::POST, "/sync/push", &[], Some(request)).await
    }

    async fn pull(&self, cursor: Option<&str>, limit: u32) -> Answer<PullResponse> {
        let mut query = vec![("limit", limit.to_string())];
        query.extend(cursor.map(|c| ("cursor", c.to_owned())));
        // Entities added to the contract later must not stop an older app from syncing.
        let mut v: serde_json::Value = self.authorized(Method::GET, "/sync/pull", &query, NO_BODY).await?;
        if let Some(changes) = v.get_mut("changes").and_then(|c| c.as_array_mut()) {
            changes.retain(|c| c["entity"].as_str().is_none_or(|e| e.parse::<SyncEntity>().is_ok()));
        }
        PullResponse::deserialize(v).map_err(|e| TransportError::protocol(format!("/sync/pull: {e}")))
    }

    async fn stock(&self, warehouse_id: Option<Uuid>) -> Answer<Vec<StockLevel>> {
        let query: Vec<_> = warehouse_id.map(|w| ("warehouse_id", w.to_string())).into_iter().collect();
        self.authorized(Method::GET, "/sync/stock", &query, NO_BODY).await
    }

    async fn devices(&self) -> Answer<Vec<Device>> {
        self.authorized(Method::GET, "/sync/devices", &[], NO_BODY).await
    }

    async fn refresh(&self) -> Answer<Option<Me>> {
        let _one_at_a_time = self.refreshing.lock().await;
        let current = lock(&self.tokens).clone().ok_or(TransportError::Unauthorized)?;
        if lock(&self.refused).as_ref().is_some_and(|r| *r != current.access_token) {
            return Ok(None);
        }
        let body = RefreshRequest { refresh_token: Some(current.refresh_token) };
        let mut attempt = 1;
        loop {
            let ask =
                self.request::<_, SessionResponse>(Method::POST, "/auth/refresh", &[], Some(&body), None);
            let answer = tokio::time::timeout(REFRESH_TIMEOUT, ask)
                .await
                .unwrap_or_else(|_| Err(TransportError::Offline { message: "no answer in time".into() }));
            match answer {
                Err(TransportError::Offline { .. }) if attempt < REFRESH_ATTEMPTS => {
                    attempt += 1;
                    tokio::time::sleep(Duration::from_millis(500)).await;
                }
                r => return self.accept(r?).map(Some),
            }
        }
    }
}

impl HttpTransport {
    /// Registers a new till. Follow with [`crate::Store::assign_device`].
    pub async fn register_device(&self, device: &DeviceInput) -> Answer<Device> {
        self.call(Method::POST, "/sync/devices", &[], Some(device)).await
    }

    /// [`Transport::devices`], renewing the session if needed.
    pub async fn list_devices(&self) -> Answer<Vec<Device>> {
        self.call(Method::GET, "/sync/devices", &[], NO_BODY).await
    }
}
