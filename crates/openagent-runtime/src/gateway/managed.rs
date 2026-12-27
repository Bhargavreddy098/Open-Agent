//! Client for the optional, **development-only** managed model gateway backend.
//!
//! `backend/server.mjs` is treated as development-only until production
//! authentication, TLS, token expiry, revocation, tenant isolation, and quotas
//! are implemented. Activation is strictly opt-in via
//! `OPENAGENT_MANAGED_GATEWAY_URL`.

use crate::agent::build_client;
use crate::gateway::discovery::parse_models_payload;
use crate::secrets::redact_secrets;
use openagent_protocol::messages::ApiKind;
use openagent_protocol::{ModelConfig, ProviderId};
use serde::Deserialize;
use serde_json::Value;

/// Stable provider identifier for the centrally managed gateway.
pub const MANAGED_PROVIDER_ID: &str = "managed";
/// Display name shown in Settings and the model picker.
pub const MANAGED_PROVIDER_NAME: &str = "OpenAgent Managed";
/// Internal provider preset marker for the managed connection.
pub const MANAGED_PROVIDER_PRESET: &str = "Managed Gateway";
/// Default backend base URL for local development.
pub const DEFAULT_MANAGED_GATEWAY_URL: &str = "http://127.0.0.1:8787";

/// Error classification for managed gateway operations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ManagedGatewayErrorKind {
    /// The backend rejected or is missing the device session token.
    Unauthorized,
    /// The backend or its upstream Bifrost service is unavailable.
    Unavailable,
    /// The backend returned a malformed or unexpected response.
    InvalidResponse,
}

/// Secret-free managed gateway error surfaced to the UI.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManagedGatewayError {
    /// Broad failure class used to decide whether to re-enroll automatically.
    pub kind: ManagedGatewayErrorKind,
    /// Human-readable message safe to display to the user.
    pub message: String,
}

impl ManagedGatewayError {
    fn new(kind: ManagedGatewayErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: redact_secrets(&message.into()),
        }
    }
}

/// Normalizes an optional raw `OPENAGENT_MANAGED_GATEWAY_URL` value, returning
/// `None` when unset or blank so managed mode stays opt-in.
pub fn normalize_configured_managed_url(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|value| !value.is_empty())
        .map(normalize_managed_base_url)
}

/// Returns the explicitly configured managed backend URL, or `None` when
/// `OPENAGENT_MANAGED_GATEWAY_URL` is unset/empty.
pub fn configured_managed_gateway_url() -> Option<String> {
    let raw = std::env::var("OPENAGENT_MANAGED_GATEWAY_URL").ok();
    normalize_configured_managed_url(raw.as_deref())
}

/// Returns the configured managed backend base URL, normalized to end with `/v1`.
///
/// Falls back to [`DEFAULT_MANAGED_GATEWAY_URL`] only for explicit callers;
/// startup sync uses [`configured_managed_gateway_url`] so managed mode stays opt-in.
pub fn managed_gateway_base_url() -> String {
    configured_managed_gateway_url()
        .unwrap_or_else(|| normalize_managed_base_url(DEFAULT_MANAGED_GATEWAY_URL))
}

/// Normalizes a managed backend URL so OpenAI-compatible paths append cleanly.
pub fn normalize_managed_base_url(raw: &str) -> String {
    let clean = raw.trim().trim_end_matches('/');
    if clean.ends_with("/v1") {
        clean.to_owned()
    } else {
        format!("{clean}/v1")
    }
}

/// Device enrollment response returned by `POST /v1/auth/device`.
#[derive(Debug, Deserialize)]
struct DeviceEnrollment {
    token: String,
}

/// Successful catalog sync result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManagedCatalogSync {
    /// Models discovered through Bifrost.
    pub models: Vec<ModelConfig>,
    /// Whether the backend reports its upstream gateway as available.
    pub gateway_available: bool,
    /// Optional availability message when degraded.
    pub availability_message: Option<String>,
}

/// Blocking HTTP client for the managed backend.
#[derive(Clone, Debug)]
pub struct ManagedGatewayClient {
    base_url: String,
}

