//! Typed payloads shared by the native host, its platform adapters, and the UI.
//!
//! This module is a leaf: it depends on serialization only, never on the
//! platform adapters or on a feature view. Secrets never appear here — the
//! session token stays inside the host runtime, and every status message is
//! passed through [`sanitize_detail`] before it is stored or rendered.

use std::fmt;

use serde::{Deserialize, Serialize};

/// Machine-readable failure category shared by every host operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TypedErrorCode {
    NotRunning,
    StartupFailed,
    HealthCheckFailed,
    RestartFailed,
    MaxRestartsExceeded,
    LockPoisoned,
    ProcessSpawnFailed,
    BunMissing,
    InvalidHandshake,
    ShutdownFailed,
    KeychainError,
    VaultStartupFailed,
    GatewayNotConfigured,
    GatewayStartupFailed,
    GatewayVersionMismatch,
    GatewayAuthFailed,
    GatewayUnavailable,
    GatewayArtifactMissing,
    GatewayArtifactInvalid,
    GatewayArtifactTampered,
    GatewayArtifactIncompatible,
    GatewayOwnershipConflict,
    GatewayDockerUnavailable,
    GatewayCredentialError,
    GatewayPermissionsFailed,
    GatewayEncryptionKeyMissing,
    GatewayCleanupPending,
    InvalidExternalUrl,
    BrowserOpenFailed,
}

/// Failure with a stable code and a human-readable, secret-free message.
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
            message: sanitize_detail(&message.into()),
        }
    }
}

impl fmt::Display for TypedError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}: {}", self.code, self.message)
    }
}

impl std::error::Error for TypedError {}

/// Authenticated loopback endpoint of the running Bun sidecar.
///
/// `Debug` is implemented by hand so logging a connection never reveals the
/// bearer session token.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SidecarConnection {
    pub base_url: String,
    pub token: String,
}

impl fmt::Debug for SidecarConnection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SidecarConnection")
            .field("base_url", &self.base_url)
            .field(
                "token",
                &if self.token.is_empty() {
                    "unset"
                } else {
                    "set"
                },
            )
            .finish()
    }
}

/// Supplies the current authenticated sidecar connection.
///
/// Kept in `contracts` so `platform` can implement it and `transport` can
/// consume it without introducing a cross-layer dependency between them.
pub trait ConnectionProvider: Send + Sync {
    fn current_connection(&self) -> Result<SidecarConnection, TypedError>;
}

/// Lifecycle of the supervised Bun child process.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SidecarLifecycleState {
    Starting,
    Running,
    Restarting,
    Stopped,
    Error,
}

/// UI-safe projection of the supervisor. Deliberately excludes the token.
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

/// State of the loopback credential vault bridge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VaultState {
    Starting,
    Ready,
    Stopped,
    Error,
}

/// UI-safe projection of the vault bridge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VaultStatus {
    pub state: VaultState,
    pub port: Option<u16>,
    pub last_error: Option<String>,
}

impl Default for VaultStatus {
    fn default() -> Self {
        Self {
            state: VaultState::Stopped,
            port: None,
            last_error: None,
        }
    }
}

/// Ownership mode of the internal connection gateway.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GatewayMode {
    Managed,
    External,
    Unconfigured,
}

/// Lifecycle of the host-owned managed connection gateway.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GatewayLifecycleState {
    Starting,
    Running,
    Restarting,
    Stopped,
    CleanupPending,
    Error,
}

/// UI-safe projection of the connection gateway. Deliberately excludes credentials.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GatewayStatus {
    pub mode: GatewayMode,
    pub state: GatewayLifecycleState,
    pub port: Option<u16>,
    pub version: Option<String>,
    #[serde(default)]
    pub inference_ready: bool,
    #[serde(default)]
    pub gateway_id: Option<String>,
    pub restart_count: u32,
    pub last_error: Option<String>,
}

impl Default for GatewayStatus {
    fn default() -> Self {
        Self {
            mode: GatewayMode::Unconfigured,
            state: GatewayLifecycleState::Stopped,
            port: None,
            version: None,
            inference_ready: false,
            gateway_id: None,
            restart_count: 0,
            last_error: None,
        }
    }
}

