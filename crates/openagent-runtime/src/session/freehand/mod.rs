//! FREEHAND harness: single bash tool, editable JSON transcript memory, direct host execution,
//! and host-level token/cost budgets.

use crate::agent::{
    AgentEvent, ProviderRetryDecision, build_client, build_stream_client, classify_provider_retry,
    execute_hooks_with_timeout, is_stream_options_error, normalize_api_base, parse_openai_sse_data,
    retry_delay, sleep_with_cancel, try_apply_auth,
};
use crate::context::estimate_tokens;
use crate::db::{AttemptState, UsageSource};
use crate::policy::{DecisionOutcome, PolicyDecision, PolicyRequest, PolicySource, resolve_policy};
use crate::secrets::redact_secrets;
use crate::store::{new_id, now_ms};
use crate::tools::{
    ResolvedMcpTool, build_extension_tool_definitions, classify_tool_risk, execute_tool,
    tool_definitions_json,
};
use openagent_protocol::policy::{ContentOrigin, InstructionBundle, PolicyGeneration};
use openagent_protocol::{
    AgentExecutionState, ChatMessage, HookTrigger, MessageId, MessageRole, PermissionDecision,
    PermissionId, PermissionMode, PermissionRequest, PermissionResponse, RunUsage, SessionUsage,
    SkillMode, SubagentId, SubagentMode, SubagentRecord, SubagentStatus, ToolCallId, ToolStatus,
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead as _, BufReader};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};

use args::{
    BatchToolCallRef, BatchValidationError, parse_bash_arguments, parse_subagent_mode,
    validate_tool_batch, validate_update_plan_args,
};
use attempt::AttemptClaim;
#[cfg(not(test))]
use attempt::{AttemptDispatchError, prepare_and_dispatch_attempt};
#[cfg(test)]
pub(crate) use attempt::{AttemptDispatchError, prepare_and_dispatch_attempt};
use compaction::{
    check_host_budget, estimate_request_tokens, strip_reasoning_content_from_transcript,
    try_emergency_compact,
};
use config::StreamedToolCall;
use ext_tools::{McpCallOutcome, handle_load_skill_call, handle_mcp_tool_call};
use formatting::{
    build_tool_record, cap_tool_result_content, emit_failure, emit_harness_notice,
    format_bash_tool_content, note_tool_failure, preview_with_footer, send_finished,
};
use instructions::{
    compile_with_context_cache, expected_trusted_inputs, persist_run_instruction_bundle,
    prepare_compile_inputs,
};
use lease::{RunLeaseGuard, ensure_run_lease};
use persistence::{
    IncrementalToolCommitter, MAX_OMITTED_BLOCK_NOTICES, PostBashVerifyOutcome,
    ToolMessageMetadata, ToolOutcomeKind, capture_pre_bash_node_snapshot, initial_logical_turn_id,
    make_execution_key, verify_and_restore_post_bash_snapshot,
};
use policy::{
    build_policy_request, effective_sandbox_label, hooks_active_for_trust, note_run_session_grant,
    permission_cwd, policy_generation_is_current, resolve_bash_permission, session_grant_covers,
    skill_usable_for_trust,
};
use subagent::{
    SUBAGENT_MAX_CONSECUTIVE_FAILURES, SUBAGENT_MAX_REPEATED_CALLS, SUBAGENT_MAX_TOKENS,
    SUBAGENT_MAX_TURNS, SUBAGENT_TIMEOUT_SECS, SubagentExecCtx, SubagentInvocation,
    SubagentRunResult, execute_subagent_wave, finalize_active_subagents, finish_subagent,
    parse_subagent_message, run_bounded_subagent, run_subagent_bash, subagent_tool_call_signature,
    update_active_subagent,
};
#[cfg(test)]
use transcript::repair_untrusted_system_messages;
use transcript::{
    append_tool_message_with_outcome, atomic_write_json, initial_transcript,
    load_transcript_strict, read_transcript_revision, snapshot_transcript, transcript_paths,
};
use usage::{
    BilledRequestUsage, UsageInfo, billed_request_id, compute_cost_usd,
    effective_initial_session_usage, parse_usage_chunk, record_billed_usage_for_target,
    record_billed_usage_row, record_subagent_billed_usage,
};

