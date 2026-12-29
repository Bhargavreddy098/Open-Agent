//! Strict recovery classifiers, post-tool rejection outcome, replay-boundary predicates,
//! run recovery budgets, and the unified [`coordinator::RecoveryCoordinator`].

pub mod budgets;
pub(crate) mod coordinator;

#[cfg(test)]
mod tests;

use crate::gateway::NormalizedStreamEvent;
use crate::gateway::client::error::is_semantic_output_event;

const CONTEXT_OVERFLOW_REJECT_PATTERNS: &[&str] = &[
    "max_tokens",
    "max_output_tokens",
    "max_completion_tokens",
    "output token limit",
    "output_token_limit",
    "completion token limit",
    "completion_token_limit",
    "output tokens",
    "completion tokens",
    "rate limit",
    "rate_limit",
    "tokens per minute",
    "requests per minute",
    "quota",
    "too many requests",
];

const CONTEXT_OVERFLOW_PATTERNS: &[&str] = &[
    "context_length_exceeded",
    "context length",
    "maximum context",
    "exceeds context",
    "context window",
    "prompt is too long",
    "prompt too long",
    "input is too long",
    "input token count exceeds",
    "input tokens exceed",
    "input exceeds context",
    "token limit",
];

const REASONING_REJECT_PATTERNS: &[&str] = &[
    "is required",
    "missing reasoning_content",
    "reasoning_content is missing",
    "reasoning_content must",
    "invalid reasoning_content",
    "cannot be empty",
];

const REASONING_UNSUPPORTED_PATTERNS: &[&str] = &[
    "unknown field",
    "unknown parameter",
    "unknown property",
    "unrecognized",
    "unsupported",
    "extra inputs are not permitted",
    "extra field",
    "extra parameter",
    "invalid parameter",
    "not supported",
    "not allowed",
    "unexpected field",
    "unexpected parameter",
];

/// Outcome returned when the provider rejects a post-tool payload with HTTP 400 or 422.
///
/// Committed tool results and transcript history are always preserved; automatic rollback
/// via `revert_from_backup` is retired (`R2`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PostToolPayloadRejected {
    /// Provider HTTP status code (`400` or `422`).
    pub status: u16,
    /// Redacted provider error message safe for UI and logs.
    pub redacted_error: String,
    /// Always `true`: committed tool results remain in `transcript.json`.
    pub preserve_history: bool,
}

impl PostToolPayloadRejected {
    /// Builds a typed post-tool rejection outcome that always preserves history.
    #[must_use]
    pub fn new(status: u16, redacted_error: String) -> Self {
        Self {
            status,
            redacted_error,
            preserve_history: true,
        }
    }

    /// Formats a clear, redacted user-visible error message explaining that history was kept.
    #[must_use]
    pub fn to_user_message(&self) -> String {
        format!(
            "Provider rejected payload after tool execution (HTTP {}); committed tool results were preserved in transcript.json: {}",
            self.status, self.redacted_error
        )
    }
}

/// Returns `true` only on HTTP `400` or `422` responses that indicate genuine
/// input context-window overflow rather than output-token, `max_tokens`, or rate-limit errors.
#[must_use]
pub fn is_context_overflow_error(status: u16, body: &str) -> bool {
    if !matches!(status, 400 | 422) {
        return false;
    }
    let lower = body.to_ascii_lowercase();
    if CONTEXT_OVERFLOW_REJECT_PATTERNS
        .iter()
        .any(|p| lower.contains(p))
    {
        return false;
    }
    CONTEXT_OVERFLOW_PATTERNS.iter().any(|p| lower.contains(p))
}

/// Returns `true` only on HTTP `400` or `422` responses rejecting `reasoning_content`
/// as an unknown or unsupported field.
#[must_use]
pub fn is_reasoning_content_error(status: u16, body: &str) -> bool {
    if !matches!(status, 400 | 422) {
        return false;
    }
    let lower = body.to_ascii_lowercase();
    if !lower.contains("reasoning_content") {
        return false;
    }
    if REASONING_REJECT_PATTERNS.iter().any(|p| lower.contains(p)) {
        return false;
    }
    REASONING_UNSUPPORTED_PATTERNS
        .iter()
        .any(|p| lower.contains(p))
}

/// Tracks whether a turn has crossed a boundary after which automatic request replay is unsafe.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ReplayBoundary {
    /// Stream delivered only SSE transport metadata/keepalives so far (replay-safe).
    pub sse_keepalive_only: bool,
    /// Semantic assistant output (text, reasoning, or refusal) was already emitted.
    pub emitted_semantic_output: bool,
    /// At least one tool call was already dispatched.
    pub dispatched_tool: bool,
    /// Provider continuation state or transcript history was already updated.
    pub continuation_updated: bool,
}

impl ReplayBoundary {
    /// Records transport metadata/keepalive without latching the replay-unsafe boundary.
    pub const fn note_keepalive(&mut self) {
        if !replay_unsafe_boundary_crossed(*self) {
            self.sse_keepalive_only = true;
        }
    }

    /// Records semantic assistant output (text, reasoning, refusal, tool delta, finish).
    pub const fn note_semantic_output(&mut self) {
        self.emitted_semantic_output = true;
        self.sse_keepalive_only = false;
    }

    /// Records a provider continuation-state update.
    pub const fn note_continuation_update(&mut self) {
        self.continuation_updated = true;
        self.sse_keepalive_only = false;
    }

    /// Records dispatch of a tool call.
    #[allow(dead_code)] // Reserved for tool-dispatch boundary tracking.
    pub const fn note_tool_dispatched(&mut self) {
        self.dispatched_tool = true;
        self.sse_keepalive_only = false;
    }

