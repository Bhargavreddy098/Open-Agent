//! Tool record builders, output truncation/previews, and terminal event helpers.

use super::tools::BashExecResult;
use crate::agent::AgentEvent;
use crate::store::{new_id, now_ms};
use crate::tools::classify_tool_category;
use openagent_protocol::{
    AgentExecutionState, ChatMessage, MessageId, MessageRole, RunUsage, SessionId, ToolCallId,
    ToolCallRecord, ToolStatus,
};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::sync::mpsc::Sender;

/// Records one failed tool call in the consecutive-failure streak and returns
/// the stop reason when the configured cap is reached. `0` disables the guard.
/// Mirrors the `SUBAGENT_MAX_CONSECUTIVE_FAILURES` semantics of the subagent loop.
pub(super) fn note_tool_failure(
    streak: &mut u32,
    max_failures: u32,
    tool_name: &str,
) -> Option<String> {
    *streak = streak.saturating_add(1);
    if max_failures > 0 && *streak >= max_failures {
        Some(format!(
            "FREEHAND stopped: {streak} consecutive tool failures (last tool: `{tool_name}`)."
        ))
    } else {
        None
    }
}

pub(super) fn send_finished(
    events: &Sender<AgentEvent>,
    ok: bool,
    error: Option<String>,
    run_usage: RunUsage,
    session_allowed: BTreeSet<String>,
    new_permanent_rules: Vec<String>,
) {
    let _ = events.send(AgentEvent::Finished {
        ok,
        error,
        session_allowed,
        new_permanent_rules,
        run_usage,
    });
}

pub(super) fn emit_failure(
    events: &Sender<AgentEvent>,
    message_id: MessageId,
    error: String,
    run_usage: RunUsage,
    session_allowed: BTreeSet<String>,
    new_permanent_rules: Vec<String>,
) {
    let _ = events.send(AgentEvent::StateChange(AgentExecutionState::Error));
    let _ = events.send(AgentEvent::MessageEnd {
        message_id,
        error: Some(error.clone()),
    });
    send_finished(
        events,
        false,
        Some(error),
        run_usage,
        session_allowed,
        new_permanent_rules,
    );
}

pub(super) fn append_truncation_notice(text: &mut String, result: &BashExecResult) {
    if result.truncated && !text.contains("[truncated:") && !text.contains("[output truncated") {
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        let len = text.len();
        let _ = write!(text, "[truncated: output capped at {len} bytes]");
    }
}

pub(super) fn build_tool_record(
    call_id: &ToolCallId,
    name: &str,
    args: BTreeMap<String, Value>,
    status: ToolStatus,
) -> ToolCallRecord {
    ToolCallRecord {
        id: call_id.clone(),
        name: name.to_owned(),
        category: classify_tool_category(name, &args),
        args,
        status,
        result: None,
        error: None,
        duration_ms: None,
        exit_code: None,
        diff: None,
        additions: 0,
        deletions: 0,
        server_name: None,
        retry_count: 0,
    }
}

pub(super) fn format_bash_tool_content(
    result: &BashExecResult,
    timeout_s: u64,
    footer: &str,
) -> String {
    let mut text = result.output.clone();
    if result.timed_out {
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        let _ = write!(text, "[bash timed out after {timeout_s}s]");
    }
    if result.cancelled {
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str("[bash cancelled]");
    }
    append_truncation_notice(&mut text, result);
    let code = result
        .exit_code
        .map_or_else(|| "none".to_owned(), |c| c.to_string());
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    let _ = write!(text, "[exit code: {code}]\n\n{footer}");
    text
}

pub(super) fn preview_with_footer(content: &str, footer: &str) -> String {
    let char_count = content.chars().count();
    if char_count <= 2_400 {
        return content.to_owned();
    }
    let footer_len = footer.chars().count();
    let keep = 2_400usize.saturating_sub(footer_len.saturating_add(8));
    let prefix: String = content.chars().take(keep).collect();
    format!("{prefix}\n…\n{footer}")
}

/// Caps one tool result entering the model transcript to `max_chars` characters
/// by keeping a head and a tail around an explicit truncation marker.
///
/// The byte-level `max_output_bytes` executor cap protects the host process; this
/// character-level cap protects the model context window, where a single large log
/// dump could consume most of it. `max_chars == 0` disables the cap, and content
/// that already fits is returned unchanged. The UI preview path
/// ([`preview_with_footer`]) is intentionally unaffected.
pub(super) fn cap_tool_result_content(content: &str, max_chars: usize) -> String {
    let total = content.chars().count();
    if max_chars == 0 || total <= max_chars {
        return content.to_owned();
    }
    // GRA-6: never silently slice valid structured JSON objects/arrays into invalid JSON.
    let trimmed = content.trim();
    if (trimmed.starts_with('{') || trimmed.starts_with('['))
        && serde_json::from_str::<Value>(trimmed).is_ok()
    {
        let meta = serde_json::json!({
            "truncated": true,
            "original_bytes": content.len(),
            "original_chars": total,
            "limit_chars": max_chars,
            "error": "structured_json_output_exceeds_cap"
        });
        let encoded = meta.to_string();
        if encoded.chars().count() <= max_chars {
            return encoded;
        }
        return serde_json::json!({ "truncated": true }).to_string();
    }
    let fallback = "[harness] tool output truncated.";
    let mut omitted = total.saturating_sub(max_chars);
    let mut marker = format_truncation_marker(omitted, total, max_chars);
    // The marker embeds the omitted count, which depends on the marker length;
    // a fixed-point pass keeps the reported number exact. The head+tail budget is
    // always computed from the final marker length, so the result never exceeds
    // `max_chars` even if the count has not fully converged.
    for _ in 0..4 {
        let marker_len = marker.chars().count();
        if marker_len >= max_chars {
            return fallback.chars().take(max_chars).collect();
        }
        let exact = total.saturating_sub(max_chars - marker_len);
        if exact == omitted {
            break;
        }
        omitted = exact;
        marker = format_truncation_marker(omitted, total, max_chars);
    }
    let marker_len = marker.chars().count();
    if marker_len >= max_chars {
        return fallback.chars().take(max_chars).collect();
    }
    let keep = max_chars - marker_len;
    let head_len = keep / 2;
    let tail_len = keep - head_len;
    let head: String = content.chars().take(head_len).collect();
    let tail: String = content.chars().skip(total - tail_len).collect();
    format!("{head}{marker}{tail}")
}

pub(super) fn format_truncation_marker(omitted: usize, total: usize, max_chars: usize) -> String {
    format!(
        "\n\n[harness] tool output truncated: {omitted} of {total} characters omitted (limit {max_chars}).\n\n"
    )
}

pub(super) fn emit_harness_notice(
    events: &Sender<AgentEvent>,
    session_id: &SessionId,
    model: &str,
    content: String,
    error: Option<String>,
) {
    let message_id = MessageId::new(new_id("msg"));
    let message = ChatMessage {
        id: message_id.clone(),
        session_id: session_id.clone(),
        role: MessageRole::Assistant,
        content,
        reasoning: None,
        tool_calls: Vec::new(),
        plan: Vec::new(),
        created_at: now_ms(),
        model: Some(model.to_owned()),
        error: error.clone(),
        is_streaming: false,
    };
    let _ = events.send(AgentEvent::MessageStart(message));
    let _ = events.send(AgentEvent::MessageEnd { message_id, error });
}
