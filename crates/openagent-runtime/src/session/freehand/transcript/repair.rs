//! In-place transcript repair for dangling tool calls and untrusted system messages.

use super::super::INTERRUPTED_TOOL_RESULT;
use serde_json::{Value, json};

/// Inserts synthetic interrupted `tool` messages for any unanswered `assistant.tool_calls`
/// in `transcript`, preserving prior conversation history instead of discarding it.
///
/// Returns the number of dangling tool calls repaired.
pub fn repair_dangling_tool_calls(transcript: &mut Value) -> usize {
    let Some(messages) = transcript.as_array_mut() else {
        return 0;
    };
    let mut repaired = Vec::with_capacity(messages.len());
    let mut pending_ids: Vec<String> = Vec::new();
    let mut repaired_count = 0usize;

    for msg in messages.drain(..) {
        let role = msg.get("role").and_then(Value::as_str);
        if role == Some("tool") {
            if let Some(call_id) = msg.get("tool_call_id").and_then(Value::as_str)
                && let Some(pos) = pending_ids.iter().position(|id| id == call_id)
            {
                pending_ids.remove(pos);
            }
            repaired.push(msg);
            continue;
        }
        if !pending_ids.is_empty() {
            for id in pending_ids.drain(..) {
                repaired.push(json!({
                    "role": "tool",
                    "tool_call_id": id,
                    "content": INTERRUPTED_TOOL_RESULT,
                }));
                repaired_count = repaired_count.saturating_add(1);
            }
        }
        if role == Some("assistant")
            && let Some(calls) = msg.get("tool_calls").and_then(Value::as_array)
        {
            for call in calls {
                if let Some(id) = call
                    .get("id")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                {
                    pending_ids.push(id.to_owned());
                }
            }
        }
        repaired.push(msg);
    }
    if !pending_ids.is_empty() {
        for id in pending_ids.drain(..) {
            repaired.push(json!({
                "role": "tool",
                "tool_call_id": id,
                "content": INTERRUPTED_TOOL_RESULT,
            }));
            repaired_count = repaired_count.saturating_add(1);
        }
    }
    *messages = repaired;
    repaired_count
}

/// Restores the harness-trusted system messages into a model-edited transcript,
/// returning `true` when the edit added, removed, modified, or relocated them.
///
/// System messages carry trusted harness instructions and live inside a file the
/// model can rewrite with `bash`, so they are never taken from the edited value:
/// the trusted copies from `trusted` replace them and are moved back to the
/// leading positions produced by [`initial_transcript`]. Every other message the
/// model edited (pruned history, summaries, user or assistant content) is
/// preserved, matching the editable-transcript contract. This is the in-place
/// repair counterpart to [`repair_dangling_tool_calls`]; callers surface the
/// returned flag as a harness notice so the blocked rewrite is visible.
pub(crate) fn repair_untrusted_system_messages(trusted: &Value, edited: &mut Value) -> bool {
    let Some(edited_messages) = edited.as_array() else {
        return false;
    };
    let is_system = |message: &Value| message.get("role").and_then(Value::as_str) == Some("system");
    let trusted_system: Vec<Value> = trusted.as_array().map_or_else(Vec::new, |messages| {
        messages.iter().filter(|m| is_system(m)).cloned().collect()
    });
    let leading_count = edited_messages.iter().take_while(|m| is_system(m)).count();
    let system_region_trusted = leading_count == trusted_system.len()
        && edited_messages[..leading_count]
            .iter()
            .zip(trusted_system.iter())
            .all(|(edited_msg, trusted_msg)| edited_msg == trusted_msg)
        && !edited_messages.iter().skip(leading_count).any(is_system);
    if system_region_trusted {
        return false;
    }
    let Some(edited_messages) = edited.as_array_mut() else {
        return false;
    };
    let rebuilt: Vec<Value> = trusted_system
        .into_iter()
        .chain(edited_messages.iter().filter(|m| !is_system(m)).cloned())
        .collect();
    *edited_messages = rebuilt;
    true
}
