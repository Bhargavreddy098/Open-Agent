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
    ActivityFeedResponse, ActivityMarkReadResult, ActivityRecord, AgentRunCancelResult,
    ApprovalChoice, ApprovalRecord, ChangeDiff, ChangeFile, ChangeRevertResult, ConnectionInput,
    DiscoveredModelCatalog, ExtractedDocument, GitBranch, GitCommit, GitStatus, ParsedFileDiff,
    PreviewTicket, ProjectScript, ProjectScriptRunResult, ProjectScriptsResponse,
    ProviderCatalogEntry, ProviderCatalogResponse, ProviderConnection, ProviderConnectionsResponse,
    RotateKeyInput, SidecarConnection, SidecarErrorResponse, TerminalOutput, TerminalSummary,
    TerminalsResponse, TypedError, TypedErrorCode, WebCapabilityStatus, WorkspaceChangesResponse,
    WorkspaceFileNode, WorkspaceGroupRecord, WorkspaceGroupsResponse, WorkspaceRecord,
    WorkspaceSearchMatch, WorkspaceSearchResponse, WorkspaceStorageStats, WorkspaceTreeResponse,
    WorkspacesResponse, sanitize_detail,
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

/// Fetches the activity feed from `GET /v1/activity`.
pub async fn fetch_activity(
    provider: &dyn ConnectionProvider,
    limit: Option<u32>,
    unread_only: bool,
) -> Result<ActivityFeedResponse, TransportError> {
    if limit.is_some_and(|value| !(1..=200).contains(&value)) {
        return Err(TransportError::new(
            TransportErrorCode::InvalidPayload,
            "Activity limit must be between 1 and 200",
        ));
    }
    let mut path = String::from("/v1/activity");
    let mut params = Vec::new();
    if let Some(value) = limit {
        params.push(format!("limit={value}"));
    }
    if unread_only {
        params.push(String::from("unreadOnly=1"));
    }
    if !params.is_empty() {
        path.push('?');
        path.push_str(&params.join("&"));
    }
    let raw: ActivityFeedResponse = get_json(provider, &path).await?;
    validate_activity_feed(raw)
}

/// Rejects activity feeds the sidecar could not have produced.
pub fn validate_activity_feed(
    feed: ActivityFeedResponse,
) -> Result<ActivityFeedResponse, TransportError> {
    if feed.items.len() > 200 {
        return Err(TransportError::new(
            TransportErrorCode::InvalidPayload,
            "The sidecar returned too many activity items",
        ));
    }
    let invalid = feed.items.iter().any(|item: &ActivityRecord| {
        item.id.is_empty()
            || item.id.len() > 80
            || item.kind.is_empty()
            || item.kind.len() > 41
            || item.summary.is_empty()
            || item.summary.len() > 240
            || item
                .session_id
                .as_deref()
                .is_some_and(|id| id.is_empty() || id.len() > 80)
            || item
                .run_id
                .as_deref()
                .is_some_and(|id| id.is_empty() || id.len() > 80)
    });
    if invalid {
        return Err(TransportError::new(
            TransportErrorCode::InvalidPayload,
            "The sidecar returned an invalid activity item",
        ));
    }
    let unread_visible = feed
        .items
        .iter()
        .filter(|item| item.read_at.is_none())
        .count() as u64;
    if unread_visible > feed.unread_count {
        return Err(TransportError::new(
            TransportErrorCode::InvalidPayload,
            "The sidecar returned an inconsistent unread activity count",
        ));
    }
    Ok(feed)
}

/// Marks activity read via `POST /v1/activity/read`.
pub async fn mark_activity_read(
    provider: &dyn ConnectionProvider,
    ids: Option<&[String]>,
    all: bool,
) -> Result<ActivityMarkReadResult, TransportError> {
    if all == ids.is_some() {
        return Err(TransportError::new(
            TransportErrorCode::InvalidPayload,
            "Supply either all or activity ids, not both",
        ));
    }
    let body = if all {
        serde_json::json!({ "all": true })
    } else {
        let ids = ids.unwrap_or(&[]);
        if ids.is_empty() || ids.len() > 200 {
            return Err(TransportError::new(
                TransportErrorCode::InvalidPayload,
                "Activity ids must contain 1 to 200 entries",
            ));
        }
        let invalid = ids.iter().any(|id| {
            id.is_empty()
                || id.len() > 80
                || !id
                    .chars()
                    .all(|character| character.is_ascii_alphanumeric() || character == '-')
        });
        if invalid {
            return Err(TransportError::new(
                TransportErrorCode::InvalidPayload,
                "An activity id is not valid",
            ));
        }
        serde_json::json!({ "ids": ids })
    };
    send_write(
        provider,
        "POST",
        "/v1/activity/read",
        Some(&body.to_string()),
    )
    .await
}

fn validate_workspace_id(id: &str) -> Result<(), TransportError> {
    if id.is_empty()
        || id.len() > 80
        || !id
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '-')
    {
        return Err(TransportError::new(
            TransportErrorCode::InvalidPayload,
            "The workspace id is not valid",
        ));
    }
    Ok(())
}

/// Rejects workspace records the sidecar could not have produced.
pub fn validate_workspaces(
    response: WorkspacesResponse,
) -> Result<Vec<WorkspaceRecord>, TransportError> {
    if response.workspaces.len() > 100 {
        return Err(TransportError::new(
            TransportErrorCode::InvalidPayload,
            "The sidecar returned too many workspaces",
        ));
    }
    let invalid = response.workspaces.iter().any(|workspace| {
        validate_workspace_id(&workspace.id).is_err()
            || workspace.path.is_empty()
            || workspace.path.len() > 1024
            || workspace.path.contains('\0')
            || workspace.name.is_empty()
            || workspace.name.len() > 80
    });
    if invalid {
        return Err(TransportError::new(
            TransportErrorCode::InvalidPayload,
            "The sidecar returned an invalid workspace record",
        ));
    }
    Ok(response.workspaces)
}