/// UI-safe health summary of saved provider connections.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProviderConnectionHealth {
    NotLoaded,
    Loading,
    Failed(String),
    Summary {
        total: usize,
        healthy: usize,
        stale: usize,
        recovery: usize,
        in_progress: usize,
        disconnected: usize,
    },
}

/// Everything the shell may display about the background host.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostStatus {
    pub sidecar: SidecarStatus,
    pub vault: VaultStatus,
    #[serde(default)]
    pub gateway: GatewayStatus,
}

/// Single stdout JSON line the sidecar writes once its listener is bound.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ReadyHandshake {
    #[serde(rename = "type")]
    pub kind: String,
    pub host: String,
    pub port: u16,
}

/// Body of the authenticated `GET /health` probe.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HealthResponse {
    pub status: String,
    pub port: u16,
    pub uptime_ms: u64,
}

/// Validates a single stdout JSON handshake line emitted by the Bun sidecar.
pub fn validate_ready_handshake(line: &str) -> Result<ReadyHandshake, TypedError> {
    let parsed: ReadyHandshake = serde_json::from_str(line.trim()).map_err(|error| {
        TypedError::new(
            TypedErrorCode::InvalidHandshake,
            format!("Invalid sidecar ready handshake JSON: {error}"),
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

/// One entry of `GET /v1/providers/catalog`.
///
/// Field names match the sidecar's camelCase JSON so the payload deserializes
/// directly; the transport validates every field before the UI sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderCatalogEntry {
    pub id: String,
    pub display_name: String,
    pub kind: String,
    pub configured: bool,
}

/// Body of the authenticated `GET /v1/providers/catalog` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderCatalogResponse {
    pub providers: Vec<ProviderCatalogEntry>,
}

/// Error envelope the sidecar returns for a non-2xx response.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct SidecarErrorResponse {
    pub error: SidecarErrorDetail,
}

/// Inner error object: stable code plus a human-readable message.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct SidecarErrorDetail {
    pub code: String,
    pub message: String,
}

/// One provider connection as the sidecar exposes it.
///
/// Mirrors `PublicProviderConnection`: no credential, no key name, no token.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderConnection {
    pub id: String,
    pub provider_id: String,
    pub display_name: String,
    pub kind: String,
    pub status: String,
    pub model_ids: Vec<String>,
    #[serde(default)]
    pub stale: bool,
    #[serde(default)]
    pub cleanup_pending: bool,
}

/// Body of `GET /v1/provider-connections`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ProviderConnectionsResponse {
    pub connections: Vec<ProviderConnection>,
}

/// One model in a provider's discovered catalog.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredModel {
    pub id: String,
    pub provider: String,
    pub kind: String,
}

/// Body of `GET /v1/provider-connections/{id}/models` and its refresh route.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredModelCatalog {
    pub provider_id: String,
    pub models: Vec<DiscoveredModel>,
    pub source: String,
    #[serde(default)]
    pub stale: bool,
    pub fetched_at: u64,
}

/// Request body for `POST /v1/provider-connections`.
///
/// The API key is borrowed for the request only; it is never stored in a
/// contract value that outlives the call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionInput {
    pub provider_id: String,
    pub display_name: String,
    pub api_key: String,
    #[serde(rename = "baseURL", skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub custom_base_provider: Option<String>,
}

/// Request body for `POST /v1/provider-connections/{id}/rotate`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RotateKeyInput {
    pub api_key: String,
}

/// Error payload carried by an SSE `error` frame.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SidecarSseError {
    pub kind: String,
    pub message: String,
    pub is_retryable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
}

// Conversation stream contracts

/// Request body for `POST /v1/agent/run`.
///
/// Sends `prompt` for a first message and `messages` for history, plus
/// optional limits and tool names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatStreamRequest {
    pub connection_id: String,
    pub model: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub system: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub messages: Option<Vec<ChatHistoryMessage>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_turns: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_duration_ms: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tools: Option<Vec<String>>,
}

/// A single message in the conversation history sent to the sidecar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatHistoryMessage {
    pub role: ChatRole,
    pub content: String,
}

