//! Authenticated loopback HTTP/SSE transport for the Bun sidecar.
//!
//! One module owns every request the native shell makes to the sidecar: it
//! resolves the current connection, attaches the bearer token, retries a stale
//! `401` once, and parses the response into typed contracts. Feature views
//! never see raw HTTP.
//!
//! The connection provider is injected so the transport never reaches into the
//! supervisor or the vault directly, and so tests can drive it against a
//! local listener without spawning a child process.

pub mod sse;
pub mod stream;

use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

pub use crate::contracts::ConnectionProvider;
use crate::contracts::{
    AgentRunCancelResult, ApprovalChoice, ApprovalRecord, ConnectionInput, DiscoveredModelCatalog,
    ExtractedDocument, ProviderCatalogEntry, ProviderCatalogResponse, ProviderConnection,
    ProviderConnectionsResponse, RotateKeyInput, SidecarConnection, SidecarErrorResponse,
    TypedError, TypedErrorCode, WebCapabilityStatus, sanitize_detail,
};

/// Ceiling for one read request/response round trip.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

/// Ceiling for write/discovery operations that wait on upstream model fetching.
const WRITE_TIMEOUT: Duration = Duration::from_secs(90);

/// Ceiling for reading a JSON body after the status line.
const MAX_BODY_BYTES: usize = 4 * 1024 * 1024;

/// Failure while talking to the sidecar, with a stable code for the UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransportError {
    pub code: TransportErrorCode,
    pub status: Option<u16>,
    pub message: String,
}

/// Machine-readable transport failure category.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransportErrorCode {
    /// No sidecar connection is available right now.
    NotRunning,
    /// The request could not be sent or the connection dropped.
    Network,
    /// The sidecar answered with a non-2xx status.
    Http,
    /// The answer was not the JSON shape the contract requires.
    InvalidPayload,
    /// The request exceeded its deadline.
    Timeout,
    /// A write was sent but the result was never confirmed; reload before retrying.
    UnknownOutcome,
}

impl TransportError {
    fn new(code: TransportErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            status: None,
            message: sanitize_detail(&message.into()),
        }
    }

    fn http(status: u16, message: impl Into<String>) -> Self {
        Self {
            code: TransportErrorCode::Http,
            status: Some(status),
            message: sanitize_detail(&message.into()),
        }
    }
}

impl std::fmt::Display for TransportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}: {}", self.code, self.message)
    }
}

impl std::error::Error for TransportError {}

/// A parsed HTTP response: status plus the raw body bytes.
struct RawResponse {
    status: u16,
    body: Vec<u8>,
}

/// Sends one authenticated `GET` and parses the JSON body into `T`.
///
/// A `401` on a read is retried exactly once against a freshly resolved
/// connection, because a restarted sidecar issues a new session token.
pub async fn get_json<T: serde::de::DeserializeOwned>(
    provider: &dyn ConnectionProvider,
    path: &str,
) -> Result<T, TransportError> {
    let response = send_authenticated(provider, "GET", path, None).await?;
    parse_json_body(&response)
}

/// Sends one authenticated write and parses the JSON body into `T`.
///
/// A write is never replayed: if the outcome is unknown (the connection dropped
/// after the request was sent), the caller is told to reload before retrying,
/// because a duplicate connect/rotate/disconnect is not safe to guess at.
pub async fn send_write<T: serde::de::DeserializeOwned>(
    provider: &dyn ConnectionProvider,
    method: &str,
    path: &str,
    body: Option<&str>,
) -> Result<T, TransportError> {
    let connection = provider
        .current_connection()
        .map_err(|error| TransportError::new(TransportErrorCode::NotRunning, error.message))?;

    let response = send_once(&connection, method, path, body, WRITE_TIMEOUT)
        .await
        .map_err(|error| {
        if error.code == TransportErrorCode::Network {
            TransportError::new(
                TransportErrorCode::UnknownOutcome,
                "The connection dropped before the result was confirmed. Reload providers before retrying.",
            )
        } else {
            error
        }
    })?;

    parse_json_body(&response)
}

