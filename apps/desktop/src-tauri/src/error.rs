use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TypedErrorCode {
    NotRunning,
    StartupFailed,
    HealthCheckFailed,
    RestartFailed,
    MaxRestartsExceeded,
    LockPoisoned,
    ProcessSpawnFailed,
    InvalidHandshake,
    ShutdownFailed,
    KeychainError,
    VaultStartupFailed,
    InvalidExternalUrl,
    BrowserOpenFailed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TypedError {
    pub code: TypedErrorCode,
    pub message: String,
}

impl TypedError {
    pub fn new(code: TypedErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl fmt::Display for TypedError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}: {}", self.code, self.message)
    }
}

impl std::error::Error for TypedError {}
