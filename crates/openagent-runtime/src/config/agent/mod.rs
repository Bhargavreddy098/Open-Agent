//! Shared OpenAI-compatible HTTP helpers, SSE chunk parsing, runtime event types,
//! provider model discovery, and lifecycle shell hooks.

mod hooks;
mod http;

#[cfg(test)]
mod tests;

pub use hooks::{execute_hooks_with_timeout, run_session_start_hooks};
#[cfg(test)]
pub(crate) use http::is_context_overflow_error;
pub use http::{
    ProviderRetryDecision, classify_provider_retry, host_matches_domain, is_loopback_endpoint,
    normalize_api_base, parse_endpoint_url, validate_gateway_endpoint,
};
pub(crate) use http::{
    auth_header, auth_header_for_mode_str, build_client, build_stream_client,
    is_stream_options_error, openrouter_extra_headers, retry_delay, sleep_with_cancel,
    try_apply_auth,
};

use openagent_protocol::{
    AgentExecutionState, AuthHeaderMode, ChatMessage, HookExecutionRecord, MessageId, ModelConfig,
    PermissionRequest, PlanStep, ProviderId, RunUsage, SubagentRecord, ToolCallRecord,
};
use serde_json::Value;
use std::collections::BTreeSet;

/// Fetches models from an OpenAI-compatible `/models` endpoint.
/// Prioritizes `DeepSeek` models at the top for convenient selection on `OpenRouter`.
pub fn fetch_provider_models(
    provider_name: &str,
    provider_id: &ProviderId,
    base_url: &str,
    api_key: Option<&str>,
    auth_mode: AuthHeaderMode,
) -> Result<Vec<ModelConfig>, String> {
    crate::gateway::discovery::discover_provider_models(
        provider_name,
        provider_id,
        base_url,
        openagent_protocol::messages::ApiKind::OpenAiChatCompletions,
        api_key,
        auth_mode,
    )
}

/// Category of a structured notice surfaced from the agent harness.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HarnessNoticeKind {
    /// A skill declared `allowed_tools`, which is currently deferred.
    AllowedToolsDeferred,
    /// A tool result or message contained media unsupported by the target wire API.
    UnsupportedMedia,
    /// A secret or credential was blocked from outbound transmission or logging.
    SecretBlocked,
    /// Transcript and attempt-ledger reconciliation is pending after partial failure.
    CrossStoreReconciliationPending,
    /// General informational harness notice.
    General,
}

/// Structured user-visible notice emitted by the runtime harness.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HarnessNotice {
    /// Notice category for filtering or presentation.
    pub kind: HarnessNoticeKind,
    /// Human-readable, redacted notice text.
    pub message: String,
}

/// Real-time events emitted by the background harness worker thread to the GPUI UI.
#[derive(Clone, Debug)]
pub enum AgentEvent {
    /// Execution phase changed (drives morphing indicator & status bar).
    StateChange(AgentExecutionState),
    /// A new assistant message placeholder began streaming.
    MessageStart(ChatMessage),
    /// Content token appended to the active assistant message.
    Token {
        /// Message identifier receiving the delta.
        message_id: MessageId,
        /// Incremental text delta.
        delta: String,
    },
    /// Reasoning token appended to the active assistant message.
    Reasoning {
        /// Message identifier receiving the delta.
        message_id: MessageId,
        /// Incremental reasoning text delta.
        delta: String,
    },
    /// Refusal text emitted by the model for the active assistant message.
    Refusal {
        /// Message identifier receiving the refusal text.
        message_id: MessageId,
        /// Redacted refusal text.
        text: String,
    },
    /// Tool call started or updated.
    ToolUpdate {
        /// Message identifier owning the tool call.
        message_id: MessageId,
        /// Updated tool call record.
        record: ToolCallRecord,
    },
    /// Live task plan updated via `update_plan`.
    PlanUpdate(Vec<PlanStep>),
    /// Tool execution requires explicit user approval.
    PermissionNeeded {
        /// Approval request metadata.
        request: PermissionRequest,
    },
    /// Parallel subagent status updated.
    SubagentUpdate(SubagentRecord),
    /// Lifecycle hook executed.
    HookExecuted(HookExecutionRecord),
    /// A workspace-mutating tool finished (UI should refresh git/files).
    WorkspaceMutated,
    /// Structured user-visible notice emitted by the harness.
    HarnessNotice(HarnessNotice),
    /// Active assistant message finished streaming.
    MessageEnd {
        /// Message identifier finalized.
        message_id: MessageId,
        /// Optional error text if the message failed.
        error: Option<String>,
    },
    /// Whole turn finished (normal completion, cancel, or fatal error).
    Finished {
        /// Whether the turn completed cleanly without error.
        ok: bool,
        /// Optional terminal status or error message.
        error: Option<String>,
        /// Session-scoped tools newly approved during this turn.
        session_allowed: BTreeSet<String>,
        /// Permanent allow rules added during this turn.
        new_permanent_rules: Vec<String>,
        /// Per-run usage totals collected across the turn and any child subagents.
        run_usage: RunUsage,
    },
}

/// Parses a single `OpenAI` SSE `data:` line and returns the decoded JSON payload.
pub fn parse_openai_sse_data(line: &str) -> Option<Value> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with(':') {
        return None;
    }
    let payload = trimmed.strip_prefix("data:")?.trim();
    if payload.is_empty() || payload == "[DONE]" {
        return None;
    }
    serde_json::from_str::<Value>(payload).ok()
}
