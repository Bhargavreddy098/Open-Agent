//! Unified Model Provider Gateway layer.
//!
//! Houses concrete `enum` dispatch over [`ApiKind`] (`OpenAiChatCompletions`,
//! `OpenAiResponses`, `AnthropicMessages`, and `GeminiGenerateContent`),
//! multi-line SSE decoding, native model discovery, and pre-delta retry /
//! fallback routing so `freehand.rs` stays lean and provider-agnostic.

pub(crate) mod accumulate;
pub(crate) mod alias;
pub mod anthropic;
pub(crate) mod client;
pub(crate) mod decoder;
pub mod discovery;
pub mod gemini;
pub mod handle;
pub(crate) mod limits;
pub mod managed;
pub mod openai_chat;
pub mod openai_responses;
pub(crate) mod recovery_types;
pub mod router;
pub(crate) mod schema;
pub mod sse;
pub(crate) mod target;
pub mod transport;
pub(crate) mod url;

pub use target::{MAX_OUTBOUND_REQUEST_BYTES, ProviderTarget, ToolResultRepresentation};

use openagent_protocol::messages::{
    ApiKind, CanonicalMessage, ContinuationState, OmittedBlock, OpaqueBlock, ProviderCompatibility,
    ReplayValidationError, TargetProvenance, prepare_conversation_for_provider_with_provenance,
    validate_replay,
};
use openagent_protocol::{EffortLevel, GenerationParams};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Explicit tool-choice directive passed to provider request compilers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToolChoice {
    /// Let the model choose between text and tool calls.
    Auto,
    /// Forbid calling any tool.
    None,
    /// Force calling at least one tool.
    Required,
    /// Force calling a specific tool by declared name.
    Named(String),
}

/// Requested output format / structured-output schema.
#[derive(Clone, Debug, PartialEq)]
pub enum ResponseFormat {
    /// Standard free-form text output.
    Text,
    /// Generic valid JSON object output.
    JsonObject,
    /// JSON matching the supplied JSON Schema.
    JsonSchema {
        /// Schema identifier required by OpenAI-style structured outputs.
        name: String,
        /// JSON Schema document.
        schema: Value,
        /// Whether strict schema adherence is requested.
        strict: bool,
    },
}

/// Parsed vs verbatim-invalid tool call arguments.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ToolCallArguments {
    /// Legitimate JSON object (including `{}` for verified zero-arg tools).
    Parsed(Value),
    /// Malformed, non-object, truncated, cancelled, or incomplete tool arguments.
    /// Calls carrying `InvalidRaw` must **never** be executed.
    InvalidRaw {
        /// Verbatim raw argument text received from the provider.
        raw: String,
        /// Validation or parse failure reason.
        error: String,
    },
}

/// Wire-level reasoning/thinking enablement independent of UI `stream_reasoning`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReasoningMode {
    /// Explicitly disable wire reasoning/thinking where supported.
    Disabled,
    /// Explicitly enable wire reasoning/thinking with optional effort or budget.
    Enabled {
        /// Optional effort hint.
        effort: Option<EffortLevel>,
        /// Optional provider-specific thinking token budget.
        budget_tokens: Option<u64>,
    },
}