/// Rejects storage stats the sidecar could not have produced.
pub fn validate_workspace_storage(
    stats: WorkspaceStorageStats,
) -> Result<WorkspaceStorageStats, TransportError> {
    let invalid = stats.areas.len() > 32
        || stats.areas.iter().any(|area| {
            area.area.is_empty()
                || area.area.len() > 40
                || !area.area.chars().all(|character| {
                    character.is_ascii_alphanumeric() || character == '-' || character == '_'
                })
        })
        || stats.areas.iter().map(|area| area.bytes).sum::<u64>() > stats.total_bytes
        || stats.areas.iter().map(|area| area.files).sum::<u64>() > stats.total_files;
    if invalid {
        return Err(TransportError::new(
            TransportErrorCode::InvalidPayload,
            "The sidecar returned invalid storage statistics",
        ));
    }
    Ok(stats)
}

/// Fetches recent workspaces from `GET /v1/workspaces`.
pub async fn fetch_workspaces(
    provider: &dyn ConnectionProvider,
    limit: Option<u32>,
) -> Result<Vec<WorkspaceRecord>, TransportError> {
    if limit.is_some_and(|value| !(1..=100).contains(&value)) {
        return Err(TransportError::new(
            TransportErrorCode::InvalidPayload,
            "Workspace limit must be between 1 and 100",
        ));
    }
    let path = limit.map_or_else(
        || String::from("/v1/workspaces"),
        |value| format!("/v1/workspaces?limit={value}"),
    );
    let raw: WorkspacesResponse = get_json(provider, &path).await?;
    validate_workspaces(raw)
}

fn validate_workspace_record(
    workspace: WorkspaceRecord,
) -> Result<WorkspaceRecord, TransportError> {
    validate_workspaces(WorkspacesResponse {
        workspaces: vec![workspace],
    })
    .map(|mut items| items.remove(0))
}

/// Opens one physical folder via `POST /v1/workspaces/open`.
pub async fn open_workspace(
    provider: &dyn ConnectionProvider,
    path: &str,
) -> Result<WorkspaceRecord, TransportError> {
    if path.is_empty() || path.len() > 1024 || path.contains('\0') {
        return Err(TransportError::new(
            TransportErrorCode::InvalidPayload,
            "The workspace path is not valid",
        ));
    }
    let body = serde_json::json!({ "path": path }).to_string();
    let raw: WorkspaceRecord =
        send_write(provider, "POST", "/v1/workspaces/open", Some(&body)).await?;
    validate_workspace_record(raw)
}

async fn update_workspace_flag(
    provider: &dyn ConnectionProvider,
    workspace_id: &str,
    action: &str,
    field: &str,
    value: bool,
) -> Result<WorkspaceRecord, TransportError> {
    validate_workspace_id(workspace_id)?;
    let path = format!("/v1/workspaces/{workspace_id}/{action}");
    let body = serde_json::json!({ field: value }).to_string();
    let raw: WorkspaceRecord = send_write(provider, "POST", &path, Some(&body)).await?;
    validate_workspace_record(raw)
}

/// Sets explicit trust via `POST /v1/workspaces/{id}/trust`.
pub async fn set_workspace_trust(
    provider: &dyn ConnectionProvider,
    workspace_id: &str,
    trusted: bool,
) -> Result<WorkspaceRecord, TransportError> {
    update_workspace_flag(provider, workspace_id, "trust", "trusted", trusted).await
}

/// Sets pinned state via `POST /v1/workspaces/{id}/pin`.
pub async fn set_workspace_pinned(
    provider: &dyn ConnectionProvider,
    workspace_id: &str,
    pinned: bool,
) -> Result<WorkspaceRecord, TransportError> {
    update_workspace_flag(provider, workspace_id, "pin", "pinned", pinned).await
}

/// Fetches bounded storage stats from `GET /v1/storage/stats`.
pub async fn fetch_workspace_storage(
    provider: &dyn ConnectionProvider,
) -> Result<WorkspaceStorageStats, TransportError> {
    let raw: WorkspaceStorageStats = get_json(provider, "/v1/storage/stats").await?;
    validate_workspace_storage(raw)
}

/// Sends one authenticated write that returns no JSON body (`204`).
async fn send_empty_write(
    provider: &dyn ConnectionProvider,
    method: &str,
    path: &str,
) -> Result<(), TransportError> {
    let response = send_authenticated(provider, method, path, None).await?;
    if !(200..300).contains(&response.status) {
        return Err(http_error_from_body(response.status, &response.body));
    }
    Ok(())
}

/// Rejects workspace groups the sidecar could not have produced.
pub fn validate_workspace_groups(
    response: WorkspaceGroupsResponse,
) -> Result<Vec<WorkspaceGroupRecord>, TransportError> {
    if response.groups.len() > 100 {
        return Err(TransportError::new(
            TransportErrorCode::InvalidPayload,
            "The sidecar returned too many workspace groups",
        ));
    }
    let invalid = response.groups.iter().any(|group| {
        validate_workspace_id(&group.id).is_err()
            || group.name.trim().is_empty()
            || group.name.len() > 80
            || group.workspace_ids.len() > 200
            || group
                .workspace_ids
                .iter()
                .any(|id| validate_workspace_id(id).is_err())
    });
    if invalid {
        return Err(TransportError::new(
            TransportErrorCode::InvalidPayload,
            "The sidecar returned an invalid workspace group",
        ));
    }
    Ok(response.groups)
}

/// Rejects project scripts the sidecar could not have produced.
pub fn validate_project_scripts(
    response: ProjectScriptsResponse,
) -> Result<Vec<ProjectScript>, TransportError> {
    if response.items.len() > 30 {
        return Err(TransportError::new(
            TransportErrorCode::InvalidPayload,
            "The sidecar returned too many project scripts",
        ));
    }
    let invalid = response.items.iter().any(|script| {
        script.name.trim().is_empty()
            || script.name.len() > 60
            || script.command.trim().is_empty()
            || script.command.len() > 4000
            || script.command.contains('\n')
            || script.command.contains('\r')
            || script.command.contains('\0')
    });
    if invalid {
        return Err(TransportError::new(
            TransportErrorCode::InvalidPayload,
            "The sidecar returned an invalid project script",
        ));
    }
    Ok(response.items)
}

