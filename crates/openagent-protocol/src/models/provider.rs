//! Model metadata, capabilities, and pricing structures.

use crate::ids::ProviderId;
use crate::messages::ApiKind;
use serde::{Deserialize, Serialize};

/// Model capability flags derived from discovery metadata and conservative
/// provider heuristics.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelCapabilities {
    /// Whether SSE streaming responses are supported.
    #[serde(default = "default_cap_true")]
    pub streaming: bool,
    /// Whether function/tool calling is supported.
    #[serde(default = "default_cap_true")]
    pub tools: bool,
    /// Whether the provider supports `parallel_tool_calls`.
    #[serde(default)]
    pub parallel_tool_calls: bool,
    /// Whether reasoning/thinking traces are supported.
    #[serde(default)]
    pub reasoning: bool,
    /// Whether image/vision input blocks are accepted.
    #[serde(default)]
    pub vision_input: bool,
    /// Whether explicit prompt caching markers are supported.
    #[serde(default)]
    pub prompt_caching: bool,
    /// Whether `stream_options.include_usage` is accepted on Chat Completions.
    #[serde(default)]
    pub stream_usage: bool,
    /// Whether `temperature` is accepted by the model.
    #[serde(default = "default_cap_true")]
    pub supports_temperature: bool,
    /// Whether `top_p` is accepted by the model.
    #[serde(default = "default_cap_true")]
    pub supports_top_p: bool,
    /// Whether custom stop sequences are accepted by the model.
    #[serde(default = "default_cap_true")]
    pub supports_stop: bool,
    /// Whether the model expects `max_completion_tokens` instead of `max_tokens`.
    #[serde(default)]
    pub uses_max_completion_tokens: bool,
    /// Whether the target supports the `developer` role for system instructions.
    ///
    /// `conservative_for` leaves this `false` because host verification requires
    /// the endpoint `base_url`.
    #[serde(default)]
    pub uses_developer_role: bool,
    /// Whether prior assistant `reasoning_content` may be replayed on Chat Completions.
    #[serde(default)]
    pub supports_reasoning_content_replay: bool,
    /// Whether Gemini `parametersJsonSchema` is verified supported for this target.
    #[serde(default)]
    pub supports_parameters_json_schema: bool,
    /// Whether strict JSON-schema structured outputs are verified supported.
    #[serde(default)]
    pub structured_outputs: bool,
    /// Whether Anthropic adaptive thinking (`thinking: { type: "adaptive" }`) is supported.
    #[serde(default)]
    pub adaptive_thinking: bool,
}

const fn default_cap_true() -> bool {
    true
}

impl Default for ModelCapabilities {
    fn default() -> Self {
        Self {
            streaming: true,
            tools: true,
            parallel_tool_calls: false,
            reasoning: false,
            vision_input: false,
            prompt_caching: false,
            stream_usage: false,
            supports_temperature: true,
            supports_top_p: true,
            supports_stop: true,
            uses_max_completion_tokens: false,
            uses_developer_role: false,
            supports_reasoning_content_replay: false,
            supports_parameters_json_schema: false,
            structured_outputs: false,
            adaptive_thinking: false,
        }
    }
}

impl ModelCapabilities {
    /// Derives conservative capability defaults from wire API family and model ID.
    ///
    /// Model-ID substring rules (`claude-3-7`, `claude-sonnet-4`, `claude-opus-4`,
    /// `claude-haiku-4`, `gpt-5`, `gemini-2.5`, `gemini-3`) are conservative
    /// heuristics and are not claims of live provider verification.
    pub fn conservative_for(api_kind: ApiKind, model_id: &str) -> Self {
        let lower = model_id.to_lowercase();
        let is_o_series = lower.starts_with("o1")
            || lower.starts_with("o3")
            || lower.starts_with("o4")
            || lower.contains("/o1")
            || lower.contains("/o3")
            || lower.contains("/o4");
        let is_gpt5 = lower.contains("gpt-5");
        let is_reasoning = is_o_series
            || is_gpt5
            || lower.contains("deepseek-r1")
            || lower.contains("deepseek-reasoner")
            || lower.contains("reasoning")
            || lower.contains("thinking")
            || lower.contains("claude-3-7")
            || lower.contains("claude-sonnet-4")
            || lower.contains("claude-opus-4")
            || lower.contains("claude-haiku-4")
            || lower.contains("gemini-2.5")
            || lower.contains("gemini-3");
        let is_vision = lower.contains("gpt-4o")
            || lower.contains("gpt-4.1")
            || is_gpt5
            || lower.contains("claude-3")
            || lower.contains("claude-sonnet-4")
            || lower.contains("claude-opus-4")
            || lower.contains("claude-haiku-4")
            || lower.contains("gemini");
        let uses_max_completion = is_o_series || is_gpt5;
        let supports_rc_replay =
            lower.contains("deepseek-r1") || lower.contains("deepseek-reasoner");

        match api_kind {
            ApiKind::AnthropicMessages => Self {
                streaming: true,
                tools: true,
                parallel_tool_calls: false,
                reasoning: is_reasoning,
                vision_input: is_vision,
                prompt_caching: false,
                stream_usage: false,
                supports_temperature: !is_reasoning,
                supports_top_p: !is_reasoning,
                supports_stop: true,
                uses_max_completion_tokens: false,
                uses_developer_role: false,
                supports_reasoning_content_replay: false,
                supports_parameters_json_schema: false,
                structured_outputs: false,
                adaptive_thinking: false,
            },
            ApiKind::OpenAiResponses => Self {
                streaming: true,
                tools: true,
                parallel_tool_calls: !is_o_series && !is_gpt5,
                reasoning: is_reasoning,
                vision_input: is_vision,
                prompt_caching: false,
                stream_usage: false,
                supports_temperature: !is_o_series && !is_gpt5,
                supports_top_p: !is_o_series && !is_gpt5,
                supports_stop: false,
                uses_max_completion_tokens: uses_max_completion,
                uses_developer_role: false,
                supports_reasoning_content_replay: false,
                supports_parameters_json_schema: false,
                structured_outputs: false,
                adaptive_thinking: false,
            },
            ApiKind::GeminiGenerateContent => Self {
                streaming: true,
                tools: true,
                parallel_tool_calls: false,
                reasoning: is_reasoning,
                vision_input: true,
                prompt_caching: false,
                stream_usage: false,
                supports_temperature: true,
                supports_top_p: true,
                supports_stop: true,
                uses_max_completion_tokens: false,
                uses_developer_role: false,
                supports_reasoning_content_replay: false,
                supports_parameters_json_schema: false,
                structured_outputs: false,
                adaptive_thinking: false,
            },
            ApiKind::OpenAiChatCompletions => Self {
                streaming: true,
                tools: true,
                parallel_tool_calls: !is_o_series
                    && !is_gpt5
                    && !lower.contains("deepseek-r1")
                    && !lower.contains("deepseek-reasoner"),
                reasoning: is_reasoning,
                vision_input: is_vision,
                prompt_caching: false,
                stream_usage: true,
                supports_temperature: !is_o_series && !is_gpt5,
                supports_top_p: !is_o_series && !is_gpt5,
                supports_stop: !is_o_series && !is_gpt5,
                uses_max_completion_tokens: uses_max_completion,
                uses_developer_role: false,
                supports_reasoning_content_replay: supports_rc_replay,
                supports_parameters_json_schema: false,
                structured_outputs: false,
                adaptive_thinking: false,
            },
        }
    }
}