/// Speaker of a chat message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChatRole {
    User,
    Assistant,
}

/// Result of `POST /v1/agent/runs/{id}/cancel`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentRunCancelResult {
    pub run_id: String,
    pub cancelled: bool,
    pub status: String,
    #[serde(default)]
    pub already_terminal: bool,
}

// Workspace manager contracts

/// One recent workspace record returned by `GET /v1/workspaces`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceRecord {
    pub id: String,
    pub path: String,
    pub name: String,
    pub trusted: bool,
    pub pinned: bool,
    pub created_at: u64,
    pub last_opened_at: u64,
}

/// Response of `GET /v1/workspaces`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspacesResponse {
    pub workspaces: Vec<WorkspaceRecord>,
}

/// One bounded storage area in `GET /v1/storage/stats`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceStorageArea {
    pub area: String,
    pub bytes: u64,
    pub files: u64,
}

/// Response of `GET /v1/storage/stats`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceStorageStats {
    pub total_bytes: u64,
    pub total_files: u64,
    pub areas: Vec<WorkspaceStorageArea>,
}

// Workspace groups and project scripts

/// One user project group.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceGroupRecord {
    pub id: String,
    pub name: String,
    pub created_at: u64,
    pub workspace_ids: Vec<String>,
}

/// Response of `GET /v1/workspace-groups`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceGroupsResponse {
    pub groups: Vec<WorkspaceGroupRecord>,
}

/// One user-owned project script (never read from the repository).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectScript {
    pub name: String,
    pub command: String,
    pub setup: bool,
}

/// Response of `GET/PUT /v1/workspaces/{id}/scripts`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectScriptsResponse {
    pub items: Vec<ProjectScript>,
}

/// Result of `POST /v1/workspaces/{id}/scripts/run`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectScriptRunResult {
    pub run_id: String,
    pub name: String,
    pub command: String,
    pub stdout: String,
    pub stderr: String,
    pub exit_code: Option<i64>,
    pub truncated: bool,
    pub timed_out: bool,
}

// Workspace files and git review contracts

/// One relative entry in the workspace file tree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceFileNode {
    pub path: String,
    pub name: String,
    pub kind: String,
    #[serde(default)]
    pub size: Option<u64>,
}

/// Response of `GET /v1/workspace/files/tree`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceTreeResponse {
    pub nodes: Vec<WorkspaceFileNode>,
}

/// One name or content search match.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceSearchMatch {
    pub path: String,
    pub kind: String,
    #[serde(default)]
    pub line: Option<u64>,
    #[serde(default)]
    pub preview: Option<String>,
}

/// Response of `GET /v1/workspace/files/search`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceSearchResponse {
    pub matches: Vec<WorkspaceSearchMatch>,
}

/// One pending file in `GET /v1/workspace/git/status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitStatusFile {
    pub path: String,
    pub index_status: String,
    pub worktree_status: String,
    pub untracked: bool,
}

/// Response of `GET /v1/workspace/git/status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitStatus {
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub upstream: Option<String>,
    pub clean: bool,
    pub files: Vec<GitStatusFile>,
}

/// One commit in `GET /v1/workspace/git/log`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitCommit {
    pub hash: String,
    pub author: String,
    pub authored_at: String,
    pub summary: String,
}

/// One branch in `GET /v1/workspace/git/branches`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitBranch {
    pub name: String,
    pub current: bool,
}

// Workspace changes panel contracts

/// One pending change entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangeFile {
    pub path: String,
    pub status: String,
    pub staged: bool,
    #[serde(default)]
    pub digest: Option<String>,
    pub untracked: bool,
}

/// Response of `GET /v1/workspace/changes`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceChangesResponse {
    pub changes: Vec<ChangeFile>,
}

/// One line inside a parsed diff hunk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffLine {
    pub kind: String,
    #[serde(default)]
    pub old_line: Option<u64>,
    #[serde(default)]
    pub new_line: Option<u64>,
    pub text: String,
}

/// One side cell of a side-by-side diff row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffSide {
    pub line: u64,
    pub text: String,
}