    /// Updates this boundary from a decoded [`NormalizedStreamEvent`].
    pub(crate) fn note_stream_event(&mut self, event: &NormalizedStreamEvent) {
        if is_semantic_output_event(event) {
            if matches!(event, NormalizedStreamEvent::ContinuationUpdate { .. }) {
                self.note_continuation_update();
            } else {
                self.note_semantic_output();
            }
        } else {
            self.note_keepalive();
        }
    }
}

/// Returns `true` once automatic request replay is unsafe because semantic output
/// was emitted, a tool was dispatched, or continuation state was updated.
#[must_use]
pub const fn replay_unsafe_boundary_crossed(boundary: ReplayBoundary) -> bool {
    boundary.emitted_semantic_output || boundary.dispatched_tool || boundary.continuation_updated
}

/// 10-row `G5` classification of a logical request attempt or terminal outcome.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecoveryOutcome {
    /// Row 1: Local pre-send compile or pre-write connect failure (0 budget burned).
    LocalPreSend,
    /// Row 2: Retryable transport timeout (`FirstByte` / `Idle`) or HTTP `5xx`.
    TransportRetryable,
    /// Row 3: HTTP `400`/`422` schema or compaction recovery, `401`/`403`/`404`/`410`, or `429`.
    HttpPolicy,
    /// Row 4: SSE transport metadata/keepalive only (replay-safe).
    #[allow(dead_code)] // Part of full 10-row G5 recovery taxonomy.
    KeepaliveOnly,
    /// Row 5: Hard stop after crossing the replay-unsafe boundary.
    UnsafeBoundaryHardStop,
    /// Row 6: Incomplete tool fragments received; non-executable hard stop.
    BlockedIncompleteTools,
    /// Row 7: Request succeeded cleanly.
    Succeeded,
    /// Row 8: Stream disconnected after meaningful output; partial preserved.
    DisconnectPartial,
    /// Row 9a: Cancelled prior to outbound wire dispatch.
    CancelledPreDispatch,
    /// Row 9b: Cancelled after outbound wire dispatch.
    CancelledPostDispatch,
    /// Row 10: Uncertain external tool execution; never auto-re-executed.
    OutcomeUnknown,
}

/// Outbound-only schema patch applied during recovery (never mutates stored canonical history).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code)]
pub(crate) enum SchemaPatch {
    /// Omit `stream_options.include_usage` from the outbound payload.
    StripStreamOptions,
    /// Omit unsupported `reasoning_content` fields from the outbound payload.
    StripReasoningContent,
}

/// Kind of outbound send executed by [`coordinator::RecoveryCoordinator`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SendKind {
    Initial,
    TransportRetry,
    SchemaStrip(SchemaPatch),
    CompactionResend,
    Fallback,
}

/// Failure payload supplied to [`coordinator::RecoveryCoordinator`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(dead_code)]
pub(crate) enum AttemptError {
    Compile(String),
    PreWriteConnect(String),
    Gateway(crate::gateway::client::error::GatewayError),
    IncompleteTools,
    OutcomeUnknown,
}

/// Next recovery decision produced by [`coordinator::RecoveryCoordinator::decide_next_action`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code)]
pub(crate) enum RecoveryAction {
    RetrySame {
        delay: std::time::Duration,
        is_transport_retry: bool,
    },
    ApplySchemaPatch {
        patch: SchemaPatch,
    },
    CompactAndResend,
    Fallback {
        reason: openagent_protocol::FallbackReason,
    },
    HardStop {
        outcome: RecoveryOutcome,
    },
}

/// Metadata passed to the outbound send closure for each attempt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AttemptContext {
    pub(crate) attempt_number: u32,
    pub(crate) send_kind: SendKind,
    pub(crate) strip_stream_options: bool,
    pub(crate) strip_reasoning_content: bool,
    pub(crate) compacted: bool,
    pub(crate) target_index: usize,
}

/// Outcome of a single outbound attempt returned by the send closure.
#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(dead_code)]
pub(crate) enum AttemptResult<T> {
    Success(T),
    Failure {
        error: AttemptError,
        boundary: ReplayBoundary,
        dispatched: bool,
    },
}

/// Final summary returned by [`coordinator::RecoveryCoordinator::execute_logical_request`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LogicalRequestResult<T> {
    pub(crate) value: Option<T>,
    pub(crate) outcome: RecoveryOutcome,
    pub(crate) budget: crate::gateway::recovery_types::LogicalRequestBudget,
    pub(crate) envelope_started: bool,
    pub(crate) boundary: ReplayBoundary,
    pub(crate) applied_patches: Vec<SchemaPatch>,
    pub(crate) compactions_applied: u32,
    pub(crate) target_index: usize,
    pub(crate) last_error: Option<AttemptError>,
    pub(crate) total_wait: std::time::Duration,
}

/// Inputs to [`coordinator::RecoveryCoordinator::decide_next_action`].
#[derive(Clone, Copy, Debug)]
pub(crate) struct DecisionInput<'a> {
    pub(crate) source_kind: openagent_protocol::ProviderSourceKind,
    pub(crate) error: &'a AttemptError,
    pub(crate) boundary: ReplayBoundary,
    pub(crate) dispatched: bool,
    pub(crate) has_next_fallback: bool,
    pub(crate) request_budget: &'a crate::gateway::recovery_types::LogicalRequestBudget,
    pub(crate) run_budget: &'a budgets::RunRecoveryBudget,
    pub(crate) applied_stream_options_strip: bool,
    pub(crate) applied_reasoning_strip: bool,
    pub(crate) already_compacted: bool,
    pub(crate) now_system: std::time::SystemTime,
    pub(crate) remaining_deadline: std::time::Duration,
    pub(crate) total_wait: std::time::Duration,
    pub(crate) is_cancelled: bool,
}
