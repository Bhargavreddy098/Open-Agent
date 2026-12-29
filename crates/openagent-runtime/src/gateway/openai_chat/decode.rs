//! Stateful streaming and non-streaming decoders for `OpenAI` Chat Completions.

use crate::gateway::alias::ToolAliasMap;
use crate::gateway::decoder::{DecoderAccounting, parse_tool_args_strict};
use crate::gateway::limits::{DecodeError, DecoderLimits};
use crate::gateway::{FinishReason, NormalizedStreamEvent, NormalizedUsage, ProviderTarget};
use openagent_protocol::messages::{ApiKind, OpaqueBlock};
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

#[derive(Clone, Debug, Default)]
struct ChatSlot {
    id: String,
    name: String,
    name_emitted: bool,
    args_bytes: usize,
    saw_id_repeat: bool,
    saw_args_delta: bool,
}

/// Stateful per-request decoder for `OpenAI` Chat Completions SSE streams.
pub(crate) struct ChatStreamDecoder {
    target: ProviderTarget,
    limits: DecoderLimits,
    accounting: DecoderAccounting,
    aliases: Option<Arc<ToolAliasMap>>,
    connection_id: Option<String>,
    saw_finish: Option<FinishReason>,
    saw_done: bool,
    saw_refusal: bool,
    saw_text: bool,
    tool_slots: BTreeMap<usize, ChatSlot>,
    seen_ids: HashSet<String>,
}

impl ChatStreamDecoder {
    /// Creates a fresh decoder bound to `target` with explicit [`DecoderLimits`].
    pub(crate) fn new(target: ProviderTarget, limits: DecoderLimits) -> Self {
        Self {
            target,
            limits,
            accounting: DecoderAccounting::default(),
            aliases: None,
            connection_id: None,
            saw_finish: None,
            saw_done: false,
            saw_refusal: false,
            saw_text: false,
            tool_slots: BTreeMap::new(),
            seen_ids: HashSet::new(),
        }
    }

    /// Attaches a shared [`ToolAliasMap`] for strict reverse lookup at terminalization.
    pub(crate) fn with_tool_aliases(mut self, aliases: Arc<ToolAliasMap>) -> Self {
        self.aliases = Some(aliases);
        self
    }

    /// Attaches owning connection provenance for decoded opaque blocks.
    pub(crate) fn with_provenance(mut self, connection_id: Option<String>) -> Self {
        self.connection_id = connection_id.filter(|s| !s.trim().is_empty());
        self
    }

