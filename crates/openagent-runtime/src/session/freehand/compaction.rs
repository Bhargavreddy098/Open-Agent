//! Token estimation, host budget checks, reasoning stripping, and emergency compaction.

use super::EMERGENCY_COMPACT_KEEP_RECENT;
use super::config::FreehandTurnConfig;
use super::formatting::emit_harness_notice;
use super::transcript::{
    atomic_write_json, read_transcript_revision, transcript_bundle_id,
    unique_timestamped_backup_path, validate_transcript,
};
use crate::agent::AgentEvent;
use crate::context::{compact_transcript, estimate_tokens};
use openagent_protocol::{FreehandConfig, SessionUsage};
use serde_json::Value;
use std::path::Path;
use std::sync::mpsc::Sender;

pub(super) fn is_reasoning_content_error(status: u16, body: &str) -> bool {
    if !matches!(status, 400 | 422) {
        return false;
    }
    let lower = body.to_lowercase();
    lower.contains("reasoning_content")
        || (lower.contains("reasoning")
            && (lower.contains("unknown")
                || lower.contains("unsupported")
                || lower.contains("unexpected")
                || lower.contains("extra")
                || lower.contains("not allowed")))
}

pub(super) fn strip_reasoning_content_from_transcript(transcript: &mut Value) -> usize {
    let Some(messages) = transcript.as_array_mut() else {
        return 0;
    };
    let mut stripped = 0usize;
    for msg in messages.iter_mut() {
        if msg.get("role").and_then(Value::as_str) == Some("assistant")
            && let Some(obj) = msg.as_object_mut()
            && obj.remove("reasoning_content").is_some()
        {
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

pub(super) fn try_emergency_compact(
    transcript_path: &Path,
    session_dir: &Path,
    transcript: &mut Value,
    events: &Sender<AgentEvent>,
    config: &FreehandTurnConfig,
    reason: &str,
) -> Result<usize, String> {
    let Some(msgs) = transcript.as_array() else {
        return Err("Emergency compaction failed: transcript is not a JSON array.".to_owned());
    };
    let (compacted, removed_count) = match compact_transcript(msgs, EMERGENCY_COMPACT_KEEP_RECENT) {
        Ok(res) => res,
        Err(err) => {
            let notice = format!(
                "[harness] Emergency compaction skipped ({reason}): {err}. Original transcript.json left untouched."
            );
            emit_harness_notice(
                events,
                &config.session_id,
                &config.model,
                String::new(),
                Some(notice),
            );
            return Err(err);
        }
    };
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
            let notice = format!(
                "[harness] Emergency compaction aborted ({reason}): compacted transcript failed guard ({err}). Original transcript.json left untouched."
            );
            emit_harness_notice(
                events,
                &config.session_id,
                &config.model,
                String::new(),
                Some(notice),
            );
            return Err(err);
        }
    };
    if let Err(err) = validate_transcript(&candidate, None) {
        let notice = format!(
            "[harness] Emergency compaction aborted ({reason}): compacted transcript failed validation ({err}). Original transcript.json left untouched."
        );
        emit_harness_notice(
            events,
            &config.session_id,
            &config.model,
            String::new(),
            Some(notice),
        );
        return Err(err);
    }
    let backup_path = unique_timestamped_backup_path(session_dir, "transcript.pre-compact");
    atomic_write_json(&backup_path, transcript)?;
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