/// Fetches workspace groups from `GET /v1/workspace-groups`.
pub async fn fetch_workspace_groups(
    provider: &dyn ConnectionProvider,
) -> Result<Vec<WorkspaceGroupRecord>, TransportError> {
    let raw: WorkspaceGroupsResponse = get_json(provider, "/v1/workspace-groups").await?;
    validate_workspace_groups(raw)
}

/// Creates a workspace group via `POST /v1/workspace-groups`.
pub async fn create_workspace_group(
    provider: &dyn ConnectionProvider,
    name: &str,
) -> Result<WorkspaceGroupRecord, TransportError> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.len() > 80 {
        return Err(TransportError::new(
            TransportErrorCode::InvalidPayload,
            "Workspace group name must be 1 to 80 characters",
        ));
    }
    let body = serde_json::json!({ "name": trimmed }).to_string();
    send_write(provider, "POST", "/v1/workspace-groups", Some(&body)).await
}

/// Deletes a workspace group via `DELETE /v1/workspace-groups/{id}`.
pub async fn delete_workspace_group(
    provider: &dyn ConnectionProvider,
    group_id: &str,
) -> Result<(), TransportError> {
    validate_workspace_id(group_id)?;
    let path = format!("/v1/workspace-groups/{group_id}");
    send_empty_write(provider, "DELETE", &path).await
}

/// Adds a workspace to a group.
pub async fn add_workspace_group_member(
    provider: &dyn ConnectionProvider,
    group_id: &str,
    workspace_id: &str,
) -> Result<bool, TransportError> {
    validate_workspace_id(group_id)?;
    validate_workspace_id(workspace_id)?;
    let path = format!("/v1/workspace-groups/{group_id}/members");
    let body = serde_json::json!({ "workspaceId": workspace_id }).to_string();
    let response: serde_json::Value = send_write(provider, "POST", &path, Some(&body)).await?;
    response
        .get("added")
        .and_then(serde_json::Value::as_bool)
        .ok_or_else(|| {
            TransportError::new(
                TransportErrorCode::InvalidPayload,
                "The sidecar returned an unexpected group member result",
            )
        })
}

/// Removes a workspace from a group.
pub async fn remove_workspace_group_member(
    provider: &dyn ConnectionProvider,
    group_id: &str,
    workspace_id: &str,
) -> Result<bool, TransportError> {
    validate_workspace_id(group_id)?;
    validate_workspace_id(workspace_id)?;
    let path = format!("/v1/workspace-groups/{group_id}/members?workspaceId={workspace_id}");
    let response: serde_json::Value = send_write(provider, "DELETE", &path, None).await?;
    response
        .get("removed")
        .and_then(serde_json::Value::as_bool)
        .ok_or_else(|| {
            TransportError::new(
                TransportErrorCode::InvalidPayload,
                "The sidecar returned an unexpected group member result",
            )
        })
}

/// Fetches user-owned project scripts for one workspace.
pub async fn fetch_project_scripts(
    provider: &dyn ConnectionProvider,
    workspace_id: &str,
) -> Result<Vec<ProjectScript>, TransportError> {
    validate_workspace_id(workspace_id)?;
    let path = format!("/v1/workspaces/{workspace_id}/scripts");
    let raw: ProjectScriptsResponse = get_json(provider, &path).await?;
    validate_project_scripts(raw)
}

/// Replaces all project scripts for one workspace.
pub async fn save_project_scripts(
    provider: &dyn ConnectionProvider,
    workspace_id: &str,
    scripts: &[ProjectScript],
) -> Result<Vec<ProjectScript>, TransportError> {
    validate_workspace_id(workspace_id)?;
    validate_project_scripts(ProjectScriptsResponse {
        items: scripts.to_vec(),
    })?;
    let path = format!("/v1/workspaces/{workspace_id}/scripts");
    let body = serde_json::json!({ "items": scripts }).to_string();
    let raw: ProjectScriptsResponse = send_write(provider, "PUT", &path, Some(&body)).await?;
    validate_project_scripts(raw)
}

/// Runs one saved project script via `POST /v1/workspaces/{id}/scripts/run`.
pub async fn run_project_script(
    provider: &dyn ConnectionProvider,
    workspace_id: &str,
    name: &str,
) -> Result<ProjectScriptRunResult, TransportError> {
    validate_workspace_id(workspace_id)?;
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.len() > 60 {
        return Err(TransportError::new(
            TransportErrorCode::InvalidPayload,
            "Script name must be 1 to 60 characters",
        ));
    }
    let path = format!("/v1/workspaces/{workspace_id}/scripts/run");
    let body = serde_json::json!({ "name": trimmed }).to_string();
    let result: ProjectScriptRunResult = send_write(provider, "POST", &path, Some(&body)).await?;
    if result.run_id.is_empty()
        || result.run_id.len() > 128
        || result.stdout.len() > 64_000
        || result.stderr.len() > 64_000
    {
        return Err(TransportError::new(
            TransportErrorCode::InvalidPayload,
            "The sidecar returned an unexpected script run result",
        ));
    }
    Ok(result)
}