    /// Decodes one SSE `data:` frame into normalized stream events.
    pub(crate) fn push_frame(
        &mut self,
        data: &str,
    ) -> Result<Vec<NormalizedStreamEvent>, DecodeError> {
        let trimmed = data.trim();
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }
        if trimmed == "[DONE]" {
            self.saw_done = true;
            return Ok(vec![NormalizedStreamEvent::StreamDone]);
        }
        if trimmed.len() > self.limits.max_temp_json_bytes {
            return Err(DecodeError::LimitExceeded {
                limit: "max_temp_json_bytes",
                max: self.limits.max_temp_json_bytes,
            });
        }
        let payload: Value = serde_json::from_str(trimmed).map_err(|err| {
            DecodeError::Protocol(format!("invalid Chat Completions JSON: {err}"))
        })?;
        self.decode_chunk_value(&payload)
    }

    /// Validates terminal state at EOF and returns any final finish event.
    pub(crate) fn finish_stream(&mut self) -> Result<Vec<NormalizedStreamEvent>, DecodeError> {
        if self.saw_finish.is_some() {
            return Ok(Vec::new());
        }
        if self.saw_done {
            for (&idx, slot) in &mut self.tool_slots {
                if slot.name.is_empty() {
                    return Err(DecodeError::Protocol(format!(
                        "empty tool call name at slot {idx}"
                    )));
                }
                if let Some(map) = &self.aliases {
                    let _ = map.resolve_wire_strict(&slot.name)?;
                }
            }
            self.saw_finish = Some(FinishReason::Incomplete);
            return Ok(vec![NormalizedStreamEvent::Finish(
                FinishReason::Incomplete,
            )]);
        }
        Err(DecodeError::Stream(
            "unexpected EOF before finish_reason or [DONE]".to_owned(),
        ))
    }

    pub(super) fn decode_chunk_value(
        &mut self,
        payload: &Value,
    ) -> Result<Vec<NormalizedStreamEvent>, DecodeError> {
        let mut events = Vec::new();
        if let Some(err) = payload.get("error")
            && !err.is_null()
        {
            self.saw_finish = Some(FinishReason::Other);
            events.push(parse_chat_inline_error(err));
            return Ok(events);
        }
        if let Some(choices) = payload.get("choices").and_then(Value::as_array) {
            for (pos, choice) in choices.iter().enumerate() {
                let choice_idx = choice
                    .get("index")
                    .and_then(Value::as_u64)
                    .unwrap_or(pos as u64);
                if choice_idx != 0 {
                    continue;
                }
                if let Some(delta) = choice.get("delta").and_then(Value::as_object) {
                    if self.saw_finish.is_some()
                        && delta
                            .get("tool_calls")
                            .and_then(Value::as_array)
                            .is_some_and(|a| !a.is_empty())
                    {
                        return Err(DecodeError::Protocol(
                            "tool_calls delta received after finish_reason".to_owned(),
                        ));
                    }
                    self.decode_delta_object(delta, &mut events)?;
                }
                if let Some(finish) = choice.get("finish_reason").and_then(Value::as_str) {
                    // Defer strict alias validation until the turn finishes so fragmented names work.
                    for (&idx, slot) in &mut self.tool_slots {
                        if slot.name.is_empty() {
                            return Err(DecodeError::Protocol(format!(
                                "empty tool call name at slot {idx}"
                            )));
                        }
                        let resolved = match &self.aliases {
                            Some(map) => map.resolve_wire_strict(&slot.name)?.to_owned(),
                            None => slot.name.clone(),
                        };
                        if !slot.name_emitted {
                            slot.name_emitted = true;
                            events.push(NormalizedStreamEvent::ToolCallDelta {
                                index: idx,
                                id: (!slot.id.is_empty()).then(|| slot.id.clone()),
                                item_id: None,
                                name: Some(resolved),
                                arguments_delta: String::new(),
                                thought_signature: None,
                            });
                        }
                    }
                    let mapped = self.map_finish_reason(finish);
                    let should_emit = self.saw_finish.is_none()
                        || (matches!(
                            self.saw_finish,
                            Some(FinishReason::Stop | FinishReason::ToolCalls)
                        ) && !matches!(mapped, FinishReason::Stop | FinishReason::ToolCalls));
                    if should_emit {
                        self.saw_finish = Some(mapped);
                        events.push(NormalizedStreamEvent::Finish(mapped));
                    }
                }
            }
        }
        if let Some(usage) = payload.get("usage")
            && usage.is_object()
        {
            let raw_len = serde_json::to_string(usage).map_or(0, |s| s.len());
            self.accounting.charge_metadata(raw_len, &self.limits)?;
            events.push(NormalizedStreamEvent::Usage(parse_chat_usage(usage)));
        }
        DecoderAccounting::check_event_vec_len(events.len(), &self.limits)?;
        Ok(events)
    }

    fn decode_delta_object(
        &mut self,
        delta: &serde_json::Map<String, Value>,
        events: &mut Vec<NormalizedStreamEvent>,
    ) -> Result<(), DecodeError> {
        if let Some(reason) = delta
            .get("reasoning_content")
            .or_else(|| delta.get("reasoning"))
            .and_then(Value::as_str)
            && !reason.is_empty()
        {
            self.accounting
                .charge_reasoning(reason.len(), &self.limits)?;
            events.push(NormalizedStreamEvent::ReasoningDelta(reason.to_owned()));
        }
        if let Some(details) = delta.get("reasoning_details").and_then(Value::as_array) {
            for item in details {
                let raw_len = serde_json::to_string(item).map_or(0, |s| s.len());
                self.accounting.charge_metadata(raw_len, &self.limits)?;
                self.accounting.charge_opaque(&self.limits)?;
                events.push(NormalizedStreamEvent::OpaqueBlockComplete(
                    OpaqueBlock::new(
                        self.target.provider_id.clone(),
                        ApiKind::OpenAiChatCompletions,
                        "reasoning_details",
                        item.clone(),
                    )
                    .with_provenance(
                        self.connection_id.clone(),
                        (!self.target.model_id.trim().is_empty())
                            .then(|| self.target.model_id.clone()),
                    ),
                ));
            }
        }
        if let Some(refusal) = delta.get("refusal").and_then(Value::as_str)
            && !refusal.is_empty()
        {
            self.accounting
                .charge_decoded(refusal.len(), &self.limits)?;
            self.saw_refusal = true;
            events.push(NormalizedStreamEvent::RefusalDelta(refusal.to_owned()));
        }
        if let Some(content) = delta.get("content").and_then(Value::as_str)
            && !content.is_empty()
        {
            self.accounting
                .charge_decoded(content.len(), &self.limits)?;
            self.saw_text = true;
            events.push(NormalizedStreamEvent::TextDelta(content.to_owned()));
        }
        if let Some(tcs) = delta.get("tool_calls").and_then(Value::as_array) {
            for (pos, tc) in tcs.iter().enumerate() {
                self.decode_tool_call_delta(pos, tc, events)?;
            }
        }
        Ok(())
    }

    fn decode_tool_call_delta(
        &mut self,
        pos: usize,
        tc: &Value,
        events: &mut Vec<NormalizedStreamEvent>,
    ) -> Result<(), DecodeError> {
        let raw_id = tc
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty());
        let index = match tc.get("index") {
            Some(raw_idx) => raw_idx
                .as_u64()
                .and_then(|v| usize::try_from(v).ok())
                .ok_or_else(|| {
                    DecodeError::Protocol(format!("invalid non-integer tool call index: {raw_idx}"))
                })?,
            None => {
                // Missing `index`: match existing slot by ID first; reject ambiguous anonymous deltas.
                if let Some(new_id) = raw_id
                    && let Some((&existing_idx, _)) = self
                        .tool_slots
                        .iter()
                        .find(|(_, s)| !s.id.is_empty() && s.id == new_id)
                {
                    existing_idx
                } else if raw_id.is_none() && self.tool_slots.len() > 1 {
                    return Err(DecodeError::Protocol(
                        "ambiguous tool call delta missing both index and id with multiple active slots"
                            .to_owned(),
                    ));
                } else if let Some(new_id) = raw_id
                    && let Some(existing) = self.tool_slots.get(&pos)
                    && ((!existing.id.is_empty() && existing.id != new_id)
                        || (existing.id.is_empty()
                            && (!existing.name.is_empty() || existing.saw_args_delta)))
                {
                    self.tool_slots.keys().next_back().map_or(0, |k| k + 1)
                } else {
                    pos
                }
            }
        };
        if index >= self.limits.max_tool_call_slots {
            return Err(DecodeError::LimitExceeded {
                limit: "max_tool_call_slots",
                max: self.limits.max_tool_call_slots,
            });
        }
        let arguments_delta = match tc.pointer("/function/arguments") {
            Some(Value::String(s)) => s.as_str(),
            None | Some(Value::Null) => "",
            Some(other) => {
                return Err(DecodeError::Protocol(format!(
                    "non-string function.arguments at tool slot {index}: {other}"
                )));
            }
        };
        let has_args_this_chunk = !arguments_delta.is_empty();

        let slot = self.tool_slots.entry(index).or_default();
        if let Some(new_id) = raw_id {
            if slot.id.is_empty() {
                if !self.seen_ids.insert(new_id.to_owned()) {
                    return Err(DecodeError::Protocol(format!(
                        "duplicate tool call id `{new_id}` in Chat Completions stream"
                    )));
                }
                self.accounting
                    .charge_metadata(new_id.len(), &self.limits)?;
                new_id.clone_into(&mut slot.id);
            } else if slot.id == new_id {
                slot.saw_id_repeat = true;
            } else {
                return Err(DecodeError::Protocol(format!(
                    "tool call slot {index} changed id from `{}` to `{new_id}`",
                    slot.id
                )));
            }
        }

        let new_name = tc
            .pointer("/function/name")
            .and_then(Value::as_str)
            .unwrap_or("");
        if !new_name.is_empty() {
            if !slot.name.is_empty()
                && (slot.saw_args_delta || has_args_this_chunk)
                && new_name != slot.name
            {
                return Err(DecodeError::Protocol(
                    "tool name mutated after arguments started".to_owned(),
                ));
            }
            if slot.name.is_empty() {
                self.accounting
                    .charge_metadata(new_name.len(), &self.limits)?;
                new_name.clone_into(&mut slot.name);
            } else if new_name == slot.name {
                // Repeated identical full name on continuation chunk; ignore duplicate.
            } else if new_name.starts_with(&slot.name) && new_name.len() > slot.name.len() {
                let delta = new_name.len() - slot.name.len();
                self.accounting.charge_metadata(delta, &self.limits)?;
                new_name.clone_into(&mut slot.name);
            } else {
                self.accounting
                    .charge_metadata(new_name.len(), &self.limits)?;
                slot.name.push_str(new_name);
            }
        }

        if has_args_this_chunk {
            slot.saw_args_delta = true;
            let new_bytes = slot.args_bytes.saturating_add(arguments_delta.len());
            self.accounting
                .charge_tool_args_replace(slot.args_bytes, new_bytes, &self.limits)?;
            slot.args_bytes = new_bytes;
        }
        // Only emit a confirmed canonical name; never leak raw/unknown/prefix-colliding names.
        let emitted_name = if slot.name.is_empty() {
            None
        } else if let Some(map) = &self.aliases {
            if slot.saw_args_delta {
                let resolved = map.resolve_wire_strict(&slot.name)?.to_owned();
                slot.name_emitted = true;
                Some(resolved)
            } else if map.has_proper_wire_prefix(&slot.name) {
                None
            } else if let Ok(resolved) = map.resolve_wire_strict(&slot.name) {
                slot.name_emitted = true;
                Some(resolved.to_owned())
            } else {
                None
            }
        } else {
            slot.name_emitted = true;
            Some(slot.name.clone())
        };
        events.push(NormalizedStreamEvent::ToolCallDelta {
            index,
            id: (!slot.id.is_empty()).then(|| slot.id.clone()),
            item_id: None,
            name: emitted_name,
            arguments_delta: arguments_delta.to_owned(),
            thought_signature: None,
        });
        Ok(())
    }

    fn map_finish_reason(&self, finish: &str) -> FinishReason {
        match finish {
            "stop" => {
                if self.saw_refusal {
                    FinishReason::Refusal
                } else if !self.tool_slots.is_empty() {
                    FinishReason::ToolCalls
                } else {
                    FinishReason::Stop
                }
            }
            "tool_calls" | "function_call" => {
                if self.saw_refusal {
                    FinishReason::Refusal
                } else {
                    FinishReason::ToolCalls
                }
            }
            "length" => FinishReason::Length,
            "content_filter" => FinishReason::ContentFilter,
            _ => FinishReason::Other,
        }
    }
}