/// Sends one authenticated `GET` and returns the parsed body, retrying a stale
/// `401` once. Shared by every read route.
async fn send_authenticated(
    provider: &dyn ConnectionProvider,
    method: &str,
    path: &str,
    body: Option<&str>,
) -> Result<RawResponse, TransportError> {
    let connection = provider
        .current_connection()
        .map_err(|error| TransportError::new(TransportErrorCode::NotRunning, error.message))?;

    let first = send_once(&connection, method, path, body, REQUEST_TIMEOUT).await?;
    if first.status != 401 {
        return Ok(first);
    }

    // The token may be stale after a sidecar restart; resolve it again once.
    let refreshed = provider
        .current_connection()
        .map_err(|error| TransportError::new(TransportErrorCode::NotRunning, error.message))?;
    if refreshed.token == connection.token && refreshed.base_url == connection.base_url {
        return Ok(first);
    }

    send_once(&refreshed, method, path, body, REQUEST_TIMEOUT).await
}

/// Performs one HTTP/1.1 request over loopback TCP and reads the full response.
async fn send_once(
    connection: &SidecarConnection,
    method: &str,
    path: &str,
    body: Option<&str>,
    timeout: Duration,
) -> Result<RawResponse, TransportError> {
    let address = connection
        .base_url
        .strip_prefix("http://")
        .ok_or_else(|| {
            TransportError::new(
                TransportErrorCode::Network,
                "Sidecar base URL must use http:// on loopback",
            )
        })?
        .to_owned();

    let mut request = format!(
        "{method} {path} HTTP/1.1\r\nHost: {address}\r\nAuthorization: Bearer {}\r\nConnection: close\r\n",
        connection.token
    );
    if let Some(payload) = body {
        request.push_str("Content-Type: application/json\r\n");
        request.push_str(&format!("Content-Length: {}\r\n", payload.len()));
    }
    request.push_str("\r\n");
    if let Some(payload) = body {
        request.push_str(payload);
    }

    let raw = tokio::time::timeout(timeout, async {
        let mut stream = TcpStream::connect(&address).await.map_err(|error| {
            TransportError::new(
                TransportErrorCode::Network,
                format!("Failed to connect to the sidecar at {address}: {error}"),
            )
        })?;

        stream
            .write_all(request.as_bytes())
            .await
            .map_err(|error| {
                TransportError::new(
                    TransportErrorCode::Network,
                    format!("Failed to send the sidecar request: {error}"),
                )
            })?;

        let mut buffer = Vec::with_capacity(2048);
        stream.read_to_end(&mut buffer).await.map_err(|error| {
            TransportError::new(
                TransportErrorCode::Network,
                format!("Failed to read the sidecar response: {error}"),
            )
        })?;
        Ok::<Vec<u8>, TransportError>(buffer)
    })
    .await
    .map_err(|_| {
        TransportError::new(
            TransportErrorCode::Timeout,
            "Timed out waiting for the sidecar response",
        )
    })??;

    if raw.len() > MAX_BODY_BYTES {
        return Err(TransportError::new(
            TransportErrorCode::InvalidPayload,
            "Sidecar response exceeded the maximum accepted size",
        ));
    }

    parse_http_response(&raw)
}

/// Splits an HTTP/1.1 response into status code and body bytes.
fn parse_http_response(raw: &[u8]) -> Result<RawResponse, TransportError> {
    let split = raw
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .ok_or_else(|| {
            TransportError::new(
                TransportErrorCode::InvalidPayload,
                "Malformed HTTP response from the sidecar",
            )
        })?;

    let head = std::str::from_utf8(&raw[..split]).map_err(|error| {
        TransportError::new(
            TransportErrorCode::InvalidPayload,
            format!("Non-UTF8 HTTP response head: {error}"),
        )
    })?;

    let status_line = head.lines().next().unwrap_or_default();
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|value| value.parse::<u16>().ok())
        .ok_or_else(|| {
            TransportError::new(
                TransportErrorCode::InvalidPayload,
                format!("Malformed HTTP status line: {status_line}"),
            )
        })?;

    Ok(RawResponse {
        status,
        body: raw[split + 4..].to_vec(),
    })
}

