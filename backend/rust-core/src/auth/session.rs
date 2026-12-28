use axum::{extract::FromRequestParts, http::header, http::request::Parts};
use businessos_contracts::permissions::grants;
use uuid::Uuid;

use super::tokens;
use crate::{
    AppState,
    db::Tx,
    error::{ApiError, ApiResult},
};

/// The authenticated caller. Role and active flag are read on every request, so revoking
/// access takes effect immediately rather than when the token expires.
#[derive(Debug, Clone)]
pub struct Session {
    pub org_id: Uuid,
    pub user_id: Uuid,
    pub territory_id: Option<Uuid>,
    pub permissions: Vec<String>,
}

impl Session {
    pub fn can(&self, permission: &str) -> bool {
        grants(&self.permissions, permission)
    }

    pub fn require(&self, permission: &str) -> ApiResult<()> {
        if self.can(permission) { Ok(()) } else { Err(ApiError::forbidden(permission)) }
    }

    /// Transaction limited to the caller's organization.
    pub async fn tx(&self, state: &AppState) -> ApiResult<Tx> {
        state.db.tenant(self.org_id).await
    }
}

impl FromRequestParts<AppState> for Session {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> ApiResult<Self> {
        let token = parts
            .headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .ok_or(ApiError::Unauthorized)?;
        let claims = tokens::verify_access(&state.config.jwt_secret, token)?;
        let mut tx = state.db.tenant(claims.org).await?;
        let row: Option<(Option<Uuid>, Vec<String>)> = sqlx::query_as(
            "SELECT u.territory_id, r.permissions FROM users u
             JOIN roles r ON r.organization_id = u.organization_id AND r.id = u.role_id
             WHERE u.id = $1 AND u.is_active",
        )
        .bind(claims.sub)
        .fetch_optional(&mut *tx)
        .await?;
        let (territory_id, permissions) = row.ok_or(ApiError::Unauthorized)?;
        Ok(Self { org_id: claims.org, user_id: claims.sub, territory_id, permissions })
    }
}
