//! Schema and invariant validation for editable transcript JSON arrays.

use serde_json::Value;

fn validate_content(
    content: Option<&Value>,
    has_tool_calls: bool,
    idx: usize,
) -> Result<(), String> {
    match content {
        Some(Value::String(_)) => Ok(()),
        Some(Value::Null) if has_tool_calls => Ok(()),
        Some(Value::Null) => Err(format!(
            "transcript message {idx}: null content requires tool_calls"
        )),
        Some(Value::Array(blocks)) => {
            for (block_idx, block) in blocks.iter().enumerate() {
                let Some(obj) = block.as_object() else {
                    return Err(format!(
                        "transcript message {idx} content block {block_idx} must be an object"
                    ));
                };
                let Some(kind) = obj.get("type").and_then(Value::as_str) else {
                    return Err(format!(
                        "transcript message {idx} content block {block_idx} missing type"
                    ));
                };
                if kind.trim().is_empty() {
                    return Err(format!(
                        "transcript message {idx} content block {block_idx} has empty type"
                    ));
                }
            }
            Ok(())
        }
        Some(_) => Err(format!("transcript message {idx}: invalid content type")),
        None => Err(format!("transcript message {idx}: missing content")),
    }
}

fn validate_tool_call_item(item: &Value, msg_idx: usize) -> Result<String, String> {
    let Some(obj) = item.as_object() else {
        return Err(format!(
            "transcript message {msg_idx}: tool_call must be an object"
        ));
    };
    let Some(id) = obj
        .get("id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    else {
        return Err(format!(
            "transcript message {msg_idx}: tool_call missing id"
        ));
    };
    let Some(function) = obj.get("function").and_then(Value::as_object) else {
        return Err(format!(
            "transcript message {msg_idx}: tool_call missing function"
        ));
    };
    let Some(name) = function
        .get("name")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    else {
        return Err(format!(
            "transcript message {msg_idx}: tool_call missing function name"
        ));
    };
    if function.get("arguments").and_then(Value::as_str).is_none() {
        return Err(format!(
            "transcript message {msg_idx}: tool_call `{name}` missing string arguments"
        ));
    }
    Ok(id.to_owned())
}

/// Validates that a provider-native `transcript.json` value satisfies message ordering and tool-call invariants.
///
/// When `pending_tool_call_id` is `Some(id)`, that tool call is permitted to remain unanswered
/// (because its tool result is currently in flight).
///
/// # Errors
///
/// Returns a human-readable validation error describing the first invariant violation found.
pub fn validate_transcript(
    value: &Value,
    pending_tool_call_id: Option<&str>,
) -> Result<(), String> {
    let Some(messages) = value.as_array() else {
        return Err("transcript must be a JSON array".to_owned());
    };
    if messages.is_empty() {
        return Err("transcript array must not be empty".to_owned());
    }
    let mut expected_tool_results: Vec<String> = Vec::new();
    let mut pending_seen = pending_tool_call_id.is_none();

    for (idx, message) in messages.iter().enumerate() {
        let Some(obj) = message.as_object() else {
            return Err(format!("transcript message {idx} must be an object"));
        };
        let Some(role) = obj.get("role").and_then(Value::as_str) else {
            return Err(format!("transcript message {idx} missing role"));
        };
        if !matches!(role, "system" | "user" | "assistant" | "tool") {
            return Err(format!(
                "transcript message {idx} has invalid role `{role}`"
            ));
        }
        if role == "tool" {
            let Some(call_id) = obj.get("tool_call_id").and_then(Value::as_str) else {
                return Err(format!(
                    "transcript message {idx}: tool message missing tool_call_id"
                ));
            };
            if let Some(pos) = expected_tool_results.iter().position(|id| id == call_id) {
                expected_tool_results.remove(pos);
            } else {
                return Err(format!(
                    "transcript message {idx}: unexpected tool_call_id `{call_id}`"
                ));
            }
            validate_content(obj.get("content"), false, idx)?;
            continue;
        }

        if !expected_tool_results.is_empty() {
            return Err(format!(
                "transcript message {idx}: missing tool result for `{}`",
                expected_tool_results[0]
            ));
        }

        let tool_calls = obj.get("tool_calls").and_then(Value::as_array);
        let has_tool_calls = tool_calls.is_some_and(|calls| !calls.is_empty());
        validate_content(obj.get("content"), has_tool_calls, idx)?;

        if let Some(calls) = tool_calls {
            if role != "assistant" {
                return Err(format!(
                    "transcript message {idx}: tool_calls only allowed on assistant messages"
                ));
            }
            if calls.is_empty() {
                return Err(format!(
                    "transcript message {idx}: tool_calls must not be empty"
                ));
            }
            for call in calls {
                let id = validate_tool_call_item(call, idx)?;
                if pending_tool_call_id == Some(id.as_str()) {
                    pending_seen = true;
                }
                expected_tool_results.push(id);
            }
        }
    }

    if let Some(pending) = pending_tool_call_id {
        if !pending_seen {
            return Err(format!(
                "transcript edit removed in-flight tool call `{pending}`"
            ));
        }
        if !expected_tool_results.iter().any(|id| id == pending) {
            return Err(format!(
                "transcript edit lost pending tool result slot for `{pending}`"
            ));
        }
    } else if !expected_tool_results.is_empty() {
        return Err(format!(
            "transcript ended with unanswered tool_call `{}`",
            expected_tool_results[0]
        ));
    }
    Ok(())
}