/// Parses a JSON body into `T`, mapping a non-2xx status to a typed error.
fn parse_json_body<T: serde::de::DeserializeOwned>(
    response: &RawResponse,
) -> Result<T, TransportError> {
    if !(200..300).contains(&response.status) {
        return Err(http_error_from_body(response.status, &response.body));
    }

    serde_json::from_slice(&response.body).map_err(|error| {
        TransportError::new(
            TransportErrorCode::InvalidPayload,
            format!("Sidecar returned an unexpected payload: {error}"),
        )
    })
}

/// Builds a typed HTTP error from the sidecar's `{ error: { code, message } }` body.
fn http_error_from_body(status: u16, body: &[u8]) -> TransportError {
    let parsed: Option<SidecarErrorResponse> = serde_json::from_slice(body).ok();
    match parsed {
        Some(envelope) => TransportError::http(
            status,
            format!("{}: {}", envelope.error.code, envelope.error.message),
        ),
        None => TransportError::http(status, format!("Sidecar responded with HTTP {status}")),
    }
}

/// Fetches `GET /v1/providers/catalog` and validates every entry.
///
/// The payload is validated once here, at the trust boundary, so the feature
/// view only ever sees a canonical typed list.
pub async fn fetch_provider_catalog(
    provider: &dyn ConnectionProvider,
) -> Result<Vec<ProviderCatalogEntry>, TransportError> {
    let raw: ProviderCatalogResponse = get_json(provider, "/v1/providers/catalog").await?;
    validate_provider_catalog(raw)
}

/// Validates the catalog payload against the sidecar contract.
///
/// Mirrors `parseProviderCatalog` in the legacy presentation layer: the id must
/// be a short slug, the display name non-empty, the kind one of the two known
/// values, and `configured` a boolean.
pub fn validate_provider_catalog(
    raw: ProviderCatalogResponse,
) -> Result<Vec<ProviderCatalogEntry>, TransportError> {
    for entry in &raw.providers {
        if !is_valid_provider_id(&entry.id) {
            return Err(TransportError::new(
                TransportErrorCode::InvalidPayload,
                format!("Provider catalog entry has an invalid id: '{}'", entry.id),
            ));
        }
        if entry.display_name.trim().is_empty() {
            return Err(TransportError::new(
                TransportErrorCode::InvalidPayload,
                format!(
                    "Provider catalog entry '{}' has an empty display name",
                    entry.id
                ),
            ));
        }
        if !matches!(entry.kind.as_str(), "builtin" | "custom") {
            return Err(TransportError::new(
                TransportErrorCode::InvalidPayload,
                format!(
                    "Provider catalog entry '{}' has an unknown kind '{}'",
                    entry.id, entry.kind
                ),
            ));
        }
    }

    Ok(raw.providers)
}

/// Fetches `GET /v1/provider-connections`.
pub async fn fetch_connections(
    provider: &dyn ConnectionProvider,
) -> Result<Vec<ProviderConnection>, TransportError> {
    let raw: ProviderConnectionsResponse = get_json(provider, "/v1/provider-connections").await?;
    validate_connections(raw)
}

/// Fetches `GET /v1/web/capabilities` and checks the reported shape.
pub async fn fetch_web_capabilities(
    provider: &dyn ConnectionProvider,
) -> Result<WebCapabilityStatus, TransportError> {
    let status: WebCapabilityStatus = get_json(provider, "/v1/web/capabilities").await?;
    validate_web_capabilities(status)
}

