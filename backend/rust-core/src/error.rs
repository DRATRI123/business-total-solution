use std::collections::BTreeMap;

use axum::{
    extract::rejection::{JsonRejection, PathRejection, QueryRejection},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use businessos_contracts::common::{ErrorBody, ErrorDetail};

pub type ApiResult<T> = Result<T, ApiError>;

#[derive(Debug, thiserror::Error)]
pub enum ApiError {
    #[error("{message}")]
    Validation { message: String, fields: BTreeMap<String, String> },
    #[error("authentication required")]
    Unauthorized,
    #[error("{message}")]
    Forbidden { message: String },
    #[error("{0} not found")]
    NotFound(&'static str),
    /// A business rule refused the operation in the current state.
    #[error("{message}")]
    Conflict { code: &'static str, message: String },
    #[error("too many attempts, try again later")]
    RateLimited,
    #[error(transparent)]
    Internal(#[from] anyhow::Error),
}

impl ApiError {
    pub fn invalid(message: impl Into<String>) -> Self {
        Self::Validation { message: message.into(), fields: BTreeMap::new() }
    }
    pub fn field(field: impl Into<String>, problem: impl Into<String>) -> Self {
        let (field, problem) = (field.into(), problem.into());
        Self::Validation { message: format!("{field}: {problem}"), fields: [(field, problem)].into() }
    }
    pub fn conflict(code: &'static str, message: impl Into<String>) -> Self {
        Self::Conflict { code, message: message.into() }
    }
    pub fn forbidden(permission: &str) -> Self {
        Self::Forbidden { message: format!("requires permission {permission}") }
    }

    pub fn status(&self) -> StatusCode {
        match self {
            Self::Validation { .. } => StatusCode::UNPROCESSABLE_ENTITY,
            Self::Unauthorized => StatusCode::UNAUTHORIZED,
            Self::Forbidden { .. } => StatusCode::FORBIDDEN,
            Self::NotFound(_) => StatusCode::NOT_FOUND,
            Self::Conflict { .. } => StatusCode::CONFLICT,
            Self::RateLimited => StatusCode::TOO_MANY_REQUESTS,
            Self::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }

    pub fn code(&self) -> &'static str {
        match self {
            Self::Validation { .. } => "VALIDATION_FAILED",
            Self::Unauthorized => "UNAUTHORIZED",
            Self::Forbidden { .. } => "FORBIDDEN",
            Self::NotFound(_) => "NOT_FOUND",
            Self::Conflict { code, .. } => code,
            Self::RateLimited => "RATE_LIMITED",
            Self::Internal(_) => "INTERNAL",
        }
    }

    /// True when retrying the identical request may succeed (sync must not record a verdict).
    pub fn is_transient(&self) -> bool {
        matches!(self, Self::Internal(_) | Self::RateLimited | Self::Conflict { code: "RETRY", .. })
    }

    pub fn detail(&self) -> ErrorDetail {
        let (message, fields) = match self {
            Self::Internal(_) => ("internal error".to_owned(), BTreeMap::new()),
            Self::Validation { message, fields } => (message.clone(), fields.clone()),
            other => (other.to_string(), BTreeMap::new()),
        };
        ErrorDetail { code: self.code().into(), message, fields }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        if let Self::Internal(e) = &self {
            tracing::error!(error = ?e, "request failed");
        }
        (self.status(), axum::Json(ErrorBody { error: self.detail() })).into_response()
    }
}

impl From<sqlx::Error> for ApiError {
    fn from(e: sqlx::Error) -> Self {
        let Some(db) = e.as_database_error() else { return Self::Internal(e.into()) };
        let constraint = db.constraint().unwrap_or("").to_owned();
        match db.code().as_deref() {
            Some("23505") => Self::conflict("DUPLICATE", format!("already exists ({constraint})")),
            Some("23503") => {
                Self::invalid(format!("refers to a record that does not exist or is in use ({constraint})"))
            }
            Some("23514") => Self::invalid(format!("violates {constraint}")),
            Some("22003") => Self::invalid("a number is out of range"),
            Some("22008") => Self::invalid("a date is out of range"),
            Some("22021" | "22P05") => Self::invalid("text contains an unsupported character"),
            // serialization failure, deadlock, lock timeout
            Some("40001" | "40P01" | "55P03") => Self::conflict("RETRY", "busy, please retry"),
            _ => Self::Internal(e.into()),
        }
    }
}

impl From<JsonRejection> for ApiError {
    fn from(r: JsonRejection) -> Self {
        Self::invalid(r.body_text())
    }
}
impl From<QueryRejection> for ApiError {
    fn from(r: QueryRejection) -> Self {
        Self::invalid(r.body_text())
    }
}
impl From<PathRejection> for ApiError {
    fn from(r: PathRejection) -> Self {
        Self::invalid(r.body_text())
    }
}
impl From<businessos_domain::gst::TaxError> for ApiError {
    fn from(e: businessos_domain::gst::TaxError) -> Self {
        Self::invalid(e.to_string())
    }
}
