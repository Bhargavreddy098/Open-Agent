//! Domain data models serialized between the openagent server and GPUI frontend.

use crate::extensions::{SkillMode, ToolApprovalDefault};
use crate::ids::{
    AutomationId, CheckpointId, HookId, MessageId, PermissionId, ProviderId, SessionId, SubagentId,
    ToolCallId, WorkspaceId,
};
use crate::messages::ApiKind;
use crate::policy::{ContentOrigin, PolicyGeneration};
use crate::settings::{AppSettings, EffortLevel, PermissionMode};
use crate::stream::AgentExecutionState;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;

/// Bearer authentication token redacted from debug output to prevent secret leaks.
#[derive(Clone, PartialEq, Eq)]
pub struct BearerToken(String);

impl BearerToken {
    /// Wraps a raw bearer token string.
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// Exposes the raw token for authenticated HTTP authorization headers.
    pub fn expose_secret(&self) -> &str {
        &self.0
    }

    /// Returns `true` when the token is empty.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Debug for BearerToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("BearerToken(***)")
    }
}

/// Authentication header strategy used when contacting an LLM gateway or provider.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
pub enum AuthHeaderMode {
    /// Standard `Authorization: Bearer <key>`.
    #[default]
    #[serde(rename = "bearer")]
    Bearer,
    /// Bifrost virtual key `x-bf-vk`.
    #[serde(rename = "x-bf-vk")]
    BifrostVirtualKey,
    /// Anthropic-style `x-api-key`.
    #[serde(rename = "x-api-key")]
    ApiKeyHeader,
    /// Google-style `x-goog-api-key` header used by Gemini.
    #[serde(rename = "x-goog-api-key")]
    GoogleApiKeyHeader,
    /// No authorization header.
    #[serde(rename = "none")]
    None,
}

/// Execution environment backing a session.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum ExecutionEnv {
    /// Direct local filesystem execution.
    #[default]
    Local,
    /// Isolated git worktree.
    Worktree,
    /// Remote SSH host.
    Ssh,
    /// Cloud sandbox.
    Cloud,
}

impl ExecutionEnv {
    /// Returns the concise UI label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Local => "Local",
            Self::Worktree => "Worktree",
            Self::Ssh => "SSH",
            Self::Cloud => "Cloud",
        }
    }
}

/// Author role for a message in a session transcript.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum MessageRole {
    /// Human user prompt.
    User,
    /// Model response.
    Assistant,
    /// System notification or compacted summary.
    System,
}

/// Lifecycle status of a single tool invocation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ToolStatus {
    /// Waiting for user approval.
    PendingApproval,
    /// Currently executing.
    #[default]
    Running,
    /// Completed successfully.
    Completed,
    /// Rejected by user or policy.
    Denied,
    /// Failed with an error.
    Error,
    /// Aborted prior to completion.
    Cancelled,
}

/// Completion state of a plan step.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum PlanStatus {
    /// Queued and not yet started.
    #[default]
    Pending,
    /// Currently active.
    InProgress,
    /// Finished cleanly.
    Completed,
    /// Stopped with failure.
    Failed,
}

/// Decision returned when resolving a tool approval prompt.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum PermissionDecision {
    /// Approve this single invocation only.
    AllowOnce,
    /// Approve matching calls for the remainder of the session.
    AllowSession,
    /// Persist a permanent allow rule.
    AllowAlways,
    /// Reject the invocation.
    Deny,
}

/// One approval decision sent back for a permission request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PermissionResponse {
    /// Decision chosen by the user.
    pub decision: PermissionDecision,
    /// Policy generation carried by the approval request this answers; a
    /// mismatch against the active generation is rejected as stale.
    #[serde(default)]
    pub policy_generation: Option<PolicyGeneration>,
    /// `true` only for a decision explicitly confirmed by the user in the UI.
    /// `AllowAlways` may persist a permanent rule only when this is set.
    #[serde(default)]
    pub confirmed: bool,
}

impl PermissionResponse {
    /// Builds a response that is not confirmed for permanent persistence.
    #[must_use]
    pub const fn new(
        decision: PermissionDecision,
        policy_generation: Option<PolicyGeneration>,
    ) -> Self {
        Self {
            decision,
            policy_generation,
            confirmed: false,
        }
    }

    /// Builds a response the user explicitly confirmed in the UI.
    #[must_use]
    pub const fn confirmed(
        decision: PermissionDecision,
        policy_generation: Option<PolicyGeneration>,
    ) -> Self {
        Self {
            decision,
            policy_generation,
            confirmed: true,
        }
    }

    /// Alias of [`PermissionResponse::confirmed`] that avoids shadowing the
    /// `confirmed` field name at call sites.
    #[must_use]
    pub const fn user_confirmed(
        decision: PermissionDecision,
        policy_generation: Option<PolicyGeneration>,
    ) -> Self {
        Self::confirmed(decision, policy_generation)
    }
}

/// Transport protocol for an MCP server.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum McpTransportKind {
    /// Local stdio subprocess.
    #[default]
    Stdio,
    /// Remote streamable HTTP endpoint.
    Http,
}

/// Opened local project folder.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Workspace {
    /// Stable workspace identifier.
    pub id: WorkspaceId,
    /// Display name derived from the folder basename.
    pub name: String,
    /// Absolute filesystem path.
    pub path: String,
    /// Default detected git branch, if any.
    #[serde(default)]
    pub default_branch: Option<String>,
    /// Last opened epoch timestamp in milliseconds.
    #[serde(default)]
    pub last_opened_at: u64,
}

/// Maximum number of per-run usage records retained on a session.
pub const MAX_SESSION_RUNS: usize = 50;

/// Maximum number of applied run IDs retained for single-apply deduplication.
pub const MAX_APPLIED_RUN_IDS: usize = 200;

/// Maximum number of subagent records retained on a session.
pub const MAX_SESSION_SUBAGENTS: usize = 50;

/// Token, cost, and timing telemetry recorded for a single agent run.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunUsage {
    /// Unique identifier for the run (used for idempotent session and global rollup).
    #[serde(default)]
    pub run_id: String,
    /// Number of model turns executed during the run.
    #[serde(default)]
    pub turns: u64,
    /// Prompt tokens consumed across the run (including subagent prompt tokens).
    #[serde(default)]
    pub input_tokens: u64,
    /// Cached prompt tokens across the run (including subagent cached tokens).
    #[serde(default)]
    pub cached_tokens: u64,
    /// Completion tokens generated across the run (including subagent completion tokens).
    #[serde(default)]
    pub output_tokens: u64,
    /// Prompt context token count observed on the final turn of this run.
    #[serde(default)]
    pub last_context_tokens: u64,
    /// Estimated total USD cost of the run (including subagent cost).
    #[serde(default)]
    pub cost_usd: f64,
    /// Wall-clock duration of the run in seconds.
    #[serde(default)]
    pub elapsed_secs: u64,
    /// Whether token counts were estimated locally rather than reported by the provider.
    #[serde(default)]
    pub estimated: bool,
    /// Subagent prompt token breakdown (already included in `input_tokens`).
    #[serde(default)]
    pub subagent_input_tokens: u64,
    /// Subagent cached token breakdown (already included in `cached_tokens`).
    #[serde(default)]
    pub subagent_cached_tokens: u64,
    /// Subagent output token breakdown (already included in `output_tokens`).
    #[serde(default)]
    pub subagent_output_tokens: u64,
    /// Subagent USD cost breakdown (already included in `cost_usd`).
    #[serde(default)]
    pub subagent_cost_usd: f64,
}

impl RunUsage {
    /// Returns total non-cached plus cached input and output tokens for this run.
    #[must_use]
    pub const fn total_tokens(&self) -> u64 {
        self.input_tokens.saturating_add(self.output_tokens)
    }

