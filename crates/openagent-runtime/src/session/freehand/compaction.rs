//! Token estimation, host budget checks, reasoning stripping, and emergency compaction.

use super::EMERGENCY_COMPACT_KEEP_RECENT;
use super::config::FreehandTurnConfig;
use super::formatting::emit_harness_notice;
use super::transcript::{
    atomic_write_bytes, atomic_write_json, read_transcript_revision, transcript_bundle_id,
    transcript_envelope_for_disk, unique_timestamped_backup_path, validate_transcript,
};
use crate::agent::AgentEvent;
use crate::context::{compact_transcript, estimate_tokens};
use crate::gateway::handle::CancelObserver;
use crate::session::freehand::recovery::budgets::{RunBudgetError, RunRecoveryBudget};
use openagent_protocol::{DEFAULT_PROACTIVE_COMPACT_RATIO, FreehandConfig, SessionUsage};
use serde_json::Value;
use std::fmt;
use std::path::Path;
use std::sync::mpsc::Sender;

/// Configuration for [`build_compacted_projection`].
#[derive(Clone, Debug, PartialEq)]
pub struct ProjectionConfig {
    /// Model context window capacity in tokens.
    pub context_window_tokens: u64,
    /// Utilization ratio (`0.50..=0.95`, default `0.82`) triggering proactive compaction.
    pub proactive_compact_ratio: f64,
    /// Minimum number of trailing messages preserved verbatim.
    pub keep_recent: usize,
    /// System prompt tokens subtracted from usable context window capacity.
    pub system_prompt_overhead: u64,
    /// Output tokens reserved from usable context window capacity.
    pub reserved_output_tokens: u64,
    /// Serialized tool-schema tokens subtracted from usable context window capacity.
    pub tool_schema_overhead: u64,
    /// Reasoning/thinking overhead tokens subtracted from usable context window capacity.
    pub reasoning_overhead: u64,
    /// Extra exact secret values scrubbed from generated summaries.
    pub extra_secrets: Vec<String>,
}

impl Default for ProjectionConfig {
    fn default() -> Self {
        Self {
            context_window_tokens: super::DEFAULT_CONTEXT_WINDOW_LIMIT,
            proactive_compact_ratio: DEFAULT_PROACTIVE_COMPACT_RATIO,
            keep_recent: EMERGENCY_COMPACT_KEEP_RECENT,
            system_prompt_overhead: 0,
            reserved_output_tokens: crate::context::DEFAULT_RESERVED_OUTPUT_TOKENS,
            tool_schema_overhead: 0,
            reasoning_overhead: crate::context::DEFAULT_REASONING_OVERHEAD_TOKENS,
            extra_secrets: Vec::new(),
        }
    }
}

/// Typed error returned by [`build_compacted_projection`].
#[derive(Clone, Debug, PartialEq)]
pub enum CompactionError {
    /// Caller cancelled compaction before completion.
    Cancelled,
    /// Run compaction budget ceiling reached.
    BudgetExhausted(RunBudgetError),
    /// Proactive ratio was non-finite or outside `0.50..=0.95`.
    InvalidRatio(f64),
    /// No older compactable messages existed outside protected regions.
    NoCompactableContent,
    /// Secret policy blocked summary emission without mutating cryptographic blocks.
    SecretBlocked(String),
    /// Guard validation rejected the compacted projection.
    GuardRejected(String),
}

impl fmt::Display for CompactionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => f.write_str("proactive compaction cancelled"),
            Self::BudgetExhausted(err) => write!(f, "proactive compaction budget exhausted: {err}"),
            Self::InvalidRatio(ratio) => {
                write!(
                    f,
                    "invalid proactive compaction ratio {ratio} (expected 0.50..=0.95)"
                )
            }
            Self::NoCompactableContent => f.write_str("no compactable messages available"),
            Self::SecretBlocked(reason) => {
                write!(f, "compaction blocked by secret policy: {reason}")
            }
            Self::GuardRejected(reason) => write!(f, "compaction guard rejected: {reason}"),
        }
    }
}

impl std::error::Error for CompactionError {}

