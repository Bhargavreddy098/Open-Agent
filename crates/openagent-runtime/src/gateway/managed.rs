//! Client for the optional, **development-only** managed model gateway backend.
//!
//! `backend/server.mjs` is treated as development-only until production
//! authentication, TLS, token expiry, revocation, tenant isolation, and quotas
//! are implemented. Activation is strictly opt-in via
//! `OPENAGENT_MANAGED_GATEWAY_URL`.

use crate::agent::{build_client, parse_endpoint_url};
use crate::gateway::discovery::{parse_models_payload, readiness_endpoint};
use crate::gateway::handle::CancelHandle;
use crate::secrets::redact_secrets;
use openagent_protocol::messages::ApiKind;
use openagent_protocol::{ModelConfig, ProviderId, ProviderSourceKind};
use serde::Deserialize;
use serde_json::Value;
use std::future::{Future, poll_fn};
use std::pin::pin;
use std::task::Poll;
use std::time::Duration;

const MAX_MANAGED_CONTROL_BODY_BYTES: u64 = 64 * 1024;

fn validate_managed_origin(base_url: &str, target_url: &str) -> Result<(), ManagedGatewayError> {
    let base = parse_endpoint_url(base_url)
        .map_err(|err| ManagedGatewayError::new(ManagedGatewayErrorKind::InvalidResponse, err))?;
    let target = parse_endpoint_url(target_url)
        .map_err(|err| ManagedGatewayError::new(ManagedGatewayErrorKind::InvalidResponse, err))?;
    if base.origin() != target.origin() {
        return Err(ManagedGatewayError::new(
            ManagedGatewayErrorKind::InvalidResponse,
            "Managed gateway target URL origin does not match configured base URL.",
        ));
    }
    Ok(())
}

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
        validate_managed_origin(&self.base_url, &url)?;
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
        if response.status().is_redirection() {
            return Err(ManagedGatewayError::new(
                ManagedGatewayErrorKind::InvalidResponse,
                format!(
                    "Managed gateway enrollment rejected redirect HTTP {}.",
                    response.status()
                ),
            ));
        }
        if !response.status().is_success() {
            return Err(ManagedGatewayError::new(
                ManagedGatewayErrorKind::Unavailable,
                format!(
                    "Managed gateway enrollment failed with HTTP {}.",
                    response.status()
                ),
            ));
        }
        let body_bytes = read_bounded_managed_bytes(response, MAX_MANAGED_CONTROL_BODY_BYTES)
            .map_err(|err| {
                ManagedGatewayError::new(
                    ManagedGatewayErrorKind::InvalidResponse,
                    format!("Managed gateway enrollment response read failed: {err}"),
                )
            })?;
        let payload: DeviceEnrollment = serde_json::from_slice(&body_bytes).map_err(|err| {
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
        validate_managed_origin(&self.base_url, &url)?;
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
        if status.is_redirection() {
            return Err(ManagedGatewayError::new(
                ManagedGatewayErrorKind::InvalidResponse,
                format!("Managed model sync rejected redirect HTTP {status}."),
            ));
        }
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
        let health_url = readiness_endpoint(ProviderSourceKind::ManagedBackend, &self.base_url)
            .map_err(|err| {
                ManagedGatewayError::new(ManagedGatewayErrorKind::InvalidResponse, err.to_string())
            })?;
        validate_managed_origin(&self.base_url, &health_url)?;
        let client = build_client(15)
            .map_err(|err| ManagedGatewayError::new(ManagedGatewayErrorKind::Unavailable, err))?;
        let response = client
            .get(&health_url)
            .bearer_auth(token)
            .send()
            .map_err(|err| {
                ManagedGatewayError::new(
                    ManagedGatewayErrorKind::Unavailable,
                    format!("Managed gateway health check failed: {err}"),
                )
            })?;
        if response.status().is_redirection() {
            return Err(ManagedGatewayError::new(
                ManagedGatewayErrorKind::InvalidResponse,
                format!(
                    "Managed gateway health check rejected redirect HTTP {}.",
                    response.status()
                ),
            ));
        }
        if response.status().as_u16() == 401 || response.status().as_u16() == 403 {
            return Err(ManagedGatewayError::new(
                ManagedGatewayErrorKind::Unauthorized,
                "Managed gateway session expired.",
            ));
        }
        if !response.status().is_success() {
            return Ok((false, Some(format!("HTTP {}", response.status()))));
        }
        let body_bytes = read_bounded_managed_bytes(response, MAX_MANAGED_CONTROL_BODY_BYTES)
            .map_err(|err| {
                ManagedGatewayError::new(
                    ManagedGatewayErrorKind::InvalidResponse,
                    format!("Managed health response read failed: {err}"),
                )
            })?;
        let payload: Value = serde_json::from_slice(&body_bytes).map_err(|err| {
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

    /// Cancellable variant of [`Self::sync_with_enrollment`] that aborts in-flight
    /// connects, requests, and streaming body reads immediately when `cancel` fires.
    ///
    /// # Errors
    ///
    /// Returns a secret-free error when cancelled, unreachable, or invalid.
    pub fn sync_with_enrollment_cancellable(
        &self,
        device_id: &str,
        existing_token: Option<&str>,
        cancel: &CancelHandle,
    ) -> Result<(ManagedCatalogSync, String), ManagedGatewayError> {
        if cancel.is_cancelled() {
            return Err(managed_cancelled_error());
        }
        let client = build_async_managed_client(25)?;
        run_cancellable(cancel, async {
            if let Some(token) = existing_token.filter(|t| !t.trim().is_empty()) {
                match self.sync_catalog_async(&client, token, cancel).await {
                    Ok(sync) => return Ok((sync, token.to_owned())),
                    Err(err) if err.kind == ManagedGatewayErrorKind::Unauthorized => {}
                    Err(err) => return Err(err),
                }
            }
            let token = self.enroll_device_async(&client, device_id, cancel).await?;
            let sync = self.sync_catalog_async(&client, &token, cancel).await?;
            Ok((sync, token))
        })
    }

    async fn enroll_device_async(
        &self,
        client: &reqwest::Client,
        device_id: &str,
        cancel: &CancelHandle,
    ) -> Result<String, ManagedGatewayError> {
        let url = format!("{}/auth/device", self.base_url);
        validate_managed_origin(&self.base_url, &url)?;
        let resp = race_managed_cancel(
            cancel,
            client
                .post(&url)
                .json(&serde_json::json!({ "deviceId": device_id }))
                .send(),
        )
        .await?
        .map_err(|err| {
            ManagedGatewayError::new(
                ManagedGatewayErrorKind::Unavailable,
                format!(
                    "Managed gateway is unavailable at {}. Start the backend gateway and retry. ({err})",
                    self.base_url
                ),
            )
        })?;
        if resp.status().is_redirection() {
            return Err(ManagedGatewayError::new(
                ManagedGatewayErrorKind::InvalidResponse,
                format!(
                    "Managed gateway enrollment rejected redirect HTTP {}.",
                    resp.status()
                ),
            ));
        }
        if !resp.status().is_success() {
            return Err(ManagedGatewayError::new(
                ManagedGatewayErrorKind::Unavailable,
                format!(
                    "Managed gateway enrollment failed with HTTP {}.",
                    resp.status()
                ),
            ));
        }
        let body_bytes =
            read_bounded_managed_bytes_async(resp, MAX_MANAGED_CONTROL_BODY_BYTES, cancel)
                .await
                .map_err(|err| {
                    if err.kind == ManagedGatewayErrorKind::Unavailable && cancel.is_cancelled() {
                        err
                    } else {
                        ManagedGatewayError::new(
                            ManagedGatewayErrorKind::InvalidResponse,
                            format!(
                                "Managed gateway enrollment response read failed: {}",
                                err.message
                            ),
                        )
                    }
                })?;
        parse_enrollment_token(&body_bytes)
    }

    async fn sync_catalog_async(
        &self,
        client: &reqwest::Client,
        token: &str,
        cancel: &CancelHandle,
    ) -> Result<ManagedCatalogSync, ManagedGatewayError> {
        let url = format!("{}/models", self.base_url);
        validate_managed_origin(&self.base_url, &url)?;
        let resp = race_managed_cancel(cancel, client.get(&url).bearer_auth(token).send())
            .await?
            .map_err(|err| {
                ManagedGatewayError::new(
                    ManagedGatewayErrorKind::Unavailable,
                    format!(
                        "Managed model sync failed: cannot reach {} ({err}).",
                        self.base_url
                    ),
                )
            })?;
        let status = resp.status();
        if status.is_redirection() {
            return Err(ManagedGatewayError::new(
                ManagedGatewayErrorKind::InvalidResponse,
                format!("Managed model sync rejected redirect HTTP {status}."),
            ));
        }
        if status.as_u16() == 401 || status.as_u16() == 403 {
            return Err(ManagedGatewayError::new(
                ManagedGatewayErrorKind::Unauthorized,
                "Managed gateway session expired.",
            ));
        }
        if !status.is_success() {
            let body = read_bounded_managed_bytes_async(resp, 64 * 1024, cancel)
                .await
                .map_or_else(
                    |_| "[error body omitted: read failed or exceeded cap]".to_owned(),
                    |b| String::from_utf8_lossy(&b).into_owned(),
                );
            return Err(ManagedGatewayError::new(
                ManagedGatewayErrorKind::Unavailable,
                managed_error_message(status.as_u16(), &body),
            ));
        }
        let body_bytes = read_bounded_managed_bytes_async(resp, 4 * 1024 * 1024, cancel)
            .await
            .map_err(|err| {
                if cancel.is_cancelled() {
                    err
                } else {
                    ManagedGatewayError::new(
                        ManagedGatewayErrorKind::InvalidResponse,
                        format!("Managed model catalog read failed: {}", err.message),
                    )
                }
            })?;
        parse_catalog_response(&self.base_url, &body_bytes)
    }
}

fn managed_cancelled_error() -> ManagedGatewayError {
    ManagedGatewayError::new(
        ManagedGatewayErrorKind::Unavailable,
        "Managed catalog sync cancelled.",
    )
}

fn build_async_managed_client(timeout_secs: u64) -> Result<reqwest::Client, ManagedGatewayError> {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(timeout_secs))
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .build()
        .map_err(|e| {
            ManagedGatewayError::new(
                ManagedGatewayErrorKind::Unavailable,
                format!("HTTP client error: {e}"),
            )
        })
}

fn run_cancellable<F, T>(cancel: &CancelHandle, fut: F) -> Result<T, ManagedGatewayError>
where
    F: Future<Output = Result<T, ManagedGatewayError>>,
{
    if cancel.is_cancelled() {
        return Err(managed_cancelled_error());
    }
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .enable_time()
        .build()
        .map_err(|err| {
            ManagedGatewayError::new(
                ManagedGatewayErrorKind::Unavailable,
                format!("Failed to initialize async managed sync runtime: {err}"),
            )
        })?;
    rt.block_on(async { race_managed_cancel(cancel, fut).await? })
}

async fn race_managed_cancel<F, T>(cancel: &CancelHandle, fut: F) -> Result<T, ManagedGatewayError>
where
    F: Future<Output = T>,
{
    let token = cancel.token();
    if token.is_cancelled() {
        return Err(managed_cancelled_error());
    }
    let mut fut = pin!(fut);
    let mut cancelled = pin!(token.cancelled());
    poll_fn(|cx| {
        if cancelled.as_mut().poll(cx).is_ready() {
            return Poll::Ready(Err(managed_cancelled_error()));
        }
        match fut.as_mut().poll(cx) {
            Poll::Ready(out) => Poll::Ready(Ok(out)),
            Poll::Pending => Poll::Pending,
        }
    })
    .await
}

async fn read_bounded_managed_bytes_async(
    mut resp: reqwest::Response,
    cap: u64,
    cancel: &CancelHandle,
) -> Result<Vec<u8>, ManagedGatewayError> {
    if resp.content_length().is_some_and(|len| len > cap) {
        return Err(ManagedGatewayError::new(
            ManagedGatewayErrorKind::InvalidResponse,
            format!("response exceeded {cap} bytes"),
        ));
    }
    let mut buf = Vec::new();
    while let Some(chunk) = race_managed_cancel(cancel, resp.chunk())
        .await?
        .map_err(|e| {
            ManagedGatewayError::new(
                ManagedGatewayErrorKind::InvalidResponse,
                format!("read failed: {e}"),
            )
        })?
    {
        if (buf.len() as u64).saturating_add(chunk.len() as u64) > cap {
            return Err(ManagedGatewayError::new(
                ManagedGatewayErrorKind::InvalidResponse,
                format!("response exceeded {cap} bytes"),
            ));
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf)
}

fn parse_enrollment_token(body_bytes: &[u8]) -> Result<String, ManagedGatewayError> {
    let payload: DeviceEnrollment = serde_json::from_slice(body_bytes).map_err(|err| {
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

fn parse_catalog_response(
    base_url: &str,
    body_bytes: &[u8],
) -> Result<ManagedCatalogSync, ManagedGatewayError> {
    let payload: Value = serde_json::from_slice(body_bytes).map_err(|err| {
        ManagedGatewayError::new(
            ManagedGatewayErrorKind::InvalidResponse,
            format!("Managed model catalog is not valid JSON: {err}"),
        )
    })?;
    let models = parse_models_payload(
        MANAGED_PROVIDER_NAME,
        &ProviderId::new(MANAGED_PROVIDER_ID),
        ApiKind::OpenAiChatCompletions,
        base_url,
        &payload,
    );
    Ok(ManagedCatalogSync {
        models,
        gateway_available: true,
        availability_message: None,
    })
}

fn read_bounded_managed_bytes(
    mut resp: reqwest::blocking::Response,
    cap: u64,
) -> Result<Vec<u8>, String> {
    use std::io::Read as _;
    if resp.content_length().is_some_and(|len| len > cap) {
        return Err(format!("response exceeded {cap} bytes"));
    }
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
#[path = "managed_tests.rs"]
mod tests;
