use sqlx::{
    PgPool, Postgres, Transaction,
    postgres::{PgConnectOptions, PgPoolOptions},
};
use uuid::Uuid;

use crate::error::ApiResult;

pub type Tx = Transaction<'static, Postgres>;

pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("../../database/migrations");

#[derive(Clone)]
pub struct Db(PgPool);

impl Db {
    pub fn new(pool: PgPool) -> Self {
        Self(pool)
    }

    pub async fn connect(url: &str, max: u32) -> anyhow::Result<Self> {
        // A cached generic plan cannot drop our optional filters ("$1 IS NULL OR ..."), which makes lists several times slower.
        let options = url.parse::<PgConnectOptions>()?.options([("plan_cache_mode", "force_custom_plan")]);
        Ok(Self(PgPoolOptions::new().max_connections(max).connect_with(options).await?))
    }

    pub fn pool(&self) -> &PgPool {
        &self.0
    }

    /// Row level security is the last line of tenant isolation and superusers bypass it.
    pub async fn ensure_rls_applies(&self) -> anyhow::Result<()> {
        let bypass: bool =
            sqlx::query_scalar("SELECT rolsuper OR rolbypassrls FROM pg_roles WHERE rolname = current_user")
                .fetch_one(&self.0)
                .await?;
        anyhow::ensure!(!bypass, "the database role bypasses row level security; use a plain role");
        Ok(())
    }

    /// The only way to touch tenant data: every query inside sees just this organization.
    pub async fn tenant(&self, org: Uuid) -> ApiResult<Tx> {
        let mut tx = self.0.begin().await?;
        sqlx::query(
            "SELECT set_config('app.org_id', $1, true), set_config('lock_timeout', '10s', true),
                    set_config('statement_timeout', '60s', true)",
        )
        .bind(org.to_string())
        .execute(&mut *tx)
        .await?;
        Ok(tx)
    }

    /// Sees users, refresh tokens and organizations of all tenants. For the auth module only.
    pub(crate) async fn auth_scope(&self) -> ApiResult<Tx> {
        let mut tx = self.0.begin().await?;
        sqlx::query("SELECT set_config('app.auth_scope', 'on', true)").execute(&mut *tx).await?;
        Ok(tx)
    }
}