/// Typed error returned by checked request compilation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CompileError {
    /// Canonical conversation replay validation failed.
    Replay(ReplayValidationError),
    /// Tool result lacked `toolName` and could not be matched to a prior `ToolCall`.
    UnresolvedToolName {
        /// Identifier of the unresolved tool call.
        tool_call_id: String,
    },
    /// Tool result `toolName` conflicted with the prior `ToolCall.name`.
    ToolNameMismatch {
        /// Identifier of the conflicting tool call.
        tool_call_id: String,
        /// Expected tool name from the original `ToolCall`.
        expected: String,
        /// Actual tool name supplied on the `ToolResult`.
        actual: String,
    },
    /// A tool schema could not be translated cleanly without losing constraints.
    UnsupportedSchema {
        /// Name of the tool whose schema failed translation.
        tool_name: String,
        /// Schema keyword that triggered rejection.
        keyword: String,
        /// Human-readable reason for rejection.
        detail: String,
    },
    /// Requested feature is unsupported on the target wire API or capabilities.
    UnsupportedFeature {
        /// Target wire API.
        api_kind: ApiKind,
        /// Feature name.
        feature: &'static str,
        /// Human-readable explanation.
        detail: String,
    },
    /// Conflicting or unsatisfiable request options.
    ConflictingOptions(String),
    /// Invalid tool definition or unsafe `rawArguments` tool call replay.
    InvalidToolDefinition {
        /// Index of the offending tool definition or message block.
        index: usize,
        /// Reason the definition was rejected.
        reason: String,
    },
    /// All messages were omitted as incompatible leaving nothing to send.
    EmptyConversationAfterOmission,
    /// Message role ordering violated the target wire contract.
    InvalidRoleOrder(String),
    /// Ambiguous or conflicting canonical metadata prevented safe replay.
    MetadataConflict {
        /// Offending field name.
        field: &'static str,
        /// Conflict explanation.
        detail: String,
    },
    /// Extending an immutable external [`alias::ToolAliasMap`] collided (`HR1-8`).
    AliasCollision {
        /// Conflict explanation.
        detail: String,
    },
    /// Multimodal tool result cannot be encoded losslessly on the target API/model (`P8`).
    UnsupportedMultimodalToolResult {
        /// Target wire API.
        api_kind: ApiKind,
        /// Originating tool call identifier.
        tool_call_id: String,
        /// Human-readable explanation.
        detail: String,
    },
    /// Aggregate multimodal tool-result payload exceeded per-turn wire-byte limits.
    MultimodalLimitExceeded {
        /// Human-readable explanation (never embeds raw base64 payloads).
        detail: String,
    },
}

impl std::fmt::Display for CompileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Replay(err) => write!(f, "Canonical replay validation failed: {err}"),
            Self::UnresolvedToolName { tool_call_id } => {
                write!(f, "Unresolved tool name for tool_call_id `{tool_call_id}`")
            }
            Self::ToolNameMismatch {
                tool_call_id,
                expected,
                actual,
            } => write!(
                f,
                "Tool name mismatch for `{tool_call_id}`: expected `{expected}`, got `{actual}`"
            ),
            Self::UnsupportedSchema {
                tool_name,
                keyword,
                detail,
            } => write!(
                f,
                "Unsupported schema for tool `{tool_name}` (keyword `{keyword}`): {detail}"
            ),
            Self::UnsupportedFeature {
                api_kind,
                feature,
                detail,
            } => write!(
                f,
                "Unsupported feature `{feature}` for {}: {detail}",
                api_kind.as_str()
            ),
            Self::ConflictingOptions(msg) => write!(f, "Conflicting compile options: {msg}"),
            Self::InvalidToolDefinition { index, reason } => {
                write!(f, "Invalid tool definition at index {index}: {reason}")
            }
            Self::EmptyConversationAfterOmission => {
                f.write_str("Conversation became empty after omitting incompatible blocks")
            }
            Self::InvalidRoleOrder(msg) => write!(f, "Invalid role order: {msg}"),
            Self::MetadataConflict { field, detail } => {
                write!(f, "Metadata conflict on `{field}`: {detail}")
            }
            Self::AliasCollision { detail } => {
                write!(f, "Tool alias collision: {detail}")
            }
            Self::UnsupportedMultimodalToolResult {
                api_kind,
                tool_call_id,
                detail,
            } => write!(
                f,
                "Unsupported multimodal tool result `{tool_call_id}` for {}: {detail}",
                api_kind.as_str()
            ),
            Self::MultimodalLimitExceeded { detail } => {
                write!(f, "Multimodal tool result limit exceeded: {detail}")
            }
        }
    }
}

impl std::error::Error for CompileError {}

