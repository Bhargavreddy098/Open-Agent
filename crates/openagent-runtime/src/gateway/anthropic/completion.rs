//! Non-streaming Anthropic Messages completion decoder.

use super::decode::{map_anthropic_stop_reason, parse_anthropic_error, parse_anthropic_usage};
use crate::gateway::alias::ToolAliasMap;
use crate::gateway::decoder::{DecoderAccounting, parse_tool_args_strict};
use crate::gateway::limits::{DecodeError, DecoderLimits};
use crate::gateway::{FinishReason, NormalizedStreamEvent, ProviderTarget, ToolCallArguments};
use openagent_protocol::messages::{ApiKind, OpaqueBlock};
use serde_json::Value;
use std::collections::HashSet;

/// Decodes a non-streaming Anthropic Messages response body in exact block order.
pub(crate) fn decode_completion_json(
    target: &ProviderTarget,
    payload: &Value,
    limits: &DecoderLimits,
    aliases: Option<&ToolAliasMap>,
    connection_id: Option<&str>,
) -> Result<Vec<NormalizedStreamEvent>, DecodeError> {
    let conn_id = connection_id
        .filter(|s| !s.trim().is_empty())
        .map(str::to_owned);
    let mut events = Vec::new();
    let has_error = payload.get("error").is_some_and(|e| !e.is_null());
    let is_message = payload.get("type").and_then(Value::as_str) == Some("message");
    let has_content_array = payload.get("content").is_some_and(Value::is_array);
    if payload.get("type").and_then(Value::as_str) == Some("error")
        || (has_error && !(is_message && has_content_array))
    {
        events.push(parse_anthropic_error(payload));
        return Ok(events);
    }
    if payload.get("type").and_then(Value::as_str) != Some("message") {
        return Err(DecodeError::Protocol(
            "non-streaming Anthropic response missing `type: \"message\"`".to_owned(),
        ));
    }
    if let Some(id) = payload.get("id").and_then(Value::as_str)
        && !id.is_empty()
    {
        events.push(NormalizedStreamEvent::ContinuationUpdate {
            response_id: id.to_owned(),
        });
    }
    let content = payload
        .get("content")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            DecodeError::Protocol(
                "non-streaming Anthropic response missing `content` array".to_owned(),
            )
        })?;
    let mut accounting = DecoderAccounting::default();
    let mut seen_tool_ids = HashSet::new();
    for (idx, block) in content.iter().enumerate() {
        accounting.charge_content_block(limits)?;
        match block.get("type").and_then(Value::as_str) {
            Some("thinking") => {
                let text = block
                    .get("thinking")
                    .and_then(Value::as_str)
                    .ok_or_else(|| {
                        DecodeError::Protocol(
                            "Anthropic thinking block missing required `thinking` string"
                                .to_owned(),
                        )
                    })?;
                if !text.is_empty() {
                    accounting.charge_reasoning(text.len(), limits)?;
                    events.push(NormalizedStreamEvent::ReasoningDelta(text.to_owned()));
                }
                let has_sig = match block.get("signature") {
                    None | Some(Value::Null) => false,
                    Some(Value::String(s)) => !s.trim().is_empty(),
                    Some(_) => {
                        return Err(DecodeError::Protocol(
                            "Anthropic thinking block `signature` field must be a string"
                                .to_owned(),
                        ));
                    }
                };
                if has_sig {
                    let raw_len = serde_json::to_string(block).map_or(0, |s| s.len());
                    accounting.charge_metadata(raw_len, limits)?;
                    accounting.charge_opaque(limits)?;
                    events.push(NormalizedStreamEvent::OpaqueBlockComplete(
                        OpaqueBlock::new(
                            target.provider_id.clone(),
                            ApiKind::AnthropicMessages,
                            "thinking",
                            block.clone(),
                        )
                        .with_provenance(
                            conn_id.clone(),
                            (!target.model_id.trim().is_empty()).then(|| target.model_id.clone()),
                        ),
                    ));
                }
            }
            Some("redacted_thinking") => {
                let data_ok = block
                    .get("data")
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.is_empty());
                if !data_ok {
                    return Err(DecodeError::Protocol(
                        "Anthropic redacted_thinking missing non-empty `data`".to_owned(),
                    ));
                }
                let raw_len = serde_json::to_string(block).map_or(0, |s| s.len());
                accounting.charge_metadata(raw_len, limits)?;
                accounting.charge_opaque(limits)?;
                events.push(NormalizedStreamEvent::OpaqueBlockComplete(
                    OpaqueBlock::new(
                        target.provider_id.clone(),
                        ApiKind::AnthropicMessages,
                        "redacted_thinking",
                        block.clone(),
                    )
                    .with_provenance(
                        conn_id.clone(),
                        (!target.model_id.trim().is_empty()).then(|| target.model_id.clone()),
                    ),
                ));
            }
            Some("text") => {
                if let Some(text) = block.get("text").and_then(Value::as_str)
                    && !text.is_empty()
                {
                    accounting.charge_decoded(text.len(), limits)?;
                    events.push(NormalizedStreamEvent::TextDelta(text.to_owned()));
                }
            }
            Some("tool_use") => {
                if seen_tool_ids.len() >= limits.max_tool_call_slots {
                    return Err(DecodeError::LimitExceeded {
                        limit: "max_tool_call_slots",
                        max: limits.max_tool_call_slots,
                    });
                }
                let id = block
                    .get("id")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        DecodeError::Protocol("Anthropic tool_use missing id".to_owned())
                    })?;
                if !seen_tool_ids.insert(id.to_owned()) {
                    return Err(DecodeError::Protocol(format!(
                        "duplicate Anthropic tool_use id `{id}`"
                    )));
                }
                let wire_name = block
                    .get("name")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        DecodeError::Protocol("Anthropic tool_use missing name".to_owned())
                    })?;
                let name = match aliases {
                    Some(map) => map.resolve_wire_strict(wire_name)?.to_owned(),
                    None => wire_name.to_owned(),
                };
                let args = match block.get("input") {
                    None => parse_tool_args_strict("", true),
                    Some(val @ Value::Object(_)) => {
                        let len = serde_json::to_string(val).map_or(0, |s| s.len());
                        accounting.charge_tool_args_replace(0, len, limits)?;
                        ToolCallArguments::Parsed(val.clone())
                    }
                    Some(other) => {
                        let raw = other.to_string();
                        accounting.charge_tool_args_replace(0, raw.len(), limits)?;
                        ToolCallArguments::InvalidRaw {
                            raw,
                            error: "Anthropic tool_use input must be a JSON object".to_owned(),
                        }
                    }
                };
                events.push(NormalizedStreamEvent::ToolCallComplete {
                    index: idx,
                    id: id.to_owned(),
                    item_id: None,
                    name,
                    arguments: args,
                    thought_signature: None,
                });
            }
            _ => {}
        }
    }
    if let Some(usage) = payload.get("usage")
        && usage.is_object()
    {
        let raw_len = serde_json::to_string(usage).map_or(0, |s| s.len());
        accounting.charge_metadata(raw_len, limits)?;
        events.push(NormalizedStreamEvent::Usage(parse_anthropic_usage(usage)));
    }
    if has_error {
        events.push(parse_anthropic_error(payload));
        DecoderAccounting::check_event_vec_len(events.len(), limits)?;
        return Ok(events);
    }
    let finish = payload
        .get("stop_reason")
        .and_then(Value::as_str)
        .map_or(FinishReason::Incomplete, map_anthropic_stop_reason);
    events.push(NormalizedStreamEvent::Finish(finish));
    DecoderAccounting::check_event_vec_len(events.len(), limits)?;
    Ok(events)
}