impl ManagedGatewayClient {
    /// Creates a client for the configured managed backend.
    pub fn new(base_url: impl Into<String>) -> Self {
        Self {
            base_url: normalize_managed_base_url(&base_url.into()),
        }
    }

    /// Creates a client using [`managed_gateway_base_url`].
    pub fn from_env() -> Self {
        Self::new(managed_gateway_base_url())
    }

    /// Returns the normalized base URL including `/v1`.
    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    /// Enrolls this desktop installation and returns a device session token.
    ///
    /// # Errors
    ///
    /// Returns a secret-free error when the backend is unreachable or rejects
    /// enrollment.
    pub fn enroll_device(&self, device_id: &str) -> Result<String, ManagedGatewayError> {
        let client = build_client(25)
            .map_err(|err| ManagedGatewayError::new(ManagedGatewayErrorKind::Unavailable, err))?;
        let url = format!("{}/auth/device", self.base_url);
        let response = client
            .post(&url)
            .json(&serde_json::json!({ "deviceId": device_id }))
            .send()
            .map_err(|err| {
                ManagedGatewayError::new(
                    ManagedGatewayErrorKind::Unavailable,
                    format!(
                        "Managed gateway is unavailable at {}. Start the backend gateway and retry. ({err})",
                        self.base_url
                    ),
                )
            })?;
        if !response.status().is_success() {
            return Err(ManagedGatewayError::new(
                ManagedGatewayErrorKind::Unavailable,
                format!(
                    "Managed gateway enrollment failed with HTTP {}.",
                    response.status()
                ),
            ));
        }
        let payload: DeviceEnrollment = response.json().map_err(|err| {
            ManagedGatewayError::new(
                ManagedGatewayErrorKind::InvalidResponse,
                format!("Managed gateway returned an invalid enrollment response: {err}"),
            )
        })?;
        if payload.token.trim().is_empty() {
            return Err(ManagedGatewayError::new(
                ManagedGatewayErrorKind::InvalidResponse,
                "Managed gateway returned an empty device token.",
            ));
        }
        Ok(payload.token)
    }

    /// Fetches the managed model catalog and gateway availability.
    ///
    /// # Errors
    ///
    /// Returns [`ManagedGatewayErrorKind::Unauthorized`] when `token` is missing
    /// or rejected, and an unavailable/invalid error for transport or payload
    /// failures.
    pub fn sync_catalog(&self, token: &str) -> Result<ManagedCatalogSync, ManagedGatewayError> {
        let client = build_client(25)
            .map_err(|err| ManagedGatewayError::new(ManagedGatewayErrorKind::Unavailable, err))?;
        let url = format!("{}/models", self.base_url);
        let response = client.get(&url).bearer_auth(token).send().map_err(|err| {
            ManagedGatewayError::new(
                ManagedGatewayErrorKind::Unavailable,
                format!(
                    "Managed model sync failed: cannot reach {} ({err}).",
                    self.base_url
                ),
            )
        })?;
        let status = response.status();
        if status.as_u16() == 401 || status.as_u16() == 403 {
            return Err(ManagedGatewayError::new(
                ManagedGatewayErrorKind::Unauthorized,
                "Managed gateway session expired.",
            ));
        }
        if !status.is_success() {
            let body = read_bounded_managed_bytes(response, 64 * 1024).map_or_else(
                |_| "[error body omitted: read failed or exceeded cap]".to_owned(),
                |b| String::from_utf8_lossy(&b).into_owned(),
            );
            return Err(ManagedGatewayError::new(
                ManagedGatewayErrorKind::Unavailable,
                managed_error_message(status.as_u16(), &body),
            ));
        }
        let body_bytes = read_bounded_managed_bytes(response, 4 * 1024 * 1024).map_err(|err| {
            ManagedGatewayError::new(
                ManagedGatewayErrorKind::InvalidResponse,
                format!("Managed model catalog read failed: {err}"),
            )
        })?;
        let payload: Value = serde_json::from_slice(&body_bytes).map_err(|err| {
            ManagedGatewayError::new(
                ManagedGatewayErrorKind::InvalidResponse,
                format!("Managed model catalog is not valid JSON: {err}"),
            )
        })?;
        let models = parse_models_payload(
            MANAGED_PROVIDER_NAME,
            &ProviderId::new(MANAGED_PROVIDER_ID),
            ApiKind::OpenAiChatCompletions,
            &self.base_url,
            &payload,
        );
        Ok(ManagedCatalogSync {
            models,
            gateway_available: true,
            availability_message: None,
        })
    }