/// Runtime options passed when compiling a canonical conversation for a target.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CompileOptions {
    /// Trusted system instructions (kept out of conversation transcript).
    pub system_prompt: String,
    /// Tool definitions in `OpenAI` function-tool schema format.
    pub tools: Vec<Value>,
    /// Optional explicit tool choice constraint.
    pub tool_choice: Option<ToolChoice>,
    /// Optional structured output format constraint.
    pub response_format: Option<ResponseFormat>,
    /// Whether to request SSE streaming responses.
    pub stream: bool,
    /// Wire-level reasoning/thinking enablement & effort (independent of UI visibility).
    pub reasoning_mode: Option<ReasoningMode>,
    /// Controls UI presentation/forwarding of visible reasoning deltas ONLY;
    /// never suppresses signatures, encrypted content, or replay metadata.
    pub stream_reasoning: bool,
    /// Whether to allow parallel tool calls when supported.
    pub enable_parallel_tool_calls: bool,
    /// Validated generation parameters gated by model capabilities.
    pub generation: GenerationParams,
    /// Legacy reasoning effort hint superseded when `reasoning_mode` is `Some`.
    pub reasoning_effort: Option<EffortLevel>,
    /// Optional `anthropic-beta` header values attached on Anthropic requests.
    pub anthropic_beta: Vec<String>,
    /// Request stateless `OpenAI` Responses (`store: false` + encrypted reasoning include).
    pub stateless_responses: bool,
    /// Optional connection ID for replay provenance (wired from `GatewayExecutionConfig`).
    pub connection_id: Option<String>,
    /// Optional discovered model maximum output token limit.
    pub max_output_tokens: Option<u64>,
    /// Optional continuation state bound to this `(provider_id, api_kind)`.
    pub continuation: Option<ContinuationState>,
    /// When `true`, reject lossy multimodal tool-result downgrades with a typed error (`P8`).
    pub require_lossless_tool_results: bool,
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
    /// Per-tool-result representation fidelity records (`P8`).
    pub tool_result_representations: Vec<ToolResultRepresentation>,
    /// Deterministic bidirectional tool-name alias map bound to this compiled request.
    pub(crate) aliases: std::sync::Arc<alias::ToolAliasMap>,
    /// Optional owning connection identifier threaded to decoders for replay provenance.
    pub(crate) connection_id: Option<String>,
}

/// Normalized usage accounting extracted from any wire API response or stream.
///
/// Buckets are mutually exclusive for billing:
/// - `input_tokens` = uncached billable input tokens
/// - `cached_read_tokens` = cache-read input tokens
/// - `cache_write_tokens` = cache-creation input tokens
/// - `output_tokens` = billable output tokens (including reasoning when billed at output rate)
/// - `reasoning_tokens` = informational subset (never added twice to `output_tokens`)
///
/// `None` means the provider did not report that bucket (unknown != explicit `Some(0)`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NormalizedUsage {
    /// Uncached billable input / prompt tokens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_tokens: Option<u64>,
    /// Billable output / completion tokens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_tokens: Option<u64>,
    /// Cached input read tokens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cached_read_tokens: Option<u64>,
    /// Prompt cache creation / write tokens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_write_tokens: Option<u64>,
    /// Reasoning / thought tokens when reported separately (informational subset).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_tokens: Option<u64>,
    /// Optional provider-reported total tokens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_tokens_reported: Option<u64>,
    /// Original raw usage JSON object preserved for billing auditability.
    pub raw_json: Value,
}

impl NormalizedUsage {
    /// Inclusive prompt/context window token count (`input + cached_read + cache_write`).
    pub const fn context_input_tokens(&self) -> u64 {
        let inp = match self.input_tokens {
            Some(v) => v,
            None => 0,
        };
        let cr = match self.cached_read_tokens {
            Some(v) => v,
            None => 0,
        };
        let cw = match self.cache_write_tokens {
            Some(v) => v,
            None => 0,
        };
        inp.saturating_add(cr).saturating_add(cw)
    }

    /// Total billable tokens (`context_input_tokens + output_tokens`).
    pub const fn total_tokens(&self) -> u64 {
        let out = match self.output_tokens {
            Some(v) => v,
            None => 0,
        };
        self.context_input_tokens().saturating_add(out)
    }

    /// Returns `true` when any token bucket (including cache-only frames) was reported.
    pub const fn has_any_tokens(&self) -> bool {
        self.input_tokens.is_some()
            || self.output_tokens.is_some()
            || self.cached_read_tokens.is_some()
            || self.cache_write_tokens.is_some()
            || self.reasoning_tokens.is_some()
            || self.total_tokens_reported.is_some()
    }

