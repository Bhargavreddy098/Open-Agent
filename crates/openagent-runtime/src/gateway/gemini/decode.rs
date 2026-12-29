//! Stateful streaming and non-streaming decoders for Gemini `generateContent`.

use crate::gateway::alias::ToolAliasMap;
use crate::gateway::decoder::DecoderAccounting;
use crate::gateway::limits::{DecodeError, DecoderLimits};
use crate::gateway::{
    FinishReason, NormalizedStreamEvent, NormalizedUsage, ProviderTarget, ToolCallArguments,
};
use openagent_protocol::messages::{ApiKind, OpaqueBlock};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::sync::Arc;

/// Stateful per-request decoder for Gemini `streamGenerateContent?alt=sse`.
pub(crate) struct GeminiStreamDecoder {
    target: ProviderTarget,
    limits: DecoderLimits,
    accounting: DecoderAccounting,
    aliases: Option<Arc<ToolAliasMap>>,
    connection_id: Option<String>,
    id_seed: u64,
    next_fc_index: usize,
    emitted_block_index: Option<usize>,
    last_block_kind: Option<u8>,
    last_text_had_sig: bool,
    seen_ids: HashSet<String>,
    saw_fc: bool,
    saw_finish: Option<FinishReason>,
    saw_prompt_block: bool,
}

