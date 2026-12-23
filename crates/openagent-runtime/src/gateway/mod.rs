//! Unified Model Provider Gateway layer.
//!
//! Houses concrete `enum` dispatch over [`ApiKind`] (`OpenAiChatCompletions`,
//! `OpenAiResponses`, `AnthropicMessages`, and `GeminiGenerateContent`),
//! multi-line SSE decoding, native model discovery, and pre-delta retry /
//! fallback routing so `freehand.rs` stays lean and provider-agnostic.

pub mod anthropic;
pub mod discovery;
pub mod gemini;
pub mod openai_chat;
pub mod openai_responses;
pub mod router;
pub mod sse;
pub mod transport;

use openagent_protocol::messages::{
    ApiKind, CanonicalMessage, ContinuationState, OmittedBlock, OpaqueBlock, ProviderCompatibility,
    prepare_conversation_for_provider, validate_replay,
};
use openagent_protocol::{
    AuthHeaderMode, EffortLevel, GenerationParams, ModelCapabilities, ProviderId,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Fully resolved provider target passed into request compilation and routing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProviderTarget {
    /// Stable owning provider identifier.
    pub provider_id: ProviderId,
    /// Wire API family used for encoding and decoding.
    pub api_kind: ApiKind,
    /// Provider base URL (normalized before request dispatch).
    pub base_url: String,
    /// Authentication header strategy (applied separately by `apply_auth`).
    pub auth_mode: AuthHeaderMode,
    /// Optional preset label (for example `Bifrost Local`).
    pub provider_preset: Option<String>,
    /// Canonical model identifier.
    pub model_id: String,
    /// Discovered or conservative model capability flags.
    pub capabilities: ModelCapabilities,
}

/// Runtime options passed when compiling a canonical conversation for a target.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CompileOptions {
    /// Trusted system instructions (kept out of conversation transcript).
    pub system_prompt: String,
    /// Tool definitions in OpenAI function-tool schema format.
    pub tools: Vec<Value>,
    /// Whether to request SSE streaming responses.
    pub stream: bool,
    /// Whether to request/forward reasoning output when supported.
    pub stream_reasoning: bool,
    /// Whether to allow parallel tool calls when supported.
    pub enable_parallel_tool_calls: bool,
    /// Validated generation parameters gated by model capabilities.
    pub generation: GenerationParams,
    /// Optional reasoning effort hint gated by `capabilities.reasoning`.
    pub reasoning_effort: Option<EffortLevel>,
    /// Optional continuation state bound to this `(provider_id, api_kind)`.
    pub continuation: Option<ContinuationState>,
}

/// Compiled provider HTTP request ready for `apply_auth` and dispatch.
#[derive(Clone, Debug, PartialEq)]
pub struct CompiledProviderRequest {
    /// Target endpoint URL (never embeds secret query parameters).
    pub url: String,
    /// Non-secret headers required by the wire API (e.g. `anthropic-version`).
    pub headers: Vec<(String, String)>,
    /// Serialized JSON request body.
    pub body: Value,
    /// Opaque blocks skipped because they belonged to another provider/API.
    pub omitted_blocks: Vec<OmittedBlock>,
}

/// Normalized usage accounting extracted from any wire API response or stream.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NormalizedUsage {
    /// Input / prompt tokens.
    pub input_tokens: u64,
    /// Output / completion tokens.
    pub output_tokens: u64,
    /// Cached input read tokens.
    pub cached_read_tokens: u64,
    /// Prompt cache creation / write tokens.
    pub cache_write_tokens: u64,
    /// Reasoning / thought tokens when reported separately.
    pub reasoning_tokens: u64,
    /// Original raw usage JSON object preserved for billing auditability.
    pub raw_json: Value,
}

impl NormalizedUsage {
    /// Total tokens (`input_tokens + output_tokens`).
    pub const fn total_tokens(&self) -> u64 {
        self.input_tokens.saturating_add(self.output_tokens)
    }

    /// Merges non-zero fields from a later usage frame (for example Anthropic
    /// `message_start` followed by `message_delta`).
    pub fn merge_from(&mut self, other: &Self) {
        if other.input_tokens > 0 {
            self.input_tokens = other.input_tokens;
        }
        if other.output_tokens > 0 {
            self.output_tokens = other.output_tokens;
        }
        if other.cached_read_tokens > 0 {
            self.cached_read_tokens = other.cached_read_tokens;
        }
        if other.cache_write_tokens > 0 {
            self.cache_write_tokens = other.cache_write_tokens;
        }
        if other.reasoning_tokens > 0 {
            self.reasoning_tokens = other.reasoning_tokens;
        }
        if !other.raw_json.is_null() {
            self.raw_json = other.raw_json.clone();
        }
    }
}

/// Normalized finish reason across all supported wire APIs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FinishReason {
    /// Natural stop sequence / end of turn.
    Stop,
    /// Model requested tool invocation(s).
    ToolCalls,
    /// Output truncated at max token limit.
    Length,
    /// Blocked by provider safety/content filter.
    ContentFilter,
    /// Other provider-specific stop reason.
    Other,
}

