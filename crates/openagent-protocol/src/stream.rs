//! Real-time Server-Sent Events (SSE) protocol matching `opencode serve`.

use crate::ids::{MessageId, SessionId};
use crate::models::{
    ChatMessage, ContextMetrics, HookExecutionRecord, McpServerStatus, PermissionRequest, PlanStep,
    SkillInfo, SubagentRecord, ToolCallRecord,
};
use serde::{Deserialize, Serialize};

/// High-level execution phase reported by the backend agent runtime.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum AgentExecutionState {
    /// No active run.
    #[default]
    Idle,
    /// Loading workspace context and model settings.
    Preparing,
    /// Model is performing extended reasoning.
    Thinking,
    /// Streaming assistant tokens.
    Streaming,
    /// Waiting on human tool approval.
    ToolPendingApproval,
    /// Executing an approved tool call.
    ToolExecuting,
    /// Running verification checks (tests, lint, build).
    Verifying,
    /// Compacting session history.
    Compacting,
    /// Recovering from a transient transport issue.
    Recovering,
    /// Run finished successfully.
    Completed,
    /// Run cancelled by user.
    Cancelled,
    /// Run was interrupted before completion (e.g. app restart or crash recovery).
    Interrupted,
    /// Run ended with an error.
    Error,
}

impl AgentExecutionState {
    /// Returns a concise label suitable for status badges and pills.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Idle => "Ready",
            Self::Preparing => "Preparing",
            Self::Thinking => "Thinking",
            Self::Streaming => "Streaming",
            Self::ToolPendingApproval => "Awaiting approval",
            Self::ToolExecuting => "Running tool",
            Self::Verifying => "Verifying",
            Self::Compacting => "Compacting",
            Self::Recovering => "Retrying",
            Self::Completed => "Completed",
            Self::Cancelled => "Cancelled",
            Self::Interrupted => "Interrupted",
            Self::Error => "Error",
        }
    }

    /// Returns `true` when the runtime is actively working.
    pub const fn is_active(self) -> bool {
        matches!(
            self,
            Self::Preparing
                | Self::Thinking
                | Self::Streaming
                | Self::ToolPendingApproval
                | Self::ToolExecuting
                | Self::Verifying
                | Self::Compacting
                | Self::Recovering
        )
    }
}

/// Discriminant for events streamed over `GET /v1/events`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum StreamEventKind {
    /// Agent execution state changed.
    StateChange,
    /// New assistant message started.
    MessageStart,
    /// Assistant content token delta.
    Token,
    /// Reasoning/thought token delta.
    Reasoning,
    /// Tool invocation began.
    ToolCallStart,
    /// Tool invocation updated.
    ToolCallUpdate,
    /// Tool invocation completed.
    ToolCallEnd,
    /// Task plan list updated.
    PlanUpdate,
    /// Tool approval request raised.
    PermissionRequest,
    /// Run checkpoint saved.
    Checkpoint,
    /// Assistant message finalized.
    MessageEnd,
    /// Recoverable error emitted.
    Error,
    /// Short status banner text updated.
    Status,
    /// Git working tree changed.
    GitChanged,
    /// Workspace filesystem changed.
    FsChanged,
    /// MCP server connection status changed.
    McpStatus,
    /// Local skill was activated for the current turn.
    SkillActivated,
    /// Parallel subagent state changed.
    SubagentUpdate,
    /// Lifecycle hook executed.
    HookExecuted,
    /// Context window estimate updated.
    ContextUpdate,
    /// Transient transport retry attempt began.
    RetryAttempt,
}

/// Event payload broadcast over the loopback SSE stream.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct StreamEvent {
    /// Event kind discriminant.
    #[serde(rename = "type")]
    pub kind: StreamEventKind,
    /// Owning session identifier (empty for global events).
    #[serde(default)]
    pub session_id: SessionId,
    /// Optional message identifier.
    #[serde(default)]
    pub message_id: Option<MessageId>,
    /// Optional new execution state.
    #[serde(default)]
    pub state: Option<AgentExecutionState>,
    /// Optional streamed text delta.
    #[serde(default)]
    pub delta: Option<String>,
    /// Optional finalized message snapshot.
    #[serde(default)]
    pub message: Option<ChatMessage>,
    /// Optional tool call record.
    #[serde(default)]
    pub tool_call: Option<ToolCallRecord>,
    /// Optional plan steps update.
    #[serde(default)]
    pub plan: Option<Vec<PlanStep>>,
    /// Optional permission request payload.
    #[serde(default)]
    pub permission: Option<PermissionRequest>,
    /// Optional error message.
    #[serde(default)]
    pub error: Option<String>,
    /// Optional short status string.
    #[serde(default)]
    pub status: Option<String>,
    /// Optional updated MCP statuses.
    #[serde(default)]
    pub mcp_statuses: Option<Vec<McpServerStatus>>,
    /// Optional activated skill metadata.
    #[serde(default)]
    pub skill: Option<SkillInfo>,
    /// Optional subagent progress record.
    #[serde(default)]
    pub subagent: Option<SubagentRecord>,
    /// Optional lifecycle hook execution record.
    #[serde(default)]
    pub hook: Option<HookExecutionRecord>,
    /// Optional context usage metrics snapshot.
    #[serde(default)]
    pub context: Option<ContextMetrics>,
}

/// Parses a single SSE `data: <json>` line into a [`StreamEvent`].
///
/// Returns `Ok(None)` for empty lines, comments (`:`), or non-data SSE fields.
pub fn parse_sse_line(line: &str) -> Result<Option<StreamEvent>, serde_json::Error> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with(':') {
        return Ok(None);
    }
    let Some(payload) = trimmed.strip_prefix("data:") else {
        return Ok(None);
    };
    let json = payload.trim();
    if json.is_empty() {
        return Ok(None);
    }
    serde_json::from_str::<StreamEvent>(json).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_sse_token_event() {
        let line = r#"data: {"type":"token","sessionId":"sess_1","delta":"hello"}"#;
        let parsed = parse_sse_line(line).ok().flatten();
        assert!(parsed.is_some());
        if let Some(event) = parsed {
            assert_eq!(event.kind, StreamEventKind::Token);
            assert_eq!(event.session_id.as_str(), "sess_1");
            assert_eq!(event.delta.as_deref(), Some("hello"));
        }
    }

    #[test]
    fn ignores_sse_comments_and_blank_lines() {
        assert_eq!(parse_sse_line(": ping").ok().flatten(), None);
        assert_eq!(parse_sse_line("").ok().flatten(), None);
    }
}