/// One side-by-side diff row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffSideBySideRow {
    pub kind: String,
    #[serde(default)]
    pub left: Option<DiffSide>,
    #[serde(default)]
    pub right: Option<DiffSide>,
}

/// One parsed diff hunk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffHunk {
    pub header: String,
    pub old_start: u64,
    pub old_count: u64,
    pub new_start: u64,
    pub new_count: u64,
    pub lines: Vec<DiffLine>,
    pub side_by_side: Vec<DiffSideBySideRow>,
}

/// One parsed file diff.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParsedFileDiff {
    pub old_path: String,
    pub new_path: String,
    pub binary: bool,
    pub additions: u64,
    pub deletions: u64,
    pub hunks: Vec<DiffHunk>,
}

/// Response of `GET /v1/workspace/changes/diff`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangeDiff {
    pub path: String,
    pub staged: Vec<ParsedFileDiff>,
    pub unstaged: Vec<ParsedFileDiff>,
}

/// Response of `POST /v1/workspace/changes/revert`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangeRevertResult {
    pub path: String,
    pub reverted: bool,
}

// Terminal and preview contracts

/// One terminal tab summary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalSummary {
    pub id: String,
    pub title: String,
    pub cwd: String,
    pub shell: String,
    pub cols: u32,
    pub rows: u32,
    pub status: String,
    #[serde(default)]
    pub exit_code: Option<i64>,
    #[serde(default)]
    pub signal: Option<String>,
    pub started_at: u64,
    pub updated_at: u64,
    pub shared: bool,
    pub scrollback_bytes: u64,
    pub scrollback_truncated: bool,
    pub backend: String,
}

/// Response of `GET /v1/terminals`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalsResponse {
    pub terminals: Vec<TerminalSummary>,
}

/// Terminal summary plus bounded scrollback output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalOutput {
    #[serde(flatten)]
    pub summary: TerminalSummary,
    pub output: String,
}

/// One-time preview origin ticket.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewTicket {
    pub ticket: String,
    pub port: u32,
    pub viewport: String,
    pub expires_at: u64,
    pub url: String,
}

// Activity feed contracts

/// One persisted sidecar activity record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivityRecord {
    pub id: String,
    pub kind: String,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub run_id: Option<String>,
    pub summary: String,
    pub created_at: u64,
    #[serde(default)]
    pub read_at: Option<u64>,
}

/// Response of `GET /v1/activity`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivityFeedResponse {
    pub items: Vec<ActivityRecord>,
    pub unread_count: u64,
}

/// Response of `POST /v1/activity/read`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivityMarkReadResult {
    pub updated: u64,
    pub unread_count: u64,
}

// Approval contracts

/// Risk label the sidecar attaches to a pending approval request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ApprovalRisk {
    #[serde(rename = "low")]
    Low,
    #[serde(rename = "medium")]
    Medium,
    #[serde(rename = "high")]
    High,
}

impl ApprovalRisk {
    pub fn label(self) -> &'static str {
        match self {
            Self::Low => "Low risk",
            Self::Medium => "Medium risk",
            Self::High => "High risk",
        }
    }

    /// Parses the sidecar label; unknown labels fail closed to high risk.
    pub fn parse(text: &str) -> Self {
        match text {
            "low" => Self::Low,
            "medium" => Self::Medium,
            _ => Self::High,
        }
    }
}

/// One pending approval from the `approval-requested` run event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalRequest {
    pub approval_id: String,
    pub tool_call_id: String,
    pub tool_name: String,
    pub risk_level: ApprovalRisk,
    pub expires_at: Option<u64>,
    pub action_preview: String,
}

/// How the user answered an approval dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalChoice {
    ApproveOnce,
    ApproveScoped,
    Deny,
}

impl ApprovalChoice {
    pub fn decision(self) -> &'static str {
        match self {
            Self::ApproveOnce | Self::ApproveScoped => "approved",
            Self::Deny => "denied",
        }
    }

    pub fn scope(self) -> Option<&'static str> {
        match self {
            Self::ApproveScoped => Some("session"),
            Self::ApproveOnce | Self::Deny => None,
        }
    }
}