impl GeminiStreamDecoder {
    /// Creates a fresh decoder bound to `target` with conversation-unique `id_seed`.
    pub(crate) fn new(target: ProviderTarget, limits: DecoderLimits, id_seed: u64) -> Self {
        Self {
            target,
            limits,
            accounting: DecoderAccounting::default(),
            aliases: None,
            connection_id: None,
            id_seed,
            next_fc_index: 0,
            emitted_block_index: None,
            last_block_kind: None,
            last_text_had_sig: false,
            seen_ids: HashSet::new(),
            saw_fc: false,
            saw_finish: None,
            saw_prompt_block: false,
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

    /// Decodes one Gemini SSE `data:` frame into normalized stream events.
    pub(crate) fn push_frame(
        &mut self,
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
            .map_err(|err| DecodeError::Protocol(format!("invalid Gemini SSE JSON: {err}")))?;
        self.decode_chunk_value(&payload)
    }

    /// Validates that a terminal `finishReason` or `promptFeedback.blockReason` arrived.
    pub(crate) fn finish_stream(&mut self) -> Result<Vec<NormalizedStreamEvent>, DecodeError> {
        if self.saw_finish.is_some() || self.saw_prompt_block {
            return Ok(Vec::new());
        }
        Err(DecodeError::Stream(
            "unexpected EOF before Gemini finishReason or promptFeedback block".to_owned(),
        ))
    }

    fn advance_block_index(&mut self, kind: u8, force_new: bool) -> usize {
        let next = match (self.emitted_block_index, self.last_block_kind) {
            (None, _) => 0,
            (Some(cur), Some(prev)) if !force_new && prev == kind => cur,
            (Some(cur), _) => cur + 1,
        };
        self.emitted_block_index = Some(next);
        self.last_block_kind = Some(kind);
        next
    }

    fn decode_chunk_value(
        &mut self,
        payload: &Value,
    ) -> Result<Vec<NormalizedStreamEvent>, DecodeError> {
        let mut events = Vec::new();
        // E-01: ignore `"error": null`.
        if let Some(err) = payload.get("error")
            && !err.is_null()
        {
            let status = err.get("status").and_then(Value::as_str).map(str::to_owned);
            let code = err
                .get("code")
                .map(|c| c.as_str().map_or_else(|| c.to_string(), str::to_owned));
            let msg = err
                .get("message")
                .and_then(Value::as_str)
                .map_or_else(|| err.to_string(), str::to_owned);
            let retryable_hint = matches!(
                status.as_deref(),
                Some("UNAVAILABLE" | "RESOURCE_EXHAUSTED")
            );
            events.push(NormalizedStreamEvent::InlineError {
                code,
                kind: status,
                message: msg,
                retryable_hint,
            });
            return Ok(events);
        }

        if let Some(block_reason) = payload
            .pointer("/promptFeedback/blockReason")
            .and_then(Value::as_str)
            && !block_reason.is_empty()
            && block_reason != "BLOCK_REASON_UNSPECIFIED"
        {
            self.saw_prompt_block = true;
            self.saw_finish = Some(FinishReason::ContentFilter);
            events.push(NormalizedStreamEvent::Finish(FinishReason::ContentFilter));
            events.push(NormalizedStreamEvent::InlineError {
                code: Some(block_reason.to_owned()),
                kind: Some("promptFeedback".to_owned()),
                message: format!("Gemini blocked prompt: {block_reason}"),
                retryable_hint: false,
            });
            if let Some(usage) = payload.get("usageMetadata")
                && usage.is_object()
            {
                let raw_len = serde_json::to_string(usage).map_or(0, |s| s.len());
                self.accounting.charge_metadata(raw_len, &self.limits)?;
                events.push(NormalizedStreamEvent::Usage(parse_gemini_usage(usage)));
            }
            DecoderAccounting::check_event_vec_len(events.len(), &self.limits)?;
            return Ok(events);
        }
        if self.saw_prompt_block {
            return Ok(events);
        }

        if let Some(candidates) = payload.get("candidates").and_then(Value::as_array) {
            for (pos, cand) in candidates.iter().enumerate() {
                // M-02: filter strictly to candidate index 0.
                let cand_idx = cand
                    .get("index")
                    .and_then(Value::as_u64)
                    .unwrap_or(pos as u64);
                if cand_idx != 0 {
                    continue;
                }
                let raw_finish = cand.get("finishReason").and_then(Value::as_str);
                // M5: suppress ToolCallComplete emitted alongside MALFORMED_FUNCTION_CALL.
                let malformed_fc = matches!(
                    raw_finish,
                    Some("MALFORMED_FUNCTION_CALL" | "UNEXPECTED_TOOL_CALL")
                );

                if let Some(parts) = cand.pointer("/content/parts").and_then(Value::as_array) {
                    for part in parts {
                        self.decode_part(part, malformed_fc, &mut events)?;
                    }
                }

                if let Some(reason) = raw_finish {
                    if malformed_fc {
                        self.saw_finish = Some(FinishReason::Other);
                        events.push(NormalizedStreamEvent::InlineError {
                            code: Some(reason.to_owned()),
                            kind: Some("finishReason".to_owned()),
                            message: format!("Gemini rejected tool call: {reason}"),
                            retryable_hint: false,
                        });
                    } else if reason != "FINISH_REASON_UNSPECIFIED" {
                        let mapped = match reason {
                            "STOP" if self.saw_fc => FinishReason::ToolCalls,
                            "STOP" => FinishReason::Stop,
                            "MAX_TOKENS" => FinishReason::Length,
                            "SAFETY" | "RECITATION" | "BLOCKLIST" | "PROHIBITED_CONTENT"
                            | "SPII" | "IMAGE_SAFETY" => FinishReason::ContentFilter,
                            _ => FinishReason::Other,
                        };
                        let should_emit = match self.saw_finish {
                            None => true,
                            Some(FinishReason::Stop | FinishReason::ToolCalls) => {
                                !matches!(mapped, FinishReason::Stop | FinishReason::ToolCalls)
                            }
                            Some(_) => false,
                        };
                        if should_emit {
                            self.saw_finish = Some(mapped);
                            events.push(NormalizedStreamEvent::Finish(mapped));
                        }
                    }
                }
            }
        }

        if let Some(usage) = payload.get("usageMetadata")
            && usage.is_object()
        {
            let raw_len = serde_json::to_string(usage).map_or(0, |s| s.len());
            self.accounting.charge_metadata(raw_len, &self.limits)?;
            events.push(NormalizedStreamEvent::Usage(parse_gemini_usage(usage)));
        }

        DecoderAccounting::check_event_vec_len(events.len(), &self.limits)?;
        Ok(events)
    }

    fn decode_part(
        &mut self,
        part: &Value,
        suppress_fc: bool,
        events: &mut Vec<NormalizedStreamEvent>,
    ) -> Result<(), DecodeError> {
        self.accounting.charge_content_block(&self.limits)?;
        let is_thought = part
            .get("thought")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let sig = part
            .get("thoughtSignature")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty());

        if is_thought {
            // M5: emit ReasoningDelta only when non-empty; emit thought OpaqueBlock if sig present.
            if let Some(text) = part.get("text").and_then(Value::as_str)
                && !text.is_empty()
            {
                self.accounting.charge_reasoning(text.len(), &self.limits)?;
                self.advance_block_index(1, false);
                events.push(NormalizedStreamEvent::ReasoningDelta(text.to_owned()));
            }
            if let Some(_s) = sig {
                let raw_len = serde_json::to_string(part).map_or(0, |s| s.len());
                self.accounting.charge_metadata(raw_len, &self.limits)?;
                self.accounting.charge_opaque(&self.limits)?;
                self.advance_block_index(4, true);
                events.push(NormalizedStreamEvent::OpaqueBlockComplete(
                    OpaqueBlock::new(
                        self.target.provider_id.clone(),
                        ApiKind::GeminiGenerateContent,
                        "thought",
                        part.clone(),
                    )
                    .with_provenance(
                        self.connection_id.clone(),
                        (!self.target.model_id.trim().is_empty())
                            .then(|| self.target.model_id.clone()),
                    ),
                ));
            }
            return Ok(());
        }

        if let Some(fc) = part.get("functionCall") {
            if suppress_fc {
                return Ok(());
            }
            let wire_name = fc
                .get("name")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    DecodeError::Protocol("Gemini functionCall missing non-empty `name`".to_owned())
                })?;
            let name = match &self.aliases {
                Some(map) => map.resolve_wire_strict(wire_name)?.to_owned(),
                None => wire_name.to_owned(),
            };
            let idx = self.next_fc_index;
            if idx >= self.limits.max_tool_call_slots {
                return Err(DecodeError::LimitExceeded {
                    limit: "max_tool_call_slots",
                    max: self.limits.max_tool_call_slots,
                });
            }
            let id = fc
                .get("id")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map_or_else(
                    || format!("gemini-fc-{}-{idx}-{name}", self.id_seed),
                    str::to_owned,
                );
            if !self.seen_ids.insert(id.clone()) {
                return Err(DecodeError::Protocol(format!(
                    "duplicate Gemini functionCall id `{id}`"
                )));
            }
            let arguments = match fc.get("args") {
                None => ToolCallArguments::Parsed(json!({})),
                Some(val @ Value::Object(_)) => {
                    let arg_bytes = serde_json::to_string(val).map_or(0, |s| s.len());
                    self.accounting
                        .charge_tool_args_replace(0, arg_bytes, &self.limits)?;
                    ToolCallArguments::Parsed(val.clone())
                }
                Some(other) => {
                    let raw = other.to_string();
                    self.accounting
                        .charge_tool_args_replace(0, raw.len(), &self.limits)?;
                    ToolCallArguments::InvalidRaw {
                        raw,
                        error: "Gemini functionCall args must be a JSON object".to_owned(),
                    }
                }
            };
            if let Some(s) = sig {
                self.accounting.charge_metadata(s.len(), &self.limits)?;
            }
            self.next_fc_index += 1;
            self.saw_fc = true;
            self.advance_block_index(3, true);
            // Q2: attach thoughtSignature inline — NO sibling OpaqueBlock!
            events.push(NormalizedStreamEvent::ToolCallComplete {
                index: idx,
                id,
                item_id: None,
                name,
                arguments,
                thought_signature: sig.map(str::to_owned),
            });
            return Ok(());
        }

