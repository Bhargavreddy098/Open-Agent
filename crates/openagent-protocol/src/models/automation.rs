//! Skills, lifecycle hooks, subagents, and saved automation task models.

use crate::extensions::SkillMode;
use crate::ids::{AutomationId, HookId, SessionId, SubagentId};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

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