    /// Rolls a child subagent's usage once into both main totals and the `subagent_*` breakdown.
    pub fn add_child_usage(&mut self, child: &Self) {
        self.input_tokens = self.input_tokens.saturating_add(child.input_tokens);
        self.cached_tokens = self.cached_tokens.saturating_add(child.cached_tokens);
        self.output_tokens = self.output_tokens.saturating_add(child.output_tokens);
        self.cost_usd += child.cost_usd;

        self.subagent_input_tokens = self
            .subagent_input_tokens
            .saturating_add(child.input_tokens);
        self.subagent_cached_tokens = self
            .subagent_cached_tokens
            .saturating_add(child.cached_tokens);
        self.subagent_output_tokens = self
            .subagent_output_tokens
            .saturating_add(child.output_tokens);
        self.subagent_cost_usd += child.cost_usd;
    }
}

/// Cumulative token, cost, and timing totals across all runs applied to a session.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionUsage {
    /// Total number of runs applied to this session.
    #[serde(default)]
    pub total_runs: u64,
    /// Total model turns executed across applied runs.
    #[serde(default)]
    pub total_turns: u64,
    /// Total prompt tokens consumed across applied runs.
    #[serde(default)]
    pub total_input_tokens: u64,
    /// Total cached prompt tokens across applied runs.
    #[serde(default)]
    pub total_cached_tokens: u64,
    /// Total completion tokens generated across applied runs.
    #[serde(default)]
    pub total_output_tokens: u64,
    /// Total tokens (`total_input_tokens + total_output_tokens`).
    #[serde(default)]
    pub total_tokens: u64,
    /// Total estimated USD cost across applied runs.
    #[serde(default)]
    pub total_cost_usd: f64,
    /// Total wall-clock elapsed seconds across applied runs.
    #[serde(default)]
    pub total_elapsed_secs: u64,
    /// Last non-zero prompt context token count observed in this session.
    #[serde(default)]
    pub last_context_tokens: u64,
}

impl SessionUsage {
    /// Applies a single run's usage metrics into this session aggregate.
    pub fn apply_run(&mut self, run: &RunUsage) {
        self.total_runs = self.total_runs.saturating_add(1);
        self.total_turns = self.total_turns.saturating_add(run.turns);
        self.total_input_tokens = self.total_input_tokens.saturating_add(run.input_tokens);
        self.total_cached_tokens = self.total_cached_tokens.saturating_add(run.cached_tokens);
        self.total_output_tokens = self.total_output_tokens.saturating_add(run.output_tokens);
        self.total_tokens = self
            .total_input_tokens
            .saturating_add(self.total_output_tokens);
        self.total_cost_usd += run.cost_usd;
        self.total_elapsed_secs = self.total_elapsed_secs.saturating_add(run.elapsed_secs);
        if run.last_context_tokens > 0 {
            self.last_context_tokens = run.last_context_tokens;
        }
    }

    /// Returns a combined usage snapshot including an in-flight run without mutating `self`.
    #[must_use]
    pub fn combined_with(&self, active_run: &RunUsage) -> Self {
        let mut combined = self.clone();
        combined.apply_run(active_run);
        combined
    }
}

/// Persisted conversation session summary.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    /// Stable session identifier.
    pub id: SessionId,
    /// User-visible session title.
    pub title: String,
    /// Associated workspace identifier.
    #[serde(default)]
    pub workspace_id: Option<WorkspaceId>,
    /// Associated workspace path.
    #[serde(default)]
    pub workspace_path: Option<String>,
    /// Active git branch for the session.
    #[serde(default)]
    pub branch: Option<String>,
    /// Execution environment mode.
    #[serde(default)]
    pub env: ExecutionEnv,
    /// Selected model identifier.
    #[serde(default)]
    pub model: String,
    /// Stable provider owning the active model, when one is recorded.
    #[serde(default)]
    pub provider_id: Option<ProviderId>,
    /// Permission mode active in this session.
    #[serde(default)]
    pub permission_mode: PermissionMode,
    /// Reasoning effort level active in this session.
    #[serde(default)]
    pub effort: EffortLevel,
    /// Whether the session is pinned in the sidebar.
    #[serde(default)]
    pub pinned: bool,
    /// Whether the session is archived.
    #[serde(default)]
    pub archived: bool,
    /// Updated epoch timestamp in milliseconds.
    #[serde(default)]
    pub updated_at: u64,
    /// Total tokens consumed in this session.
    #[serde(default)]
    pub total_tokens: u64,
    /// Total estimated USD cost in this session.
    #[serde(default)]
    pub total_cost_usd: f64,
    /// Current live plan steps.
    #[serde(default)]
    pub plan: Vec<PlanStep>,
    /// Last known agent execution state.
    #[serde(default)]
    pub last_state: AgentExecutionState,
    /// Cumulative token, cost, and timing usage for this session.
    #[serde(default)]
    pub usage: SessionUsage,
    /// Bounded history of recent per-run usage records.
    #[serde(default)]
    pub runs: Vec<RunUsage>,
    /// Bounded list of run IDs already applied to prevent double counting.
    #[serde(default)]
    pub applied_run_ids: Vec<String>,
    /// Bounded history of subagent records associated with this session.
    #[serde(default)]
    pub subagents: Vec<SubagentRecord>,
}

impl Session {
    /// Applies a run's usage metrics once to this session and the global summary.
    ///
    /// Returns `false` if `run.run_id` is empty or has already been applied to this session.
    /// Enforces [`MAX_APPLIED_RUN_IDS`] and [`MAX_SESSION_RUNS`] ring caps by evicting the oldest
    /// entries, and keeps legacy `total_tokens` and `total_cost_usd` in sync with `usage`.
    pub fn apply_run_usage(&mut self, run: RunUsage, global: &mut UsageSummary) -> bool {
        if run.run_id.is_empty() || self.applied_run_ids.contains(&run.run_id) {
            return false;
        }

        self.applied_run_ids.push(run.run_id.clone());
        if self.applied_run_ids.len() > MAX_APPLIED_RUN_IDS {
            let overflow = self
                .applied_run_ids
                .len()
                .saturating_sub(MAX_APPLIED_RUN_IDS);
            self.applied_run_ids.drain(0..overflow);
        }

        self.usage.apply_run(&run);
        global.apply_run(&run);
        self.total_tokens = self.usage.total_tokens;
        self.total_cost_usd = self.usage.total_cost_usd;

        self.runs.push(run);
        if self.runs.len() > MAX_SESSION_RUNS {
            let overflow = self.runs.len().saturating_sub(MAX_SESSION_RUNS);
            self.runs.drain(0..overflow);
        }

        true
    }
}

/// Individual step in the agent's task plan.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanStep {
    /// Stable step identifier.
    pub id: String,
    /// Step description.
    pub content: String,
    /// Current status of the step.
    #[serde(default)]
    pub status: PlanStatus,
}

/// Semantic category used to select dedicated expandable UI cards for tool calls.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ToolCallCategory {
    /// Reading files, listing directories, or globbing paths.
    FileRead,
    /// Creating, editing, or deleting workspace files.
    FileEdit,
    /// Searching text or regex across code.
    FileSearch,
    /// Shell / terminal command execution.
    Terminal,
    /// Git status, diff, commit, or worktree operations.
    Git,
    /// External MCP server tool invocation.
    Mcp,
    /// Skill activation or plugin execution.
    Skill,
    /// Parallel subagent delegation.
    Subagent,
    /// Automated test, lint, typecheck, or build verification.
    Verification,
    /// Task plan update.
    Planning,
    /// Fallback category for custom tools.
    #[default]
    Other,
}