    /// Queries backend availability for the managed gateway.
    ///
    /// # Errors
    ///
    /// Returns an error when the backend is unreachable or the token is rejected.
    pub fn health(&self, token: &str) -> Result<(bool, Option<String>), ManagedGatewayError> {
        let client = build_client(15)
            .map_err(|err| ManagedGatewayError::new(ManagedGatewayErrorKind::Unavailable, err))?;
        let response = client
            .get(format!("{}/health", self.base_url))
            .bearer_auth(token)
            .send()
            .map_err(|err| {
                ManagedGatewayError::new(
                    ManagedGatewayErrorKind::Unavailable,
                    format!("Managed gateway health check failed: {err}"),
                )
            })?;
        if response.status().as_u16() == 401 || response.status().as_u16() == 403 {
            return Err(ManagedGatewayError::new(
                ManagedGatewayErrorKind::Unauthorized,
                "Managed gateway session expired.",
            ));
        }
        if !response.status().is_success() {
            return Ok((false, Some(format!("HTTP {}", response.status()))));
        }
        let payload: Value = response.json().map_err(|err| {
            ManagedGatewayError::new(
                ManagedGatewayErrorKind::InvalidResponse,
                format!("Invalid managed health response: {err}"),
            )
        })?;
        let available = payload
            .pointer("/gateway/available")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let message = payload
            .pointer("/gateway/message")
            .and_then(Value::as_str)
            .map(str::to_owned);
        Ok((available, message))
    }

    /// Performs the full sync flow, enrolling a device token when needed.
    ///
    /// Returns the catalog plus the active token so callers can persist it in
    /// the OS keychain without re-enrolling on every launch.
    ///
    /// # Errors
    ///
    /// Returns a secret-free error when enrollment or discovery fails.
    pub fn sync_with_enrollment(
        &self,
        device_id: &str,
        existing_token: Option<&str>,
    ) -> Result<(ManagedCatalogSync, String), ManagedGatewayError> {
        if let Some(token) = existing_token.filter(|token| !token.trim().is_empty()) {
            match self.sync_catalog(token) {
                Ok(sync) => return Ok((sync, token.to_owned())),
                Err(err) if err.kind == ManagedGatewayErrorKind::Unauthorized => {}
                Err(err) => return Err(err),
            }
        }
        let token = self.enroll_device(device_id)?;
        let sync = self.sync_catalog(&token)?;
        Ok((sync, token))
    }
}

fn read_bounded_managed_bytes(
    mut resp: reqwest::blocking::Response,
    cap: u64,
) -> Result<Vec<u8>, String> {
    use std::io::Read as _;
    let mut buf = Vec::new();
    resp.by_ref()
        .take(cap.saturating_add(1))
        .read_to_end(&mut buf)
        .map_err(|e| format!("read failed: {e}"))?;
    if buf.len() as u64 > cap {
        return Err(format!("response exceeded {cap} bytes"));
    }
    Ok(buf)
}