        if let Some(text) = part.get("text").and_then(Value::as_str)
            && !text.is_empty()
        {
            self.accounting.charge_decoded(text.len(), &self.limits)?;
            let force_new = self.last_text_had_sig || sig.is_some();
            let block_index = self.advance_block_index(0, force_new);
            self.last_text_had_sig = sig.is_some();
            events.push(NormalizedStreamEvent::TextDelta(text.to_owned()));
            if let Some(s) = sig {
                self.accounting.charge_metadata(s.len(), &self.limits)?;
                events.push(NormalizedStreamEvent::TextSignature {
                    block_index,
                    signature: s.to_owned(),
                });
            }
            return Ok(());
        }

        // Standalone thoughtSignature with no thought/text/functionCall.
        if sig.is_some() {
            let raw_len = serde_json::to_string(part).map_or(0, |s| s.len());
            self.accounting.charge_metadata(raw_len, &self.limits)?;
            self.accounting.charge_opaque(&self.limits)?;
            self.advance_block_index(4, true);
            events.push(NormalizedStreamEvent::OpaqueBlockComplete(
                OpaqueBlock::new(
                    self.target.provider_id.clone(),
                    ApiKind::GeminiGenerateContent,
                    "thought_signature",
                    part.clone(),
                )
                .with_provenance(
                    self.connection_id.clone(),
                    (!self.target.model_id.trim().is_empty()).then(|| self.target.model_id.clone()),
                ),
            ));
        }
        Ok(())
    }
}

