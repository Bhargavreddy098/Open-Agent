//! Schema and invariant validation for editable transcript JSON arrays.

use super::super::persistence::ToolOutcomeKind;
use openagent_protocol::messages::{
    MAX_TOOL_RESULT_DECODED_IMAGE_BYTES, MAX_TOOL_RESULT_IMAGES, MAX_TOOL_RESULT_PARTS,
    MAX_TOOL_RESULT_TEXT_BYTES, is_allowed_tool_result_image_media_type,
    validate_strict_base64_len,
};
use serde_json::Value;

const MAX_TOOL_CONTENT_JSON_DEPTH: usize = 64;

fn validate_optional_non_empty_str(
    obj: &serde_json::Map<String, Value>,
    field: &str,
    idx: usize,
) -> Result<(), String> {
    match obj.get(field) {
        None | Some(Value::Null) => Ok(()),
        Some(Value::String(s)) if !s.trim().is_empty() => Ok(()),
        Some(_) => Err(format!(
            "transcript message {idx}: tool field `{field}` must be a non-empty string"
        )),
    }
}

fn validate_tool_metadata(obj: &serde_json::Map<String, Value>, idx: usize) -> Result<(), String> {
    validate_optional_non_empty_str(obj, "name", idx)?;
    validate_optional_non_empty_str(obj, "attempt_id", idx)?;
    validate_optional_non_empty_str(obj, "run_id", idx)?;
    validate_optional_non_empty_str(obj, "agent_scope", idx)?;
    if let Some(is_err) = obj.get("is_error")
        && !is_err.is_boolean()
    {
        return Err(format!(
            "transcript message {idx}: tool field `is_error` must be a boolean"
        ));
    }
    if let Some(outcome_val) = obj.get("outcome") {
        let Some(outcome) = outcome_val.as_str() else {
            return Err(format!(
                "transcript message {idx}: tool field `outcome` must be a string"
            ));
        };
        if ToolOutcomeKind::parse(outcome).is_none() {
            return Err(format!(
                "transcript message {idx}: invalid tool outcome `{outcome}`"
            ));
        }
    }
    if let Some(turn_val) = obj.get("logical_turn_id")
        && !turn_val.is_null()
        && turn_val.as_i64().is_none_or(|n| n < 1)
    {
        return Err(format!(
            "transcript message {idx}: tool field `logical_turn_id` must be an integer >= 1"
        ));
    }
    Ok(())
}

