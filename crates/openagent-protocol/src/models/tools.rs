//! Tool call lifecycle, categories, permissions, and built-in tool metadata.

use crate::ids::{PermissionId, SessionId, ToolCallId};
use crate::policy::{ContentOrigin, PolicyGeneration};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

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
    /// mismatch or missing value is rejected as stale.
    #[serde(default)]
    pub policy_generation: Option<PolicyGeneration>,
    /// `true` only for a decision explicitly confirmed by the user in the UI.
    /// `AllowAlways` may persist a permanent rule only when this is set.
    #[serde(default)]
    pub confirmed: bool,
    /// Identifier of the permission request this reply answers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<PermissionId>,
    /// Session identifier bound to the permission request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<SessionId>,
    /// Run identifier bound to the permission request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    /// Tool call identifier bound to the permission request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    /// SHA-256 hex digest of length-prefixed tool name and canonical JSON args.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub args_digest: Option<String>,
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
            request_id: None,
            session_id: None,
            run_id: None,
            tool_call_id: None,
            args_digest: None,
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
            request_id: None,
            session_id: None,
            run_id: None,
            tool_call_id: None,
            args_digest: None,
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

    /// Attaches the full 6-field approval identity copied from `request`.
    #[must_use]
    pub fn with_identity(mut self, request: &PermissionRequest) -> Self {
        self.request_id = Some(request.id.clone());
        self.session_id = Some(request.session_id.clone());
        self.run_id.clone_from(&request.run_id);
        self.tool_call_id.clone_from(&request.tool_call_id);
        self.args_digest.clone_from(&request.args_digest);
        self.policy_generation = request.policy_generation;
        self
    }
}

/// Transport protocol for an MCP server.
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
    /// Identifier of the tool call awaiting approval.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    /// SHA-256 hex digest of length-prefixed tool name and canonical JSON args.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub args_digest: Option<String>,
    /// Ordered subagent run or role identifiers when the request originates inside a subagent.
    #[serde(default)]
    pub subagent_chain: Vec<String>,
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