/// Model-facing projected transcript view produced by [`build_compacted_projection`].
#[derive(Clone, Debug, PartialEq)]
pub struct ProjectionResult {
    /// Cloned/projected messages for outbound compilation (never mutates durable `transcript.json`).
    pub messages: Vec<Value>,
    /// Whether compaction actually ran and replaced older messages.
    pub compacted: bool,
    /// Number of older messages replaced by the summary.
    pub removed_count: usize,
    /// Estimated input tokens prior to compaction (excluding raw base64 image payloads).
    pub estimated_tokens_before: u64,
    /// Estimated input tokens after projection.
    pub estimated_tokens_after: u64,
    /// Usable context capacity after subtracting overheads.
    pub usable_limit_tokens: u64,
    /// Token trigger threshold computed from `usable_limit_tokens * proactive_compact_ratio`.
    pub trigger_tokens: u64,
    /// Index of the first trailing protected message preserved verbatim.
    pub protected_tail_start: usize,
    /// Number of multimodal image blocks accounted for via fixed overhead.
    pub image_count: u64,
    /// Optional non-authoritative scrubbed summary text inserted into the projection.
    pub summary_text: Option<String>,
}

fn is_system_like_role(msg: &Value) -> bool {
    matches!(
        msg.get("role").and_then(Value::as_str),
        Some("system" | "developer")
    )
}

fn scrub_and_guard_projection(
    original: &[Value],
    mut projected: Vec<Value>,
    extra_secrets: &[String],
    bundle_id: &str,
    cancel: &CancelObserver,
) -> Result<(Vec<Value>, String), CompactionError> {
    let mut scrubbed_summaries = Vec::new();
    for msg in &mut projected {
        if cancel.is_cancelled() {
            return Err(CompactionError::Cancelled);
        }
        if msg.get("role").and_then(Value::as_str) == Some("user")
            && let Some(raw_content) = msg.get("content").and_then(Value::as_str)
            && raw_content.contains("[harness] Compacted Context Summary")
        {
            let scrubbed_summary =
                match crate::secrets::protect_outbound_text(raw_content, extra_secrets, false) {
                    crate::secrets::SecretProtectionOutcome::Scrubbed { text, .. } => text,
                    crate::secrets::SecretProtectionOutcome::BlockOutbound { reason } => {
                        return Err(CompactionError::SecretBlocked(reason));
                    }
                };
            let final_summary =
                if scrubbed_summary.contains(crate::context::NON_AUTHORITATIVE_SUMMARY_TAG) {
                    scrubbed_summary
                } else {
                    format!(
                        "{}\n{scrubbed_summary}",
                        crate::context::NON_AUTHORITATIVE_SUMMARY_TAG
                    )
                };
            msg["content"] = Value::String(final_summary.clone());
            scrubbed_summaries.push(final_summary);
        }
    }

    if cancel.is_cancelled() {
        return Err(CompactionError::Cancelled);
    }
    let orig_prefix_len = original
        .iter()
        .take_while(|m| is_system_like_role(m))
        .count();
    let proj_prefix_len = projected
        .iter()
        .take_while(|m| is_system_like_role(m))
        .count();
    if original[..orig_prefix_len] != projected[..proj_prefix_len] {
        return Err(CompactionError::GuardRejected(
            "compaction altered leading system message prefix".to_owned(),
        ));
    }
    guard_compaction_candidate(
        bundle_id,
        0,
        &original[orig_prefix_len..],
        &projected[proj_prefix_len..],
    )
    .map_err(CompactionError::GuardRejected)?;
    validate_transcript(&Value::Array(projected.clone()), None)
        .map_err(CompactionError::GuardRejected)?;
    Ok((projected, scrubbed_summaries.join("\n\n")))
}

/// Validates reactive compaction for HTTP 400/422 context-overflow retries without
/// mutating durable `transcript.json`.
///
/// Rejects cancellation, uncompactable transcripts, secret-policy blocks, guard
/// failures, and non-shrinking projections.
pub(super) fn compact_for_overflow_retry(
    messages: &[Value],
    keep_recent: usize,
    extra_secrets: &[String],
    bundle_id: &str,
    cancel: &CancelObserver,
) -> Result<Vec<Value>, CompactionError> {
    if cancel.is_cancelled() {
        return Err(CompactionError::Cancelled);
    }
    let (before_tokens, _) = crate::context::estimate_transcript_tokens_excluding_images(messages);
    let before_bytes = serde_json::to_string(messages).map_or(usize::MAX, |s| s.len());
    let (compacted, _, _) =
        crate::context::compact_preserving_protected(messages, keep_recent, extra_secrets)
            .map_err(|_| CompactionError::NoCompactableContent)?;
    let (projected, _) =
        scrub_and_guard_projection(messages, compacted, extra_secrets, bundle_id, cancel)?;
    let (after_tokens, _) = crate::context::estimate_transcript_tokens_excluding_images(&projected);
    let after_bytes = serde_json::to_string(&projected).map_or(usize::MAX, |s| s.len());
    if after_bytes >= before_bytes || after_tokens > before_tokens {
        return Err(CompactionError::GuardRejected(format!(
            "compaction did not shrink outbound payload ({after_bytes} >= {before_bytes} bytes, {after_tokens}/{before_tokens} tokens)"
        )));
    }
    Ok(projected)
}