/// Serializable per-model pricing in micro-dollars per million tokens.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelPricingMeta {
    /// Micro-dollars per million input tokens.
    pub input_usd_micros_per_million: i64,
    /// Optional micro-dollars per million cached-input read tokens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cached_input_usd_micros_per_million: Option<i64>,
    /// Optional micro-dollars per million cache-creation write tokens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_write_usd_micros_per_million: Option<i64>,
    /// Micro-dollars per million output tokens.
    pub output_usd_micros_per_million: i64,
}

impl ModelPricingMeta {
    /// Returns `true` when all populated prices are non-negative.
    pub const fn is_valid(self) -> bool {
        self.input_usd_micros_per_million >= 0
            && self.output_usd_micros_per_million >= 0
            && match self.cached_input_usd_micros_per_million {
                Some(v) => v >= 0,
                None => true,
            }
            && match self.cache_write_usd_micros_per_million {
                Some(v) => v >= 0,
                None => true,
            }
    }
}

/// Discovered LLM model metadata.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelConfig {
    /// Canonical model identifier.
    pub id: String,
    /// Human-readable display label.
    pub name: String,
    /// Owning provider display name (legacy label, kept for display only).
    #[serde(default)]
    pub provider: String,
    /// Stable owning provider identifier; sessions and billing bind to this,
    /// not the display name, so renaming a provider cannot break bindings.
    #[serde(default)]
    pub provider_id: ProviderId,
    /// Optional context length in tokens reported by provider discovery.
    #[serde(default)]
    pub context_length: Option<u64>,
    /// Optional maximum output tokens reported by provider discovery.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<u64>,
    /// Optional user-configured context window override for this model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_limit_override: Option<u64>,
    /// Capability flags inferred from discovery and conservative defaults.
    #[serde(default)]
    pub capabilities: ModelCapabilities,
    /// Optional per-model micro-dollar pricing (`None` = explicit unpriced).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pricing: Option<ModelPricingMeta>,
    /// Whether this model is favorited.
    #[serde(default)]
    pub is_favorite: bool,
}

impl ModelConfig {
    /// Resolves effective context limit with precedence:
    /// `context_limit_override` -> `context_length` -> `gateway_fallback` -> `128_000`.
    pub fn effective_context_limit(&self, gateway_fallback: u32) -> u64 {
        self.context_limit_override
            .filter(|v| *v > 0)
            .or_else(|| self.context_length.filter(|v| *v > 0))
            .or_else(|| (gateway_fallback > 0).then_some(u64::from(gateway_fallback)))
            .unwrap_or(128_000)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conservative_for_gpt5_and_gemini3_detects_reasoning() {
        let gpt5 = ModelCapabilities::conservative_for(ApiKind::OpenAiResponses, "gpt-5");
        assert!(gpt5.reasoning, "expected gpt-5 to report reasoning=true");
        assert!(
            !gpt5.supports_temperature,
            "expected gpt-5 to report supports_temperature=false"
        );

        let gemini3 =
            ModelCapabilities::conservative_for(ApiKind::GeminiGenerateContent, "gemini-3-pro");
        assert!(
            gemini3.reasoning,
            "expected gemini-3-pro to report reasoning=true"
        );

        let claude =
            ModelCapabilities::conservative_for(ApiKind::AnthropicMessages, "claude-sonnet-4");
        assert!(
            !claude.prompt_caching,
            "expected AnthropicMessages prompt_caching to default to conservative false"
        );

        let ds = ModelCapabilities::conservative_for(
            ApiKind::OpenAiChatCompletions,
            "deepseek-reasoner",
        );
        assert!(ds.reasoning);
        assert!(ds.supports_reasoning_content_replay);
        assert!(!ds.parallel_tool_calls);
    }
}