fn encode_query_value(value: &str) -> String {
    let mut encoded = String::new();
    for byte in value.as_bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~' | b'/') {
            encoded.push(char::from(*byte));
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

fn validate_relative_path(path: &str) -> Result<(), TransportError> {
    if path.is_empty()
        || path.len() > 4096
        || path.contains('\\')
        || path.contains('\0')
        || path.starts_with('/')
        || path.starts_with("..")
    {
        return Err(TransportError::new(
            TransportErrorCode::InvalidPayload,
            "The workspace path is not valid",
        ));
    }
    Ok(())
}

/// Rejects file trees the sidecar could not have produced.
pub fn validate_workspace_tree(
    response: WorkspaceTreeResponse,
) -> Result<Vec<WorkspaceFileNode>, TransportError> {
    if response.nodes.len() > 1000 {
        return Err(TransportError::new(
            TransportErrorCode::InvalidPayload,
            "The sidecar returned too many file tree entries",
        ));
    }
    let invalid = response.nodes.iter().any(|node| {
        validate_relative_path(&node.path).is_err()
            || node.name.is_empty()
            || node.name.len() > 255
            || (node.kind != "file" && node.kind != "directory")
    });
    if invalid {
        return Err(TransportError::new(
            TransportErrorCode::InvalidPayload,
            "The sidecar returned an invalid file tree entry",
        ));
    }
    Ok(response.nodes)
}

/// Rejects search results the sidecar could not have produced.
pub fn validate_workspace_search(
    response: WorkspaceSearchResponse,
) -> Result<Vec<WorkspaceSearchMatch>, TransportError> {
    if response.matches.len() > 100 {
        return Err(TransportError::new(
            TransportErrorCode::InvalidPayload,
            "The sidecar returned too many search matches",
        ));
    }
    let invalid = response.matches.iter().any(|entry| {
        validate_relative_path(&entry.path).is_err()
            || (entry.kind != "name" && entry.kind != "content")
            || entry
                .preview
                .as_deref()
                .is_some_and(|preview| preview.len() > 512)
    });
    if invalid {
        return Err(TransportError::new(
            TransportErrorCode::InvalidPayload,
            "The sidecar returned an invalid search match",
        ));
    }
    Ok(response.matches)
}

/// Rejects git status payloads the sidecar could not have produced.
pub fn validate_git_status(status: GitStatus) -> Result<GitStatus, TransportError> {
    if status.files.len() > 1000 {
        return Err(TransportError::new(
            TransportErrorCode::InvalidPayload,
            "The sidecar returned too many git status files",
        ));
    }
    let invalid = status.files.iter().any(|file| {
        validate_relative_path(&file.path).is_err()
            || file.index_status.len() > 8
            || file.worktree_status.len() > 8
    });
    if invalid {
        return Err(TransportError::new(
            TransportErrorCode::InvalidPayload,
            "The sidecar returned an invalid git status entry",
        ));
    }
    Ok(status)
}

/// Fetches the workspace file tree via `GET /v1/workspace/files/tree`.
pub async fn fetch_workspace_tree(
    provider: &dyn ConnectionProvider,
    path: Option<&str>,
    depth: Option<u32>,
) -> Result<Vec<WorkspaceFileNode>, TransportError> {
    if path.is_some_and(|value| value.len() > 4096 || value.contains('\0')) {
        return Err(TransportError::new(
            TransportErrorCode::InvalidPayload,
            "The workspace tree path is not valid",
        ));
    }
    if depth.is_some_and(|value| !(1..=4).contains(&value)) {
        return Err(TransportError::new(
            TransportErrorCode::InvalidPayload,
            "Workspace tree depth must be between 1 and 4",
        ));
    }
    let mut params = Vec::new();
    if let Some(path) = path {
        params.push(format!("path={}", encode_query_value(path)));
    }
    if let Some(depth) = depth {
        params.push(format!("depth={depth}"));
    }
    let request_path = if params.is_empty() {
        String::from("/v1/workspace/files/tree")
    } else {
        format!("/v1/workspace/files/tree?{}", params.join("&"))
    };
    let raw: WorkspaceTreeResponse = get_json(provider, &request_path).await?;
    validate_workspace_tree(raw)
}

/// Searches workspace names/content via `GET /v1/workspace/files/search`.
pub async fn search_workspace_files(
    provider: &dyn ConnectionProvider,
    query: &str,
    limit: Option<u32>,
) -> Result<Vec<WorkspaceSearchMatch>, TransportError> {
    let trimmed = query.trim();
    if trimmed.is_empty() || trimmed.len() > 256 || trimmed.contains('\0') {
        return Err(TransportError::new(
            TransportErrorCode::InvalidPayload,
            "The workspace search query is not valid",
        ));
    }
    if limit.is_some_and(|value| !(1..=100).contains(&value)) {
        return Err(TransportError::new(
            TransportErrorCode::InvalidPayload,
            "Workspace search limit must be between 1 and 100",
        ));
    }
    let mut request_path = format!(
        "/v1/workspace/files/search?q={}",
        encode_query_value(trimmed)
    );
    if let Some(limit) = limit {
        request_path.push_str(&format!("&limit={limit}"));
    }
    let raw: WorkspaceSearchResponse = get_json(provider, &request_path).await?;
    validate_workspace_search(raw)
}

/// Fetches git status via `GET /v1/workspace/git/status`.
pub async fn fetch_git_status(
    provider: &dyn ConnectionProvider,
) -> Result<GitStatus, TransportError> {
    let raw: GitStatus = get_json(provider, "/v1/workspace/git/status").await?;
    validate_git_status(raw)
}

/// Fetches recent commits via `GET /v1/workspace/git/log`.
pub async fn fetch_git_log(
    provider: &dyn ConnectionProvider,
    limit: Option<u32>,
) -> Result<Vec<GitCommit>, TransportError> {
    if limit.is_some_and(|value| !(1..=200).contains(&value)) {
        return Err(TransportError::new(
            TransportErrorCode::InvalidPayload,
            "Git log limit must be between 1 and 200",
        ));
    }
    let path = limit.map_or_else(
        || String::from("/v1/workspace/git/log"),
        |value| format!("/v1/workspace/git/log?limit={value}"),
    );
    let commits: Vec<GitCommit> = get_json(provider, &path).await?;
    if commits.len() > 200
        || commits.iter().any(|commit| {
            commit.hash.is_empty() || commit.hash.len() > 64 || commit.summary.len() > 2000
        })
    {
        return Err(TransportError::new(
            TransportErrorCode::InvalidPayload,
            "The sidecar returned invalid git log entries",
        ));
    }
    Ok(commits)
}

/// Fetches branches via `GET /v1/workspace/git/branches`.
pub async fn fetch_git_branches(
    provider: &dyn ConnectionProvider,
) -> Result<Vec<GitBranch>, TransportError> {
    let branches: Vec<GitBranch> = get_json(provider, "/v1/workspace/git/branches").await?;
    if branches.len() > 500
        || branches
            .iter()
            .any(|branch| branch.name.is_empty() || branch.name.len() > 200)
    {
        return Err(TransportError::new(
            TransportErrorCode::InvalidPayload,
            "The sidecar returned invalid git branch entries",
        ));
    }
    Ok(branches)
}

fn validate_hex_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .chars()
            .all(|character| character.is_ascii_hexdigit() && !character.is_ascii_uppercase())
}