/// Decodes a non-streaming `OpenAI` Chat Completions response body strictly from
/// `choices[0].message` (never falling back to `delta.unwrap_or(choice)`).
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
        events.push(parse_chat_inline_error(err));
        return Ok(events);
    }
    let Some(choices) = payload.get("choices").and_then(Value::as_array) else {
        return Err(DecodeError::Protocol(
            "non-streaming Chat Completions response missing `choices` array".to_owned(),
        ));
    };
    let choice = choices
        .iter()
        .find(|c| c.get("index").and_then(Value::as_u64).unwrap_or(0) == 0)
        .ok_or_else(|| {
            DecodeError::Protocol(
                "non-streaming Chat Completions response missing choice index 0".to_owned(),
            )
        })?;
    let mut accounting = DecoderAccounting::default();
    let mut saw_tool_calls = false;
    let mut saw_refusal = false;
    let msg = choice
        .get("message")
        .and_then(Value::as_object)
        .ok_or_else(|| {
            DecodeError::Protocol(
                "non-streaming Chat Completions choice[0] missing `message` object".to_owned(),
            )
        })?;
    if let Some(reason) = msg
        .get("reasoning_content")
        .or_else(|| msg.get("reasoning"))
        .and_then(Value::as_str)
        && !reason.is_empty()
    {
        accounting.charge_reasoning(reason.len(), limits)?;
        events.push(NormalizedStreamEvent::ReasoningDelta(reason.to_owned()));
    }
    if let Some(details) = msg.get("reasoning_details").and_then(Value::as_array) {
        for item in details {
            let raw_len = serde_json::to_string(item).map_or(0, |s| s.len());
            accounting.charge_metadata(raw_len, limits)?;
            accounting.charge_opaque(limits)?;
            events.push(NormalizedStreamEvent::OpaqueBlockComplete(
                OpaqueBlock::new(
                    target.provider_id.clone(),
                    ApiKind::OpenAiChatCompletions,
                    "reasoning_details",
                    item.clone(),
                )
                .with_provenance(
                    conn_id.clone(),
                    (!target.model_id.trim().is_empty()).then(|| target.model_id.clone()),
                ),
            ));
        }
    }
    if let Some(refusal) = msg.get("refusal").and_then(Value::as_str)
        && !refusal.is_empty()
    {
        accounting.charge_decoded(refusal.len(), limits)?;
        saw_refusal = true;
        events.push(NormalizedStreamEvent::RefusalDelta(refusal.to_owned()));
    }
    if let Some(content) = msg.get("content").and_then(Value::as_str)
        && !content.is_empty()
    {
        accounting.charge_decoded(content.len(), limits)?;
        events.push(NormalizedStreamEvent::TextDelta(content.to_owned()));
    }
    let finish_raw = choice.get("finish_reason").and_then(Value::as_str);
    let clean_termination = matches!(finish_raw, Some("stop" | "tool_calls" | "function_call"));
    if let Some(tcs) = msg.get("tool_calls").and_then(Value::as_array) {
        let mut seen_ids = HashSet::new();
        for (idx, tc) in tcs.iter().enumerate() {
            if idx >= limits.max_tool_call_slots {
                return Err(DecodeError::LimitExceeded {
                    limit: "max_tool_call_slots",
                    max: limits.max_tool_call_slots,
                });
            }
            let id = tc
                .get("id")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    DecodeError::Protocol("Chat Completions tool_call missing id".to_owned())
                })?;
            if !seen_ids.insert(id.to_owned()) {
                return Err(DecodeError::Protocol(format!(
                    "duplicate tool call id `{id}`"
                )));
            }
            let wire_name = tc
                .pointer("/function/name")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    DecodeError::Protocol("Chat Completions tool_call missing name".to_owned())
                })?;
            let name = match aliases {
                Some(map) => map.resolve_wire_strict(wire_name)?.to_owned(),
                None => wire_name.to_owned(),
            };
            let args_raw = match tc.pointer("/function/arguments") {
                Some(Value::String(s)) => s.as_str(),
                None | Some(Value::Null) => "",
                Some(other) => {
                    return Err(DecodeError::Protocol(format!(
                        "non-string function.arguments at tool slot {idx}: {other}"
                    )));
                }
            };
            accounting.charge_tool_args_replace(0, args_raw.len(), limits)?;
            let arguments = parse_tool_args_strict(args_raw, clean_termination);
            saw_tool_calls = true;
            events.push(NormalizedStreamEvent::ToolCallComplete {
                index: idx,
                id: id.to_owned(),
                item_id: None,
                name,
                arguments,
                thought_signature: None,
            });
        }
    } else if let Some(fc) = msg.get("function_call").and_then(Value::as_object) {
        let wire_name = fc
            .get("name")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| DecodeError::Protocol("legacy function_call missing name".to_owned()))?;
        let name = match aliases {
            Some(map) => map.resolve_wire_strict(wire_name)?.to_owned(),
            None => wire_name.to_owned(),
        };
        let args_raw = match fc.get("arguments") {
            Some(Value::String(s)) => s.as_str(),
            None | Some(Value::Null) => "",
            Some(other) => {
                return Err(DecodeError::Protocol(format!(
                    "non-string legacy function_call.arguments: {other}"
                )));
            }
        };
        accounting.charge_tool_args_replace(0, args_raw.len(), limits)?;
        saw_tool_calls = true;
        events.push(NormalizedStreamEvent::ToolCallComplete {
            index: 0,
            id: format!("legacy-fc-{name}"),
            item_id: None,
            name,
            arguments: parse_tool_args_strict(args_raw, clean_termination),
            thought_signature: None,
        });
    }
    let mapped = match finish_raw {
        Some("stop" | "tool_calls" | "function_call") if saw_refusal => FinishReason::Refusal,
        Some("stop") if saw_tool_calls => FinishReason::ToolCalls,
        Some("stop") => FinishReason::Stop,
        Some("tool_calls" | "function_call") => FinishReason::ToolCalls,
        Some("length") => FinishReason::Length,
        Some("content_filter") => FinishReason::ContentFilter,
        None => FinishReason::Incomplete,
        Some(_) => FinishReason::Other,
    };
    events.push(NormalizedStreamEvent::Finish(mapped));
    if let Some(usage) = payload.get("usage")
        && usage.is_object()
    {
        let raw_len = serde_json::to_string(usage).map_or(0, |s| s.len());
        accounting.charge_metadata(raw_len, limits)?;
        events.push(NormalizedStreamEvent::Usage(parse_chat_usage(usage)));
    }
    DecoderAccounting::check_event_vec_len(events.len(), limits)?;
    Ok(events)
}