fn managed_error_message(status: u16, body: &str) -> String {
    let parsed = serde_json::from_str::<Value>(body).ok();
    let detail = parsed
        .as_ref()
        .and_then(|value| value.pointer("/error/message"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|message| !message.is_empty())
        .map(|message| {
            let scrubbed = redact_secrets(message);
            scrubbed.chars().take(280).collect::<String>()
        });
    match detail {
        Some(detail) => detail,
        None => format!("Managed gateway returned HTTP {status}."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    fn spawn_mock(
        responses: Vec<(u16, String)>,
    ) -> Result<(String, thread::JoinHandle<()>), String> {
        let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| format!("bind mock: {e}"))?;
        let addr = listener
            .local_addr()
            .map_err(|e| format!("mock addr: {e}"))?;
        let handle = thread::spawn(move || {
            for (status, body) in responses {
                let Ok((mut stream, _)) = listener.accept() else {
                    return;
                };
                let mut buf = [0_u8; 8192];
                let _ = stream.read(&mut buf);
                let response = format!(
                    "HTTP/1.1 {status} OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(response.as_bytes());
                let _ = stream.flush();
            }
        });
        Ok((format!("http://{addr}"), handle))
    }

    #[test]
    fn sync_with_enrollment_enrolls_then_discovers_models() -> Result<(), String> {
        let (base, handle) = spawn_mock(vec![
            (200, r#"{"token":"oa_dev_test_token"}"#.to_owned()),
            (
                200,
                r#"{"data":[{"id":"openai/gpt-4o-mini","name":"GPT-4o mini","context_length":128000}]}"#
                    .to_owned(),
            ),
        ])?;
        let client = ManagedGatewayClient::new(&base);
        let (sync, token) = client
            .sync_with_enrollment("device-1", None)
            .map_err(|e| format!("managed sync: {}", e.message))?;
        handle
            .join()
            .map_err(|_| "mock server panicked".to_owned())?;
        assert_eq!(token, "oa_dev_test_token");
        assert!(sync.gateway_available);
        assert_eq!(sync.models.len(), 1);
        assert_eq!(sync.models[0].id, "openai/gpt-4o-mini");
        assert_eq!(sync.models[0].provider_id.as_str(), MANAGED_PROVIDER_ID);
        assert_eq!(sync.models[0].provider, MANAGED_PROVIDER_NAME);
        Ok(())
    }

    #[test]
    fn unauthorized_token_re_enrolls_and_reports_unavailable() -> Result<(), String> {
        let (base, handle) = spawn_mock(vec![
            (401, r#"{"error":{"message":"expired"}}"#.to_owned()),
            (200, r#"{"token":"oa_dev_fresh"}"#.to_owned()),
            (
                200,
                r#"{"data":[{"id":"anthropic/claude-sonnet-4"}]}"#.to_owned(),
            ),
        ])?;
        let client = ManagedGatewayClient::new(&base);
        let (sync, token) = client
            .sync_with_enrollment("device-2", Some("stale-token"))
            .map_err(|e| format!("re-enrolled sync: {}", e.message))?;
        handle
            .join()
            .map_err(|_| "mock server panicked".to_owned())?;
        assert_eq!(token, "oa_dev_fresh");
        assert_eq!(sync.models.len(), 1);
        assert_eq!(sync.models[0].id, "anthropic/claude-sonnet-4");

        let dead = ManagedGatewayClient::new("http://127.0.0.1:1");
        let Err(err) = dead.sync_with_enrollment("device-3", None) else {
            return Err("expected unreachable backend error".to_owned());
        };
        assert_eq!(err.kind, ManagedGatewayErrorKind::Unavailable);
        assert!(!err.message.contains("sk-bf"));
        Ok(())
    }

    #[test]
    fn normalizes_managed_base_url() {
        assert_eq!(
            normalize_managed_base_url("http://127.0.0.1:8787"),
            "http://127.0.0.1:8787/v1"
        );
        assert_eq!(
            normalize_managed_base_url("http://127.0.0.1:8787/v1/"),
            "http://127.0.0.1:8787/v1"
        );
    }

    #[test]
    fn configured_managed_url_is_opt_in_only() {
        assert_eq!(normalize_configured_managed_url(None), None);
        assert_eq!(normalize_configured_managed_url(Some("")), None);
        assert_eq!(normalize_configured_managed_url(Some("   ")), None);
        assert_eq!(
            normalize_configured_managed_url(Some("http://127.0.0.1:8787")),
            Some("http://127.0.0.1:8787/v1".to_owned())
        );
    }
}
