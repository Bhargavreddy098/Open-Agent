//! Shared stateful stream decoder skeleton, execution eligibility, and strict
//! tool-argument validation.
//!
//! Deliberately has **zero** dependencies on `crate::gateway::client`.

use crate::gateway::alias::ToolAliasMap;
use crate::gateway::limits::{DecodeError, DecoderLimits};
use crate::gateway::{NormalizedStreamEvent, ProviderTarget, ToolCallArguments};
use serde_json::{Value, json};
use std::sync::Arc;

/// Whether syntactically valid tool calls may be executed after stream finalization.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ToolExecutionEligibility {
    /// Semantic terminal state permits executing parsed tool calls.
    Eligible,
    /// One or more safety/terminal conditions forbid executing **any** tool call.
    Blocked(ToolBlockReason),
}

/// Specific reason tool execution is forbidden for a response.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ToolBlockReason {
    /// Request was cancelled.
    Cancelled,
    /// Stream ended unexpectedly without a semantic terminal event.
    UnexpectedEof,
    /// Response hit `Length` or `Incomplete`.
    IncompleteOutput,
    /// Response was blocked by provider safety/content filter.
    ContentFiltered,
    /// Model refused the request.
    Refusal,
    /// Provider emitted an inline error.
    ProviderError,
    /// Provider emitted `MALFORMED_FUNCTION_CALL` or `UNEXPECTED_TOOL_CALL`.
    MalformedFunctionCall,
    /// One or more tool calls carried invalid/non-object/truncated arguments.
    InvalidArguments,
    /// No terminal finish event was observed.
    MissingTerminalEvent,
}

/// Shared per-decoder payload-byte and slot-count accounting (checked against [`DecoderLimits`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct DecoderAccounting {
    pub(crate) total_decoded_bytes: usize,
    pub(crate) reasoning_bytes: usize,
    pub(crate) metadata_bytes: usize,
    pub(crate) tool_args_total_bytes: usize,
    pub(crate) opaque_blocks: usize,
    pub(crate) content_blocks: usize,
    pub(crate) extension_events: usize,
}

impl DecoderAccounting {
    pub(crate) fn charge_decoded(
        &mut self,
        delta: usize,
        limits: &DecoderLimits,
    ) -> Result<(), DecodeError> {
        let next = self.total_decoded_bytes.saturating_add(delta);
        if next > limits.max_total_decoded_bytes {
            return Err(DecodeError::LimitExceeded {
                limit: "max_total_decoded_bytes",
                max: limits.max_total_decoded_bytes,
            });
        }
        self.total_decoded_bytes = next;
        Ok(())
    }

    pub(crate) fn charge_reasoning(
        &mut self,
        delta: usize,
        limits: &DecoderLimits,
    ) -> Result<(), DecodeError> {
        let next = self.reasoning_bytes.saturating_add(delta);
        if next > limits.max_reasoning_buffer_bytes {
            return Err(DecodeError::LimitExceeded {
                limit: "max_reasoning_buffer_bytes",
                max: limits.max_reasoning_buffer_bytes,
            });
        }
        self.charge_decoded(delta, limits)?;
        self.reasoning_bytes = next;
        Ok(())
    }

    pub(crate) fn charge_metadata(
        &mut self,
        delta: usize,
        limits: &DecoderLimits,
    ) -> Result<(), DecodeError> {
        let next = self.metadata_bytes.saturating_add(delta);
        if next > limits.max_metadata_bytes {
            return Err(DecodeError::LimitExceeded {
                limit: "max_metadata_bytes",
                max: limits.max_metadata_bytes,
            });
        }
        self.charge_decoded(delta, limits)?;
        self.metadata_bytes = next;
        Ok(())
    }

    /// Charges tool-argument bytes using exact delta-accounting when replacing
    /// a previously streamed slot with its completed form.
    pub(crate) fn charge_tool_args_replace(
        &mut self,
        old_bytes: usize,
        new_bytes: usize,
        limits: &DecoderLimits,
    ) -> Result<(), DecodeError> {
        if new_bytes > limits.max_tool_args_bytes_per_call {
            return Err(DecodeError::LimitExceeded {
                limit: "max_tool_args_bytes_per_call",
                max: limits.max_tool_args_bytes_per_call,
            });
        }
        let next_total = self
            .tool_args_total_bytes
            .checked_sub(old_bytes)
            .ok_or_else(|| {
                DecodeError::Protocol(format!(
                    "decoder accounting underflow: tool_args_total_bytes ({}) < old_bytes ({old_bytes})",
                    self.tool_args_total_bytes
                ))
            })?
            .saturating_add(new_bytes);
        if next_total > limits.max_tool_args_bytes_total {
            return Err(DecodeError::LimitExceeded {
                limit: "max_tool_args_bytes_total",
                max: limits.max_tool_args_bytes_total,
            });
        }
        let next_decoded = self
            .total_decoded_bytes
            .checked_sub(old_bytes)
            .ok_or_else(|| {
                DecodeError::Protocol(format!(
                    "decoder accounting underflow: total_decoded_bytes ({}) < old_bytes ({old_bytes})",
                    self.total_decoded_bytes
                ))
            })?
            .saturating_add(new_bytes);
        if next_decoded > limits.max_total_decoded_bytes {
            return Err(DecodeError::LimitExceeded {
                limit: "max_total_decoded_bytes",
                max: limits.max_total_decoded_bytes,
            });
        }
        self.tool_args_total_bytes = next_total;
        self.total_decoded_bytes = next_decoded;
        Ok(())
    }