/// Result of `POST /v1/approvals/{id}/decisions`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalRecord {
    pub id: String,
    pub status: String,
    #[serde(default)]
    pub tool_name: String,
    #[serde(default)]
    pub run_id: String,
}

/// Token usage from the sidecar finish events. Absent fields are unknown;
/// a present zero is a measured zero.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct TokenUsage {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_read_input_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_write_input_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_tokens: Option<u64>,
    /// Reported cost in USD; `None` means unknown and is never shown as zero.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cost: Option<f64>,
}

impl TokenUsage {
    /// Total tokens, falling back to input + output when the sidecar omits it.
    pub fn total(&self) -> Option<u64> {
        self.total_tokens
            .or_else(|| match (self.input_tokens, self.output_tokens) {
                (Some(input), Some(output)) => Some(input + output),
                _ => None,
            })
    }

    /// One-line label for the transcript footer, if anything was reported.
    pub fn label(&self) -> Option<String> {
        if let Some(total) = self.total() {
            return Some(format!("{total} tokens"));
        }
        match (self.input_tokens, self.output_tokens) {
            (None, None) => None,
            (input, output) => {
                let mut parts = Vec::new();
                if let Some(input) = input {
                    parts.push(format!("{input} in"));
                }
                if let Some(output) = output {
                    parts.push(format!("{output} out"));
                }
                Some(parts.join(" / "))
            }
        }
    }

    /// Whether any meter value (tokens or cost) was reported.
    pub fn has_any(&self) -> bool {
        self.input_tokens.is_some()
            || self.output_tokens.is_some()
            || self.total_tokens.is_some()
            || self.reasoning_tokens.is_some()
            || self.cache_read_input_tokens.is_some()
            || self.cache_write_input_tokens.is_some()
            || self.context_tokens.is_some()
            || self.cost_label().is_some()
    }

    /// Display cost; invalid or negative numbers are treated as unknown.
    pub fn cost_label(&self) -> Option<String> {
        let cost = self.cost?;
        if !cost.is_finite() || cost < 0.0 {
            return None;
        }
        if cost == 0.0 {
            return Some("$0.00".to_owned());
        }
        if cost < 0.01 {
            return Some(format!("${cost:.4}"));
        }
        Some(format!("${cost:.2}"))
    }
}

/// Finish reason detail carried by `finish`, `turn-finish`, and `run-finish`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FinishDetail {
    pub reason: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// Terminal status of an agent run, as reported by `run-finish`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentRunTerminalStatus {
    Completed,
    MaxTurns,
    Timeout,
    Cancelled,
    Error,
}

impl AgentRunTerminalStatus {
    /// Parses a `run-finish` status, defaulting to `Error` for an unknown value.
    pub fn parse(raw: &str) -> Self {
        match raw {
            "completed" => Self::Completed,
            "max_turns" => Self::MaxTurns,
            "timeout" => Self::Timeout,
            "cancelled" => Self::Cancelled,
            _ => Self::Error,
        }
    }

    /// User-facing label for a run that ended in this status.
    pub fn label(self) -> &'static str {
        match self {
            Self::Completed => "Completed",
            Self::MaxTurns => "Max turns reached",
            Self::Timeout => "Timed out",
            Self::Cancelled => "Cancelled",
            Self::Error => "Agent run failed",
        }
    }
}

/// Run status while streaming, or a terminal status once finished.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentRunStatus {
    Starting,
    RunningModel,
    RunningTools,
    Completed,
    MaxTurns,
    Timeout,
    Cancelled,
    Error,
}

impl AgentRunStatus {
    /// The terminal status this state represents, if any.
    pub fn terminal(self) -> Option<AgentRunTerminalStatus> {
        match self {
            Self::Starting | Self::RunningModel | Self::RunningTools => None,
            Self::Completed => Some(AgentRunTerminalStatus::Completed),
            Self::MaxTurns => Some(AgentRunTerminalStatus::MaxTurns),
            Self::Timeout => Some(AgentRunTerminalStatus::Timeout),
            Self::Cancelled => Some(AgentRunTerminalStatus::Cancelled),
            Self::Error => Some(AgentRunTerminalStatus::Error),
        }
    }