impl ToolCallCategory {
    /// Returns a compact human-readable label for badges and headers.
    pub const fn label(self) -> &'static str {
        match self {
            Self::FileRead => "Read",
            Self::FileEdit => "Edit",
            Self::FileSearch => "Search",
            Self::Terminal => "Command",
            Self::Git => "Git",
            Self::Mcp => "MCP",
            Self::Skill => "Skill",
            Self::Subagent => "Subagent",
            Self::Verification => "Verify",
            Self::Planning => "Plan",
            Self::Other => "Tool",
        }
    }
}

/// Recorded tool invocation inside a chat message.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolCallRecord {
    /// Stable tool call identifier.
    pub id: ToolCallId,
    /// Registered tool name.
    pub name: String,
    /// Semantic category driving dedicated card rendering.
    #[serde(default)]
    pub category: ToolCallCategory,
    /// Raw JSON arguments passed to the tool.
    #[serde(default)]
    pub args: BTreeMap<String, serde_json::Value>,
    /// Current execution status.
    #[serde(default)]
    pub status: ToolStatus,
    /// Optional truncated output summary.
    #[serde(default)]
    pub result: Option<String>,
    /// Optional failure message.
    #[serde(default)]
    pub error: Option<String>,
    /// Execution duration in milliseconds.
    #[serde(default)]
    pub duration_ms: Option<u64>,
    /// Process exit code for terminal or verification commands.
    #[serde(default)]
    pub exit_code: Option<i32>,
    /// Unified diff preview for file edits and writes.
    #[serde(default)]
    pub diff: Option<String>,
    /// Lines added by this tool call.
    #[serde(default)]
    pub additions: u32,
    /// Lines removed by this tool call.
    #[serde(default)]
    pub deletions: u32,
    /// Owning MCP server name for `mcp__*` invocations.
    #[serde(default)]
    pub server_name: Option<String>,
    /// Number of retry attempts performed.
    #[serde(default)]
    pub retry_count: u32,
}

/// Chat message displayed in the transcript.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatMessage {
    /// Stable message identifier.
    pub id: MessageId,
    /// Owning session identifier.
    pub session_id: SessionId,
    /// Author role.
    pub role: MessageRole,
    /// Markdown body text.
    #[serde(default)]
    pub content: String,
    /// Optional reasoning/thought text.
    #[serde(default)]
    pub reasoning: Option<String>,
    /// Tool calls invoked during this message.
    #[serde(default)]
    pub tool_calls: Vec<ToolCallRecord>,
    /// Optional plan snapshot attached to this message.
    #[serde(default)]
    pub plan: Vec<PlanStep>,
    /// Creation timestamp in milliseconds.
    #[serde(default)]
    pub created_at: u64,
    /// Model identifier that produced the message.
    #[serde(default)]
    pub model: Option<String>,
    /// Optional inline error banner.
    #[serde(default)]
    pub error: Option<String>,
    /// Whether tokens are still streaming.
    #[serde(default)]
    pub is_streaming: bool,
}

/// Pending tool approval prompt raised by the backend.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PermissionRequest {
    /// Unique approval request identifier.
    pub id: PermissionId,
    /// Owning session identifier.
    pub session_id: SessionId,
    /// Tool name awaiting approval.
    pub tool_name: String,
    /// Human-readable reason explaining the request.
    pub reason: String,
    /// Suggested permanent allow rule pattern.
    #[serde(default)]
    pub suggested_rule: String,
    /// Provenance of the content or action that raised the permission request.
    #[serde(default)]
    pub origin: Option<ContentOrigin>,
    /// Absolute working directory the approved operation will run in.
    #[serde(default)]
    pub cwd: Option<String>,
    /// Generation of the effective policy the request was decided under.
    #[serde(default)]
    pub policy_generation: Option<PolicyGeneration>,
    /// Human-readable effective sandbox label for this request.
    #[serde(default)]
    pub effective_sandbox: Option<String>,
    /// Identifier of the run requesting approval.
    #[serde(default)]
    pub run_id: Option<String>,
    /// Ordered subagent run or role identifiers when the request originates inside a subagent.
    #[serde(default)]
    pub subagent_chain: Vec<String>,
}

/// Source of a provider's active credential (never contains raw secret text).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum CredentialSource {
    /// Stored in the OS keychain (`keyring`).
    Keychain,
    /// Loaded from an explicit environment variable (e.g. `BIFROST_VIRTUAL_KEY`).
    Env {
        /// Environment variable name providing the credential.
        var_name: String,
    },
    /// Held in session-only memory because the OS keychain is unavailable.
    SessionMemory,
    /// No credential is currently configured.
    #[default]
    None,
}

impl CredentialSource {
    /// Returns a concise, secret-free label for display in Settings.
    pub fn label(&self) -> String {
        match self {
            Self::Keychain => "OS keychain".to_owned(),
            Self::Env { var_name } => format!("Env: {var_name}"),
            Self::SessionMemory => "Session memory".to_owned(),
            Self::None => "Not configured".to_owned(),
        }
    }
}

/// Masked provider connection returned by the backend (never contains raw keys).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderConnection {
    /// Provider identifier.
    pub id: ProviderId,
    /// Display name.
    pub name: String,
    /// OpenAI-compatible base URL.
    pub base_url: String,
    /// Wire API family used when contacting this provider.
    #[serde(default)]
    pub api_kind: ApiKind,
    /// Optional preset label used to render provider-specific defaults (for
    /// example `Bifrost Local`, `OpenAI`, `Anthropic`, `Gemini`, `OpenRouter`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_preset: Option<String>,
    /// Auth header mode.
    #[serde(default)]
    pub auth_header_mode: AuthHeaderMode,
    /// Whether the provider is enabled.
    #[serde(default)]
    pub enabled: bool,
    /// Whether a secret key is stored in the OS keychain or matched env var.
    #[serde(default)]
    pub has_api_key: bool,
    /// Masked representation of the stored key.
    #[serde(default)]
    pub masked_api_key: Option<String>,
    /// Where the active credential comes from (never contains raw secret text).
    #[serde(default)]
    pub credential_source: CredentialSource,
}

/// Payload sent when adding or updating a provider connection.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderSaveRequest {
    name: String,
    base_url: String,
    /// Wire API family used when contacting this provider.
    #[serde(default)]
    pub api_kind: ApiKind,
    /// Optional preset label used to render provider-specific defaults.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_preset: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    api_key: Option<String>,
    auth_header_mode: AuthHeaderMode,
}

impl ProviderSaveRequest {
    /// Creates a new provider save request.
    pub fn new(
        name: impl Into<String>,
        base_url: impl Into<String>,
        api_kind: ApiKind,
        auth_header_mode: AuthHeaderMode,
    ) -> Self {
        Self {
            name: name.into(),
            base_url: base_url.into(),
            api_kind,
            provider_preset: None,
            api_key: None,
            auth_header_mode,
        }
    }

    /// Attaches an optional preset label (for example `Bifrost Local`).
    #[must_use]
    pub fn with_provider_preset(mut self, preset: impl Into<String>) -> Self {
        self.provider_preset = Some(preset.into());
        self
    }

    /// Attaches an API key that will be redacted in [`fmt::Debug`].
    #[must_use]
    pub fn with_api_key(mut self, key: impl Into<String>) -> Self {
        let value = key.into();
        if !value.trim().is_empty() {
            self.api_key = Some(value);
        }
        self
    }

    /// Returns the provider display name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Returns the provider base URL.
    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    /// Returns the wire API family.
    pub const fn api_kind(&self) -> ApiKind {
        self.api_kind
    }

