use serde_json::Value;
use uuid::Uuid;

use crate::{auth::Session, db::Tx, error::ApiResult};

/// Appends to the audit log in the caller's transaction. Never put secrets in `details`.
pub async fn record(
    tx: &mut Tx,
    s: &Session,
    action: &str,
    entity: &str,
    entity_id: Uuid,
    details: Value,
) -> ApiResult<()> {
    sqlx::query(
        "INSERT INTO audit_log (organization_id, user_id, action, entity, entity_id, details) VALUES ($1,$2,$3,$4,$5,$6)",
    )
    .bind(s.org_id)
    .bind(s.user_id)
    .bind(action)
    .bind(entity)
    .bind(entity_id)
    .bind(details)
    .execute(&mut **tx)
    .await?;
    Ok(())
}
