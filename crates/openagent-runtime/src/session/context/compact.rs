use super::extract::{
    collapse_whitespace, extract_message_text, push_unique_bounded, truncate_chars,
};
use super::summary::SummaryAccumulator;
use super::{
    COMPACTED_SUMMARY_HEADER, MAX_ITEM_CHARS, MAX_OBJECTIVE_CHARS, MAX_PLAN_ITEMS,
    MAX_SECTION_ITEMS,
};
use crate::store::{new_id, now_ms};
use openagent_protocol::{ChatMessage, MessageId, MessageRole, SessionId};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::fmt::Write as _;

/// Explicit non-authoritative provenance marker attached to compaction summaries.
pub const NON_AUTHORITATIVE_SUMMARY_TAG: &str =
    "[compacted context summary — not authoritative execution evidence]";

/// Returns `true` when `message` carries opaque provider blocks or cryptographically signed
/// reasoning (`thoughtSignature`, `thinking`, `redacted_thinking`, `encrypted_content`).
#[must_use]
pub fn message_has_crypto_metadata(message: &Value) -> bool {
    value_has_crypto_metadata(message)
}

fn value_has_crypto_metadata(value: &Value) -> bool {
    match value {
        Value::Array(items) => items.iter().any(value_has_crypto_metadata),
        Value::Object(map) => {
            if let Some(Value::Array(blocks)) = map.get("opaque_blocks")
                && !blocks.is_empty()
            {
                return true;
            }
            if let Some(Value::Array(blocks)) = map.get("opaqueBlocks")
                && !blocks.is_empty()
            {
                return true;
            }
            if map.contains_key("thoughtSignature")
                || map.contains_key("thought_signature")
                || map.contains_key("signature")
                || map.contains_key("encrypted_content")
                || map.contains_key("redacted_thinking")
            {
                return true;
            }
            if matches!(
                map.get("type").and_then(Value::as_str),
                Some("thinking" | "redacted_thinking")
            ) || matches!(
                map.get("kind").and_then(Value::as_str),
                Some("thinking" | "redacted_thinking")
            ) {
                return true;
            }
            if let Some(reasoning) = map.get("reasoning").and_then(Value::as_object)
                && reasoning.contains_key("encrypted_content")
            {
                return true;
            }
            map.values().any(value_has_crypto_metadata)
        }
        _ => false,
    }
}

fn message_has_idless_tool_call(message: &Value) -> bool {
    match msg_role(message) {
        Some("assistant") => message
            .get("tool_calls")
            .and_then(Value::as_array)
            .is_some_and(|calls| {
                calls.iter().any(|c| {
                    c.get("id")
                        .and_then(Value::as_str)
                        .is_none_or(|id| id.trim().is_empty())
                })
            }),
        Some("tool") => message
            .get("tool_call_id")
            .and_then(Value::as_str)
            .is_none_or(|id| id.trim().is_empty()),
        _ => false,
    }
}

fn message_has_unresolved_intent(message: &Value) -> bool {
    message.get("outcome").and_then(Value::as_str) == Some("outcome_unknown")
        || message.get("execution_intent").is_some()
}

fn message_has_committed_outcome_and_attempt(message: &Value) -> bool {
    message
        .get("outcome")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.is_empty())
        && message
            .get("attempt_id")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.is_empty())
}

fn is_protected_message(message: &Value) -> bool {
    message_has_crypto_metadata(message)
        || message_has_idless_tool_call(message)
        || message_has_unresolved_intent(message)
        || message_has_committed_outcome_and_attempt(message)
}