    /// Returns the optional preset label.
    pub fn provider_preset(&self) -> Option<&str> {
        self.provider_preset.as_deref()
    }

    /// Returns the raw API key, when supplied.
    pub fn api_key(&self) -> Option<&str> {
        self.api_key.as_deref()
    }

    /// Returns the explicit authentication header mode.
    pub const fn auth_header_mode(&self) -> AuthHeaderMode {
        self.auth_header_mode
    }
}

impl fmt::Debug for ProviderSaveRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProviderSaveRequest")
            .field("name", &self.name)
            .field("base_url", &self.base_url)
            .field("api_kind", &self.api_kind)
            .field("provider_preset", &self.provider_preset)
            .field("api_key", &self.api_key.as_ref().map(|_| "***"))
            .field("auth_header_mode", &self.auth_header_mode)
            .finish()
    }
}

/// Model capability flags derived from discovery metadata and conservative
/// provider heuristics.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelCapabilities {
    /// Whether SSE streaming responses are supported.
    #[serde(default = "default_cap_true")]
    pub streaming: bool,
    /// Whether function/tool calling is supported.
    #[serde(default = "default_cap_true")]
    pub tools: bool,
    /// Whether the provider supports `parallel_tool_calls`.
    #[serde(default)]
    pub parallel_tool_calls: bool,
    /// Whether reasoning/thinking traces are supported.
    #[serde(default)]
    pub reasoning: bool,
    /// Whether image/vision input blocks are accepted.
    #[serde(default)]
    pub vision_input: bool,
    /// Whether explicit prompt caching markers are supported.
    #[serde(default)]
    pub prompt_caching: bool,
    /// Whether `stream_options.include_usage` is accepted on Chat Completions.
    #[serde(default)]
    pub stream_usage: bool,
    /// Whether `temperature` is accepted by the model.
    #[serde(default = "default_cap_true")]
    pub supports_temperature: bool,
    /// Whether `top_p` is accepted by the model.
    #[serde(default = "default_cap_true")]
    pub supports_top_p: bool,
    /// Whether custom stop sequences are accepted by the model.
    #[serde(default = "default_cap_true")]
    pub supports_stop: bool,
}

const fn default_cap_true() -> bool {
    true
}

impl Default for ModelCapabilities {
    fn default() -> Self {
        Self {
            streaming: true,
            tools: true,
            parallel_tool_calls: false,
            reasoning: false,
            vision_input: false,
            prompt_caching: false,
            stream_usage: false,
            supports_temperature: true,
            supports_top_p: true,
            supports_stop: true,
        }
    }
}

impl ModelCapabilities {
    /// Derives conservative capability defaults from wire API family and model ID.
    pub fn conservative_for(api_kind: ApiKind, model_id: &str) -> Self {
        let lower = model_id.to_lowercase();
        let is_o_series = lower.starts_with("o1")
            || lower.starts_with("o3")
            || lower.starts_with("o4")
            || lower.contains("/o1")
            || lower.contains("/o3")
            || lower.contains("/o4");
        let is_reasoning = is_o_series
            || lower.contains("deepseek-r1")
            || lower.contains("reasoning")
            || lower.contains("thinking")
            || lower.contains("claude-3-7")
            || lower.contains("claude-sonnet-4")
            || lower.contains("claude-opus-4")
            || lower.contains("gemini-2.5");
        let is_vision = lower.contains("gpt-4o")
            || lower.contains("gpt-4.1")
            || lower.contains("gpt-5")
            || lower.contains("claude-3")
            || lower.contains("claude-sonnet-4")
            || lower.contains("claude-opus-4")
            || lower.contains("gemini");

        match api_kind {
            ApiKind::AnthropicMessages => Self {
                streaming: true,
                tools: true,
                parallel_tool_calls: false,
                reasoning: is_reasoning,
                vision_input: is_vision,
                prompt_caching: true,
                stream_usage: false,
                supports_temperature: !is_reasoning,
                supports_top_p: !is_reasoning,
                supports_stop: true,
            },
            ApiKind::OpenAiResponses => Self {
                streaming: true,
                tools: true,
                parallel_tool_calls: !is_o_series,
                reasoning: is_reasoning,
                vision_input: is_vision,
                prompt_caching: false,
                stream_usage: false,
                supports_temperature: !is_o_series,
                supports_top_p: !is_o_series,
                supports_stop: false,
            },
            ApiKind::GeminiGenerateContent => Self {
                streaming: true,
                tools: true,
                parallel_tool_calls: false,
                reasoning: is_reasoning,
                vision_input: true,
                prompt_caching: false,
                stream_usage: false,
                supports_temperature: true,
                supports_top_p: true,
                supports_stop: true,
            },
            ApiKind::OpenAiChatCompletions => Self {
                streaming: true,
                tools: true,
                parallel_tool_calls: !is_o_series && !lower.contains("deepseek-r1"),
                reasoning: is_reasoning,
                vision_input: is_vision,
                prompt_caching: false,
                stream_usage: !lower.contains("localhost") && !lower.contains("127.0.0.1"),
                supports_temperature: !is_o_series,
                supports_top_p: !is_o_series,
                supports_stop: !is_o_series,
            },
        }
    }
}

/// Serializable per-model pricing in micro-dollars per million tokens.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelPricingMeta {
    /// Micro-dollars per million input tokens.
    pub input_usd_micros_per_million: i64,
    /// Optional micro-dollars per million cached-input read tokens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cached_input_usd_micros_per_million: Option<i64>,
    /// Optional micro-dollars per million cache-creation write tokens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_write_usd_micros_per_million: Option<i64>,
    /// Micro-dollars per million output tokens.
    pub output_usd_micros_per_million: i64,
}

impl ModelPricingMeta {
    /// Returns `true` when all populated prices are non-negative.
    pub const fn is_valid(self) -> bool {
        self.input_usd_micros_per_million >= 0
            && self.output_usd_micros_per_million >= 0
            && match self.cached_input_usd_micros_per_million {
                Some(v) => v >= 0,
                None => true,
            }
            && match self.cache_write_usd_micros_per_million {
                Some(v) => v >= 0,
                None => true,
            }
    }
}

/// Discovered LLM model metadata.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelConfig {
    /// Canonical model identifier.
    pub id: String,
    /// Human-readable display label.
    pub name: String,
    /// Owning provider display name (legacy label, kept for display only).
    #[serde(default)]
    pub provider: String,
    /// Stable owning provider identifier; sessions and billing bind to this,
    /// not the display name, so renaming a provider cannot break bindings.
    #[serde(default)]
    pub provider_id: ProviderId,
    /// Optional context length in tokens reported by provider discovery.
    #[serde(default)]
    pub context_length: Option<u64>,
    /// Optional maximum output tokens reported by provider discovery.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<u64>,
    /// Optional user-configured context window override for this model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_limit_override: Option<u64>,
    /// Capability flags inferred from discovery and conservative defaults.
    #[serde(default)]
    pub capabilities: ModelCapabilities,
    /// Optional per-model micro-dollar pricing (`None` = explicit unpriced).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pricing: Option<ModelPricingMeta>,
    /// Whether this model is favorited.
    #[serde(default)]
    pub is_favorite: bool,
}

impl ModelConfig {
    /// Resolves effective context limit with precedence:
    /// `context_limit_override` -> `context_length` -> `gateway_fallback` -> `128_000`.
    pub fn effective_context_limit(&self, gateway_fallback: u32) -> u64 {
        self.context_limit_override
            .filter(|v| *v > 0)
            .or_else(|| self.context_length.filter(|v| *v > 0))
            .or_else(|| (gateway_fallback > 0).then_some(u64::from(gateway_fallback)))
            .unwrap_or(128_000)
    }
}