fn validate_parsed_diff(entry: &ParsedFileDiff) -> Result<(), TransportError> {
    if entry.hunks.len() > 500
        || entry.hunks.iter().any(|hunk| {
            hunk.lines.len() > 10_000
                || hunk.header.len() > 500
                || hunk.side_by_side.len() > 20_000
                || hunk.lines.iter().any(|line| {
                    !matches!(line.kind.as_str(), "context" | "add" | "remove")
                        || line.text.len() > 4000
                })
                || hunk.side_by_side.iter().any(|row| {
                    !matches!(row.kind.as_str(), "context" | "add" | "remove" | "change")
                        || row.left.as_ref().is_some_and(|side| side.text.len() > 4000)
                        || row
                            .right
                            .as_ref()
                            .is_some_and(|side| side.text.len() > 4000)
                })
        })
    {
        return Err(TransportError::new(
            TransportErrorCode::InvalidPayload,
            "The sidecar returned an invalid parsed diff",
        ));
    }
    Ok(())
}

/// Rejects change lists the sidecar could not have produced.
pub fn validate_workspace_changes(
    response: WorkspaceChangesResponse,
) -> Result<Vec<ChangeFile>, TransportError> {
    if response.changes.len() > 1000 {
        return Err(TransportError::new(
            TransportErrorCode::InvalidPayload,
            "The sidecar returned too many pending changes",
        ));
    }
    let invalid = response.changes.iter().any(|change| {
        validate_relative_path(&change.path).is_err()
            || !matches!(change.status.as_str(), "added" | "modified" | "deleted")
            || change
                .digest
                .as_deref()
                .is_some_and(|digest| !validate_hex_sha256(digest))
    });
    if invalid {
        return Err(TransportError::new(
            TransportErrorCode::InvalidPayload,
            "The sidecar returned an invalid pending change",
        ));
    }
    Ok(response.changes)
}

/// Rejects parsed change diffs the sidecar could not have produced.
pub fn validate_change_diff(diff: ChangeDiff) -> Result<ChangeDiff, TransportError> {
    let invalid = validate_relative_path(&diff.path).is_err()
        || diff.staged.len() > 500
        || diff.unstaged.len() > 500;
    if invalid {
        return Err(TransportError::new(
            TransportErrorCode::InvalidPayload,
            "The sidecar returned an invalid change diff",
        ));
    }
    for entry in diff.staged.iter().chain(diff.unstaged.iter()) {
        validate_parsed_diff(entry)?;
    }
    Ok(diff)
}

/// Fetches pending changes via `GET /v1/workspace/changes`.
pub async fn fetch_workspace_changes(
    provider: &dyn ConnectionProvider,
) -> Result<Vec<ChangeFile>, TransportError> {
    let raw: WorkspaceChangesResponse = get_json(provider, "/v1/workspace/changes").await?;
    validate_workspace_changes(raw)
}

/// Fetches parsed staged/unstaged diff for one change.
pub async fn fetch_change_diff(
    provider: &dyn ConnectionProvider,
    path: &str,
) -> Result<ChangeDiff, TransportError> {
    validate_relative_path(path)?;
    let request_path = format!(
        "/v1/workspace/changes/diff?path={}",
        encode_query_value(path)
    );
    let raw: ChangeDiff = get_json(provider, &request_path).await?;
    validate_change_diff(raw)
}

/// Reverts one pending file bound to the reviewed digest.
pub async fn revert_workspace_change(
    provider: &dyn ConnectionProvider,
    path: &str,
    expected_digest: Option<&str>,
) -> Result<ChangeRevertResult, TransportError> {
    validate_relative_path(path)?;
    if expected_digest.is_some_and(|digest| !validate_hex_sha256(digest)) {
        return Err(TransportError::new(
            TransportErrorCode::InvalidPayload,
            "The expected change digest is not valid",
        ));
    }
    let body = serde_json::json!({ "path": path, "expectedDigest": expected_digest }).to_string();
    let result: ChangeRevertResult = send_write(
        provider,
        "POST",
        "/v1/workspace/changes/revert",
        Some(&body),
    )
    .await?;
    if result.path != path || !result.reverted {
        return Err(TransportError::new(
            TransportErrorCode::InvalidPayload,
            "The sidecar returned an unexpected revert result",
        ));
    }
    Ok(result)
}

/// Sends input to a terminal via `POST /v1/terminals/{id}/input`.
pub async fn write_terminal(
    provider: &dyn ConnectionProvider,
    terminal_id: &str,
    data: &str,
    paste: bool,
) -> Result<(), TransportError> {
    validate_workspace_id(terminal_id)?;
    if data.is_empty() || data.len() > 65_536 {
        return Err(TransportError::new(
            TransportErrorCode::InvalidPayload,
            "Terminal input must be 1 to 65536 bytes",
        ));
    }
    let path = format!("/v1/terminals/{terminal_id}/input");
    let body = serde_json::json!({ "data": data, "paste": paste }).to_string();
    let result: serde_json::Value = send_write(provider, "POST", &path, Some(&body)).await?;
    if result.get("accepted").and_then(serde_json::Value::as_bool) != Some(true) {
        return Err(TransportError::new(
            TransportErrorCode::InvalidPayload,
            "The sidecar returned an unexpected terminal input result",
        ));
    }
    Ok(())
}

/// Interrupts a terminal via `POST /v1/terminals/{id}/interrupt`.
pub async fn interrupt_terminal(
    provider: &dyn ConnectionProvider,
    terminal_id: &str,
) -> Result<(), TransportError> {
    validate_workspace_id(terminal_id)?;
    let path = format!("/v1/terminals/{terminal_id}/interrupt");
    let result: serde_json::Value = send_write(provider, "POST", &path, Some("{}")).await?;
    if result
        .get("interrupted")
        .and_then(serde_json::Value::as_bool)
        != Some(true)
    {
        return Err(TransportError::new(
            TransportErrorCode::InvalidPayload,
            "The sidecar returned an unexpected terminal interrupt result",
        ));
    }
    Ok(())
}