    /// True once the run can no longer change.
    pub fn is_terminal(self) -> bool {
        self.terminal().is_some()
    }

    /// Short label for the transcript footer.
    pub fn label(self) -> &'static str {
        match self {
            Self::Starting => "Starting",
            Self::RunningModel => "Thinking",
            Self::RunningTools => "Running tools",
            Self::Completed => "Completed",
            Self::MaxTurns => "Max turns",
            Self::Timeout => "Timed out",
            Self::Cancelled => "Cancelled",
            Self::Error => "Failed",
        }
    }
}

/// Status of one tool call in the transcript.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolCallStatus {
    Running,
    Complete,
    Error,
}

impl ToolCallStatus {
    /// Short label for a tool row.
    pub fn label(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Complete => "complete",
            Self::Error => "failed",
        }
    }
}

/// One tool invocation shown in the transcript.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentToolCallEntry {
    pub id: String,
    pub turn: u32,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_error: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider_executed: Option<bool>,
    pub status: ToolCallStatus,
    pub started_at: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<u64>,
    /// Length in bytes of the assistant text already accumulated when this
    /// call started. It anchors the call between the text that preceded it
    /// and the text that follows, so activity renders in execution order.
    #[serde(default)]
    pub text_offset: usize,
}

impl AgentToolCallEntry {
    /// True while the tool has neither succeeded nor failed.
    pub fn is_in_flight(&self) -> bool {
        self.status == ToolCallStatus::Running
    }
}

/// One reasoning ("Thought process") segment recorded during an agent turn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentReasoningEntry {
    pub id: String,
    pub turn: u32,
    pub text: String,
    pub is_complete: bool,
    pub started_at: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<u64>,
    /// Length in bytes of assistant text already accumulated when this
    /// reasoning segment started, anchoring it chronologically in the turn.
    #[serde(default)]
    pub text_offset: usize,
}

impl AgentReasoningEntry {
    /// True while the model is still streaming this reasoning block.
    pub fn is_in_flight(&self) -> bool {
        !self.is_complete
    }
}

/// Agent run metadata attached to an assistant message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentRunMetadata {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    pub status: AgentRunStatus,
    pub turn: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_turns: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_duration_ms: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_at: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finish: Option<FinishDetail>,
}

impl AgentRunMetadata {
    /// A fresh metadata value for the first turn of a run.
    pub fn starting() -> Self {
        Self {
            run_id: None,
            status: AgentRunStatus::Starting,
            turn: 0,
            max_turns: None,
            max_duration_ms: None,
            started_at: None,
            duration_ms: None,
            finish: None,
        }
    }

    /// Marks a non-terminal run as errored; a terminal run is left untouched.
    pub fn mark_errored(mut self) -> Self {
        if !self.status.is_terminal() {
            self.status = AgentRunStatus::Error;
        }
        self
    }
}

/// Removes bearer-token-shaped runs from any text that may reach the UI or a log.
///
/// Session tokens are 64 lowercase hex characters; redacting every long hex run
/// keeps a leaked token out of a status line even if an adapter embeds one by
/// accident.
pub fn sanitize_detail(message: &str) -> String {
    const MIN_SECRET_RUN: usize = 32;

    let mut sanitized = String::with_capacity(message.len());
    let mut hex_run = String::new();

    for character in message.chars() {
        if character.is_ascii_hexdigit() {
            hex_run.push(character);
            continue;
        }
        push_redacted(&mut sanitized, &mut hex_run, MIN_SECRET_RUN);
        sanitized.push(character);
    }
    push_redacted(&mut sanitized, &mut hex_run, MIN_SECRET_RUN);

    sanitized
}

fn push_redacted(sanitized: &mut String, hex_run: &mut String, min_secret_run: usize) {
    if hex_run.len() >= min_secret_run {
        sanitized.push_str("[redacted]");
    } else {
        sanitized.push_str(hex_run);
    }
    hex_run.clear();
}

/// Assistant message metadata: which provider/model answered, and the request
/// identity so a late event can be matched to its message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssistantMessageMetadata {
    pub provider_id: String,
    pub model_id: String,
    pub request_id: String,
    pub started_at: u64,
}

