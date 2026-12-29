//! FREEHAND execution budgets, context compaction, fallback routes, and generation defaults.

use super::app::{
    default_max_consecutive_tool_failures, default_max_repeated_tool_calls,
    default_max_turn_tokens, default_max_turns, default_true, default_turn_timeout_secs,
};
use super::appearance::EffortLevel;
use crate::ids::ProviderId;
use serde::{Deserialize, Serialize};

/// Default proactive compaction utilization threshold (`82%`).
pub const DEFAULT_PROACTIVE_COMPACT_RATIO: f64 = 0.82;
/// Minimum allowed proactive compaction utilization ratio (`50%`).
pub const MIN_PROACTIVE_COMPACT_RATIO: f64 = 0.50;
/// Maximum allowed proactive compaction utilization ratio (`95%`).
pub const MAX_PROACTIVE_COMPACT_RATIO: f64 = 0.95;

/// Configuration for automatic context-window compaction guards.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextManagementConfig {
    /// Whether emergency automatic compaction triggers before overflowing the context window.
    #[serde(default = "default_true")]
    pub emergency_compact_enabled: bool,
    /// Context utilization fraction (`0.0..=1.0`) that triggers emergency compaction.
    #[serde(default = "default_emergency_compact_threshold")]
    pub emergency_compact_threshold: f32,
    /// Context utilization ratio (`0.50..=0.95`) that triggers proactive projected compaction.
    #[serde(default = "default_proactive_compact_ratio")]
    pub proactive_compact_ratio: f64,
}

const fn default_emergency_compact_threshold() -> f32 {
    0.95
}

const fn default_proactive_compact_ratio() -> f64 {
    DEFAULT_PROACTIVE_COMPACT_RATIO
}

impl ContextManagementConfig {
    /// Returns [`Self::proactive_compact_ratio`] validated and clamped to `0.50..=0.95`.
    ///
    /// Non-finite values fall back to [`DEFAULT_PROACTIVE_COMPACT_RATIO`].
    #[must_use]
    pub fn validated_proactive_compact_ratio(&self) -> f64 {
        if self.proactive_compact_ratio.is_finite() {
            self.proactive_compact_ratio
                .clamp(MIN_PROACTIVE_COMPACT_RATIO, MAX_PROACTIVE_COMPACT_RATIO)
        } else {
            DEFAULT_PROACTIVE_COMPACT_RATIO
        }
    }
}

impl Default for ContextManagementConfig {
    fn default() -> Self {
        Self {
            emergency_compact_enabled: true,
            emergency_compact_threshold: default_emergency_compact_threshold(),
            proactive_compact_ratio: default_proactive_compact_ratio(),
        }
    }
}

/// Configuration for FREEHAND direct host execution, budgets, and pricing.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FreehandConfig {
    /// Default bash tool timeout in seconds.
    #[serde(default = "default_freehand_timeout")]
    pub default_timeout_secs: u64,
    /// Hard session token budget ceiling.
    #[serde(default = "default_max_session_tokens")]
    pub max_session_tokens: u64,
    /// Optional hard session cost ceiling in USD.
    #[serde(default)]
    pub max_cost_usd: Option<f64>,
    /// Input token price per million tokens in USD.
    #[serde(default)]
    pub input_usd_per_mtok: f64,
    /// Cached input token price per million tokens in USD.
    #[serde(default)]
    pub cached_input_usd_per_mtok: f64,
    /// Output token price per million tokens in USD.
    #[serde(default)]
    pub output_usd_per_mtok: f64,
    /// OOM-safety cap for captured bash output bytes.
    #[serde(default = "default_max_output_bytes")]
    pub max_output_bytes: usize,
    /// Context-window compaction threshold settings.
    #[serde(default)]
    pub context_management: ContextManagementConfig,
    /// Maximum characters of one bash or MCP tool result sent into the model
    /// transcript. Head and tail are kept around an explicit truncation marker.
    /// `0` disables the cap. The UI preview path is unaffected.
    #[serde(default = "default_max_tool_result_chars")]
    pub max_tool_result_chars: usize,
    /// Safety cap for autonomous agent loop iterations within one run,
    /// mirroring the `AppSettings::max_agent_turns` guard of the same name.
    /// `0` disables the guard.
    #[serde(default = "default_max_turns")]
    pub max_agent_turns: u16,
    /// Maximum consecutive failed tool calls tolerated in one run before the
    /// loop aborts, mirroring `AppSettings::max_consecutive_tool_failures`.
    /// `0` disables the guard.
    #[serde(default = "default_max_consecutive_tool_failures")]
    pub max_consecutive_tool_failures: u32,
    /// Maximum consecutive identical tool calls tolerated in one run before the
    /// loop aborts, mirroring `AppSettings::max_repeated_tool_calls`. The guard
    /// stops the loop when the count exceeds this value, so the configured
    /// number of identical calls in a row is still allowed. `0` disables it.
    #[serde(default = "default_max_repeated_tool_calls")]
    pub max_repeated_tool_calls: u32,
    /// Maximum cumulative prompt plus completion tokens for one agent turn,
    /// mirroring `AppSettings::max_turn_tokens`. `0` disables the guard.
    #[serde(default = "default_max_turn_tokens")]
    pub max_turn_tokens: u64,
    /// Optional wall-clock timebox for one agent turn in seconds, mirroring
    /// `AppSettings::turn_timeout_secs`. `None` disables the guard.
    #[serde(default = "default_turn_timeout_secs")]
    pub turn_timeout_secs: Option<u64>,
    /// Stream stall watchdog: abort a streaming provider response when no SSE
    /// data arrives for this many seconds. Replaces the removed total request
    /// timeout so long responses are not cut off mid-stream.
    #[serde(default = "default_stream_stall_timeout_secs")]
    pub stream_stall_timeout_secs: u64,
    /// Optional reasoning effort hint sent to the provider as `reasoning_effort`.
    /// When `None` the field is omitted entirely so providers that reject it
    /// keep working.
    #[serde(default)]
    pub reasoning_effort: Option<EffortLevel>,
}