/// Connection lifecycle state of an MCP server.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum McpConnectionState {
    /// Not yet connected.
    #[default]
    Disconnected,
    /// Executing JSON-RPC `initialize` handshake.
    Connecting,
    /// Connected and serving tools.
    Connected,
    /// Connection or handshake failed.
    Error,
}

/// Tool schema metadata discovered from a connected MCP server.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpToolInfo {
    /// Tool name exposed by the MCP server.
    pub name: String,
    /// Human-readable description.
    #[serde(default)]
    pub description: String,
    /// Optional JSON schema object describing input parameters.
    #[serde(default)]
    pub input_schema: serde_json::Value,
}

/// Configured MCP server entry.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpServerConfig {
    /// Server identifier.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Transport protocol.
    #[serde(default)]
    pub transport: McpTransportKind,
    /// Executable command for stdio transport.
    #[serde(default)]
    pub command: String,
    /// Command-line arguments for stdio transport.
    #[serde(default)]
    pub args: Vec<String>,
    /// Optional environment variables passed to the stdio subprocess.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// Static HTTP headers sent with Streamable HTTP requests (`${ENV}` resolved from vault).
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    /// Credential environment variable names resolved from `SecretStore` at runtime.
    #[serde(default)]
    pub secret_env_refs: Vec<String>,
    /// Endpoint URL for streamable HTTP transport.
    #[serde(default)]
    pub url: String,
    /// Whether the server is enabled.
    #[serde(default)]
    pub enabled: bool,
    /// Handshake/request timeout in milliseconds.
    #[serde(default = "default_mcp_timeout_ms")]
    pub timeout_ms: u64,
    /// Owning plugin identifier when managed by an installed plugin.
    #[serde(default)]
    pub plugin_id: Option<String>,
    /// Default approval policy for tools exposed by this server.
    #[serde(default)]
    pub default_policy: ToolApprovalDefault,
    /// Last discovered tool metadata cached from a live probe.
    #[serde(default)]
    pub cached_tools: Vec<McpToolInfo>,
}

const fn default_mcp_timeout_ms() -> u64 {
    15_000
}

/// Runtime status snapshot for an MCP server.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpServerStatus {
    /// Server identifier.
    pub id: String,
    /// Server display name.
    pub name: String,
    /// Current connection status label.
    pub status: String,
    /// Typed connection lifecycle state.
    #[serde(default)]
    pub state: McpConnectionState,
    /// Handshake round-trip latency in milliseconds.
    #[serde(default)]
    pub latency_ms: Option<u64>,
    /// Reported server version from MCP `initialize` response.
    #[serde(default)]
    pub server_version: Option<String>,
    /// Negotiated MCP protocol version (e.g. `2025-03-26`).
    #[serde(default)]
    pub protocol_version: Option<String>,
    /// Owning plugin identifier when managed by an installed plugin.
    #[serde(default)]
    pub plugin_id: Option<String>,
    /// Tools discovered from `tools/list`.
    #[serde(default)]
    pub tools: Vec<McpToolInfo>,
    /// Optional error message.
    #[serde(default)]
    pub error: Option<String>,
}

/// Locally discovered reusable skill metadata parsed from `SKILL.md`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillInfo {
    /// Stable skill identifier derived from folder name.
    pub id: String,
    /// Human-readable skill name.
    pub name: String,
    /// Short description from frontmatter.
    #[serde(default)]
    pub description: String,
    /// Source scope label (`workspace`, `global`, or `plugin`).
    #[serde(default)]
    pub scope: String,
    /// Absolute path to the `SKILL.md` file.
    pub path: String,
    /// Whether this skill is currently enabled for agent turns.
    #[serde(default)]
    pub enabled: bool,
    /// Whether this skill is pinned/activated in the current session.
    #[serde(default)]
    pub active: bool,
    /// Injection mode (`auto`, `pinned`, or `disabled`).
    #[serde(default)]
    pub mode: SkillMode,
    /// Owning plugin identifier when contributed by an installed plugin.
    #[serde(default)]
    pub plugin_id: Option<String>,
    /// Optional SPDX license declared in frontmatter.
    #[serde(default)]
    pub license: Option<String>,
    /// Optional compatibility notes declared in frontmatter.
    #[serde(default)]
    pub compatibility: Option<String>,
    /// Arbitrary string metadata pairs from frontmatter.
    #[serde(default)]
    pub metadata: BTreeMap<String, String>,
    /// Tool names hinted in `allowed-tools` frontmatter.
    #[serde(default)]
    pub allowed_tools: Vec<String>,
    /// Whether the skill directory contains a `scripts/` folder.
    #[serde(default)]
    pub has_scripts: bool,
    /// Whether the skill directory contains a `references/` folder.
    #[serde(default)]
    pub has_references: bool,
    /// Whether the skill directory contains an `assets/` folder.
    #[serde(default)]
    pub has_assets: bool,
}

/// Lifecycle trigger point for a configured hook.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum HookTrigger {
    /// Fires before executing a tool call.
    #[default]
    PreToolUse,
    /// Fires after a tool call completes.
    PostToolUse,
    /// Fires when a new session starts.
    OnSessionStart,
    /// Fires when an agent turn completes.
    OnTurnEnd,
}

impl HookTrigger {
    /// Returns a readable label for the trigger.
    pub const fn label(self) -> &'static str {
        match self {
            Self::PreToolUse => "Pre-tool use",
            Self::PostToolUse => "Post-tool use",
            Self::OnSessionStart => "Session start",
            Self::OnTurnEnd => "Turn end",
        }
    }
}

/// Configured lifecycle shell hook persisted locally.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HookConfig {
    /// Stable hook identifier.
    pub id: HookId,
    /// Display name.
    pub name: String,
    /// Lifecycle trigger point.
    #[serde(default)]
    pub trigger: HookTrigger,
    /// Optional tool name glob/prefix matcher (empty = match all).
    #[serde(default)]
    pub matcher: String,
    /// Shell command to execute in the workspace root.
    pub command: String,
    /// Whether the hook is enabled.
    #[serde(default)]
    pub enabled: bool,
    /// Owning plugin identifier when contributed by an installed plugin.
    #[serde(default)]
    pub plugin_id: Option<String>,
}

/// Observed execution record for a lifecycle hook.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HookExecutionRecord {
    /// Hook identifier.
    pub hook_id: HookId,
    /// Hook name.
    pub name: String,
    /// Trigger that fired.
    pub trigger: HookTrigger,
    /// Whether the hook exited with code 0.
    pub ok: bool,
    /// Captured truncated output.
    #[serde(default)]
    pub output: String,
    /// Execution duration in milliseconds.
    #[serde(default)]
    pub duration_ms: u64,
}

/// Saved snapshot allowing rollback of transcript and plan state.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionCheckpoint {
    /// Stable checkpoint identifier.
    pub id: CheckpointId,
    /// Owning session identifier.
    pub session_id: SessionId,
    /// Short user-visible label (e.g. `Before refactor` or `Auto: turn 3`).
    pub label: String,
    /// Epoch timestamp in milliseconds.
    pub created_at: u64,
    /// Optional git HEAD short SHA captured at checkpoint time.
    #[serde(default)]
    pub git_head: Option<String>,
    /// Number of modified files at checkpoint time.
    #[serde(default)]
    pub dirty_files: usize,
    /// Snapshot of session messages at checkpoint time.
    #[serde(default)]
    pub messages: Vec<ChatMessage>,
    /// Snapshot of active plan steps at checkpoint time.
    #[serde(default)]
    pub plan: Vec<PlanStep>,
    /// Optional serialized runtime transcript snapshot captured at checkpoint time.
    #[serde(default)]
    pub transcript_snapshot: Option<String>,
    /// Snapshot of cumulative session usage metrics at checkpoint time.
    #[serde(default)]
    pub session_usage: SessionUsage,
}