fn parse_chat_inline_error(err: &Value) -> NormalizedStreamEvent {
    let msg = err
        .get("message")
        .and_then(Value::as_str)
        .map_or_else(|| err.to_string(), str::to_owned);
    let kind = err.get("type").and_then(Value::as_str).map(str::to_owned);
    let code = err
        .get("code")
        .map(|c| c.as_str().map_or_else(|| c.to_string(), str::to_owned));
    let retryable_hint = matches!(kind.as_deref(), Some("server_error" | "rate_limit_error"))
        || matches!(code.as_deref(), Some("rate_limit_exceeded" | "overloaded"));
    NormalizedStreamEvent::InlineError {
        code,
        kind,
        message: msg,
        retryable_hint,
    }
}

fn parse_chat_usage(usage: &Value) -> NormalizedUsage {
    let prompt = usage.get("prompt_tokens").and_then(Value::as_u64);
    let cached = usage
        .pointer("/prompt_tokens_details/cached_tokens")
        .and_then(Value::as_u64);
    let input = prompt.map(|p| p.saturating_sub(cached.unwrap_or(0)));
    let output = usage.get("completion_tokens").and_then(Value::as_u64);
    let reasoning = usage
        .pointer("/completion_tokens_details/reasoning_tokens")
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

/// Decodes one parsed `OpenAI` Chat Completions JSON chunk (stateless compat wrapper).
pub fn decode_sse_json(payload: &Value) -> Vec<NormalizedStreamEvent> {
    let target = ProviderTarget {
        provider_id: openagent_protocol::ProviderId::new("openai-chat"),
        api_kind: ApiKind::OpenAiChatCompletions,
        base_url: String::new(),
        auth_mode: openagent_protocol::AuthHeaderMode::Bearer,
        provider_preset: None,
        model_id: String::new(),
        capabilities: openagent_protocol::ModelCapabilities::default(),
    };
    let mut decoder = ChatStreamDecoder::new(target, DecoderLimits::default());
    decoder.decode_chunk_value(payload).unwrap_or_default()
}
