//! Workspace, session, transcript message, checkpoint, and bootstrap models.

use super::auth::ProviderConnection;
use super::automation::SubagentRecord;
use super::mcp::McpServerStatus;
use super::provider::ModelConfig;
use super::tools::ToolCallRecord;
use super::usage::{MAX_APPLIED_RUN_IDS, MAX_SESSION_RUNS, RunUsage, SessionUsage, UsageSummary};
use crate::ids::{CheckpointId, MessageId, ProviderId, SessionId, WorkspaceId};
use crate::settings::{AppSettings, EffortLevel, PermissionMode};
use crate::stream::AgentExecutionState;
use serde::{Deserialize, Serialize};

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