/// Builds a model-facing compacted projection without mutating or overwriting durable
/// `transcript.json`.
///
/// # Errors
///
/// Returns [`CompactionError`] on cancellation, invalid ratio, exhausted compaction budget,
/// uncompactable transcript, secret-policy block, or guard failure.
pub fn build_compacted_projection(
    messages: &[Value],
    config: &ProjectionConfig,
    budget: &mut RunRecoveryBudget,
    cancel: &CancelObserver,
) -> Result<ProjectionResult, CompactionError> {
    if cancel.is_cancelled() {
        return Err(CompactionError::Cancelled);
    }
    if !config.proactive_compact_ratio.is_finite()
        || !(openagent_protocol::MIN_PROACTIVE_COMPACT_RATIO
            ..=openagent_protocol::MAX_PROACTIVE_COMPACT_RATIO)
            .contains(&config.proactive_compact_ratio)
    {
        return Err(CompactionError::InvalidRatio(
            config.proactive_compact_ratio,
        ));
    }

    let (estimated_before, image_count) =
        crate::context::estimate_transcript_tokens_excluding_images(messages);
    let overhead = crate::context::ContextBudgetOverhead {
        system_prompt_overhead: config.system_prompt_overhead,
        reserved_output_tokens: config.reserved_output_tokens,
        tool_schema_overhead: config.tool_schema_overhead,
        image_overhead: image_count.saturating_mul(crate::context::DEFAULT_IMAGE_TOKEN_ESTIMATE),
        reasoning_overhead: config.reasoning_overhead,
    };
    let usable_limit = overhead.usable_limit(config.context_window_tokens);
    #[allow(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss
    )]
    let trigger_tokens = ((usable_limit as f64) * config.proactive_compact_ratio).floor() as u64;
    let tail_start = crate::context::protected_tail_start(messages, config.keep_recent);

    if estimated_before < trigger_tokens {
        return Ok(ProjectionResult {
            messages: messages.to_vec(),
            compacted: false,
            removed_count: 0,
            estimated_tokens_before: estimated_before,
            estimated_tokens_after: estimated_before,
            usable_limit_tokens: usable_limit,
            trigger_tokens,
            protected_tail_start: tail_start,
            image_count,
            summary_text: None,
        });
    }
    if cancel.is_cancelled() {
        return Err(CompactionError::Cancelled);
    }

    let (projected, removed_count, _raw_summary) = crate::context::compact_preserving_protected(
        messages,
        config.keep_recent,
        &config.extra_secrets,
    )
    .map_err(|_| CompactionError::NoCompactableContent)?;

    let (projected, final_summary) = scrub_and_guard_projection(
        messages,
        projected,
        &config.extra_secrets,
        "projection",
        cancel,
    )?;
    budget
        .try_consume_compaction()
        .map_err(CompactionError::BudgetExhausted)?;
    let (estimated_after, _) =
        crate::context::estimate_transcript_tokens_excluding_images(&projected);

    Ok(ProjectionResult {
        messages: projected,
        compacted: true,
        removed_count,
        estimated_tokens_before: estimated_before,
        estimated_tokens_after: estimated_after,
        usable_limit_tokens: usable_limit,
        trigger_tokens,
        protected_tail_start: tail_start,
        image_count,
        summary_text: Some(final_summary),
    })
}

fn active_tool_batch_start(messages: &[Value]) -> Option<usize> {
    let mut idx = messages.len();
    while idx > 0 {
        let role = messages[idx - 1].get("role").and_then(Value::as_str);
        if role == Some("tool") {
            idx -= 1;
            continue;
        }
        if role == Some("assistant")
            && messages[idx - 1]
                .get("tool_calls")
                .and_then(Value::as_array)
                .is_some_and(|calls| !calls.is_empty())
        {
            return Some(idx - 1);
        }
        break;
    }
    None
}