mod args;
pub mod artifacts;
mod attempt;
pub mod bridge;
mod compaction;
mod config;
mod ext_tools;
mod formatting;
mod instructions;
mod lease;
mod persistence;
mod policy;
pub(crate) mod policy_gate;
pub mod recovery;
mod subagent;
mod tools;
mod transcript;
mod turn;
mod usage;

#[cfg(test)]
mod tests;

pub use args::resolve_bash_timeout;
pub use config::{FreehandExtensions, FreehandTurnConfig, ToolExecutionKey};
pub use tools::{
    BashExecResult, BashExecutor, HostShellExecutor, freehand_tool_definitions, resolve_host_bash,
};
pub use transcript::{repair_dangling_tool_calls, validate_transcript};
#[cfg(test)]
use turn::emit_omitted_block_notices;
pub use turn::run_freehand_turn;
pub use usage::{format_harness_footer, format_harness_footer_with_limit};

/// Descriptive system prompt for the foundational Freehand harness.
pub const FREEHAND_SYSTEM_PROMPT: &str = "Open-Agent runs on the Freehand harness. The primary tool is bash(command, timeout_s?), which executes `bash -lc` directly in the project working directory with the current OS user's permissions, returning combined stdout and stderr with an exit code. Commands follow the active permission policy (per-command approval unless Full Access is enabled). Files are read, searched, and edited directly on disk via bash. The default timeout is 120 seconds and timeout_s accepts values from 1 through 86400 seconds.\n\nTwo optional extensions are also available: update_plan(steps) updates the visible task checklist, and spawn_subagent(role, task) runs a bounded parallel subagent with `bash` under the active permission policy. Using either extension is optional.\n\nThe active conversation history is stored at $FREEHAND_SESSION/transcript.json on the host. The file contains the provider-native API JSON message array, including multimodal content blocks, and it can be edited with bash: old logs may be pruned, subtasks summarized, state checkpointed to disk, and native image blocks such as image_url, input_image, or image inserted as base64. Malformed edits or payloads rejected by the API revert to the previous valid snapshot automatically and return error feedback.\n\nReplying without a tool call ends the task.\n\nEach turn appends a [harness] telemetry line reporting the turn number, context tokens, cumulative input and output tokens with cached input count, cumulative cost, and elapsed minutes.\n\nNothing else is decided for you. How you approach the task, how you use your context, and so on are all yours to manage.";

/// Maximum number of subagents executed concurrently within one parallel wave.
pub const MAX_CONCURRENT_SUBAGENTS: usize = 4;

pub(super) const DEFAULT_CONTEXT_WINDOW_LIMIT: u64 = 128_000;
pub(super) const EMERGENCY_COMPACT_KEEP_RECENT: usize = 4;
pub(super) const INTERRUPTED_TOOL_RESULT: &str = "[harness] Interrupted before completion.";
pub(super) const SYSTEM_MESSAGE_REVERT_NOTE: &str = "[harness] note: transcript system message edits were reverted; \
     system messages are harness-controlled.";
pub(super) const SYSTEM_MESSAGE_REVERT_NOTICE: &str = "[harness] Rejected model edit to transcript system messages; \
     trusted harness instructions were restored.";
pub(super) const POLICY_CHANGED_ERROR: &str =
    "Policy changed: workspace trust or permissions were revoked.";
pub(super) const POLICY_CHANGED_TOOL_MESSAGE: &str =
    "Workspace policy changed (trust or permissions were revoked); run cancelled.";
pub(super) const STALE_APPROVAL_MESSAGE: &str = "Approval rejected (stale policy generation).";
pub(super) const SUBAGENT_MAX_RETRIES: u32 = 3;
pub(super) const STREAM_POLL_SLICE: Duration = Duration::from_millis(200);
pub(super) static CORRUPT_BACKUP_SEQ: AtomicU64 = AtomicU64::new(1);
