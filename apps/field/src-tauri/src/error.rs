use businessos_offline_core::{Error, ErrorReport, TransportError};
use serde::Serialize;

pub type Result<T, E = Failure> = std::result::Result<T, E>;

/// Reaches the UI as `{code, message, detail?}`.
#[derive(Debug, Serialize)]
#[serde(untagged)]
pub enum Failure {
    Core(ErrorReport),
    App { code: &'static str, message: String },
}

impl Failure {
    pub fn app(code: &'static str, message: impl Into<String>) -> Self {
        Self::App { code, message: message.into() }
    }
    pub fn keystore(reason: impl std::fmt::Display) -> Self {
        Self::app(
            "KEYSTORE_UNAVAILABLE",
            format!(
                "The system key store cannot be used ({reason}). BusinessOS keeps its passwords only there. \
                 On Linux, install and unlock GNOME Keyring or KWallet, then try again."
            ),
        )
    }
    pub fn invalid(field: &str, problem: &str) -> Self {
        Error::Invalid { field: field.into(), problem: problem.into() }.into()
    }
    #[cfg(test)]
    pub fn code(&self) -> String {
        serde_json::to_value(self).unwrap()["code"].as_str().unwrap().to_owned()
    }
}
impl From<Error> for Failure {
    fn from(e: Error) -> Self {
        match e {
            Error::Sync(TransportError::TokenStore { message }) => Self::keystore(message),
            e => Self::Core(e.into()),
        }
    }
}
impl From<TransportError> for Failure {
    fn from(e: TransportError) -> Self {
        Error::from(e).into()
    }
}
impl From<std::io::Error> for Failure {
    fn from(e: std::io::Error) -> Self {
        Error::from(e).into()
    }
}