    pub(crate) fn charge_opaque(&mut self, limits: &DecoderLimits) -> Result<(), DecodeError> {
        let next = self.opaque_blocks.saturating_add(1);
        if next > limits.max_opaque_blocks {
            return Err(DecodeError::LimitExceeded {
                limit: "max_opaque_blocks",
                max: limits.max_opaque_blocks,
            });
        }
        self.opaque_blocks = next;
        Ok(())
    }

    pub(crate) fn charge_content_block(
        &mut self,
        limits: &DecoderLimits,
    ) -> Result<(), DecodeError> {
        let next = self.content_blocks.saturating_add(1);
        if next > limits.max_content_blocks {
            return Err(DecodeError::LimitExceeded {
                limit: "max_content_blocks",
                max: limits.max_content_blocks,
            });
        }
        self.content_blocks = next;
        Ok(())
    }

    pub(crate) fn charge_extension(&mut self, limits: &DecoderLimits) -> Result<(), DecodeError> {
        if self.extension_events >= limits.max_extension_events {
            return Err(DecodeError::LimitExceeded {
                limit: "max_extension_events",
                max: limits.max_extension_events,
            });
        }
        self.extension_events += 1;
        Ok(())
    }

    pub(crate) fn check_event_vec_len(
        len: usize,
        limits: &DecoderLimits,
    ) -> Result<(), DecodeError> {
        if len > limits.max_event_vec_len {
            return Err(DecodeError::LimitExceeded {
                limit: "max_event_vec_len",
                max: limits.max_event_vec_len,
            });
        }
        Ok(())
    }
}

/// Strictly parses accumulated JSON tool-call arguments without coercing
/// malformed, non-object, or unterminated input into executable `{}`.
pub(crate) fn parse_tool_args_strict(raw: &str, terminated_cleanly: bool) -> ToolCallArguments {
    if !terminated_cleanly {
        return ToolCallArguments::InvalidRaw {
            raw: raw.to_owned(),
            error: "tool call argument stream did not terminate cleanly".to_owned(),
        };
    }
    let trimmed = raw.trim_matches(|c| matches!(c, ' ' | '\t' | '\n' | '\r'));
    if trimmed.is_empty() {
        return ToolCallArguments::Parsed(json!({}));
    }
    match serde_json::from_str::<Value>(trimmed) {
        Ok(val @ Value::Object(_)) => ToolCallArguments::Parsed(val),
        Ok(_) => ToolCallArguments::InvalidRaw {
            raw: raw.to_owned(),
            error: "tool arguments must be a JSON object".to_owned(),
        },
        Err(err) => ToolCallArguments::InvalidRaw {
            raw: raw.to_owned(),
            error: err.to_string(),
        },
    }
}

/// Resolves the canonical SSE event kind preferring `payload.type` over generic
/// `event: message`, and rejecting contradictory specific event names (M-03).
pub(crate) fn resolve_event_kind<'a>(
    event_name: Option<&'a str>,
    payload: &'a Value,
) -> Result<Option<&'a str>, DecodeError> {
    let payload_type = payload
        .get("type")
        .and_then(Value::as_str)
        .filter(|t| !t.is_empty());
    let specific_header = event_name.filter(|name| !name.is_empty() && *name != "message");
    match (specific_header, payload_type) {
        (Some(hdr), Some(body)) if hdr != body => Err(DecodeError::Protocol(format!(
            "contradictory SSE event name `{hdr}` and payload.type `{body}`"
        ))),
        (Some(hdr), _) => Ok(Some(hdr)),
        (None, Some(body)) => Ok(Some(body)),
        (None, None) => Ok(None),
    }
}

/// Closed 4-variant stateful stream decoder dispatching directly to each
/// protocol adapter's stateful decoder (zero `gateway::client` imports).
pub(crate) enum StreamDecoder {
    OpenAiChat(crate::gateway::openai_chat::ChatStreamDecoder),
    OpenAiResponses(crate::gateway::openai_responses::ResponsesStreamDecoder),
    Anthropic(crate::gateway::anthropic::AnthropicStreamDecoder),
    Gemini(crate::gateway::gemini::GeminiStreamDecoder),
}