/// Reads one user-picked local document through `POST /v1/documents/extract`.
///
/// The path is sent as-is; the sidecar validates it, refuses paths inside
/// OpenAgent's own data, and extracts text inside the managed Hound venv.
pub async fn extract_document(
    provider: &dyn ConnectionProvider,
    path: &str,
) -> Result<ExtractedDocument, TransportError> {
    let body = serde_json::json!({ "path": path }).to_string();
    let document: ExtractedDocument =
        send_write(provider, "POST", "/v1/documents/extract", Some(&body)).await?;
    validate_extracted_document(document)
}

/// Rejects document payloads the sidecar could not have produced.
pub fn validate_extracted_document(
    document: ExtractedDocument,
) -> Result<ExtractedDocument, TransportError> {
    let content_chars = document.content.chars().count();
    let invalid = document.name.trim().is_empty()
        || document.name.len() > 255
        || document.content.trim().is_empty()
        || document.characters as usize != content_chars
        || content_chars > 60_000
        || document.characters > document.total_characters
        || document.truncated != (document.total_characters > document.characters)
        || !(0.0..=1.0).contains(&document.quality_score);
    if invalid {
        return Err(TransportError::new(
            TransportErrorCode::InvalidPayload,
            "The sidecar returned an unexpected document payload",
        ));
    }
    Ok(document)
}

/// Rejects capability snapshots the sidecar could not have produced.
pub fn validate_web_capabilities(
    status: WebCapabilityStatus,
) -> Result<WebCapabilityStatus, TransportError> {
    if status.provider != "hound" || status.engine_version.trim().is_empty() {
        return Err(TransportError::new(
            TransportErrorCode::InvalidPayload,
            "The sidecar returned an unexpected web capability snapshot",
        ));
    }
    if status
        .profiles
        .iter()
        .any(|profile| profile.trim().is_empty() || profile.len() > 32)
    {
        return Err(TransportError::new(
            TransportErrorCode::InvalidPayload,
            "The sidecar returned an unexpected web capability snapshot",
        ));
    }
    Ok(status)
}

/// Validates the connections payload against the sidecar contract.
pub fn validate_connections(
    raw: ProviderConnectionsResponse,
) -> Result<Vec<ProviderConnection>, TransportError> {
    for connection in &raw.connections {
        if !is_valid_provider_id(&connection.provider_id) {
            return Err(TransportError::new(
                TransportErrorCode::InvalidPayload,
                format!(
                    "Connection has an invalid provider id: '{}'",
                    connection.provider_id
                ),
            ));
        }
        if connection.display_name.trim().is_empty() {
            return Err(TransportError::new(
                TransportErrorCode::InvalidPayload,
                format!(
                    "Connection '{}' has an empty display name",
                    connection.provider_id
                ),
            ));
        }
        if !matches!(
            connection.status.as_str(),
            "connecting" | "connected" | "recovery-required" | "disconnecting" | "disconnected"
        ) {
            return Err(TransportError::new(
                TransportErrorCode::InvalidPayload,
                format!(
                    "Connection '{}' has an unknown status '{}'",
                    connection.provider_id, connection.status
                ),
            ));
        }
    }
    Ok(raw.connections)
}

/// Connects a provider: `POST /v1/provider-connections`.
pub async fn connect_provider(
    provider: &dyn ConnectionProvider,
    input: &ConnectionInput,
) -> Result<ProviderConnection, TransportError> {
    let body = serde_json::to_string(input).map_err(|error| {
        TransportError::new(
            TransportErrorCode::InvalidPayload,
            format!("Could not encode the connection request: {error}"),
        )
    })?;
    send_write(provider, "POST", "/v1/provider-connections", Some(&body)).await
}

/// Rotates a connection's key: `POST /v1/provider-connections/{id}/rotate`.
pub async fn rotate_connection(
    provider: &dyn ConnectionProvider,
    connection_id: &str,
    api_key: &str,
) -> Result<ProviderConnection, TransportError> {
    let body = serde_json::to_string(&RotateKeyInput {
        api_key: api_key.to_owned(),
    })
    .map_err(|error| {
        TransportError::new(
            TransportErrorCode::InvalidPayload,
            format!("Could not encode the rotate request: {error}"),
        )
    })?;
    let path = format!("/v1/provider-connections/{connection_id}/rotate");
    send_write(provider, "POST", &path, Some(&body)).await
}

