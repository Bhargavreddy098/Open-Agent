//! Stateful streaming and non-streaming decoders for Anthropic Messages.

use crate::gateway::alias::ToolAliasMap;
use crate::gateway::decoder::{DecoderAccounting, resolve_event_kind};
use crate::gateway::limits::{DecodeError, DecoderLimits};
use crate::gateway::{
    FinishReason, NormalizedStreamEvent, NormalizedUsage, ProviderTarget, ToolCallArguments,
};
use openagent_protocol::messages::{ApiKind, OpaqueBlock};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

enum AnthropicBlockState {
    Thinking {
        text: String,
        signature: String,
        extra: Map<String, Value>,
    },
    RedactedThinking,
    ToolUse {
        id: String,
        name: String,
        inline_input: Option<ToolCallArguments>,
        args_bytes: usize,
        saw_delta: bool,
    },
    Text,
    Unknown,
}

/// Stateful per-request decoder for Anthropic Messages SSE streams.
pub(crate) struct AnthropicStreamDecoder {
    target: ProviderTarget,
    limits: DecoderLimits,
    accounting: DecoderAccounting,
    aliases: Option<Arc<ToolAliasMap>>,
    connection_id: Option<String>,
    active_blocks: BTreeMap<usize, AnthropicBlockState>,
    closed_indices: HashSet<usize>,
    seen_tool_ids: HashSet<String>,
    saw_finish: Option<FinishReason>,
}

impl AnthropicStreamDecoder {
    /// Creates a fresh decoder bound to `target` with explicit [`DecoderLimits`].
    pub(crate) fn new(target: ProviderTarget, limits: DecoderLimits) -> Self {
        Self {
            target,
            limits,
            accounting: DecoderAccounting::default(),
            aliases: None,
            connection_id: None,
            active_blocks: BTreeMap::new(),
            closed_indices: HashSet::new(),
            seen_tool_ids: HashSet::new(),
            saw_finish: None,
        }
    }

    /// Attaches a shared [`ToolAliasMap`] for strict reverse tool-name lookup.
    pub(crate) fn with_tool_aliases(mut self, aliases: Arc<ToolAliasMap>) -> Self {
        self.aliases = Some(aliases);
        self
    }

    /// Attaches owning connection provenance for decoded opaque blocks.
    pub(crate) fn with_provenance(mut self, connection_id: Option<String>) -> Self {
        self.connection_id = connection_id.filter(|s| !s.trim().is_empty());
        self
    }