/// One message in the transcript.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatMessage {
    pub id: String,
    pub role: ChatRole,
    pub content: String,
    #[serde(default)]
    pub is_streaming: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<SidecarSseError>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metadata: Option<AssistantMessageMetadata>,
    #[serde(default)]
    pub tool_calls: Vec<AgentToolCallEntry>,
    #[serde(default)]
    pub reasoning_steps: Vec<AgentReasoningEntry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_run: Option<AgentRunMetadata>,
    /// Token usage the sidecar reported for this response, when it did.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage: Option<TokenUsage>,
    /// Documents the user attached to this message, shown as chips in the transcript.
    #[serde(default)]
    pub attachments: Vec<DocumentAttachment>,
}

/// Summary of a document attached to a user message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentAttachment {
    pub name: String,
    pub pages: u32,
    pub characters: u32,
    pub truncated: bool,
}

/// Result of `POST /v1/documents/extract` for a user-picked local document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtractedDocument {
    pub name: String,
    pub pages: u32,
    pub ocr_used: bool,
    pub quality_score: f64,
    pub characters: u32,
    pub total_characters: u32,
    pub truncated: bool,
    pub content: String,
}

impl ExtractedDocument {
    /// The transcript chip summary for this document.
    pub fn attachment(&self) -> DocumentAttachment {
        DocumentAttachment {
            name: self.name.clone(),
            pages: self.pages,
            characters: self.characters,
            truncated: self.truncated,
        }
    }

    /// The text the model receives: a tagged block the prompt can refer to.
    pub fn model_block(&self) -> String {
        format!(
            "<document name=\"{}\" pages=\"{}\">\n{}\n</document>",
            self.name, self.pages, self.content
        )
    }
}

impl ChatMessage {
    /// A user message.
    pub fn user(id: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            role: ChatRole::User,
            content: content.into(),
            is_streaming: false,
            error: None,
            metadata: None,
            tool_calls: Vec::new(),
            reasoning_steps: Vec::new(),
            agent_run: None,
            usage: None,
            attachments: Vec::new(),
        }
    }

    /// A streaming assistant placeholder that will receive deltas.
    pub fn assistant_streaming(
        id: impl Into<String>,
        metadata: AssistantMessageMetadata,
        agent_run: Option<AgentRunMetadata>,
    ) -> Self {
        Self {
            id: id.into(),
            role: ChatRole::Assistant,
            content: String::new(),
            is_streaming: true,
            error: None,
            metadata: Some(metadata),
            tool_calls: Vec::new(),
            reasoning_steps: Vec::new(),
            agent_run,
            usage: None,
            attachments: Vec::new(),
        }
    }

    /// Tool calls still waiting for a result.
    pub fn in_flight_tools(&self) -> Vec<&AgentToolCallEntry> {
        self.tool_calls
            .iter()
            .filter(|tool| tool.is_in_flight())
            .collect()
    }
}

/// One selectable model belonging to an active provider connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelOption {
    pub connection_id: String,
    pub provider_id: String,
    pub provider_name: String,
    pub model_id: String,
}

/// Built-in provider IDs accepted by `POST /v1/provider-connections` using
/// a single API key (mirrored from `apps/sidecar/src/gateway/connections/schemas.ts`).
pub const SIMPLE_API_KEY_PROVIDER_IDS: &[&str] = &[
    "openai",
    "anthropic",
    "gemini",
    "deepseek",
    "groq",
    "mistral",
    "openrouter",
    "xai",
    "cerebras",
    "cohere",
    "perplexity",
    "fireworks",
    "huggingface",
    "minimax",
];

/// Returns `true` when an unconfigured catalog provider supports direct API-key
/// setup without additional gateway/plugin configuration.
pub fn supports_api_key_connect(entry: &ProviderCatalogEntry) -> bool {
    entry.kind == "custom" || SIMPLE_API_KEY_PROVIDER_IDS.contains(&entry.id.as_str())
}

/// Validates a custom provider identifier (`^[a-z0-9_-]{1,64}$`, excluding
/// known built-in IDs if reserving built-in names isn't intended).
pub fn is_valid_provider_slug(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id.chars().all(|character| {
            character.is_ascii_lowercase()
                || character.is_ascii_digit()
                || character == '_'
                || character == '-'
        })
}

