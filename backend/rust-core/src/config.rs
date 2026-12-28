use anyhow::{Context, ensure};

#[derive(Clone, Debug)]
pub struct Config {
    pub database_url: String,
    pub bind: String,
    pub jwt_secret: String,
    /// Browser origins allowed to call the API with credentials.
    pub allowed_origins: Vec<String>,
    /// Set the `Secure` flag on the refresh cookie. Only disable for plain-http development.
    pub secure_cookies: bool,
    pub allow_signup: bool,
    /// Take the client IP from X-Forwarded-For. Only enable behind a proxy that overwrites it.
    pub trust_proxy: bool,
    pub db_max_connections: u32,
}

impl Config {
    pub fn from_env() -> anyhow::Result<Self> {
        let var = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        let flag = |k: &str, default: bool| match var(k).as_deref() {
            None => Ok(default),
            Some("true" | "1") => Ok(true),
            Some("false" | "0") => Ok(false),
            Some(v) => anyhow::bail!("{k} must be true or false, got {v:?}"),
        };
        let jwt_secret = var("JWT_SECRET").context("JWT_SECRET is required (openssl rand -hex 32)")?;
        ensure!(jwt_secret.len() >= 32, "JWT_SECRET must be at least 32 characters");
        Ok(Self {
            database_url: var("DATABASE_URL").context("DATABASE_URL is required")?,
            bind: var("BIND_ADDR").unwrap_or_else(|| "127.0.0.1:8080".into()),
            jwt_secret,
            allowed_origins: var("ALLOWED_ORIGINS")
                .map(|v| v.split(',').map(|s| s.trim().to_owned()).collect())
                .unwrap_or_default(),
            secure_cookies: flag("SECURE_COOKIES", true)?,
            allow_signup: flag("ALLOW_SIGNUP", false)?,
            trust_proxy: flag("TRUST_PROXY", false)?,
            db_max_connections: var("DB_MAX_CONNECTIONS").map_or(Ok(10), |v| v.parse())?,
        })
    }
}
