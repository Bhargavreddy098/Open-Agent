//! Provider-agnostic HTTP/SSE transport, canonical message conversion,
//! retry/fallback execution, and micro-dollar billing helpers.

mod canonical;
mod convert;
mod events;
mod stream;

#[cfg(test)]
pub(crate) use canonical::output_blocks_to_canonical;
pub(crate) use canonical::{
    insert_canonical_blocks, output_blocks_to_canonical_checked, synthesize_flat_canonical_blocks,
};
pub(crate) use convert::try_openai_messages_to_canonical_for_provider;
pub use convert::{
    ConversionDiagnostic, ConversionResult, build_gateway_client, compute_cost_micros,
    openai_messages_to_canonical, openai_messages_to_canonical_with_diagnostics,
};
#[cfg(test)]
pub(crate) use convert::{
    MAX_TOOL_RESULT_SERIALIZED_BYTES, openai_messages_to_canonical_for_provider,
};
pub use stream::execute_gateway_stream;

use crate::gateway::{FinishReason, NormalizedUsage, ProviderTarget};
use openagent_protocol::messages::{ApiKind, ContinuationState, OmittedBlock, OpaqueBlock};
use openagent_protocol::{
    GenerationParams, ModelCapabilities, ModelPricingMeta, ProviderId, ProviderSourceKind,
};
use serde_json::Value;

const DEFAULT_STALL_TIMEOUT_SECS: u64 = 180;

/// Resolved fallback target including its credential (redacted in `Debug`).
#[derive(Clone)]
pub struct ProviderFallbackTarget {
    /// Target metadata (ID, API kind, base URL, auth mode, model, capabilities).
    pub target: ProviderTarget,
    /// Connection mode required for HTTPS/Bifrost endpoint binding (`I5`).
    pub source_kind: ProviderSourceKind,
    /// Optional owning connection identifier for replay provenance (`P1`, `ER-M7`).
    pub connection_id: Option<String>,
    /// Optional resolved API key for this target.
    pub api_key: Option<String>,
    /// Optional micro-dollar per-model pricing.
    pub pricing: Option<ModelPricingMeta>,
}

impl std::fmt::Debug for ProviderFallbackTarget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProviderFallbackTarget")
            .field("target", &self.target)
            .field("source_kind", &self.source_kind)
            .field("connection_id", &self.connection_id)
            .field("api_key", &self.api_key.as_ref().map(|_| "[REDACTED]"))
            .field("pricing", &self.pricing)
            .finish()
    }
}

/// Gateway execution options threaded from `AppSettings` into `FreehandTurnConfig`.
#[derive(Clone, Debug)]
pub struct GatewayExecutionConfig {
    /// Stable owning provider identifier recorded in `billed_usage`.
    pub provider_id: ProviderId,
    /// Optional owning connection identifier for replay provenance (`R-C2`).
    pub connection_id: Option<String>,
    /// Wire API family used for encoding and decoding.
    pub api_kind: ApiKind,
    /// Optional preset label (e.g. `Bifrost Local`).
    pub provider_preset: Option<String>,
    /// Discovered or conservative capabilities for the primary model.
    pub capabilities: ModelCapabilities,
    /// Optional per-model micro-dollar pricing (`None` = unpriced unless user set global rates).
    pub pricing: Option<ModelPricingMeta>,
    /// Connect timeout in milliseconds (streaming liveness is enforced by
    /// `stream_stall_timeout_secs`, never by a total request timeout).
    pub timeout_ms: u64,
    /// Maximum idle gap (in seconds) between SSE chunks before aborting a stalled stream.
    pub stream_stall_timeout_secs: u64,
    /// Whether to request/forward reasoning blocks when supported.
    pub stream_reasoning: bool,
    /// Whether to pass `parallel_tool_calls` when supported.
    pub enable_parallel_tool_calls: bool,
    /// Validated default generation parameters gated by model capabilities.
    pub generation: GenerationParams,
    /// Ordered, deduplicated fallback targets tried on pre-delta failure only.
    pub fallback_targets: Vec<ProviderFallbackTarget>,
    /// Optional persisted continuation state bound to `(provider_id, api_kind)`.
    pub continuation: Option<ContinuationState>,
}

impl Default for GatewayExecutionConfig {
    fn default() -> Self {
        Self {
            provider_id: ProviderId::new(""),
            connection_id: None,
            api_kind: ApiKind::OpenAiChatCompletions,
            provider_preset: None,
            capabilities: ModelCapabilities::default(),
            pricing: None,
            timeout_ms: 120_000,
            stream_stall_timeout_secs: DEFAULT_STALL_TIMEOUT_SECS,
            stream_reasoning: true,
            enable_parallel_tool_calls: true,
            generation: GenerationParams::default(),
            fallback_targets: Vec::new(),
            continuation: None,
        }
    }
}

/// Result of one completed provider turn executed through [`execute_gateway_stream`].
#[derive(Clone, Debug)]
pub struct GatewayStreamResult {
    /// Provider target that actually served the response (may be a fallback).
    pub served_by: ProviderTarget,
    /// Owning connection identifier for the target that actually served the response (`P1`).
    pub served_connection_id: Option<String>,
    /// Pricing metadata for the target that served the response.
    pub served_pricing: Option<ModelPricingMeta>,
    /// Attempt index on the winning target (0-based).
    pub accepted_attempt: u32,
    /// Accumulated assistant text output.
    pub text: String,
    /// Accumulated plain reasoning text output.
    pub reasoning: String,
    /// Accumulated refusal text, if the model refused the request.
    pub refusal: Option<String>,
    /// Ordered canonical output blocks preserving exact signature ownership (Safeguard #1, B2).
    pub(crate) output_blocks: Vec<crate::gateway::accumulate::OutputBlock>,
    /// Verbatim opaque provider blocks emitted during the turn.
    pub opaque_blocks: Vec<OpaqueBlock>,
    /// Assembled tool calls in index order.
    pub tool_calls: Vec<Value>,
    /// Whether any tool calls in this result are safe to execute (Safeguard #2).
    pub(crate) execution_eligibility: crate::gateway::decoder::ToolExecutionEligibility,
    /// Normalized usage accounting merged across frames.
    pub usage: NormalizedUsage,
    /// Updated continuation response ID, when emitted (e.g. `OpenAI` Responses).
    pub response_id: Option<String>,
    /// Terminal finish reason.
    pub finish_reason: FinishReason,
    /// Opaque blocks omitted when switching providers.
    pub omitted_blocks: Vec<OmittedBlock>,
    /// Notices emitted if pre-delta fallback occurred.
    pub fallback_notices: Vec<String>,
    /// Whether the turn stopped due to user cancellation.
    pub cancelled: bool,
}