/// Capabilities the sidecar reports as enabled for the web tools.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebCapabilityFlags {
    pub web_search: bool,
    pub web_fetch: bool,
    pub web_crawl: bool,
    pub browser_rendering: bool,
    pub pdf_extraction: bool,
    pub ocr: bool,
    pub neural_ranking: bool,
}

/// A capability the sidecar keeps disabled, with the reason it is off.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct WebDisabledCapability {
    pub capability: String,
    pub reason: String,
}

/// The sidecar's `GET /v1/web/capabilities` snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebCapabilityStatus {
    pub provider: String,
    pub engine_version: String,
    pub configured: bool,
    pub profiles: Vec<String>,
    pub capabilities: WebCapabilityFlags,
    pub disabled: Vec<WebDisabledCapability>,
}

fn is_public_ipv4(octets: [u8; 4]) -> bool {
    let [first, second, third, _] = octets;
    !(first == 0
        || first == 10
        || first == 127
        || (first == 100 && (64..128).contains(&second))
        || (first == 169 && second == 254)
        || (first == 172 && (16..32).contains(&second))
        || (first == 192 && second == 168)
        || (first == 192 && second == 0 && third == 0)
        || (first == 192 && second == 0 && third == 2)
        || (first == 192 && second == 88 && third == 99)
        || (first == 198 && (second == 18 || second == 19))
        || (first == 198 && second == 51 && third == 100)
        || (first == 203 && second == 0 && third == 113)
        || first >= 224)
}

fn is_public_ipv6(address: std::net::Ipv6Addr) -> bool {
    if let Some(mapped) = address.to_ipv4_mapped() {
        return is_public_ipv4(mapped.octets());
    }
    let segments = address.segments();
    let first = segments[0];
    if (first & 0xe000) != 0x2000 {
        return false;
    }
    !(address.is_unspecified()
        || address.is_loopback()
        || (first & 0xfe00) == 0xfc00
        || (first & 0xffc0) == 0xfe80
        || (first & 0xffc0) == 0xfec0
        || (first & 0xff00) == 0xff00
        || (first == 0x2001 && segments[1] == 0x0db8)
        || (first == 0x2001 && segments[1] == 0x0002)
        || (first == 0x2001 && segments[1] == 0)
        || (first == 0x2002)
        || (first == 0x0100 && segments[1] == 0 && segments[2] == 0 && segments[3] == 0)
        || (first == 0x3fff && (segments[1] & 0xf000) == 0))
}

/// Validates an HTTPS custom provider base URL using a canonical URL parser.
/// `https://` scheme, <= 2048 bytes, no credentials/query/fragment/whitespace,
/// a DNS hostname or public IP literal, and no local/private-use hostnames.
pub fn is_valid_custom_base_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > 2048
        || trimmed.chars().any(char::is_whitespace)
        || trimmed.chars().any(char::is_control)
    {
        return false;
    }
    let Ok(parsed) = url::Url::parse(trimmed) else {
        return false;
    };
    if parsed.scheme() != "https"
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return false;
    }
    let Some(raw_host) = parsed.host_str() else {
        return false;
    };
    let host = raw_host.trim_end_matches('.');
    if host.is_empty() || host.len() > 253 {
        return false;
    }
    let literal = host
        .strip_prefix('[')
        .and_then(|value| value.strip_suffix(']'))
        .unwrap_or(host);
    if let Ok(address) = literal.parse::<std::net::IpAddr>() {
        return match address {
            std::net::IpAddr::V4(ipv4) => is_public_ipv4(ipv4.octets()),
            std::net::IpAddr::V6(ipv6) => is_public_ipv6(ipv6),
        };
    }
    let lower = host.to_ascii_lowercase();
    if !lower.contains('.')
        || lower == "localhost"
        || lower.ends_with(".localhost")
        || lower.ends_with(".local")
        || lower.ends_with(".internal")
        || lower.ends_with(".home.arpa")
    {
        return false;
    }
    host.split('.').all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .chars()
                .all(|character| character.is_ascii_alphanumeric() || character == '-')
    })
}