    /// Merges present `Some(_)` fields and recursively deep-merges `raw_json` object keys,
    /// returning `LimitExceeded` if the merged raw metadata exceeds `max_metadata_bytes`
    /// or `Protocol` if a non-object attempts to overwrite a nested object.
    pub(crate) fn merge_from_bounded(
        &mut self,
        other: &Self,
        max_metadata_bytes: usize,
    ) -> Result<(), limits::DecodeError> {
        fn merge_objects(
            target: &mut serde_json::Map<String, Value>,
            incoming: &serde_json::Map<String, Value>,
            depth: usize,
        ) -> Result<(), limits::DecodeError> {
            const MAX_USAGE_MERGE_DEPTH: usize = 32;
            if depth >= MAX_USAGE_MERGE_DEPTH {
                return Err(limits::DecodeError::Protocol(
                    "usage raw_json exceeded maximum nesting depth".to_owned(),
                ));
            }
            for (k, v) in incoming {
                match (target.get_mut(k), v) {
                    (Some(Value::Object(existing_child)), Value::Object(incoming_child)) => {
                        merge_objects(existing_child, incoming_child, depth + 1)?;
                    }
                    (Some(Value::Object(_)), non_obj) if !non_obj.is_null() => {
                        return Err(limits::DecodeError::Protocol(format!(
                            "usage raw_json field `{k}` cannot replace nested object with non-object"
                        )));
                    }
                    (Some(Value::Object(_)), Value::Null) => {
                        // Preserve existing nested object when incremental frame omits it as null.
                    }
                    _ => {
                        target.insert(k.clone(), v.clone());
                    }
                }
            }
            Ok(())
        }

        let mut candidate_raw = if other.raw_json.is_null() {
            None
        } else {
            match (&self.raw_json, &other.raw_json) {
                (Value::Object(existing), Value::Object(incoming)) => {
                    let mut merged = existing.clone();
                    merge_objects(&mut merged, incoming, 0)?;
                    Some(Value::Object(merged))
                }
                (Value::Object(_), _) => {
                    return Err(limits::DecodeError::Protocol(
                        "usage raw_json cannot replace root object with non-object".to_owned(),
                    ));
                }
                _ => Some(other.raw_json.clone()),
            }
        };
        if let Some(raw) = &candidate_raw {
            let len = serde_json::to_string(raw)
                .map_err(|err| {
                    limits::DecodeError::Protocol(format!(
                        "failed to serialize usage raw_json: {err}"
                    ))
                })?
                .len();
            if len > max_metadata_bytes {
                return Err(limits::DecodeError::LimitExceeded {
                    limit: "max_metadata_bytes",
                    max: max_metadata_bytes,
                });
            }
        }
        if other.input_tokens.is_some() {
            self.input_tokens = other.input_tokens;
        }
        if other.output_tokens.is_some() {
            self.output_tokens = other.output_tokens;
        }
        if other.cached_read_tokens.is_some() {
            self.cached_read_tokens = other.cached_read_tokens;
        }
        if other.cache_write_tokens.is_some() {
            self.cache_write_tokens = other.cache_write_tokens;
        }
        if other.reasoning_tokens.is_some() {
            self.reasoning_tokens = other.reasoning_tokens;
        }
        if other.total_tokens_reported.is_some() {
            self.total_tokens_reported = other.total_tokens_reported;
        }
        if let Some(raw) = candidate_raw.take() {
            self.raw_json = raw;
        }
        Ok(())
    }