/// Restarts a terminal via `POST /v1/terminals/{id}/restart`.
pub async fn restart_terminal(
    provider: &dyn ConnectionProvider,
    terminal_id: &str,
) -> Result<TerminalSummary, TransportError> {
    validate_workspace_id(terminal_id)?;
    let path = format!("/v1/terminals/{terminal_id}/restart");
    let raw: TerminalSummary = send_write(provider, "POST", &path, Some("{}")).await?;
    validate_terminal_summary(raw)
}

/// Sets explicit terminal sharing via `POST /v1/terminals/{id}/share`.
pub async fn set_terminal_shared(
    provider: &dyn ConnectionProvider,
    terminal_id: &str,
    enabled: bool,
) -> Result<TerminalSummary, TransportError> {
    validate_workspace_id(terminal_id)?;
    let path = format!("/v1/terminals/{terminal_id}/share");
    let body = serde_json::json!({ "enabled": enabled }).to_string();
    let raw: TerminalSummary = send_write(provider, "POST", &path, Some(&body)).await?;
    validate_terminal_summary(raw)
}

/// Deletes a terminal tab via `DELETE /v1/terminals/{id}`.
pub async fn delete_terminal(
    provider: &dyn ConnectionProvider,
    terminal_id: &str,
) -> Result<(), TransportError> {
    validate_workspace_id(terminal_id)?;
    let path = format!("/v1/terminals/{terminal_id}");
    send_empty_write(provider, "DELETE", &path).await
}

/// Issues a one-time isolated preview ticket via `POST /v1/preview/tickets`.
pub async fn issue_preview_ticket(
    provider: &dyn ConnectionProvider,
    port: u32,
    viewport: Option<&str>,
) -> Result<PreviewTicket, TransportError> {
    if !(1..=65_535).contains(&port) {
        return Err(TransportError::new(
            TransportErrorCode::InvalidPayload,
            "Preview port must be between 1 and 65535",
        ));
    }
    if viewport.is_some_and(|value| value != "desktop" && value != "mobile") {
        return Err(TransportError::new(
            TransportErrorCode::InvalidPayload,
            "Preview viewport must be desktop or mobile",
        ));
    }
    let body = match viewport {
        Some(value) => serde_json::json!({ "port": port, "viewport": value }),
        None => serde_json::json!({ "port": port }),
    }
    .to_string();
    let ticket: PreviewTicket =
        send_write(provider, "POST", "/v1/preview/tickets", Some(&body)).await?;
    let valid = ticket.ticket.len() == 32
        && ticket
            .ticket
            .chars()
            .all(|character| character.is_ascii_hexdigit())
        && ticket.port == port
        && matches!(ticket.viewport.as_str(), "desktop" | "mobile")
        && ticket.expires_at > 0
        && ticket.url.starts_with("http://127.0.0.1:")
        && ticket.url.contains(&ticket.ticket);
    if !valid {
        return Err(TransportError::new(
            TransportErrorCode::InvalidPayload,
            "The sidecar returned an invalid preview ticket",
        ));
    }
    Ok(ticket)
}

/// Rejects terminal summaries the sidecar could not have produced.
pub fn validate_terminal_summary(
    summary: TerminalSummary,
) -> Result<TerminalSummary, TransportError> {
    let invalid = summary.id.is_empty()
        || summary.id.len() > 80
        || !summary
            .id
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '-')
        || summary.title.len() > 200
        || summary.cols == 0
        || summary.cols > 1000
        || summary.rows == 0
        || summary.rows > 1000
        || !matches!(summary.status.as_str(), "running" | "exited")
        || summary.scrollback_bytes > 512 * 1024
        || summary.backend.len() > 80;
    if invalid {
        return Err(TransportError::new(
            TransportErrorCode::InvalidPayload,
            "The sidecar returned an invalid terminal summary",
        ));
    }
    Ok(summary)
}

/// Fetches terminal tabs via `GET /v1/terminals`.
pub async fn fetch_terminals(
    provider: &dyn ConnectionProvider,
) -> Result<Vec<TerminalSummary>, TransportError> {
    let raw: TerminalsResponse = get_json(provider, "/v1/terminals").await?;
    if raw.terminals.len() > 32 {
        return Err(TransportError::new(
            TransportErrorCode::InvalidPayload,
            "The sidecar returned too many terminal tabs",
        ));
    }
    raw.terminals
        .into_iter()
        .map(validate_terminal_summary)
        .collect()
}

/// Creates a terminal tab via `POST /v1/terminals`.
pub async fn create_terminal(
    provider: &dyn ConnectionProvider,
    cwd: Option<&str>,
    shell: Option<&str>,
    cols: Option<u32>,
    rows: Option<u32>,
) -> Result<TerminalSummary, TransportError> {
    if cwd.is_some_and(|value| {
        value.is_empty() || value.len() > 1024 || value.contains(char::from(0))
    }) {
        return Err(TransportError::new(
            TransportErrorCode::InvalidPayload,
            "The terminal cwd is not valid",
        ));
    }
    if shell
        .is_some_and(|value| value.is_empty() || value.len() > 200 || value.contains(char::from(0)))
    {
        return Err(TransportError::new(
            TransportErrorCode::InvalidPayload,
            "The terminal shell is not valid",
        ));
    }
    if cols.is_some_and(|value| !(1..=1000).contains(&value))
        || rows.is_some_and(|value| !(1..=1000).contains(&value))
    {
        return Err(TransportError::new(
            TransportErrorCode::InvalidPayload,
            "Terminal dimensions must be between 1 and 1000",
        ));
    }
    let mut body = serde_json::Map::new();
    if let Some(cwd) = cwd {
        body.insert("cwd".to_owned(), serde_json::Value::String(cwd.to_owned()));
    }
    if let Some(shell) = shell {
        body.insert(
            "shell".to_owned(),
            serde_json::Value::String(shell.to_owned()),
        );
    }
    if let Some(cols) = cols {
        body.insert("cols".to_owned(), serde_json::json!(cols));
    }
    if let Some(rows) = rows {
        body.insert("rows".to_owned(), serde_json::json!(rows));
    }
    let payload = serde_json::Value::Object(body).to_string();
    let raw: TerminalSummary =
        send_write(provider, "POST", "/v1/terminals", Some(&payload)).await?;
    validate_terminal_summary(raw)
}