/// Permission and isolation mode assigned to a spawned subagent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum SubagentMode {
    /// Read-only access for research, inspection, and verification.
    #[default]
    ReadOnly,
    /// Write access allowing edits inside the assigned workspace or worktree.
    Write,
}

impl SubagentMode {
    /// Returns a compact human-readable label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::ReadOnly => "Read-only",
            Self::Write => "Write",
        }
    }
}

/// Lifecycle status of a parallel subagent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum SubagentStatus {
    /// Queued and starting up.
    #[default]
    Starting,
    /// Actively executing tools or streaming tokens.
    Running,
    /// Completed successfully.
    Completed,
    /// Cancelled by user.
    Cancelled,
    /// Failed with an error.
    Failed,
}

impl SubagentStatus {
    /// Returns a compact UI status label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Starting => "Starting",
            Self::Running => "Running",
            Self::Completed => "Done",
            Self::Cancelled => "Cancelled",
            Self::Failed => "Failed",
        }
    }

    /// Returns `true` when the subagent is still active.
    pub const fn is_active(self) -> bool {
        matches!(self, Self::Starting | Self::Running)
    }
}

/// Live progress snapshot for a parallel subagent run.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubagentRecord {
    /// Stable subagent identifier.
    pub id: SubagentId,
    /// Owning session identifier.
    pub session_id: SessionId,
    /// Role or short title (e.g. `Codebase Researcher`).
    pub role: String,
    /// Task prompt assigned to the subagent.
    pub task: String,
    /// Current lifecycle status.
    #[serde(default)]
    pub status: SubagentStatus,
    /// Latest concise status message or tool activity.
    #[serde(default)]
    pub activity: String,
    /// Final summarized output returned when completed.
    #[serde(default)]
    pub output: Option<String>,
    /// Optional error message on failure.
    #[serde(default)]
    pub error: Option<String>,
    /// Start epoch timestamp in milliseconds.
    #[serde(default)]
    pub started_at: u64,
    /// Duration in milliseconds once finished (or elapsed).
    #[serde(default)]
    pub duration_ms: Option<u64>,
    /// Estimated tokens used by the subagent.
    #[serde(default)]
    pub tokens_used: u64,
    /// Number of tool calls executed by the subagent.
    #[serde(default)]
    pub tool_calls_count: u32,
}

/// Kind of saved automation task.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum AutomationKind {
    /// Runs a shell command in the workspace terminal.
    #[default]
    Command,
    /// Sends a reusable prompt to the active agent session.
    Prompt,
}

/// Saved workspace automation / quick action.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutomationTask {
    /// Stable automation identifier.
    pub id: AutomationId,
    /// Short display title.
    pub name: String,
    /// Optional description.
    #[serde(default)]
    pub description: String,
    /// Whether this automation executes a shell command or sends an agent prompt.
    #[serde(default)]
    pub kind: AutomationKind,
    /// Command line or prompt body.
    pub payload: String,
    /// Last execution timestamp in milliseconds.
    #[serde(default)]
    pub last_run_at: Option<u64>,
    /// Optional last execution exit status summary.
    #[serde(default)]
    pub last_status: Option<String>,
}

/// Context window utilization breakdown computed from current session state.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextMetrics {
    /// Estimated tokens used by system prompt and tool definitions.
    #[serde(default)]
    pub system_tokens: u64,
    /// Estimated tokens used by memory (`AGENTS.md`) and active skills.
    #[serde(default)]
    pub memory_tokens: u64,
    /// Estimated tokens used by conversation messages.
    #[serde(default)]
    pub message_tokens: u64,
    /// Estimated tokens used by tool call outputs.
    #[serde(default)]
    pub tool_tokens: u64,
    /// Configured model context window limit.
    #[serde(default = "default_context_window")]
    pub limit_tokens: u64,
}

const fn default_context_window() -> u64 {
    128_000
}

impl Default for ContextMetrics {
    fn default() -> Self {
        Self {
            system_tokens: 0,
            memory_tokens: 0,
            message_tokens: 0,
            tool_tokens: 0,
            limit_tokens: default_context_window(),
        }
    }
}

impl ContextMetrics {
    /// Returns total estimated prompt tokens.
    pub const fn total_tokens(&self) -> u64 {
        self.system_tokens
            .saturating_add(self.memory_tokens)
            .saturating_add(self.message_tokens)
            .saturating_add(self.tool_tokens)
    }

    /// Returns clamped utilization fraction in `0.0..=1.0`.
    // Display-only ratio clamped to 0.0..=1.0; f32 mantissa precision is
    // ample for a progress bar, so the u64 -> f32 precision loss is moot.
    #[allow(clippy::cast_precision_loss)]
    pub fn utilization(&self) -> f32 {
        let limit = self.limit_tokens.max(1);
        let ratio = self.total_tokens() as f32 / limit as f32;
        ratio.clamp(0.0, 1.0)
    }
}

/// Metadata for a git worktree linked to the repository.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitWorktreeInfo {
    /// Absolute filesystem path of the worktree.
    pub path: String,
    /// Checked-out branch name (or detached label).
    #[serde(default)]
    pub branch: String,
    /// Short HEAD commit hash.
    #[serde(default)]
    pub head: String,
    /// Whether this is the active workspace worktree.
    #[serde(default)]
    pub is_current: bool,
}

/// Summary row for a recent git commit.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitCommitInfo {
    /// Short commit hash.
    pub hash: String,
    /// Commit subject line.
    pub subject: String,
    /// Author name.
    #[serde(default)]
    pub author: String,
    /// Relative commit date string.
    #[serde(default)]
    pub date: String,
}

/// Workspace file tree entry.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct FileNode {
    /// Entry filename.
    pub name: String,
    /// Absolute path.
    pub path: String,
    /// Relative path from workspace root.
    pub relative_path: String,
    /// Entry kind (`"file"` or `"directory"`).
    #[serde(rename = "type")]
    pub kind: String,
    /// Optional git status badge (`M`, `A`, `D`, `?`).
    #[serde(default)]
    pub git_status: Option<String>,
    /// Child entries for directories.
    #[serde(default)]
    pub children: Vec<FileNode>,
}

/// Git change status for a single file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitFileStatus {
    /// Relative path within the repository.
    pub path: String,
    /// Short git status code.
    pub status: String,
    /// Lines added.
    #[serde(default)]
    pub additions: u32,
    /// Lines deleted.
    #[serde(default)]
    pub deletions: u32,
}

/// Git repository status snapshot.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitStatusInfo {
    /// Whether the workspace is inside a git repository.
    #[serde(default)]
    pub is_repo: bool,
    /// Current branch name.
    #[serde(default)]
    pub branch: String,
    /// Short HEAD commit hash.
    #[serde(default)]
    pub head: String,
    /// Commits ahead of upstream.
    #[serde(default)]
    pub ahead: u32,
    /// Commits behind upstream.
    #[serde(default)]
    pub behind: u32,
    /// Changed files in the working tree or index.
    #[serde(default)]
    pub files: Vec<GitFileStatus>,
    /// Linked git worktrees.
    #[serde(default)]
    pub worktrees: Vec<GitWorktreeInfo>,
    /// Recent commits on the active branch.
    #[serde(default)]
    pub commits: Vec<GitCommitInfo>,
}