pub(super) fn strip_reasoning_content_from_transcript(transcript: &mut Value) -> usize {
    let Some(messages) = transcript.as_array_mut() else {
        return 0;
    };
    let mut stripped = 0usize;
    for msg in messages.iter_mut() {
        if msg.get("role").and_then(Value::as_str) != Some("assistant") {
            continue;
        }
        let Some(obj) = msg.as_object_mut() else {
            continue;
        };
        let mut msg_stripped = obj.remove("reasoning_content").is_some();
        let remove_canonical = if let Some(Value::Array(blocks)) = obj.get_mut("canonical_blocks") {
            let before = blocks.len();
            blocks.retain(|b| b.get("type").and_then(Value::as_str) != Some("reasoning"));
            if blocks.len() < before {
                msg_stripped = true;
            }
            blocks.is_empty() && before > 0
        } else {
            false
        };
        if remove_canonical {
            obj.remove("canonical_blocks");
        }
        let remove_output = if let Some(Value::Array(blocks)) = obj.get_mut("output_blocks") {
            let before = blocks.len();
            blocks.retain(|b| b.get("type").and_then(Value::as_str) != Some("reasoning"));
            if blocks.len() < before {
                msg_stripped = true;
            }
            blocks.is_empty() && before > 0
        } else {
            false
        };
        if remove_output {
            obj.remove("output_blocks");
        }
        if msg_stripped {
            stripped = stripped.saturating_add(1);
        }
    }
    stripped
}

pub(super) fn estimate_request_tokens(transcript: &Value, tools: &Value) -> u64 {
    let transcript_tokens = estimate_tokens(&serde_json::to_string(transcript).unwrap_or_default());
    let tools_tokens = estimate_tokens(&serde_json::to_string(tools).unwrap_or_default());
    transcript_tokens.saturating_add(tools_tokens)
}

pub(super) fn check_host_budget(
    config: &FreehandConfig,
    combined: &SessionUsage,
) -> Option<String> {
    if config.max_session_tokens > 0 && combined.total_tokens >= config.max_session_tokens {
        return Some(format!(
            "FREEHAND stopped: session token budget of {} reached ({} used).",
            config.max_session_tokens, combined.total_tokens
        ));
    }
    if let Some(max_cost) = config.max_cost_usd
        && max_cost >= 0.0
        && combined.total_cost_usd >= max_cost
    {
        return Some(format!(
            "FREEHAND stopped: session cost budget of ${max_cost:.4} reached (${:.4} used).",
            combined.total_cost_usd
        ));
    }
    None
}

pub(super) fn guard_compaction_candidate(
    bundle_id: &str,
    previous_revision: u64,
    previous: &[Value],
    compacted: &[Value],
) -> Result<Value, String> {
    let previous_envelope =
        crate::instructions::new_v2_transcript(bundle_id, previous_revision, previous);
    let next_revision = previous_revision.saturating_add(1).max(1);
    let compacted_envelope =
        crate::instructions::new_v2_transcript(bundle_id, next_revision, compacted);
    let guarded = crate::harness::guard_compacted_transcript(
        &previous_envelope,
        &compacted_envelope,
        Some(next_revision),
    )
    .map_err(|err| err.to_string())?;
    let guarded_messages = crate::instructions::transcript_messages(&guarded)
        .ok_or_else(|| "guarded compaction transcript is missing messages array".to_owned())?;
    Ok(Value::Array(guarded_messages.to_vec()))
}

#[derive(Clone, Copy)]
pub(super) struct EmergencyCompactOptions<'a> {
    pub(super) reason: &'a str,
    pub(super) cancel: &'a crate::gateway::handle::CancelHandle,
    pub(super) preserve_active_batch: bool,
}