impl StreamDecoder {
    /// Creates a fresh decoder instance bound to `target` with explicit limits and `id_seed`.
    pub(crate) fn new(target: &ProviderTarget, limits: DecoderLimits, id_seed: u64) -> Self {
        use openagent_protocol::messages::ApiKind;
        match target.api_kind {
            ApiKind::OpenAiChatCompletions => Self::OpenAiChat(
                crate::gateway::openai_chat::ChatStreamDecoder::new(target.clone(), limits),
            ),
            ApiKind::OpenAiResponses => Self::OpenAiResponses(
                crate::gateway::openai_responses::ResponsesStreamDecoder::new(
                    target.clone(),
                    limits,
                ),
            ),
            ApiKind::AnthropicMessages => Self::Anthropic(
                crate::gateway::anthropic::AnthropicStreamDecoder::new(target.clone(), limits),
            ),
            ApiKind::GeminiGenerateContent => Self::Gemini(
                crate::gateway::gemini::GeminiStreamDecoder::new(target.clone(), limits, id_seed),
            ),
        }
    }

    /// Attaches a shared [`ToolAliasMap`] for strict reverse tool-name resolution.
    pub(crate) fn with_tool_aliases(self, aliases: Arc<ToolAliasMap>) -> Self {
        match self {
            Self::OpenAiChat(d) => Self::OpenAiChat(d.with_tool_aliases(aliases)),
            Self::OpenAiResponses(d) => Self::OpenAiResponses(d.with_tool_aliases(aliases)),
            Self::Anthropic(d) => Self::Anthropic(d.with_tool_aliases(aliases)),
            Self::Gemini(d) => Self::Gemini(d.with_tool_aliases(aliases)),
        }
    }

    /// Attaches owning connection provenance for decoded opaque blocks.
    pub(crate) fn with_provenance(self, connection_id: Option<String>) -> Self {
        let normalized = connection_id.filter(|s| !s.trim().is_empty());
        match self {
            Self::OpenAiChat(d) => Self::OpenAiChat(d.with_provenance(normalized)),
            Self::OpenAiResponses(d) => Self::OpenAiResponses(d.with_provenance(normalized)),
            Self::Anthropic(d) => Self::Anthropic(d.with_provenance(normalized)),
            Self::Gemini(d) => Self::Gemini(d.with_provenance(normalized)),
        }
    }

    /// Decodes one SSE frame into zero or more normalized stream events.
    pub(crate) fn push_frame(
        &mut self,
        event_name: Option<&str>,
        data: &str,
    ) -> Result<Vec<NormalizedStreamEvent>, DecodeError> {
        match self {
            Self::OpenAiChat(d) => d.push_frame(data),
            Self::OpenAiResponses(d) => d.push_frame(event_name, data),
            Self::Anthropic(d) => d.push_frame(event_name, data),
            Self::Gemini(d) => d.push_frame(data),
        }
    }

    /// Validates terminal state at EOF and emits any final pending events.
    pub(crate) fn finish_stream(&mut self) -> Result<Vec<NormalizedStreamEvent>, DecodeError> {
        match self {
            Self::OpenAiChat(d) => d.finish_stream(),
            Self::OpenAiResponses(d) => d.finish_stream(),
            Self::Anthropic(d) => d.finish_stream(),
            Self::Gemini(d) => d.finish_stream(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_tool_args_strict_distinguishes_zero_arg_from_malformed_and_non_object() {
        assert_eq!(
            parse_tool_args_strict("", true),
            ToolCallArguments::Parsed(json!({}))
        );
        assert_eq!(
            parse_tool_args_strict("   ", true),
            ToolCallArguments::Parsed(json!({}))
        );
        assert!(matches!(
            parse_tool_args_strict("", false),
            ToolCallArguments::InvalidRaw { .. }
        ));
        assert!(matches!(
            parse_tool_args_strict("{\"a\":", true),
            ToolCallArguments::InvalidRaw { .. }
        ));
        assert!(matches!(
            parse_tool_args_strict("[1,2,3]", true),
            ToolCallArguments::InvalidRaw { .. }
        ));
        assert!(matches!(
            parse_tool_args_strict("\"hello\"", true),
            ToolCallArguments::InvalidRaw { .. }
        ));
        assert_eq!(
            parse_tool_args_strict("{\"a\":1}", true),
            ToolCallArguments::Parsed(json!({"a": 1}))
        );
    }

    #[test]
    fn resolve_event_kind_prefers_payload_type_over_generic_message() {
        let p = json!({ "type": "response.completed" });
        assert_eq!(
            resolve_event_kind(Some("message"), &p).ok().flatten(),
            Some("response.completed")
        );
        assert!(matches!(
            resolve_event_kind(Some("response.failed"), &p),
            Err(DecodeError::Protocol(_))
        ));
        let empty_type = json!({ "type": "" });
        assert_eq!(
            resolve_event_kind(Some("message"), &empty_type)
                .ok()
                .flatten(),
            None
        );
    }

    #[test]
    fn charge_tool_args_replace_rejects_underflow_without_mutating() {
        let limits = DecoderLimits::default();
        let mut acc = DecoderAccounting::default();
        assert!(acc.charge_tool_args_replace(0, 10, &limits).is_ok());
        assert!(matches!(
            acc.charge_tool_args_replace(20, 5, &limits),
            Err(DecodeError::Protocol(_))
        ));
        assert_eq!(acc.tool_args_total_bytes, 10);
        assert_eq!(acc.total_decoded_bytes, 10);
    }
}