/// Complete git snapshot rendered by the inspector Review and Worktrees views.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitInspectorSnapshot {
    /// Repository status including branch, changed files, worktrees, and commits.
    #[serde(default)]
    pub status: GitStatusInfo,
    /// Unified working-tree diff text.
    #[serde(default)]
    pub diff: String,
    /// Human-readable error when the folder cannot be inspected as a git repository.
    #[serde(default)]
    pub error: Option<String>,
}

/// Aggregated token and cost usage metrics.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct UsageSummary {
    /// Total sessions tracked globally.
    #[serde(default)]
    pub total_sessions: u64,
    /// Total requests or runs executed.
    #[serde(default)]
    pub total_requests: u64,
    /// Total prompt tokens consumed globally.
    #[serde(default)]
    pub total_input_tokens: u64,
    /// Total cached prompt tokens globally.
    #[serde(default)]
    pub total_cached_tokens: u64,
    /// Total completion tokens generated globally.
    #[serde(default)]
    pub total_output_tokens: u64,
    /// Total tokens processed (`total_input_tokens + total_output_tokens`).
    #[serde(default)]
    pub total_tokens: u64,
    /// Estimated total USD spend.
    #[serde(default)]
    pub total_cost_usd: f64,
}

impl UsageSummary {
    /// Applies a single run's usage metrics into this global aggregate.
    pub fn apply_run(&mut self, run: &RunUsage) {
        self.total_requests = self.total_requests.saturating_add(1);
        self.total_input_tokens = self.total_input_tokens.saturating_add(run.input_tokens);
        self.total_cached_tokens = self.total_cached_tokens.saturating_add(run.cached_tokens);
        self.total_output_tokens = self.total_output_tokens.saturating_add(run.output_tokens);
        self.total_tokens = self
            .total_input_tokens
            .saturating_add(self.total_output_tokens);
        self.total_cost_usd += run.cost_usd;
    }
}

/// Metadata describing a built-in agent tool exposed in Settings.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BuiltinToolInfo {
    /// Exact tool identifier sent to the model.
    pub name: String,
    /// Display category grouping (e.g. `Reading & inspecting`, `Editing`, `Git`).
    pub category: String,
    /// Concise human-readable description of what the tool does.
    pub description: String,
    /// Whether the tool is read-only (auto-allowed without prompting).
    pub read_only: bool,
}