pub(super) fn try_emergency_compact(
    transcript_path: &Path,
    session_dir: &Path,
    transcript: &mut Value,
    events: &Sender<AgentEvent>,
    config: &FreehandTurnConfig,
    opts: EmergencyCompactOptions<'_>,
) -> Result<usize, String> {
    let mut extra_secrets: Vec<String> = config
        .extensions
        .as_ref()
        .map(|ext| ext.secret_snapshot.values().cloned().collect())
        .unwrap_or_default();
    if let Some(key) = config.api_key.as_deref().filter(|k| !k.trim().is_empty()) {
        extra_secrets.push(key.to_owned());
    }
    let scrub = |raw: &str| crate::secrets::scrub_text_with_registry(raw, &extra_secrets);
    let reason = scrub(opts.reason);
    let cancel = opts.cancel;
    let preserve_active_batch = opts.preserve_active_batch;
    if cancel.is_cancelled() {
        return Err("Emergency compaction cancelled.".to_owned());
    }
    let Some(msgs) = transcript.as_array() else {
        return Err("Emergency compaction failed: transcript is not a JSON array.".to_owned());
    };
    let active_batch_start = if preserve_active_batch {
        active_tool_batch_start(msgs)
    } else {
        None
    };
    let keep_recent = active_batch_start.map_or(EMERGENCY_COMPACT_KEEP_RECENT, |start| {
        EMERGENCY_COMPACT_KEEP_RECENT.max(msgs.len().saturating_sub(start))
    });
    let (mut compacted, removed_count) = match compact_transcript(msgs, keep_recent) {
        Ok(res) => res,
        Err(err) => {
            let scrubbed_err = scrub(&err);
            let notice = format!(
                "[harness] Emergency compaction skipped ({reason}): {scrubbed_err}. Original transcript.json left untouched."
            );
            emit_harness_notice(
                events,
                &config.session_id,
                &config.model,
                String::new(),
                Some(notice),
            );
            return Err(scrubbed_err);
        }
    };
    // Ensure the newly generated summary message scrubs both global registry and caller extra secrets
    // without touching preserved recent or protected messages.
    let summary_idx = compacted
        .iter()
        .take_while(|msg| msg.get("role").and_then(Value::as_str) == Some("system"))
        .count();
    if let Some(content_val) = compacted
        .get_mut(summary_idx)
        .and_then(|msg| msg.get_mut("content"))
        && let Some(content) = content_val.as_str()
    {
        let scrubbed = scrub(content);
        if scrubbed != content {
            *content_val = Value::String(scrubbed);
        }
    }
    if cancel.is_cancelled() {
        return Err("Emergency compaction cancelled.".to_owned());
    }
    if let Some(start) = active_batch_start {
        let active_tail = &msgs[start..];
        let preserved = compacted.len() >= active_tail.len()
            && &compacted[compacted.len() - active_tail.len()..] == active_tail;
        if !preserved {
            return Err(
                "Emergency compaction aborted: active tool batch would not be preserved verbatim."
                    .to_owned(),
            );
        }
    }
    let bundle_id = transcript_bundle_id(transcript_path);
    let previous_revision = read_transcript_revision(transcript_path);
    let candidate = match guard_compaction_candidate(
        &bundle_id,
        previous_revision,
        msgs,
        &compacted,
    ) {
        Ok(value) => value,
        Err(err) => {
            let scrubbed_err = scrub(&err);
            let notice = format!(
                "[harness] Emergency compaction aborted ({reason}): compacted transcript failed guard ({scrubbed_err}). Original transcript.json left untouched."
            );
            emit_harness_notice(
                events,
                &config.session_id,
                &config.model,
                String::new(),
                Some(notice),
            );
            return Err(scrubbed_err);
        }
    };
    if let Err(err) = validate_transcript(&candidate, None) {
        let scrubbed_err = scrub(&err);
        let notice = format!(
            "[harness] Emergency compaction aborted ({reason}): compacted transcript failed validation ({scrubbed_err}). Original transcript.json left untouched."
        );
        emit_harness_notice(
            events,
            &config.session_id,
            &config.model,
            String::new(),
            Some(notice),
        );
        return Err(scrubbed_err);
    }
    if cancel.is_cancelled() {
        return Err("Emergency compaction cancelled.".to_owned());
    }
    let backup_path = unique_timestamped_backup_path(session_dir, "transcript.pre-compact");
    let backup_envelope = transcript_envelope_for_disk(transcript_path, transcript);
    let backup_bytes = serde_json::to_vec(&backup_envelope).map_err(|e| e.to_string())?;
    atomic_write_bytes(&backup_path, &backup_bytes)?;
    atomic_write_json(transcript_path, &candidate)?;
    *transcript = candidate;
    let backup_label = backup_path.file_name().map_or_else(
        || "transcript.pre-compact.json".to_owned(),
        |n| n.to_string_lossy().into_owned(),
    );
    emit_harness_notice(
        events,
        &config.session_id,
        &config.model,
        format!(
            "[harness] Emergency compaction ran ({reason}): compacted {removed_count} older message(s) into a summary; pre-compaction backup saved to {backup_label}."
        ),
        None,
    );
    Ok(removed_count)
}