/// Decodes a non-streaming Gemini `generateContent` JSON body using the same
/// stateful part/finish/promptFeedback logic.
pub(crate) fn decode_completion_json(
    target: &ProviderTarget,
    payload: &Value,
    limits: &DecoderLimits,
    aliases: Option<&ToolAliasMap>,
    connection_id: Option<&str>,
    id_seed: u64,
) -> Result<Vec<NormalizedStreamEvent>, DecodeError> {
    let has_error = payload.get("error").is_some_and(|e| !e.is_null());
    let has_block = payload
        .pointer("/promptFeedback/blockReason")
        .and_then(Value::as_str)
        .is_some_and(|r| !r.is_empty() && r != "BLOCK_REASON_UNSPECIFIED");
    let has_candidates = payload
        .get("candidates")
        .and_then(Value::as_array)
        .is_some_and(|a| !a.is_empty());
    if !has_error && !has_block && !has_candidates {
        return Err(DecodeError::Protocol(
            "non-streaming Gemini response missing `candidates`, `promptFeedback`, or `error`"
                .to_owned(),
        ));
    }
    let mut decoder = GeminiStreamDecoder::new(target.clone(), limits.clone(), id_seed)
        .with_provenance(connection_id.map(str::to_owned));
    if let Some(map) = aliases {
        decoder = decoder.with_tool_aliases(Arc::new(map.clone()));
    }
    decoder.decode_chunk_value(payload)
}

fn parse_gemini_usage(usage: &Value) -> NormalizedUsage {
    let prompt = usage.get("promptTokenCount").and_then(Value::as_u64);
    let cached = usage.get("cachedContentTokenCount").and_then(Value::as_u64);
    let input = prompt.map(|p| p.saturating_sub(cached.unwrap_or(0)));
    let candidates = usage.get("candidatesTokenCount").and_then(Value::as_u64);
    let thoughts = usage.get("thoughtsTokenCount").and_then(Value::as_u64);
    let output = match (candidates, thoughts) {
        (Some(c), Some(t)) => Some(c.saturating_add(t)),
        (Some(c), None) => Some(c),
        (None, Some(t)) => Some(t),
        (None, None) => None,
    };
    let total_tokens_reported = usage.get("totalTokenCount").and_then(Value::as_u64);
    NormalizedUsage {
        input_tokens: input,
        output_tokens: output,
        cached_read_tokens: cached,
        cache_write_tokens: None,
        reasoning_tokens: thoughts,
        total_tokens_reported,
        raw_json: usage.clone(),
    }
}

/// Decodes one parsed Gemini `streamGenerateContent` JSON chunk (stateless compat wrapper).
pub fn decode_sse_json(target: &ProviderTarget, payload: &Value) -> Vec<NormalizedStreamEvent> {
    let mut decoder = GeminiStreamDecoder::new(target.clone(), DecoderLimits::default(), 0);
    decoder.decode_chunk_value(payload).unwrap_or_default()
}