/// Initial bootstrap payload returned by `GET /v1/bootstrap`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct AppBootstrap {
    /// Saved workspaces.
    #[serde(default)]
    pub workspaces: Vec<Workspace>,
    /// Saved sessions.
    #[serde(default)]
    pub sessions: Vec<Session>,
    /// Persisted application settings.
    #[serde(default)]
    pub settings: AppSettings,
    /// Configured LLM providers (keys masked).
    #[serde(default)]
    pub providers: Vec<ProviderConnection>,
    /// Discovered models.
    #[serde(default)]
    pub models: Vec<ModelConfig>,
    /// MCP server runtime statuses.
    #[serde(default)]
    pub mcp_statuses: Vec<McpServerStatus>,
    /// Aggregated token usage metrics.
    #[serde(default)]
    pub usage_summary: UsageSummary,
    /// Application version.
    #[serde(default)]
    pub app_version: String,
    /// Host platform identifier.
    #[serde(default)]
    pub platform: String,
    /// SQLite database file path.
    #[serde(default)]
    pub db_path: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_session() -> Session {
        Session {
            id: SessionId::new("sess_1"),
            title: "Test session".to_owned(),
            workspace_id: None,
            workspace_path: None,
            branch: None,
            env: ExecutionEnv::Local,
            model: "gpt-test".to_owned(),
            provider_id: None,
            permission_mode: PermissionMode::Ask,
            effort: EffortLevel::Medium,
            pinned: false,
            archived: false,
            updated_at: 0,
            total_tokens: 0,
            total_cost_usd: 0.0,
            plan: Vec::new(),
            last_state: AgentExecutionState::Idle,
            usage: SessionUsage::default(),
            runs: Vec::new(),
            applied_run_ids: Vec::new(),
            subagents: Vec::new(),
        }
    }

    fn approx_eq(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn add_child_usage_rolls_up_once() {
        let mut parent = RunUsage {
            run_id: "run_parent".to_owned(),
            turns: 2,
            input_tokens: 1_000,
            cached_tokens: 200,
            output_tokens: 300,
            last_context_tokens: 900,
            cost_usd: 0.10,
            elapsed_secs: 5,
            estimated: false,
            ..RunUsage::default()
        };
        let child = RunUsage {
            run_id: "run_child".to_owned(),
            turns: 1,
            input_tokens: 400,
            cached_tokens: 50,
            output_tokens: 150,
            last_context_tokens: 350,
            cost_usd: 0.04,
            elapsed_secs: 2,
            estimated: false,
            ..RunUsage::default()
        };

        parent.add_child_usage(&child);

        assert_eq!(parent.input_tokens, 1_400);
        assert_eq!(parent.cached_tokens, 250);
        assert_eq!(parent.output_tokens, 450);
        assert_eq!(parent.total_tokens(), 1_850);
        assert!(approx_eq(parent.cost_usd, 0.14));
        assert_eq!(parent.subagent_input_tokens, 400);
        assert_eq!(parent.subagent_cached_tokens, 50);
        assert_eq!(parent.subagent_output_tokens, 150);
        assert!(approx_eq(parent.subagent_cost_usd, 0.04));
        // Parent turn count, last_context_tokens, and elapsed_secs are untouched by child rollup.
        assert_eq!(parent.turns, 2);
        assert_eq!(parent.last_context_tokens, 900);
        assert_eq!(parent.elapsed_secs, 5);
    }

    #[test]
    fn apply_run_usage_rejects_empty_and_duplicate_run_ids_and_evicts_ring_caps() {
        let mut session = sample_session();
        let mut global = UsageSummary::default();

        // Empty run_id is rejected.
        assert!(!session.apply_run_usage(RunUsage::default(), &mut global));
        assert_eq!(session.usage.total_runs, 0);
        assert_eq!(global.total_requests, 0);

        let run = RunUsage {
            run_id: "run_dup".to_owned(),
            turns: 1,
            input_tokens: 100,
            output_tokens: 50,
            cost_usd: 0.01,
            ..RunUsage::default()
        };
        assert!(session.apply_run_usage(run.clone(), &mut global));
        assert!(!session.apply_run_usage(run, &mut global));
        assert_eq!(session.usage.total_runs, 1);
        assert_eq!(session.runs.len(), 1);
        assert_eq!(session.applied_run_ids.len(), 1);
        assert_eq!(global.total_requests, 1);

        let total_inserted = MAX_APPLIED_RUN_IDS + 10;
        for idx in 0..total_inserted {
            let next = RunUsage {
                run_id: format!("run_{idx}"),
                turns: 1,
                input_tokens: 10,
                output_tokens: 5,
                cost_usd: 0.001,
                ..RunUsage::default()
            };
            assert!(session.apply_run_usage(next, &mut global));
        }

        assert_eq!(session.runs.len(), MAX_SESSION_RUNS);
        assert_eq!(session.applied_run_ids.len(), MAX_APPLIED_RUN_IDS);
        assert_eq!(
            session.applied_run_ids.first().map(String::as_str),
            Some("run_10")
        );
        assert_eq!(
            session.runs.first().map(|r| r.run_id.as_str()),
            Some("run_160")
        );
        assert_eq!(session.usage.total_runs, (total_inserted + 1) as u64);
        assert_eq!(global.total_requests, (total_inserted + 1) as u64);
    }

    #[test]
    fn session_and_global_totals_match_across_three_runs_with_child_usage() {
        let mut session = sample_session();
        let mut global = UsageSummary::default();

        let mut run1 = RunUsage {
            run_id: "r1".to_owned(),
            turns: 2,
            input_tokens: 1_000,
            cached_tokens: 100,
            output_tokens: 200,
            last_context_tokens: 800,
            cost_usd: 0.10,
            elapsed_secs: 4,
            ..RunUsage::default()
        };
        run1.add_child_usage(&RunUsage {
            run_id: "r1_child".to_owned(),
            input_tokens: 500,
            cached_tokens: 50,
            output_tokens: 100,
            cost_usd: 0.05,
            ..RunUsage::default()
        });

        let run2 = RunUsage {
            run_id: "r2".to_owned(),
            turns: 1,
            input_tokens: 600,
            cached_tokens: 200,
            output_tokens: 150,
            last_context_tokens: 0,
            cost_usd: 0.03,
            elapsed_secs: 2,
            ..RunUsage::default()
        };

        let run3 = RunUsage {
            run_id: "r3".to_owned(),
            turns: 3,
            input_tokens: 2_000,
            cached_tokens: 400,
            output_tokens: 500,
            last_context_tokens: 1_900,
            cost_usd: 0.22,
            elapsed_secs: 9,
            ..RunUsage::default()
        };

        let active_preview = RunUsage {
            run_id: "active".to_owned(),
            turns: 1,
            input_tokens: 100,
            cached_tokens: 10,
            output_tokens: 40,
            last_context_tokens: 1_950,
            cost_usd: 0.01,
            elapsed_secs: 1,
            ..RunUsage::default()
        };

        assert!(session.apply_run_usage(run1, &mut global));
        assert!(session.apply_run_usage(run2, &mut global));
        assert!(session.apply_run_usage(run3, &mut global));

        assert_eq!(session.usage.total_runs, 3);
        assert_eq!(session.usage.total_turns, 6);
        assert_eq!(session.usage.total_input_tokens, 4_100);
        assert_eq!(session.usage.total_cached_tokens, 750);
        assert_eq!(session.usage.total_output_tokens, 950);
        assert_eq!(session.usage.total_tokens, 5_050);
        assert!(approx_eq(session.usage.total_cost_usd, 0.40));
        assert_eq!(session.usage.total_elapsed_secs, 15);
        assert_eq!(session.usage.last_context_tokens, 1_900);

        // Legacy fields mirror SessionUsage.
        assert_eq!(session.total_tokens, session.usage.total_tokens);
        assert!(approx_eq(
            session.total_cost_usd,
            session.usage.total_cost_usd
        ));

        // Global summary matches session totals exactly across the 3 runs.
        assert_eq!(global.total_requests, 3);
        assert_eq!(global.total_input_tokens, session.usage.total_input_tokens);
        assert_eq!(
            global.total_cached_tokens,
            session.usage.total_cached_tokens
        );
        assert_eq!(
            global.total_output_tokens,
            session.usage.total_output_tokens
        );
        assert_eq!(global.total_tokens, session.usage.total_tokens);
        assert!(approx_eq(
            global.total_cost_usd,
            session.usage.total_cost_usd
        ));

        // combined_with does not mutate self.
        let combined = session.usage.combined_with(&active_preview);
        assert_eq!(combined.total_runs, 4);
        assert_eq!(combined.total_tokens, 5_190);
        assert_eq!(combined.last_context_tokens, 1_950);
        assert_eq!(session.usage.total_runs, 3);
    }

    #[test]
    fn deserializes_legacy_json_missing_new_fields() {
        let legacy_session = r#"{
            "id": "sess_old",
            "title": "Legacy",
            "totalTokens": 120,
            "totalCostUsd": 0.02
        }"#;
        let session = serde_json::from_str::<Session>(legacy_session).ok();
        assert!(session.is_some());
        if let Some(s) = session {
            assert_eq!(s.total_tokens, 120);
            assert!(approx_eq(s.total_cost_usd, 0.02));
            assert_eq!(s.usage, SessionUsage::default());
            assert_eq!(s.runs, Vec::new());
            assert_eq!(s.applied_run_ids, Vec::<String>::new());
            assert_eq!(s.subagents, Vec::new());
        }

        let legacy_checkpoint = r#"{
            "id": "cp_1",
            "sessionId": "sess_old",
            "label": "Before edit",
            "createdAt": 12345
        }"#;
        let cp = serde_json::from_str::<SessionCheckpoint>(legacy_checkpoint).ok();
        assert!(cp.is_some());
        if let Some(c) = cp {
            assert_eq!(c.transcript_snapshot, None);
            assert_eq!(c.session_usage, SessionUsage::default());
        }

        let legacy_usage = r#"{"totalRequests": 4, "totalTokens": 500, "totalCostUsd": 0.5}"#;
        let usage = serde_json::from_str::<UsageSummary>(legacy_usage).ok();
        assert!(usage.is_some());
        if let Some(u) = usage {
            assert_eq!(u.total_sessions, 0);
            assert_eq!(u.total_requests, 4);
            assert_eq!(u.total_input_tokens, 0);
            assert_eq!(u.total_cached_tokens, 0);
            assert_eq!(u.total_output_tokens, 0);
            assert_eq!(u.total_tokens, 500);
            assert!(approx_eq(u.total_cost_usd, 0.5));
        }

        let legacy_freehand = r#"{"defaultTimeoutSecs": 60}"#;
        let freehand =
            serde_json::from_str::<crate::settings::FreehandConfig>(legacy_freehand).ok();
        assert!(freehand.is_some());
        if let Some(f) = freehand {
            assert_eq!(f.default_timeout_secs, 60);
            assert!(f.context_management.emergency_compact_enabled);
            assert!((f.context_management.emergency_compact_threshold - 0.95).abs() < 1e-6);
        }

        let interrupted = serde_json::from_str::<AgentExecutionState>(r#""interrupted""#).ok();
        assert_eq!(interrupted, Some(AgentExecutionState::Interrupted));
        assert_eq!(AgentExecutionState::Interrupted.label(), "Interrupted");
        assert!(!AgentExecutionState::Interrupted.is_active());
    }

    #[test]
    fn permission_response_defaults_missing_fields() -> Result<(), String> {
        let decoded = serde_json::from_str::<PermissionResponse>(r#"{"decision":"deny"}"#)
            .map_err(|err| err.to_string())?;

        assert_eq!(decoded.decision, PermissionDecision::Deny);
        assert_eq!(decoded.policy_generation, None);
        assert!(!decoded.confirmed);
        Ok(())
    }

    #[test]
    fn permission_response_round_trips_confirmed_allow_always() -> Result<(), String> {
        let raw = r#"{"decision":"allow_always","policyGeneration":1,"confirmed":true}"#;
        let decoded =
            serde_json::from_str::<PermissionResponse>(raw).map_err(|err| err.to_string())?;

        assert_eq!(decoded.decision, PermissionDecision::AllowAlways);
        assert_eq!(decoded.policy_generation, Some(PolicyGeneration::INITIAL));
        assert!(decoded.confirmed);
        assert_eq!(
            decoded,
            PermissionResponse::confirmed(
                PermissionDecision::AllowAlways,
                Some(PolicyGeneration::INITIAL)
            )
        );

        let encoded = serde_json::to_string(&decoded).map_err(|err| err.to_string())?;
        assert_eq!(encoded, raw);
        let redecoded =
            serde_json::from_str::<PermissionResponse>(&encoded).map_err(|err| err.to_string())?;
        assert_eq!(redecoded, decoded);

        let unconfirmed = PermissionResponse::new(PermissionDecision::AllowOnce, None);
        assert!(!unconfirmed.confirmed);
        assert_eq!(
            unconfirmed,
            PermissionResponse::new(PermissionDecision::AllowOnce, None)
        );
        Ok(())
    }
}