/// Normalized streaming event decoded from any provider SSE frame or JSON reply.
#[derive(Clone, Debug, PartialEq)]
pub enum NormalizedStreamEvent {
    /// Incremental assistant text content.
    TextDelta(String),
    /// Incremental reasoning / thinking text content.
    ReasoningDelta(String),
    /// Complete opaque provider block (for example Anthropic `thinking` +
    /// `signature`, `redacted_thinking`, OpenAI Responses `reasoning`, Gemini
    /// `thought_signature`).
    OpaqueBlockComplete(OpaqueBlock),
    /// Incremental tool call fragment.
    ToolCallDelta {
        /// Zero-based tool call index within the assistant turn.
        index: usize,
        /// Optional provider tool call ID.
        id: Option<String>,
        /// Optional tool function name fragment.
        name: Option<String>,
        /// Optional raw JSON arguments fragment.
        arguments_delta: String,
    },
    /// Complete tool call block emitted in a single frame (e.g. Gemini).
    ToolCallComplete {
        /// Zero-based index within the turn.
        index: usize,
        /// Stable tool call ID.
        id: String,
        /// Tool function name.
        name: String,
        /// Parsed JSON arguments object.
        arguments: Value,
    },
    /// Normalized token usage metrics.
    Usage(NormalizedUsage),
    /// Updated provider continuation state (`response.id` etc.).
    ContinuationUpdate {
        /// Provider response identifier to record in [`ContinuationState`].
        response_id: String,
    },
    /// Stream reached a terminal stop reason.
    Finish(FinishReason),
    /// Provider reported an inline error frame.
    Error(String),
}

/// Concrete enum adapter dispatching directly on [`ApiKind`] (no `dyn` traits).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProviderAdapter {
    /// OpenAI Chat Completions (`/chat/completions`).
    OpenAiChatCompletions,
    /// OpenAI Responses (`/responses`).
    OpenAiResponses,
    /// Anthropic Messages (`/v1/messages`).
    AnthropicMessages,
    /// Gemini `generateContent` / `streamGenerateContent?alt=sse`.
    GeminiGenerateContent,
}

impl ProviderAdapter {
    /// Selects the concrete adapter matching `api_kind`.
    pub const fn for_api_kind(api_kind: ApiKind) -> Self {
        match api_kind {
            ApiKind::OpenAiChatCompletions => Self::OpenAiChatCompletions,
            ApiKind::OpenAiResponses => Self::OpenAiResponses,
            ApiKind::AnthropicMessages => Self::AnthropicMessages,
            ApiKind::GeminiGenerateContent => Self::GeminiGenerateContent,
        }
    }

    /// Prepares canonical messages for `target` (omitting incompatible opaque
    /// blocks without mutating the stored conversation), validates replay
    /// invariants, and compiles the wire request.
    ///
    /// # Errors
    ///
    /// Returns a human-readable error if replay validation fails or
    /// continuation state does not match `target`.
    pub fn compile(
        self,
        target: &ProviderTarget,
        stored_messages: &[CanonicalMessage],
        options: &CompileOptions,
    ) -> Result<CompiledProviderRequest, String> {
        let compatibility = ProviderCompatibility::none();
        let prepared = prepare_conversation_for_provider(
            stored_messages,
            &target.provider_id,
            target.api_kind,
            &compatibility,
        );
        validate_replay(&prepared.messages)
            .map_err(|err| format!("Canonical replay validation failed: {err}"))?;
        if let Some(cont) = &options.continuation {
            cont.ensure_compatible(&target.provider_id, target.api_kind)
                .map_err(|err| format!("Incompatible continuation state: {err}"))?;
        }

        let mut compiled = match self {
            Self::OpenAiChatCompletions => {
                openai_chat::compile_request(target, &prepared.messages, options)
            }
            Self::OpenAiResponses => {
                openai_responses::compile_request(target, &prepared.messages, options)
            }
            Self::AnthropicMessages => {
                anthropic::compile_request(target, &prepared.messages, options)
            }
            Self::GeminiGenerateContent => {
                gemini::compile_request(target, &prepared.messages, options)
            }
        };
        compiled.omitted_blocks = prepared.omitted;
        Ok(compiled)
    }

    /// Decodes one parsed SSE frame (`event_name`, `data`) into zero or more
    /// normalized stream events.
    pub fn decode_sse_frame(
        self,
        target: &ProviderTarget,
        event_name: Option<&str>,
        data: &str,
    ) -> Vec<NormalizedStreamEvent> {
        let trimmed = data.trim();
        if trimmed.is_empty() {
            return Vec::new();
        }
        if trimmed == "[DONE]" {
            return vec![NormalizedStreamEvent::Finish(FinishReason::Stop)];
        }
        let Ok(payload) = serde_json::from_str::<Value>(trimmed) else {
            return Vec::new();
        };
        match self {
            Self::OpenAiChatCompletions => openai_chat::decode_sse_json(&payload),
            Self::OpenAiResponses => {
                openai_responses::decode_sse_json(target, event_name, &payload)
            }
            Self::AnthropicMessages => anthropic::decode_sse_json(target, event_name, &payload),
            Self::GeminiGenerateContent => gemini::decode_sse_json(target, &payload),
        }
    }
}

/// Converts an OpenAI-style function tool JSON definition into `(name, description, parameters)`.
pub(crate) fn extract_function_tool(tool: &Value) -> Option<(&str, &str, Value)> {
    let func = tool.get("function").unwrap_or(tool);
    let name = func.get("name")?.as_str()?;
    let description = func
        .get("description")
        .and_then(Value::as_str)
        .unwrap_or("");
    let parameters = func
        .get("parameters")
        .cloned()
        .unwrap_or_else(|| serde_json::json!({ "type": "object", "properties": {} }));
    Some((name, description, parameters))
}

/// Computes an approximate Anthropic thinking budget token count from [`EffortLevel`].
pub(crate) const fn thinking_budget_for_effort(effort: EffortLevel) -> u64 {
    match effort {
        EffortLevel::Low => 1_024,
        EffortLevel::Medium => 4_096,
        EffortLevel::High => 16_384,
        _ => 4_096,
    }
}

#[cfg(test)]
mod tests;