/// Recovers a connection: `POST /v1/provider-connections/{id}/recover`.
pub async fn recover_connection(
    provider: &dyn ConnectionProvider,
    connection_id: &str,
) -> Result<ProviderConnection, TransportError> {
    let path = format!("/v1/provider-connections/{connection_id}/recover");
    send_write(provider, "POST", &path, None).await
}

/// Disconnects a connection: `DELETE /v1/provider-connections/{id}`.
pub async fn disconnect_connection(
    provider: &dyn ConnectionProvider,
    connection_id: &str,
) -> Result<ProviderConnection, TransportError> {
    let path = format!("/v1/provider-connections/{connection_id}");
    send_write(provider, "DELETE", &path, None).await
}

/// Permanently deletes a connection (and custom gateway provider): `POST /v1/provider-connections/{id}/delete`.
pub async fn delete_connection(
    provider: &dyn ConnectionProvider,
    connection_id: &str,
) -> Result<ProviderConnection, TransportError> {
    let path = format!("/v1/provider-connections/{connection_id}/delete");
    send_write(provider, "POST", &path, None).await
}

/// Fetches a connection's model catalog: `GET .../models` or `POST .../models/refresh`.
pub async fn fetch_models(
    provider: &dyn ConnectionProvider,
    connection_id: &str,
    refresh: bool,
) -> Result<DiscoveredModelCatalog, TransportError> {
    let base = format!("/v1/provider-connections/{connection_id}/models");
    if refresh {
        let path = format!("{base}/refresh");
        send_write::<DiscoveredModelCatalog>(provider, "POST", &path, None).await
    } else {
        get_json(provider, &base).await
    }
}

/// True when `id` matches `^[a-z0-9_-]{1,64}$`.
fn is_valid_provider_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id.chars().all(|character| {
            character.is_ascii_lowercase()
                || character.is_ascii_digit()
                || character == '_'
                || character == '-'
        })
}

/// Maps a supervisor/host failure onto a transport error for the UI.
pub fn from_typed_error(error: TypedError) -> TransportError {
    let code = match error.code {
        TypedErrorCode::NotRunning => TransportErrorCode::NotRunning,
        _ => TransportErrorCode::Network,
    };
    TransportError {
        code,
        status: None,
        message: sanitize_detail(&error.message),
    }
}

/// Cancels an agent run: `POST /v1/agent/runs/{id}/cancel`.
///
/// This is a separate write from the stream itself: aborting the local stream
/// only stops reading, so the server keeps a run alive until it is cancelled.
pub async fn cancel_agent_run(
    provider: &dyn ConnectionProvider,
    run_id: &str,
) -> Result<AgentRunCancelResult, TransportError> {
    let path = format!("/v1/agent/runs/{run_id}/cancel");
    send_write(provider, "POST", &path, Some("{}")).await
}

/// Sends one approval decision to `POST /v1/approvals/{id}/decisions`.
pub async fn decide_approval(
    provider: &dyn ConnectionProvider,
    approval_id: &str,
    choice: ApprovalChoice,
) -> Result<ApprovalRecord, TransportError> {
    if approval_id.is_empty()
        || !approval_id
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '-')
    {
        return Err(TransportError::new(
            TransportErrorCode::InvalidPayload,
            "The approval id is not valid",
        ));
    }
    let path = format!("/v1/approvals/{approval_id}/decisions");
    let mut body = serde_json::json!({ "decision": choice.decision() });
    if let Some(scope) = choice.scope() {
        body["scope"] = serde_json::Value::String(scope.to_owned());
    }
    send_write(provider, "POST", &path, Some(&body.to_string())).await
}