    /// Merges present `Some(_)` fields and deep-merges `raw_json` object keys
    /// using the default decoder metadata budget.
    pub fn merge_from(&mut self, other: &Self) {
        let _ = self.merge_from_bounded(other, limits::DecoderLimits::default().max_metadata_bytes);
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
    /// Model refused the request.
    Refusal,
    /// Stream/response ended incompletely (e.g. `response.incomplete` or `[DONE]` without reason).
    Incomplete,
    /// Server-side turn pause (e.g. Anthropic `stop_reason: "pause_turn"`).
    PauseTurn,
    /// Other provider-specific stop reason.
    Other,
}

/// Normalized streaming event decoded from any provider SSE frame or JSON reply.
#[derive(Clone, Debug, PartialEq)]
pub enum NormalizedStreamEvent {
    /// Incremental assistant text content.
    TextDelta(String),
    /// Thought signature attached to the text block at `block_index`.
    ///
    /// `StreamDecoder` assigns a monotonic `emitted_block_index` (`None` -> `Some(0)`
    /// on first content block, incrementing on block-kind change or distinct signed part).
    /// `EventAccumulator` attaches the signature to the matching `OutputBlock::Text`, or
    /// splits the trailing `TextDelta` into a new signed `OutputBlock::Text` when
    /// `block_index == blocks.len()`.
    TextSignature {
        /// Zero-based index of the owning content block in the ordered block list.
        block_index: usize,
        /// Provider signature string bound to that text block.
        signature: String,
    },
    /// Incremental reasoning / thinking text content.
    ReasoningDelta(String),
    /// Incremental refusal text content.
    RefusalDelta(String),
    /// Complete opaque provider block (for example Anthropic `thinking` +
    /// `signature`, `redacted_thinking`, `OpenAI` Responses `reasoning`, Gemini
    /// `thought_signature`).
    OpaqueBlockComplete(OpaqueBlock),
    /// Incremental tool call fragment.
    ToolCallDelta {
        /// Zero-based tool call index within the assistant turn.
        index: usize,
        /// Optional provider tool call ID.
        id: Option<String>,
        /// Optional Responses API item ID distinct from `id` (`call_id`).
        item_id: Option<String>,
        /// Optional tool function name fragment.
        name: Option<String>,
        /// Optional raw JSON arguments fragment.
        arguments_delta: String,
        /// Optional thought signature attached to the owning tool call.
        thought_signature: Option<String>,
    },
    /// Complete tool call block emitted in a single frame (e.g. Gemini).
    ToolCallComplete {
        /// Zero-based index within the turn.
        index: usize,
        /// Stable tool call ID.
        id: String,
        /// Optional Responses API item ID distinct from `id` (`call_id`).
        item_id: Option<String>,
        /// Tool function name.
        name: String,
        /// Strictly validated tool arguments (`InvalidRaw` must never execute).
        arguments: ToolCallArguments,
        /// Optional thought signature attached to the owning tool call.
        thought_signature: Option<String>,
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
    /// Transport terminator (`[DONE]`, `message_stop`). Never overwrites `Finish`.
    StreamDone,
    /// Provider reported an inline error frame.
    InlineError {
        /// Optional provider error code.
        code: Option<String>,
        /// Optional provider error kind/type/status.
        kind: Option<String>,
        /// Error message (scrubbed before surfacing to callers).
        message: String,
        /// Whether retrying before any output is emitted is safe.
        retryable_hint: bool,
    },
    /// Unknown non-fatal provider extension event (counted against `max_extension_events`).
    ExtensionEvent {
        /// Raw event type or SSE event name.
        name: String,
    },
}

/// Concrete enum adapter dispatching directly on [`ApiKind`] (no `dyn` traits).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProviderAdapter {
    /// `OpenAI` Chat Completions (`/chat/completions`).
    OpenAiChatCompletions,
    /// `OpenAI` Responses (`/responses`).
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