/// Fetches one terminal tab's bounded output.
pub async fn fetch_terminal_output(
    provider: &dyn ConnectionProvider,
    terminal_id: &str,
) -> Result<TerminalOutput, TransportError> {
    validate_workspace_id(terminal_id)?;
    let path = format!("/v1/terminals/{terminal_id}/output");
    let raw: TerminalOutput = get_json(provider, &path).await?;
    let summary = validate_terminal_summary(raw.summary)?;
    if raw.output.len() > 512 * 1024 {
        return Err(TransportError::new(
            TransportErrorCode::InvalidPayload,
            "The sidecar returned oversized terminal output",
        ));
    }
    Ok(TerminalOutput {
        summary,
        output: raw.output,
    })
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

#[cfg(test)]
mod activity_tests {
    use super::*;

    fn sample_item(id: &str, read: bool) -> ActivityRecord {
        ActivityRecord {
            id: id.to_owned(),
            kind: "run-completed".to_owned(),
            session_id: Some("session-1".to_owned()),
            run_id: Some("run-1".to_owned()),
            summary: "Run completed".to_owned(),
            created_at: 10,
            read_at: if read { Some(20) } else { None },
        }
    }

    #[test]
    fn validates_activity_feed_shape_and_unread_consistency() {
        let valid = ActivityFeedResponse {
            items: vec![sample_item("activity-1", false)],
            unread_count: 1,
        };
        assert!(validate_activity_feed(valid).is_ok());

        let inconsistent = ActivityFeedResponse {
            items: vec![sample_item("activity-1", false)],
            unread_count: 0,
        };
        assert!(validate_activity_feed(inconsistent).is_err());

        let mut bad_item = sample_item("activity-1", false);
        bad_item.summary = String::new();
        assert!(
            validate_activity_feed(ActivityFeedResponse {
                items: vec![bad_item],
                unread_count: 1,
            })
            .is_err()
        );

        let too_many = ActivityFeedResponse {
            items: (0..201)
                .map(|index| sample_item(&format!("activity-{index}"), true))
                .collect(),
            unread_count: 0,
        };
        assert!(validate_activity_feed(too_many).is_err());
    }
}

#[cfg(test)]
mod workspace_tests {
    use super::*;
    use crate::contracts::WorkspaceStorageArea;

    fn workspace(id: &str) -> WorkspaceRecord {
        WorkspaceRecord {
            id: id.to_owned(),
            path: "/tmp/project".to_owned(),
            name: "project".to_owned(),
            trusted: true,
            pinned: false,
            created_at: 1,
            last_opened_at: 2,
        }
    }

    #[test]
    fn validates_workspace_records_and_storage_stats() {
        let valid = WorkspacesResponse {
            workspaces: vec![workspace("workspace-1")],
        };
        assert!(validate_workspaces(valid).is_ok());

        let bad_id = WorkspacesResponse {
            workspaces: vec![workspace("bad id!")],
        };
        assert!(validate_workspaces(bad_id).is_err());

        let mut bad_path = workspace("workspace-1");
        bad_path.path = String::new();
        assert!(
            validate_workspaces(WorkspacesResponse {
                workspaces: vec![bad_path],
            })
            .is_err()
        );

        let stats = WorkspaceStorageStats {
            total_bytes: 10,
            total_files: 2,
            areas: vec![
                WorkspaceStorageArea {
                    area: "lifecycle".to_owned(),
                    bytes: 4,
                    files: 1,
                },
                WorkspaceStorageArea {
                    area: "skills".to_owned(),
                    bytes: 6,
                    files: 1,
                },
            ],
        };
        assert!(validate_workspace_storage(stats).is_ok());

        let inconsistent = WorkspaceStorageStats {
            total_bytes: 1,
            total_files: 1,
            areas: vec![WorkspaceStorageArea {
                area: "lifecycle".to_owned(),
                bytes: 2,
                files: 1,
            }],
        };
        assert!(validate_workspace_storage(inconsistent).is_err());
    }
}

#[cfg(test)]
mod workspace_scripts_tests {
    use super::*;

    #[test]
    fn validates_workspace_groups_and_project_scripts() {
        let groups = WorkspaceGroupsResponse {
            groups: vec![WorkspaceGroupRecord {
                id: "group-1".to_owned(),
                name: "Backend".to_owned(),
                created_at: 1,
                workspace_ids: vec!["workspace-1".to_owned()],
            }],
        };
        assert!(validate_workspace_groups(groups).is_ok());

        let bad_member = WorkspaceGroupsResponse {
            groups: vec![WorkspaceGroupRecord {
                id: "group-1".to_owned(),
                name: "Backend".to_owned(),
                created_at: 1,
                workspace_ids: vec!["bad id".to_owned()],
            }],
        };
        assert!(validate_workspace_groups(bad_member).is_err());

        let scripts = ProjectScriptsResponse {
            items: vec![ProjectScript {
                name: "Build".to_owned(),
                command: "bun run build".to_owned(),
                setup: true,
            }],
        };
        assert!(validate_project_scripts(scripts).is_ok());

        let multiline = ProjectScriptsResponse {
            items: vec![ProjectScript {
                name: "Build".to_owned(),
                command: "line1\nline2".to_owned(),
                setup: false,
            }],
        };
        assert!(validate_project_scripts(multiline).is_err());

        let too_many = ProjectScriptsResponse {
            items: (0..31)
                .map(|index| ProjectScript {
                    name: format!("script-{index}"),
                    command: "echo ok".to_owned(),
                    setup: false,
                })
                .collect(),
        };
        assert!(validate_project_scripts(too_many).is_err());
    }
}

#[cfg(test)]
mod workspace_files_git_tests {
    use super::*;
    use crate::contracts::GitStatusFile;

    #[test]
    fn validates_file_tree_search_and_git_payloads() {
        let tree = WorkspaceTreeResponse {
            nodes: vec![WorkspaceFileNode {
                path: "src/app.ts".to_owned(),
                name: "app.ts".to_owned(),
                kind: "file".to_owned(),
                size: Some(10),
            }],
        };
        assert!(validate_workspace_tree(tree).is_ok());
        let escaped = WorkspaceTreeResponse {
            nodes: vec![WorkspaceFileNode {
                path: "../escape.ts".to_owned(),
                name: "escape.ts".to_owned(),
                kind: "file".to_owned(),
                size: None,
            }],
        };
        assert!(validate_workspace_tree(escaped).is_err());

        let search = WorkspaceSearchResponse {
            matches: vec![WorkspaceSearchMatch {
                path: "src/app.ts".to_owned(),
                kind: "content".to_owned(),
                line: Some(3),
                preview: Some("needle".to_owned()),
            }],
        };
        assert!(validate_workspace_search(search).is_ok());

        let status = GitStatus {
            branch: Some("main".to_owned()),
            upstream: None,
            clean: false,
            files: vec![GitStatusFile {
                path: "src/app.ts".to_owned(),
                index_status: " ".to_owned(),
                worktree_status: "M".to_owned(),
                untracked: false,
            }],
        };
        assert!(validate_git_status(status).is_ok());
        let bad_status = GitStatus {
            branch: None,
            upstream: None,
            clean: false,
            files: vec![GitStatusFile {
                path: "/abs".to_owned(),
                index_status: " ".to_owned(),
                worktree_status: "M".to_owned(),
                untracked: false,
            }],
        };
        assert!(validate_git_status(bad_status).is_err());
    }
}

#[cfg(test)]
mod workspace_changes_tests {
    use super::*;
    use crate::contracts::{ChangeFile, DiffHunk, DiffLine, DiffSideBySideRow};

    #[test]
    fn validates_change_lists_and_parsed_diffs() {
        let changes = WorkspaceChangesResponse {
            changes: vec![ChangeFile {
                path: "src/app.ts".to_owned(),
                status: "modified".to_owned(),
                staged: false,
                digest: Some("a".repeat(64)),
                untracked: false,
            }],
        };
        assert!(validate_workspace_changes(changes).is_ok());

        let bad_digest = WorkspaceChangesResponse {
            changes: vec![ChangeFile {
                path: "src/app.ts".to_owned(),
                status: "modified".to_owned(),
                staged: false,
                digest: Some("not-a-digest".to_owned()),
                untracked: false,
            }],
        };
        assert!(validate_workspace_changes(bad_digest).is_err());

        let diff = ChangeDiff {
            path: "src/app.ts".to_owned(),
            staged: vec![],
            unstaged: vec![ParsedFileDiff {
                old_path: "src/app.ts".to_owned(),
                new_path: "src/app.ts".to_owned(),
                binary: false,
                additions: 1,
                deletions: 0,
                hunks: vec![DiffHunk {
                    header: "@@ -1 +1,2 @@".to_owned(),
                    old_start: 1,
                    old_count: 1,
                    new_start: 1,
                    new_count: 2,
                    lines: vec![DiffLine {
                        kind: "add".to_owned(),
                        old_line: None,
                        new_line: Some(2),
                        text: "line".to_owned(),
                    }],
                    side_by_side: vec![DiffSideBySideRow {
                        kind: "change".to_owned(),
                        left: None,
                        right: Some(crate::contracts::DiffSide {
                            line: 2,
                            text: "line".to_owned(),
                        }),
                    }],
                }],
            }],
        };
        assert!(validate_change_diff(diff).is_ok());

        let bad_kind = ChangeDiff {
            path: "src/app.ts".to_owned(),
            staged: vec![],
            unstaged: vec![ParsedFileDiff {
                old_path: "src/app.ts".to_owned(),
                new_path: "src/app.ts".to_owned(),
                binary: false,
                additions: 0,
                deletions: 0,
                hunks: vec![DiffHunk {
                    header: "@@ -1 +1 @@".to_owned(),
                    old_start: 1,
                    old_count: 1,
                    new_start: 1,
                    new_count: 1,
                    lines: vec![DiffLine {
                        kind: "bogus".to_owned(),
                        old_line: Some(1),
                        new_line: Some(1),
                        text: "x".to_owned(),
                    }],
                    side_by_side: vec![],
                }],
            }],
        };
        assert!(validate_change_diff(bad_kind).is_err());

        let escaped = ChangeDiff {
            path: "../escape".to_owned(),
            staged: vec![],
            unstaged: vec![],
        };
        assert!(validate_change_diff(escaped).is_err());
    }
}

#[cfg(test)]
mod terminal_preview_tests {
    use super::*;

    fn terminal() -> TerminalSummary {
        TerminalSummary {
            id: "terminal-1".to_owned(),
            title: "Terminal 1".to_owned(),
            cwd: "/tmp/project".to_owned(),
            shell: "/bin/bash".to_owned(),
            cols: 80,
            rows: 24,
            status: "running".to_owned(),
            exit_code: None,
            signal: None,
            started_at: 1,
            updated_at: 2,
            shared: false,
            scrollback_bytes: 0,
            scrollback_truncated: false,
            backend: "fake".to_owned(),
        }
    }

    #[test]
    fn validates_terminal_summary_bounds() {
        assert!(validate_terminal_summary(terminal()).is_ok());

        let mut bad_id = terminal();
        bad_id.id = "bad id".to_owned();
        assert!(validate_terminal_summary(bad_id).is_err());

        let mut zero_cols = terminal();
        zero_cols.cols = 0;
        assert!(validate_terminal_summary(zero_cols).is_err());

        let mut bad_status = terminal();
        bad_status.status = "unknown".to_owned();
        assert!(validate_terminal_summary(bad_status).is_err());

        let mut huge_scrollback = terminal();
        huge_scrollback.scrollback_bytes = 600 * 1024;
        assert!(validate_terminal_summary(huge_scrollback).is_err());
    }
}