fn trailing_active_tool_batch_start(messages: &[Value]) -> Option<usize> {
    let mut idx = messages.len();
    let mut saw_tool = false;
    while idx > 0 {
        let role = msg_role(&messages[idx - 1]);
        if role == Some("tool") {
            saw_tool = true;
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
        if saw_tool {
            return Some(idx);
        }
        break;
    }
    None
}

/// Returns the earliest index in `messages` that MUST be preserved verbatim during compaction.
///
/// Protects at least `keep_recent` trailing messages, the entire trailing active/just-committed
/// tool batch (even when larger than 4 messages), and never splits `tool_call`/`tool_result`
/// pairs.
#[must_use]
pub fn protected_tail_start(messages: &[Value], keep_recent: usize) -> usize {
    let system_prefix_len = messages
        .iter()
        .take_while(|msg| msg_role(msg) == Some("system"))
        .count();
    if system_prefix_len >= messages.len() {
        return messages.len();
    }
    let mut desired_split = messages
        .len()
        .saturating_sub(keep_recent)
        .max(system_prefix_len);
    if let Some(batch_start) = trailing_active_tool_batch_start(messages) {
        desired_split = desired_split.min(batch_start).max(system_prefix_len);
    }
    let boundaries = clean_boundaries(messages, system_prefix_len);
    boundaries
        .into_iter()
        .filter(|&idx| idx <= desired_split)
        .max()
        .unwrap_or(system_prefix_len)
}

/// Compacts older non-system transcript messages while preserving leading `system` messages,
/// `protected_tail_start`, tool-pair boundaries, ID-less tool calls, unresolved execution
/// intent, committed `outcome`+`attempt_id` rows, `opaque_blocks`, and cryptographically signed
/// reasoning verbatim.
///
/// Returns `(projected_messages, removed_count, summary_text)`.
///
/// # Errors
///
/// Returns an error string when no older compactable messages exist.
pub fn compact_preserving_protected(
    messages: &[Value],
    keep_recent: usize,
    extra_secrets: &[String],
) -> Result<(Vec<Value>, usize, String), String> {
    let system_prefix_len = messages
        .iter()
        .take_while(|msg| msg_role(msg) == Some("system"))
        .count();
    let split = protected_tail_start(messages, keep_recent);
    if split <= system_prefix_len {
        return Err(
            "Nothing old enough to compact while preserving recent context and tool-call pairs."
                .to_owned(),
        );
    }
    let system_msgs = &messages[..system_prefix_len];
    let older = &messages[system_prefix_len..split];
    let recent = &messages[split..];

    // Walk `older` in tool-pair-safe spans; preserve any span containing protected metadata
    // in place and summarize contiguous compactable runs strictly in chronological order.
    let rel_bounds = clean_boundaries(older, 0);
    let mut out = Vec::with_capacity(system_msgs.len() + older.len() + recent.len());
    out.extend_from_slice(system_msgs);
    let mut compactable_run: Vec<Value> = Vec::new();
    let mut summaries: Vec<String> = Vec::new();
    let mut removed_count = 0usize;

    let flush_run = |run: &mut Vec<Value>,
                     out: &mut Vec<Value>,
                     summaries: &mut Vec<String>,
                     removed_count: &mut usize| {
        if run.is_empty() {
            return;
        }
        let raw_summary = build_structured_summary(system_msgs, run);
        let summary_text = crate::secrets::scrub_text_with_registry(&raw_summary, extra_secrets);
        *removed_count = removed_count.saturating_add(run.len());
        out.push(json!({
            "role": "user",
            "content": summary_text.clone(),
        }));
        summaries.push(summary_text);
        run.clear();
    };

    let mut win_start = 0usize;
    for &win_end in &rel_bounds {
        if win_end <= win_start {
            continue;
        }
        let span = &older[win_start..win_end];
        if span.iter().any(is_protected_message) {
            flush_run(
                &mut compactable_run,
                &mut out,
                &mut summaries,
                &mut removed_count,
            );
            out.extend_from_slice(span);
        } else {
            compactable_run.extend_from_slice(span);
        }
        win_start = win_end;
    }
    if win_start < older.len() {
        let tail = &older[win_start..];
        if tail.iter().any(is_protected_message) {
            flush_run(
                &mut compactable_run,
                &mut out,
                &mut summaries,
                &mut removed_count,
            );
            out.extend_from_slice(tail);
        } else {
            compactable_run.extend_from_slice(tail);
        }
    }
    flush_run(
        &mut compactable_run,
        &mut out,
        &mut summaries,
        &mut removed_count,
    );
    if removed_count == 0 {
        return Err(
            "Nothing old enough to compact while preserving protected reasoning and tool pairs."
                .to_owned(),
        );
    }
    let summary_text = summaries.join("\n\n");
    out.extend_from_slice(recent);
    Ok((out, removed_count, summary_text))
}

/// Compacts older non-system transcript messages into a structured 11-section context summary
/// while preserving leading `system` messages, at least `keep_recent` recent messages, and
/// complete `assistant.tool_calls` / `tool` result pairs.
///
/// Returns `(compacted_messages, removed_count)` on success.
///
/// # Errors
///
/// Returns an error string when no older non-system messages can be compacted without
/// violating `keep_recent` or splitting an `assistant.tool_calls` message from its matching
/// `tool` result messages.
pub fn compact_transcript(
    messages: &[Value],
    keep_recent: usize,
) -> Result<(Vec<Value>, usize), String> {
    let system_prefix_len = messages
        .iter()
        .take_while(|msg| msg_role(msg) == Some("system"))
        .count();

    if system_prefix_len >= messages.len() {
        return Err(
            "Nothing old enough to compact while preserving recent context and tool-call pairs."
                .to_owned(),
        );
    }

    let desired_split = messages
        .len()
        .saturating_sub(keep_recent)
        .max(system_prefix_len);
    let boundaries = clean_boundaries(messages, system_prefix_len);
    let split = boundaries
        .into_iter()
        .filter(|&idx| idx <= desired_split)
        .max()
        .unwrap_or(system_prefix_len);

    if split <= system_prefix_len {
        return Err(
            "Nothing old enough to compact while preserving recent context and tool-call pairs."
                .to_owned(),
        );
    }

    let system_msgs = &messages[..system_prefix_len];
    let older = &messages[system_prefix_len..split];
    let recent = &messages[split..];
    let removed_count = older.len();

    let summary_text = crate::secrets::scrub_text_with_registry(
        &build_structured_summary(system_msgs, older),
        &[],
    );
    let summary_msg = json!({
        "role": "user",
        "content": summary_text,
    });

    let mut compacted = Vec::with_capacity(system_msgs.len() + 1 + recent.len());
    compacted.extend_from_slice(system_msgs);
    compacted.push(summary_msg);
    compacted.extend_from_slice(recent);

    Ok((compacted, removed_count))
}

pub(super) fn msg_role(message: &Value) -> Option<&str> {
    message.get("role").and_then(Value::as_str)
}

fn clean_boundaries(messages: &[Value], start: usize) -> Vec<usize> {
    let mut boundaries = Vec::new();
    let mut pending: Vec<String> = Vec::new();

    for (idx, message) in messages.iter().enumerate() {
        if idx >= start && pending.is_empty() && msg_role(message) != Some("tool") {
            boundaries.push(idx);
        }
        update_pending_tool_calls(message, &mut pending);
    }
    if pending.is_empty() {
        boundaries.push(messages.len());
    }

    boundaries
}

fn update_pending_tool_calls(message: &Value, pending: &mut Vec<String>) {
    match msg_role(message) {
        Some("assistant") => {
            if let Some(calls) = message.get("tool_calls").and_then(Value::as_array) {
                for call in calls {
                    if let Some(id) = call.get("id").and_then(Value::as_str) {
                        pending.push(id.to_owned());
                    }
                }
            }
        }
        Some("tool") => {
            if let Some(call_id) = message.get("tool_call_id").and_then(Value::as_str) {
                if let Some(pos) = pending.iter().position(|id| id == call_id) {
                    pending.remove(pos);
                }
            }
        }
        _ => {}
    }
}

fn build_structured_summary(system_msgs: &[Value], older: &[Value]) -> String {
    let mut acc = SummaryAccumulator::default();

    for sys_msg in system_msgs {
        acc.ingest_system_message(&extract_message_text(sys_msg));
    }

    for message in older {
        let text = extract_message_text(message);
        match msg_role(message) {
            Some("system") => acc.ingest_system_message(&text),
            Some("user") => {
                if text.trim_start().starts_with(COMPACTED_SUMMARY_HEADER) {
                    acc.ingest_summary_message(&text);
                } else {
                    acc.ingest_user_message(&text);
                }
            }
            Some("assistant") => acc.ingest_assistant_message(message, &text),
            Some("tool") => acc.ingest_tool_result(&text),
            _ => {}
        }
    }

    acc.render(older.len())
}

/// Compacts older conversation turns into a concise system summary message while
/// preserving the most recent `keep_recent` messages verbatim.
#[must_use]
pub fn compact_messages(
    session_id: &SessionId,
    messages: &[ChatMessage],
    keep_recent: usize,
) -> (Vec<ChatMessage>, usize) {
    if messages.len() <= keep_recent.saturating_add(1) {
        return (messages.to_vec(), 0);
    }
    let split = messages.len().saturating_sub(keep_recent);
    let older = &messages[..split];
    let recent = &messages[split..];

    let mut summary = String::from("## Compacted Conversation Summary\n");
    let mut objective: Option<String> = None;
    let mut entries = Vec::new();
    let mut errors = Vec::new();
    let mut tool_names = BTreeSet::new();
    let mut latest_plan = Vec::new();
    let mut tool_count = 0usize;

    for msg in older {
        let role = match msg.role {
            MessageRole::User => "User",
            MessageRole::Assistant => "Assistant",
            MessageRole::System | _ => "System",
        };
        let collapsed = collapse_whitespace(&msg.content);
        if !collapsed.is_empty() {
            if objective.is_none() && msg.role == MessageRole::User {
                objective = Some(truncate_chars(&collapsed, MAX_OBJECTIVE_CHARS));
            }
            if entries.len() < MAX_PLAN_ITEMS {
                entries.push(format!("- **{role}**: {}", truncate_chars(&collapsed, 240)));
            }
        }
        if let Some(err) = &msg.error {
            push_unique_bounded(&mut errors, err, MAX_SECTION_ITEMS, MAX_ITEM_CHARS);
        }
        for tc in &msg.tool_calls {
            tool_names.insert(tc.name.clone());
            if let Some(err) = &tc.error {
                let note = format!("{}: {err}", tc.name);
                push_unique_bounded(&mut errors, &note, MAX_SECTION_ITEMS, MAX_ITEM_CHARS);
            }
        }
        tool_count = tool_count.saturating_add(msg.tool_calls.len());
        if !msg.plan.is_empty() {
            latest_plan.clone_from(&msg.plan);
        }
    }

    if let Some(obj) = objective {
        let _ = writeln!(summary, "\n### Original Objective\n{obj}");
    }
    if !entries.is_empty() {
        let _ = writeln!(summary, "\n### Key Exchanges");
        for entry in entries {
            let _ = writeln!(summary, "{entry}");
        }
    }
    if !latest_plan.is_empty() {
        let _ = writeln!(summary, "\n### Plan Snapshot");
        for step in latest_plan.iter().take(MAX_PLAN_ITEMS) {
            let _ = writeln!(
                summary,
                "- [{:?}] {}",
                step.status,
                truncate_chars(&step.content, MAX_ITEM_CHARS)
            );
        }
    }
    if !errors.is_empty() {
        let _ = writeln!(summary, "\n### Errors Observed");
        for err in errors {
            let _ = writeln!(summary, "- {err}");
        }
    }
    if tool_count > 0 {
        let names = tool_names.into_iter().collect::<Vec<String>>().join(", ");
        let _ = writeln!(
            summary,
            "\n*{tool_count} earlier tool invocation(s) compacted ({names}). Restore a checkpoint to inspect full history.*"
        );
    }

    let summary_msg = ChatMessage {
        id: MessageId::new(new_id("msg")),
        session_id: session_id.clone(),
        role: MessageRole::System,
        content: summary,
        reasoning: None,
        tool_calls: Vec::new(),
        plan: Vec::new(),
        created_at: now_ms(),
        model: None,
        error: None,
        is_streaming: false,
    };

    let mut compacted = Vec::with_capacity(1 + recent.len());
    compacted.push(summary_msg);
    compacted.extend_from_slice(recent);
    (compacted, split)
}
