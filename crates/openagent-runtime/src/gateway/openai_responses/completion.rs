//! Non-streaming `OpenAI` Responses API completion decoder.

use super::decode::{require_reasoning_id, resolve_name};
use crate::gateway::alias::ToolAliasMap;
use crate::gateway::decoder::{DecoderAccounting, parse_tool_args_strict};
use crate::gateway::limits::{DecodeError, DecoderLimits};
use crate::gateway::{
    FinishReason, NormalizedStreamEvent, NormalizedUsage, ProviderTarget, ToolCallArguments,
};
use openagent_protocol::messages::{ApiKind, OpaqueBlock};
use serde_json::Value;
use std::collections::HashSet;

/// Decodes a non-streaming `OpenAI` Responses JSON body (I-02: checks `status: "failed"` w/o `type`).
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
    if let Some(err) = payload.get("error")
        && !err.is_null()
    {
        events.push(parse_responses_error(payload));
        return Ok(events);
    }
    if payload.get("status").and_then(Value::as_str) == Some("failed")
        || payload.get("type").and_then(Value::as_str) == Some("response.failed")
        || payload
            .pointer("/response/error")
            .is_some_and(|e| !e.is_null())
    {
        events.push(parse_responses_error(payload));
        return Ok(events);
    }
    let Some(output) = payload.get("output").and_then(Value::as_array) else {
        return Err(DecodeError::Protocol(
            "non-streaming Responses body missing `output` array".to_owned(),
        ));
    };
    let mut accounting = DecoderAccounting::default();
    let mut seen_call_ids = HashSet::new();
    let mut tool_calls = 0usize;
    let mut saw_fc = false;
    let mut saw_refusal = false;
    let status = payload.get("status").and_then(Value::as_str);
    let is_incomplete = matches!(status, Some("incomplete" | "cancelled"));
    for (idx, item) in output.iter().enumerate() {
        accounting.charge_content_block(limits)?;
        match item.get("type").and_then(Value::as_str) {
            Some("message") => {
                if let Some(parts) = item.get("content").and_then(Value::as_array) {
                    for part in parts {
                        match part.get("type").and_then(Value::as_str) {
                            Some("output_text") => {
                                if let Some(text) = part.get("text").and_then(Value::as_str)
                                    && !text.is_empty()
                                {
                                    accounting.charge_decoded(text.len(), limits)?;
                                    events.push(NormalizedStreamEvent::TextDelta(text.to_owned()));
                                }
                            }
                            Some("refusal") => {
                                if let Some(text) = part.get("refusal").and_then(Value::as_str)
                                    && !text.is_empty()
                                {
                                    accounting.charge_decoded(text.len(), limits)?;
                                    saw_refusal = true;
                                    events
                                        .push(NormalizedStreamEvent::RefusalDelta(text.to_owned()));
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
            Some("reasoning") => {
                require_reasoning_id(item)?;
                let raw_len = serde_json::to_string(item).map_or(0, |s| s.len());
                accounting.charge_metadata(raw_len, limits)?;
                accounting.charge_opaque(limits)?;
                events.push(NormalizedStreamEvent::OpaqueBlockComplete(
                    OpaqueBlock::new(
                        target.provider_id.clone(),
                        ApiKind::OpenAiResponses,
                        "reasoning",
                        item.clone(),
                    )
                    .with_provenance(
                        conn_id.clone(),
                        (!target.model_id.trim().is_empty()).then(|| target.model_id.clone()),
                    ),
                ));
            }
            Some("function_call") => {
                if tool_calls >= limits.max_tool_call_slots {
                    return Err(DecodeError::LimitExceeded {
                        limit: "max_tool_call_slots",
                        max: limits.max_tool_call_slots,
                    });
                }
                let call_id = item
                    .get("call_id")
                    .or_else(|| item.get("id"))
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        DecodeError::Protocol("Responses function_call missing call_id".to_owned())
                    })?;
                if !seen_call_ids.insert(call_id.to_owned()) {
                    return Err(DecodeError::Protocol(format!(
                        "duplicate Responses call_id `{call_id}`"
                    )));
                }
                let wire_name = item
                    .get("name")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        DecodeError::Protocol("Responses function_call missing name".to_owned())
                    })?;
                let name = resolve_name(wire_name, aliases)?;
                let item_id = item.get("id").and_then(Value::as_str).map(str::to_owned);
                let arg_bytes = item.get("arguments").map_or(0, |v| {
                    v.as_str()
                        .map_or_else(|| serde_json::to_string(v).map_or(0, |s| s.len()), str::len)
                });
                accounting.charge_tool_args_replace(0, arg_bytes, limits)?;
                let args = item.get("arguments").map_or_else(
                    || parse_tool_args_strict("", !is_incomplete),
                    |v| {
                        if let Some(s) = v.as_str() {
                            parse_tool_args_strict(s, !is_incomplete)
                        } else if v.is_object() && !is_incomplete {
                            ToolCallArguments::Parsed(v.clone())
                        } else {
                            ToolCallArguments::InvalidRaw {
                                raw: v.to_string(),
                                error: "invalid or incomplete function_call arguments".to_owned(),
                            }
                        }
                    },
                );
                tool_calls += 1;
                saw_fc = true;
                events.push(NormalizedStreamEvent::ToolCallComplete {
                    index: idx,
                    id: call_id.to_owned(),
                    item_id,
                    name,
                    arguments: args,
                    thought_signature: None,
                });
            }
            _ => {}
        }
    }
    if let Some(id) = payload.get("id").and_then(Value::as_str)
        && !id.is_empty()
    {
        events.push(NormalizedStreamEvent::ContinuationUpdate {
            response_id: id.to_owned(),
        });
    }
    if let Some(usage) = payload.get("usage")
        && usage.is_object()
    {
        let raw_len = serde_json::to_string(usage).map_or(0, |s| s.len());
        accounting.charge_metadata(raw_len, limits)?;
        events.push(NormalizedStreamEvent::Usage(parse_responses_usage(usage)));
    }
    let finish = if is_incomplete {
        match payload
            .pointer("/incomplete_details/reason")
            .and_then(Value::as_str)
        {
            Some("max_output_tokens") => FinishReason::Length,
            Some("content_filter") => FinishReason::ContentFilter,
            _ => FinishReason::Incomplete,
        }
    } else if saw_refusal {
        FinishReason::Refusal
    } else if saw_fc {
        FinishReason::ToolCalls
    } else {
        FinishReason::Stop
    };
    events.push(NormalizedStreamEvent::Finish(finish));
    DecoderAccounting::check_event_vec_len(events.len(), limits)?;
    Ok(events)
}

pub(super) fn parse_responses_error(payload: &Value) -> NormalizedStreamEvent {
    let err_obj = payload
        .pointer("/response/error")
        .or_else(|| payload.get("error"))
        .filter(|v| !v.is_null());
    let msg = err_obj
        .and_then(|e| e.get("message"))
        .or_else(|| payload.get("message"))
        .and_then(Value::as_str)
        .map_or_else(|| payload.to_string(), str::to_owned);
    let code = err_obj
        .and_then(|e| e.get("code"))
        .map(|c| c.as_str().map_or_else(|| c.to_string(), str::to_owned));
    let kind = err_obj
        .and_then(|e| e.get("type"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    let retryable_hint = matches!(
        code.as_deref(),
        Some("rate_limit_exceeded" | "server_error")
    );
    NormalizedStreamEvent::InlineError {
        code,
        kind,
        message: msg,
        retryable_hint,
    }
}

pub(super) fn parse_responses_usage(usage: &Value) -> NormalizedUsage {
    let prompt = usage.get("input_tokens").and_then(Value::as_u64);
    let cached = usage
        .pointer("/input_tokens_details/cached_tokens")
        .and_then(Value::as_u64);
    let input = prompt.map(|p| p.saturating_sub(cached.unwrap_or(0)));
    let output = usage.get("output_tokens").and_then(Value::as_u64);
    let reasoning = usage
        .pointer("/output_tokens_details/reasoning_tokens")
        .and_then(Value::as_u64);
    let total_tokens_reported = usage.get("total_tokens").and_then(Value::as_u64);
    NormalizedUsage {
        input_tokens: input,
        output_tokens: output,
        cached_read_tokens: cached,
        cache_write_tokens: None,
        reasoning_tokens: reasoning,
        total_tokens_reported,
        raw_json: usage.clone(),
    }
}
