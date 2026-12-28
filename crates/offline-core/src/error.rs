use std::collections::BTreeMap;

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Serializes as `{"code": "...", "detail": ...}`; see [`ErrorReport`] for a form with the message.
#[derive(Debug, Clone, PartialEq, thiserror::Error, Serialize, Deserialize)]
#[serde(tag = "code", content = "detail", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Error {
    #[error("the local database cannot be opened: wrong key or damaged file (the file was not changed)")]
    WrongKey,
    #[error("this local database belongs to another server, organization or user")]
    WrongIdentity,
    #[error(
        "the local database was written by a newer app version (schema {found}, this app knows {supported})"
    )]
    SchemaTooNew { found: i64, supported: i64 },
    #[error("the local database is closed")]
    Closed,
    #[error("not ready for offline work: {0}")]
    NotReady(String),
    #[error("{entity} not found on this device")]
    NotFound { entity: String, id: Option<Uuid> },
    #[error("{field} {problem}")]
    Invalid { field: String, problem: String },
    #[error("requires permission {0}")]
    PermissionDenied(String),
    #[error("the customer is not approved")]
    CustomerNotApproved,
    #[error("tenders are {due} short and the customer has no credit for it")]
    CreditExceeded { due: Decimal, available: Decimal },
    #[error("no till is assigned to this local database")]
    DeviceNotAssigned,
    #[error("this till has been deactivated")]
    DeviceInactive,
    #[error("this till is already used by another account on this machine; register a separate one")]
    DeviceInUse,
    #[error("a different record with this id already exists")]
    DuplicateId,
    #[error("{count} records have not reached the server")]
    PendingItems { count: i64 },
    #[error("{0}")]
    InvalidState(String),
    #[error("local storage: {0}")]
    Storage(String),
    #[error(transparent)]
    Sync(#[from] TransportError),
}

impl Error {
    pub(crate) fn invalid(field: impl Into<String>, problem: impl Into<String>) -> Self {
        Self::Invalid { field: field.into(), problem: problem.into() }
    }
    pub(crate) fn not_found(entity: &str, id: impl Into<Option<Uuid>>) -> Self {
        Self::NotFound { entity: entity.into(), id: id.into() }
    }
    pub(crate) fn damaged(what: &str) -> Self {
        Self::Storage(format!("unreadable {what}"))
    }
}

impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        Self::Storage(e.to_string())
    }
}
impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Self::Storage(e.to_string())
    }
}
impl From<serde_json::Error> for Error {
    fn from(e: serde_json::Error) -> Self {
        Self::Storage(format!("unreadable record: {e}"))
    }
}
impl From<businessos_domain::gst::TaxError> for Error {
    fn from(e: businessos_domain::gst::TaxError) -> Self {
        Self::invalid("items", e.to_string())
    }
}

/// What went wrong between this device and the server.
#[derive(Debug, Clone, PartialEq, thiserror::Error, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TransportError {
    /// No usable answer. The request may or may not have been processed.
    #[error("server not reachable: {message}")]
    Offline { message: String },
    #[error("sign in again")]
    Unauthorized,
    /// 5xx, 429 or 409 RETRY: the same request may succeed later.
    #[error("server error {status}: {message}")]
    Server { status: u16, error_code: String, message: String },
    #[error("refused by the server ({error_code}): {message}")]
    Rejected { status: u16, error_code: String, message: String, fields: BTreeMap<String, String> },
    #[error("unexpected answer from the server: {message}")]
    Protocol { message: String },
    #[error("sign-in could not be saved: {message}")]
    TokenStore { message: String },
}

impl TransportError {
    pub(crate) fn protocol(message: impl Into<String>) -> Self {
        Self::Protocol { message: message.into() }
    }
}

/// [`Error`] plus its readable message, for handing to a UI.
#[derive(Debug, Clone, Serialize)]
pub struct ErrorReport {
    #[serde(flatten)]
    pub error: Error,
    pub message: String,
}
impl From<Error> for ErrorReport {
    fn from(error: Error) -> Self {
        Self { message: error.to_string(), error }
    }
}