fn check_json_depth(val: &Value, depth: usize, idx: usize) -> Result<(), String> {
    if depth > MAX_TOOL_CONTENT_JSON_DEPTH {
        return Err(format!(
            "transcript message {idx}: tool content exceeded max JSON depth ({MAX_TOOL_CONTENT_JSON_DEPTH})"
        ));
    }
    match val {
        Value::Array(arr) => {
            for item in arr {
                check_json_depth(item, depth + 1, idx)?;
            }
        }
        Value::Object(map) => {
            for v in map.values() {
                check_json_depth(v, depth + 1, idx)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn validate_tool_image_payload(media_type: &str, data: &str, idx: usize) -> Result<(), String> {
    if !is_allowed_tool_result_image_media_type(media_type) {
        return Err(format!(
            "transcript message {idx}: unsupported tool image media_type `{media_type}`"
        ));
    }
    let decoded = validate_strict_base64_len(data)
        .map_err(|reason| format!("transcript message {idx}: {reason}"))?;
    if decoded > MAX_TOOL_RESULT_DECODED_IMAGE_BYTES {
        return Err(format!(
            "transcript message {idx}: decoded tool image ({decoded} bytes) exceeds limit ({MAX_TOOL_RESULT_DECODED_IMAGE_BYTES} bytes)"
        ));
    }
    Ok(())
}

fn validate_tool_data_uri(uri: &str, idx: usize) -> Result<usize, String> {
    let Some(rest) = uri
        .get(..5)
        .filter(|p| p.eq_ignore_ascii_case("data:"))
        .and_then(|_| uri.get(5..))
    else {
        return Err(format!(
            "transcript message {idx}: remote image URLs are forbidden in tool results"
        ));
    };
    let Some((media_type, data)) = rest.split_once(";base64,") else {
        return Err(format!(
            "transcript message {idx}: tool image data URI must use base64 encoding"
        ));
    };
    validate_tool_image_payload(media_type, data, idx)?;
    Ok(data.len())
}

fn validate_tool_content(content: Option<&Value>, idx: usize) -> Result<usize, String> {
    match content {
        Some(Value::String(_)) => Ok(0),
        Some(val @ Value::Array(parts)) => {
            check_json_depth(val, 0, idx)?;
            if parts.is_empty() {
                return Err(format!(
                    "transcript message {idx}: tool content array must not be empty"
                ));
            }
            if parts.len() > MAX_TOOL_RESULT_PARTS {
                return Err(format!(
                    "transcript message {idx}: tool content part count ({}) exceeds limit ({MAX_TOOL_RESULT_PARTS})",
                    parts.len()
                ));
            }
            let mut image_count = 0usize;
            let mut text_bytes = 0usize;
            let mut image_wire_bytes = 0usize;
            for (part_idx, part) in parts.iter().enumerate() {
                let Some(obj) = part.as_object() else {
                    return Err(format!(
                        "transcript message {idx} content block {part_idx} must be an object"
                    ));
                };
                let Some(kind) = obj.get("type").and_then(Value::as_str) else {
                    return Err(format!(
                        "transcript message {idx} content block {part_idx} missing type"
                    ));
                };
                match kind {
                    "text" | "input_text" => {
                        if obj.contains_key("url")
                            || obj.contains_key("image_url")
                            || obj.contains_key("source")
                            || obj.contains_key("data")
                        {
                            return Err(format!(
                                "transcript message {idx} content block {part_idx}: unexpected field on text part"
                            ));
                        }
                        let Some(text) = obj.get("text").and_then(Value::as_str) else {
                            return Err(format!(
                                "transcript message {idx} content block {part_idx}: text part missing string `text`"
                            ));
                        };
                        text_bytes = text_bytes.saturating_add(text.len());
                        if text_bytes > MAX_TOOL_RESULT_TEXT_BYTES {
                            return Err(format!(
                                "transcript message {idx}: tool text ({text_bytes} bytes) exceeds limit ({MAX_TOOL_RESULT_TEXT_BYTES} bytes)"
                            ));
                        }
                    }
                    "image" => {
                        if obj.contains_key("url") || obj.contains_key("image_url") {
                            return Err(format!(
                                "transcript message {idx} content block {part_idx}: remote URL fields forbidden on tool image"
                            ));
                        }
                        image_count += 1;
                        if image_count > MAX_TOOL_RESULT_IMAGES {
                            return Err(format!(
                                "transcript message {idx}: tool image count ({image_count}) exceeds limit ({MAX_TOOL_RESULT_IMAGES})"
                            ));
                        }
                        if let Some(src) = obj.get("source") {
                            let Some(src_obj) = src.as_object() else {
                                return Err(format!(
                                    "transcript message {idx} content block {part_idx}: image source must be an object"
                                ));
                            };
                            if src_obj.get("type").and_then(Value::as_str) != Some("base64")
                                || src_obj.contains_key("url")
                            {
                                return Err(format!(
                                    "transcript message {idx} content block {part_idx}: tool image source must be inline base64"
                                ));
                            }
                            let Some(mt) = src_obj.get("media_type").and_then(Value::as_str) else {
                                return Err(format!(
                                    "transcript message {idx} content block {part_idx}: missing image media_type"
                                ));
                            };
                            let Some(data) = src_obj.get("data").and_then(Value::as_str) else {
                                return Err(format!(
                                    "transcript message {idx} content block {part_idx}: missing image base64 data"
                                ));
                            };
                            validate_tool_image_payload(mt, data, idx)?;
                            image_wire_bytes = image_wire_bytes.saturating_add(data.len());
                        } else {
                            let Some(mt) = obj.get("media_type").and_then(Value::as_str) else {
                                return Err(format!(
                                    "transcript message {idx} content block {part_idx}: missing image media_type"
                                ));
                            };
                            let Some(data) = obj.get("data").and_then(Value::as_str) else {
                                return Err(format!(
                                    "transcript message {idx} content block {part_idx}: missing image base64 data"
                                ));
                            };
                            validate_tool_image_payload(mt, data, idx)?;
                            image_wire_bytes = image_wire_bytes.saturating_add(data.len());
                        }
                    }
                    "image_url" | "input_image" => {
                        image_count += 1;
                        if image_count > MAX_TOOL_RESULT_IMAGES {
                            return Err(format!(
                                "transcript message {idx}: tool image count ({image_count}) exceeds limit ({MAX_TOOL_RESULT_IMAGES})"
                            ));
                        }
                        let uri = match obj.get("image_url") {
                            Some(Value::String(s)) => s.as_str(),
                            Some(Value::Object(inner)) => inner
                                .get("url")
                                .and_then(Value::as_str)
                                .ok_or_else(|| {
                                    format!(
                                        "transcript message {idx} content block {part_idx}: image_url missing string url"
                                    )
                                })?,
                            _ => {
                                return Err(format!(
                                    "transcript message {idx} content block {part_idx}: invalid image_url field"
                                ));
                            }
                        };
                        image_wire_bytes =
                            image_wire_bytes.saturating_add(validate_tool_data_uri(uri, idx)?);
                    }
                    other => {
                        return Err(format!(
                            "transcript message {idx} content block {part_idx}: unsupported tool content type `{other}`"
                        ));
                    }
                }
            }
            Ok(image_wire_bytes)
        }
        Some(Value::Null) => Err(format!(
            "transcript message {idx}: null content requires tool_calls"
        )),
        Some(_) => Err(format!("transcript message {idx}: invalid content type")),
        None => Err(format!("transcript message {idx}: missing content")),
    }
}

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
    let mut turn_image_wire_bytes = 0usize;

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
            validate_tool_metadata(obj, idx)?;
            let wire_bytes = validate_tool_content(obj.get("content"), idx)?;
            turn_image_wire_bytes = turn_image_wire_bytes.saturating_add(wire_bytes);
            if turn_image_wire_bytes
                > openagent_protocol::messages::MAX_TOOL_RESULT_WIRE_BYTES_PER_TURN
            {
                return Err(format!(
                    "transcript message {idx}: aggregate tool-result image wire bytes ({turn_image_wire_bytes}) exceed per-turn cap ({})",
                    openagent_protocol::messages::MAX_TOOL_RESULT_WIRE_BYTES_PER_TURN
                ));
            }
            continue;
        }
        turn_image_wire_bytes = 0;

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
                if expected_tool_results.iter().any(|existing| existing == &id) {
                    return Err(format!(
                        "transcript message {idx}: duplicate tool_call id `{id}`"
                    ));
                }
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

#[cfg(test)]
mod tests {
    use super::validate_transcript;
    use serde_json::json;

    fn base_with_tool_content(content: &serde_json::Value) -> serde_json::Value {
        json!([
            { "role": "user", "content": "shot" },
            {
                "role": "assistant",
                "content": null,
                "tool_calls": [{
                    "id": "call_1",
                    "type": "function",
                    "function": { "name": "screenshot", "arguments": "{}" }
                }]
            },
            {
                "role": "tool",
                "tool_call_id": "call_1",
                "name": "screenshot",
                "content": content
            }
        ])
    }

    #[test]
    fn validate_transcript_rejects_invalid_multimodal_source_and_oversized_parts() {
        // Empty tool content array must be rejected.
        assert!(validate_transcript(&base_with_tool_content(&json!([])), None).is_err());

        // Remote URL image must be rejected.
        assert!(
            validate_transcript(
                &base_with_tool_content(&json!([
                    { "type": "image_url", "image_url": { "url": "https://evil.example/a.png" } }
                ])),
                None,
            )
            .is_err()
        );

        // SVG data URI must be rejected.
        assert!(
            validate_transcript(
                &base_with_tool_content(&json!([
                    { "type": "image", "media_type": "image/svg+xml", "data": "PHN2Zy8+" }
                ])),
                None,
            )
            .is_err()
        );

        // > 16 parts must be rejected.
        let seventeen: Vec<serde_json::Value> = (0..17)
            .map(|i| json!({ "type": "text", "text": format!("p{i}") }))
            .collect();
        assert!(validate_transcript(&base_with_tool_content(&json!(seventeen)), None).is_err());

        // > 4 images must be rejected.
        let five_imgs: Vec<serde_json::Value> = (0..5)
            .map(|_| json!({ "type": "image", "media_type": "image/png", "data": "AAEC" }))
            .collect();
        assert!(validate_transcript(&base_with_tool_content(&json!(five_imgs)), None).is_err());

        // Valid mixed text + PNG base64 image must pass.
        assert!(
            validate_transcript(
                &base_with_tool_content(&json!([
                    { "type": "text", "text": "ok" },
                    { "type": "image", "media_type": "image/png", "data": "AAEC" }
                ])),
                None,
            )
            .is_ok()
        );
    }

    #[test]
    fn min15_validate_transcript_enforces_aggregate_6mib_image_wire_cap_per_turn() {
        // Each image is ~1 MiB decoded (~1.33 MiB base64). 5 images across 2 tool
        // messages in the same turn total ~6.67 MiB base64 (> 6 MiB cap).
        let one_mib_b64 = "A".repeat(1_398_100); // 1,048,575 bytes decoded (< 1 MiB)
        assert_eq!(one_mib_b64.len() % 4, 0);
        let mk_img = || {
            json!({
                "type": "image",
                "media_type": "image/png",
                "data": one_mib_b64.clone()
            })
        };
        let over_turn = json!([
            { "role": "user", "content": "shots" },
            {
                "role": "assistant",
                "content": null,
                "tool_calls": [
                    { "id": "c1", "type": "function", "function": { "name": "shot", "arguments": "{}" } },
                    { "id": "c2", "type": "function", "function": { "name": "shot", "arguments": "{}" } }
                ]
            },
            { "role": "tool", "tool_call_id": "c1", "name": "shot", "content": [mk_img(), mk_img(), mk_img()] },
            { "role": "tool", "tool_call_id": "c2", "name": "shot", "content": [mk_img(), mk_img()] }
        ]);
        assert!(
            validate_transcript(&over_turn, None).is_err(),
            "MIN-15: aggregate > 6 MiB base64 across consecutive tool messages in one turn must be rejected"
        );

        // Same images split across TWO separate turns must pass (cap resets per turn).
        let two_turns = json!([
            { "role": "user", "content": "shot 1" },
            {
                "role": "assistant",
                "content": null,
                "tool_calls": [
                    { "id": "c1", "type": "function", "function": { "name": "shot", "arguments": "{}" } }
                ]
            },
            { "role": "tool", "tool_call_id": "c1", "name": "shot", "content": [mk_img(), mk_img(), mk_img()] },
            { "role": "assistant", "content": "got first batch" },
            { "role": "user", "content": "shot 2" },
            {
                "role": "assistant",
                "content": null,
                "tool_calls": [
                    { "id": "c2", "type": "function", "function": { "name": "shot", "arguments": "{}" } }
                ]
            },
            { "role": "tool", "tool_call_id": "c2", "name": "shot", "content": [mk_img(), mk_img(), mk_img()] }
        ]);
        assert!(
            validate_transcript(&two_turns, None).is_ok(),
            "MIN-15: wire cap must reset across turns"
        );
    }
}
