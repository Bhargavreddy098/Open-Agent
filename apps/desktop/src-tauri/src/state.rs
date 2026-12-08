use serde::{Deserialize, Serialize};

use crate::error::{TypedError, TypedErrorCode};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SidecarConnection {
    pub base_url: String,
    pub token: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SidecarLifecycleState {
    Starting,
    Running,
    Restarting,
    Stopped,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SidecarStatus {
    pub state: SidecarLifecycleState,
    pub port: Option<u16>,
    pub restart_count: u32,
    pub last_error: Option<String>,
}

impl Default for SidecarStatus {
    fn default() -> Self {
        Self {
            state: SidecarLifecycleState::Stopped,
            port: None,
            restart_count: 0,
            last_error: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ReadyHandshake {
    #[serde(rename = "type")]
    pub kind: String,
    pub host: String,
    pub port: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HealthResponse {
    pub status: String,
    pub port: u16,
    pub uptime_ms: u64,
}

/// Validates a single stdout JSON handshake line emitted by the Bun sidecar.
pub fn validate_ready_handshake(line: &str) -> Result<ReadyHandshake, TypedError> {
    let parsed: ReadyHandshake = serde_json::from_str(line.trim()).map_err(|err| {
        TypedError::new(
            TypedErrorCode::InvalidHandshake,
            format!("Invalid sidecar ready handshake JSON: {err}"),
        )
    })?;

    if parsed.kind != "ready" {
        return Err(TypedError::new(
            TypedErrorCode::InvalidHandshake,
            format!(
                "Unexpected handshake type '{}'; expected 'ready'",
                parsed.kind
            ),
        ));
    }

    if parsed.host != "127.0.0.1" {
        return Err(TypedError::new(
            TypedErrorCode::InvalidHandshake,
            format!(
                "Sidecar handshake host '{}' violates loopback-only constraint",
                parsed.host
            ),
        ));
    }

    if parsed.port == 0 {
        return Err(TypedError::new(
            TypedErrorCode::InvalidHandshake,
            "Sidecar handshake reported invalid port 0",
        ));
    }

    Ok(parsed)
}