const fn default_freehand_timeout() -> u64 {
    120
}

const fn default_max_session_tokens() -> u64 {
    1_000_000
}

const fn default_max_output_bytes() -> usize {
    512 * 1024
}

const fn default_max_tool_result_chars() -> usize {
    16_000
}

const fn default_stream_stall_timeout_secs() -> u64 {
    180
}

impl Default for FreehandConfig {
    fn default() -> Self {
        Self {
            default_timeout_secs: default_freehand_timeout(),
            max_session_tokens: default_max_session_tokens(),
            max_cost_usd: None,
            input_usd_per_mtok: 0.0,
            cached_input_usd_per_mtok: 0.0,
            output_usd_per_mtok: 0.0,
            max_output_bytes: default_max_output_bytes(),
            context_management: ContextManagementConfig::default(),
            max_tool_result_chars: default_max_tool_result_chars(),
            max_agent_turns: default_max_turns(),
            max_consecutive_tool_failures: default_max_consecutive_tool_failures(),
            max_repeated_tool_calls: default_max_repeated_tool_calls(),
            max_turn_tokens: default_max_turn_tokens(),
            turn_timeout_secs: default_turn_timeout_secs(),
            stream_stall_timeout_secs: default_stream_stall_timeout_secs(),
            reasoning_effort: None,
        }
    }
}

/// Explicit `(provider_id, model_id)` target used in fallback routing chains.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelRouteTarget {
    /// Owning provider identifier.
    pub provider_id: ProviderId,
    /// Model identifier served by that provider.
    pub model_id: String,
}

impl ModelRouteTarget {
    /// Creates a new route target.
    pub fn new(provider_id: ProviderId, model_id: impl Into<String>) -> Self {
        Self {
            provider_id,
            model_id: model_id.into(),
        }
    }
}

/// Reason a pre-delta request failed over to the next fallback route target.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum FallbackReason {
    /// Provider returned HTTP 429 rate-limit response.
    RateLimited,
    /// Provider returned HTTP 5xx server error.
    ServerError,
    /// TCP/DNS/TLS connection failure before any bytes were streamed.
    ConnectError,
    /// Missing credential or HTTP 401/403 authentication failure.
    AuthOrMissingKey,
    /// Model not found or unavailable (HTTP 404/410).
    ModelUnavailable,
    /// Request timed out before any content delta arrived.
    Timeout,
}

impl FallbackReason {
    /// Human-readable short label for UI notices.
    pub const fn label(self) -> &'static str {
        match self {
            Self::RateLimited => "rate limited",
            Self::ServerError => "server error",
            Self::ConnectError => "connection error",
            Self::AuthOrMissingKey => "missing or rejected credentials",
            Self::ModelUnavailable => "model unavailable",
            Self::Timeout => "request timed out",
        }
    }
}

/// Capability-gated generation parameter defaults applied to provider requests.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GenerationParams {
    /// Optional sampling temperature (`0.0..=2.0`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f32>,
    /// Optional nucleus sampling mass (`0.0..=1.0`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_p: Option<f32>,
    /// Optional maximum generated output tokens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<u64>,
    /// Optional reasoning effort hint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<EffortLevel>,
    /// Optional custom stop sequences (max 16 non-empty entries).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stop_sequences: Vec<String>,
}

impl GenerationParams {
    /// Returns a copy with non-finite values dropped and bounded ranges clamped.
    #[must_use]
    pub fn validated(&self) -> Self {
        let temperature = self
            .temperature
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 2.0));
        let top_p = self
            .top_p
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 1.0));
        let max_output_tokens = self.max_output_tokens.filter(|v| *v > 0);
        let stop_sequences = self
            .stop_sequences
            .iter()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .take(16)
            .map(str::to_owned)
            .collect();
        Self {
            temperature,
            top_p,
            max_output_tokens,
            reasoning_effort: self.reasoning_effort,
            stop_sequences,
        }
    }
}