    /// Decodes one Anthropic SSE frame into normalized stream events.
    pub(crate) fn push_frame(
        &mut self,
        event_name: Option<&str>,
        data: &str,
    ) -> Result<Vec<NormalizedStreamEvent>, DecodeError> {
        let trimmed = data.trim();
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }
        if trimmed.len() > self.limits.max_temp_json_bytes {
            return Err(DecodeError::LimitExceeded {
                limit: "max_temp_json_bytes",
                max: self.limits.max_temp_json_bytes,
            });
        }
        let payload: Value = serde_json::from_str(trimmed)
            .map_err(|err| DecodeError::Protocol(format!("invalid Anthropic SSE JSON: {err}")))?;
        self.decode_event_value(event_name, &payload)
    }

    /// Validates that all content blocks closed and a semantic `stop_reason` arrived.
    pub(crate) fn finish_stream(&mut self) -> Result<Vec<NormalizedStreamEvent>, DecodeError> {
        if !self.active_blocks.is_empty() {
            return Err(DecodeError::Stream(
                "unexpected EOF with unclosed Anthropic content block(s)".to_owned(),
            ));
        }
        if self.saw_finish.is_none() {
            return Err(DecodeError::Stream(
                "unexpected EOF before Anthropic stop_reason".to_owned(),
            ));
        }
        Ok(Vec::new())
    }

    pub(super) fn decode_event_value(
        &mut self,
        event_name: Option<&str>,
        payload: &Value,
    ) -> Result<Vec<NormalizedStreamEvent>, DecodeError> {
        let kind = resolve_event_kind(event_name, payload)?.unwrap_or("");
        let mut events = Vec::new();
        match kind {
            "ping" => {}
            "message_start" => {
                if let Some(id) = payload.pointer("/message/id").and_then(Value::as_str)
                    && !id.is_empty()
                {
                    events.push(NormalizedStreamEvent::ContinuationUpdate {
                        response_id: id.to_owned(),
                    });
                }
                if let Some(usage) = payload.pointer("/message/usage")
                    && usage.is_object()
                {
                    let raw_len = serde_json::to_string(usage).map_or(0, |s| s.len());
                    self.accounting.charge_metadata(raw_len, &self.limits)?;
                    events.push(NormalizedStreamEvent::Usage(parse_anthropic_usage(usage)));
                }
            }
            "content_block_start" => self.on_block_start(payload, &mut events)?,
            "content_block_delta" => self.on_block_delta(payload, &mut events)?,
            "content_block_stop" => self.on_block_stop(payload, &mut events)?,
            "message_delta" => {
                if let Some(usage) = payload.get("usage")
                    && usage.is_object()
                {
                    let raw_len = serde_json::to_string(usage).map_or(0, |s| s.len());
                    self.accounting.charge_metadata(raw_len, &self.limits)?;
                    events.push(NormalizedStreamEvent::Usage(parse_anthropic_usage(usage)));
                }
                if let Some(reason) = payload
                    .pointer("/delta/stop_reason")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                {
                    let mapped = map_anthropic_stop_reason(reason);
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
            "message_stop" => events.push(NormalizedStreamEvent::StreamDone),
            "error" => events.push(parse_anthropic_error(payload)),
            other if !other.is_empty() => {
                self.accounting.charge_extension(&self.limits)?;
                events.push(NormalizedStreamEvent::ExtensionEvent {
                    name: other.to_owned(),
                });
            }
            _ => {}
        }
        DecoderAccounting::check_event_vec_len(events.len(), &self.limits)?;
        Ok(events)
    }

    fn on_block_start(
        &mut self,
        payload: &Value,
        events: &mut Vec<NormalizedStreamEvent>,
    ) -> Result<(), DecodeError> {
        let index = require_block_index(payload)?;
        if self.active_blocks.contains_key(&index) || self.closed_indices.contains(&index) {
            return Err(DecodeError::Protocol(format!(
                "duplicate Anthropic content_block_start for index {index}"
            )));
        }
        self.accounting.charge_content_block(&self.limits)?;
        let Some(block) = payload.get("content_block").and_then(Value::as_object) else {
            return Err(DecodeError::Protocol(
                "Anthropic content_block_start missing `content_block` object".to_owned(),
            ));
        };
        match block.get("type").and_then(Value::as_str) {
            Some("thinking") => {
                let mut extra = block.clone();
                let init_text = match extra.remove("thinking") {
                    Some(Value::String(s)) => s,
                    None => {
                        return Err(DecodeError::Protocol(
                            "Anthropic thinking block missing required `thinking` string"
                                .to_owned(),
                        ));
                    }
                    Some(_) => {
                        return Err(DecodeError::Protocol(
                            "Anthropic thinking block `thinking` field must be a string".to_owned(),
                        ));
                    }
                };
                let init_sig = match extra.remove("signature") {
                    None | Some(Value::Null) => String::new(),
                    Some(Value::String(s)) => s,
                    Some(_) => {
                        return Err(DecodeError::Protocol(
                            "Anthropic thinking block `signature` field must be a string"
                                .to_owned(),
                        ));
                    }
                };
                extra.remove("type");
                if !init_text.is_empty() {
                    self.accounting
                        .charge_reasoning(init_text.len(), &self.limits)?;
                    events.push(NormalizedStreamEvent::ReasoningDelta(init_text.clone()));
                }
                if !init_sig.trim().is_empty() {
                    self.accounting
                        .charge_metadata(init_sig.len(), &self.limits)?;
                }
                if !extra.is_empty() {
                    let extra_len = serde_json::to_string(&extra).map_or(0, |s| s.len());
                    self.accounting.charge_metadata(extra_len, &self.limits)?;
                }
                self.active_blocks.insert(
                    index,
                    AnthropicBlockState::Thinking {
                        text: init_text,
                        signature: init_sig,
                        extra,
                    },
                );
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
                let raw_val = Value::Object(block.clone());
                let raw_len = serde_json::to_string(&raw_val).map_or(0, |s| s.len());
                self.accounting.charge_metadata(raw_len, &self.limits)?;
                self.accounting.charge_opaque(&self.limits)?;
                self.active_blocks
                    .insert(index, AnthropicBlockState::RedactedThinking);
                events.push(NormalizedStreamEvent::OpaqueBlockComplete(
                    OpaqueBlock::new(
                        self.target.provider_id.clone(),
                        ApiKind::AnthropicMessages,
                        "redacted_thinking",
                        raw_val,
                    )
                    .with_provenance(
                        self.connection_id.clone(),
                        (!self.target.model_id.trim().is_empty())
                            .then(|| self.target.model_id.clone()),
                    ),
                ));
            }
            Some("text") => {
                if let Some(text) = block.get("text").and_then(Value::as_str)
                    && !text.is_empty()
                {
                    self.accounting.charge_decoded(text.len(), &self.limits)?;
                    events.push(NormalizedStreamEvent::TextDelta(text.to_owned()));
                }
                self.active_blocks.insert(index, AnthropicBlockState::Text);
            }
            Some("tool_use") => {
                if self.seen_tool_ids.len() >= self.limits.max_tool_call_slots {
                    return Err(DecodeError::LimitExceeded {
                        limit: "max_tool_call_slots",
                        max: self.limits.max_tool_call_slots,
                    });
                }
                let id = block
                    .get("id")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        DecodeError::Protocol(
                            "Anthropic tool_use missing non-empty `id`".to_owned(),
                        )
                    })?;
                if !self.seen_tool_ids.insert(id.to_owned()) {
                    return Err(DecodeError::Protocol(format!(
                        "duplicate Anthropic tool_use id `{id}`"
                    )));
                }
                let wire_name = block
                    .get("name")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        DecodeError::Protocol(
                            "Anthropic tool_use missing non-empty `name`".to_owned(),
                        )
                    })?;
                let name = match &self.aliases {
                    Some(map) => map.resolve_wire_strict(wire_name)?.to_owned(),
                    None => wire_name.to_owned(),
                };
                let (inline_input, args_bytes) = match block.get("input") {
                    None => (None, 0),
                    Some(Value::Object(map)) if map.is_empty() => (None, 0),
                    Some(val @ Value::Object(_)) => {
                        let len = serde_json::to_string(val).map_or(0, |s| s.len());
                        self.accounting
                            .charge_tool_args_replace(0, len, &self.limits)?;
                        (Some(ToolCallArguments::Parsed(val.clone())), len)
                    }
                    Some(other) => {
                        let raw = other.to_string();
                        let len = raw.len();
                        self.accounting
                            .charge_tool_args_replace(0, len, &self.limits)?;
                        (
                            Some(ToolCallArguments::InvalidRaw {
                                raw,
                                error: "Anthropic tool_use inline input must be a JSON object"
                                    .to_owned(),
                            }),
                            len,
                        )
                    }
                };
                self.active_blocks.insert(
                    index,
                    AnthropicBlockState::ToolUse {
                        id: id.to_owned(),
                        name: name.clone(),
                        inline_input,
                        args_bytes,
                        saw_delta: false,
                    },
                );
                events.push(NormalizedStreamEvent::ToolCallDelta {
                    index,
                    id: Some(id.to_owned()),
                    item_id: None,
                    name: Some(name),
                    arguments_delta: String::new(),
                    thought_signature: None,
                });
            }
            _ => {
                self.active_blocks
                    .insert(index, AnthropicBlockState::Unknown);
            }
        }
        Ok(())
    }

    fn on_block_delta(
        &mut self,
        payload: &Value,
        events: &mut Vec<NormalizedStreamEvent>,
    ) -> Result<(), DecodeError> {
        let index = require_block_index(payload)?;
        if !self.active_blocks.contains_key(&index) {
            return Err(DecodeError::Protocol(format!(
                "Anthropic content_block_delta for unknown or closed block index {index}"
            )));
        }
        let Some(delta) = payload.get("delta").and_then(Value::as_object) else {
            return Err(DecodeError::Protocol(
                "Anthropic content_block_delta missing `delta` object".to_owned(),
            ));
        };
        match delta.get("type").and_then(Value::as_str) {
            Some("text_delta") => {
                if !matches!(
                    self.active_blocks.get(&index),
                    Some(AnthropicBlockState::Text)
                ) {
                    return Err(DecodeError::Protocol(format!(
                        "text_delta received for non-text block index {index}"
                    )));
                }
                if let Some(text) = delta.get("text").and_then(Value::as_str)
                    && !text.is_empty()
                {
                    self.accounting.charge_decoded(text.len(), &self.limits)?;
                    events.push(NormalizedStreamEvent::TextDelta(text.to_owned()));
                }
            }
            Some("thinking_delta") => {
                if !matches!(
                    self.active_blocks.get(&index),
                    Some(AnthropicBlockState::Thinking { .. })
                ) {
                    return Err(DecodeError::Protocol(format!(
                        "thinking_delta received for non-thinking block index {index}"
                    )));
                }
                if let Some(thinking) = delta.get("thinking").and_then(Value::as_str)
                    && !thinking.is_empty()
                {
                    self.accounting
                        .charge_reasoning(thinking.len(), &self.limits)?;
                    if let Some(AnthropicBlockState::Thinking { text, .. }) =
                        self.active_blocks.get_mut(&index)
                    {
                        text.push_str(thinking);
                    }
                    events.push(NormalizedStreamEvent::ReasoningDelta(thinking.to_owned()));
                }
            }
            Some("signature_delta") => {
                if !matches!(
                    self.active_blocks.get(&index),
                    Some(AnthropicBlockState::Thinking { .. })
                ) {
                    return Err(DecodeError::Protocol(format!(
                        "signature_delta received for non-thinking block index {index}"
                    )));
                }
                let sig = match delta.get("signature") {
                    None | Some(Value::Null) => None,
                    Some(Value::String(s)) => Some(s.as_str()),
                    Some(_) => {
                        return Err(DecodeError::Protocol(
                            "Anthropic signature_delta `signature` field must be a string"
                                .to_owned(),
                        ));
                    }
                };
                if let Some(sig) = sig
                    && !sig.is_empty()
                {
                    self.accounting.charge_metadata(sig.len(), &self.limits)?;
                    if let Some(AnthropicBlockState::Thinking { signature, .. }) =
                        self.active_blocks.get_mut(&index)
                    {
                        signature.push_str(sig);
                    }
                }
            }
            Some("input_json_delta") => {
                if !matches!(
                    self.active_blocks.get(&index),
                    Some(AnthropicBlockState::ToolUse { .. })
                ) {
                    return Err(DecodeError::Protocol(format!(
                        "input_json_delta received for non-tool_use block index {index}"
                    )));
                }
                let partial = match delta.get("partial_json") {
                    None | Some(Value::Null) => None,
                    Some(Value::String(s)) => Some(s.as_str()),
                    Some(_) => {
                        return Err(DecodeError::Protocol(
                            "Anthropic input_json_delta `partial_json` field must be a string"
                                .to_owned(),
                        ));
                    }
                };
                if let Some(partial) = partial
                    && !partial.is_empty()
                {
                    if let Some(AnthropicBlockState::ToolUse {
                        inline_input,
                        args_bytes,
                        saw_delta,
                        ..
                    }) = self.active_blocks.get_mut(&index)
                    {
                        if inline_input.is_some() {
                            return Err(DecodeError::Protocol(format!(
                                "Anthropic input_json_delta received after inline tool_use input at block index {index}"
                            )));
                        }
                        let old = *args_bytes;
                        let new = old.saturating_add(partial.len());
                        self.accounting
                            .charge_tool_args_replace(old, new, &self.limits)?;
                        *args_bytes = new;
                        *saw_delta = true;
                    }
                    events.push(NormalizedStreamEvent::ToolCallDelta {
                        index,
                        id: None,
                        item_id: None,
                        name: None,
                        arguments_delta: partial.to_owned(),
                        thought_signature: None,
                    });
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn on_block_stop(
        &mut self,
        payload: &Value,
        events: &mut Vec<NormalizedStreamEvent>,
    ) -> Result<(), DecodeError> {
        let index = require_block_index(payload)?;
        let Some(state) = self.active_blocks.remove(&index) else {
            return Ok(());
        };
        self.closed_indices.insert(index);
        match state {
            AnthropicBlockState::Thinking {
                text,
                signature,
                mut extra,
            } => {
                if !signature.trim().is_empty() {
                    extra.insert("type".to_owned(), json!("thinking"));
                    extra.insert("thinking".to_owned(), json!(text));
                    extra.insert("signature".to_owned(), json!(signature));
                    self.accounting.charge_opaque(&self.limits)?;
                    events.push(NormalizedStreamEvent::OpaqueBlockComplete(
                        OpaqueBlock::new(
                            self.target.provider_id.clone(),
                            ApiKind::AnthropicMessages,
                            "thinking",
                            Value::Object(extra),
                        )
                        .with_provenance(
                            self.connection_id.clone(),
                            (!self.target.model_id.trim().is_empty())
                                .then(|| self.target.model_id.clone()),
                        ),
                    ));
                }
            }
            AnthropicBlockState::ToolUse {
                id,
                name,
                inline_input,
                saw_delta,
                ..
            } => {
                if !saw_delta {
                    let args = inline_input.unwrap_or_else(|| ToolCallArguments::Parsed(json!({})));
                    events.push(NormalizedStreamEvent::ToolCallComplete {
                        index,
                        id,
                        item_id: None,
                        name,
                        arguments: args,
                        thought_signature: None,
                    });
                }
            }
            AnthropicBlockState::RedactedThinking
            | AnthropicBlockState::Text
            | AnthropicBlockState::Unknown => {}
        }
        Ok(())
    }
}

fn require_block_index(payload: &Value) -> Result<usize, DecodeError> {
    payload
        .get("index")
        .and_then(Value::as_u64)
        .and_then(|v| usize::try_from(v).ok())
        .ok_or_else(|| {
            DecodeError::Protocol(
                "Anthropic content block event missing integer `index`".to_owned(),
            )
        })
}

pub(super) fn map_anthropic_stop_reason(reason: &str) -> FinishReason {
    match reason {
        "end_turn" | "stop_sequence" => FinishReason::Stop,
        "tool_use" => FinishReason::ToolCalls,
        "max_tokens" | "model_context_window_exceeded" => FinishReason::Length,
        "refusal" => FinishReason::Refusal,
        "pause_turn" => FinishReason::PauseTurn,
        _ => FinishReason::Other,
    }
}

pub(super) fn parse_anthropic_error(payload: &Value) -> NormalizedStreamEvent {
    let kind = payload
        .pointer("/error/type")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let msg = payload
        .pointer("/error/message")
        .and_then(Value::as_str)
        .map_or_else(|| payload.to_string(), str::to_owned);
    let retryable_hint = matches!(
        kind.as_deref(),
        Some("overloaded_error" | "rate_limit_error")
    );
    NormalizedStreamEvent::InlineError {
        code: None,
        kind,
        message: msg,
        retryable_hint,
    }
}

pub(super) fn parse_anthropic_usage(usage: &Value) -> NormalizedUsage {
    NormalizedUsage {
        input_tokens: usage.get("input_tokens").and_then(Value::as_u64),
        output_tokens: usage.get("output_tokens").and_then(Value::as_u64),
        cached_read_tokens: usage.get("cache_read_input_tokens").and_then(Value::as_u64),
        cache_write_tokens: usage
            .get("cache_creation_input_tokens")
            .and_then(Value::as_u64),
        reasoning_tokens: None,
        total_tokens_reported: None,
        raw_json: usage.clone(),
    }
}

/// Decodes one parsed Anthropic Messages SSE event (stateless compat wrapper).
pub fn decode_sse_json(
    target: &ProviderTarget,
    event_name: Option<&str>,
    payload: &Value,
) -> Vec<NormalizedStreamEvent> {
    let mut decoder = AnthropicStreamDecoder::new(target.clone(), DecoderLimits::default());
    decoder
        .decode_event_value(event_name, payload)
        .unwrap_or_default()
}