    /// Prepares canonical messages with replay provenance, validates replay
    /// invariants, builds or uses a deterministic [`alias::ToolAliasMap`], and
    /// compiles the wire request with typed [`CompileError`] reporting.
    ///
    /// Note: Slices 4–7 replace the delegating `compile_request` shims with
    /// full checked per-adapter compilers.
    pub(crate) fn compile_checked(
        self,
        target: &ProviderTarget,
        stored_messages: &[CanonicalMessage],
        options: &CompileOptions,
        aliases: Option<&alias::ToolAliasMap>,
    ) -> Result<CompiledProviderRequest, CompileError> {
        let conn_id = target::normalize_connection_id(options.connection_id.as_deref());
        let compatibility = ProviderCompatibility::none();
        let provenance = TargetProvenance {
            provider_id: &target.provider_id,
            api_kind: target.api_kind,
            connection_id: conn_id.as_deref(),
            model_id: Some(target.model_id.as_str()),
        };
        let prepared = prepare_conversation_for_provider_with_provenance(
            stored_messages,
            &provenance,
            &compatibility,
        );
        validate_replay(&prepared.messages).map_err(CompileError::Replay)?;
        if let Some(cont) = &options.continuation {
            cont.ensure_compatible(&target.provider_id, target.api_kind, conn_id.as_deref())
                .map_err(|err| {
                    CompileError::ConflictingOptions(format!(
                        "Incompatible continuation state: {err}"
                    ))
                })?;
        }
        let alias_arc =
            target::resolve_compile_aliases(aliases, &options.tools, &prepared.messages)?;
        let alias_ref = alias_arc.as_ref();

        let mut compiled = match self {
            Self::OpenAiChatCompletions => openai_chat::compile_request_checked(
                target,
                &prepared.messages,
                options,
                Some(alias_ref),
            )?,
            Self::OpenAiResponses => openai_responses::compile_request_checked(
                target,
                &prepared.messages,
                options,
                Some(alias_ref),
            )?,
            Self::AnthropicMessages => anthropic::compile_request_checked(
                target,
                &prepared.messages,
                options,
                Some(alias_ref),
            )?,
            Self::GeminiGenerateContent => gemini::compile_request_checked(
                target,
                &prepared.messages,
                options,
                Some(alias_ref),
            )?,
        };
        let mut omitted = prepared.omitted;
        omitted.append(&mut compiled.omitted_blocks);
        compiled.omitted_blocks = omitted;
        compiled.aliases = alias_arc;
        compiled.connection_id = conn_id;
        Ok(compiled)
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
        self.compile_checked(target, stored_messages, options, None)
            .map_err(|err| err.to_string())
    }

    /// Decodes a non-streaming completion JSON object strictly according to `self`,
    /// attaching optional owning `connection_id` provenance to decoded opaque blocks.
    pub(crate) fn decode_completion_json_with_provenance(
        self,
        target: &ProviderTarget,
        payload: &Value,
        limits: &limits::DecoderLimits,
        aliases: Option<&alias::ToolAliasMap>,
        connection_id: Option<&str>,
        id_seed: u64,
    ) -> Result<Vec<NormalizedStreamEvent>, limits::DecodeError> {
        let events = match self {
            Self::OpenAiChatCompletions => {
                openai_chat::decode_completion_json(target, payload, limits, aliases, connection_id)
            }
            Self::OpenAiResponses => openai_responses::decode_completion_json(
                target,
                payload,
                limits,
                aliases,
                connection_id,
            ),
            Self::AnthropicMessages => {
                anthropic::decode_completion_json(target, payload, limits, aliases, connection_id)
            }
            Self::GeminiGenerateContent => gemini::decode_completion_json(
                target,
                payload,
                limits,
                aliases,
                connection_id,
                id_seed,
            ),
        }?;
        Ok(events)
    }

    /// Decodes a non-streaming completion JSON object strictly according to `self`.
    #[cfg(test)]
    pub(crate) fn decode_completion_json(
        self,
        target: &ProviderTarget,
        payload: &Value,
        limits: &limits::DecoderLimits,
        aliases: Option<&alias::ToolAliasMap>,
        id_seed: u64,
    ) -> Result<Vec<NormalizedStreamEvent>, limits::DecodeError> {
        self.decode_completion_json_with_provenance(target, payload, limits, aliases, None, id_seed)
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
            return vec![NormalizedStreamEvent::StreamDone];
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
#[cfg(test)]
pub(crate) fn extract_function_tool(tool: &Value) -> Option<(&str, &str, Value)> {
    schema::extract_function_tool(tool)
}

/// Computes an approximate Anthropic thinking budget token count from [`EffortLevel`].
pub(crate) const fn thinking_budget_for_effort(effort: EffortLevel) -> u64 {
    match effort {
        EffortLevel::Low => 1_024,
        EffortLevel::High => 16_384,
        _ => 4_096,
    }
}

#[cfg(test)]
mod tests;
