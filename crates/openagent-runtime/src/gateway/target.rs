//! Target specification, outbound request profiles, and strict `P1` replay provenance helpers.

use crate::gateway::alias::ToolAliasMap;
use crate::gateway::client::request::Credential;
use crate::gateway::{CompileError, CompileOptions};
use openagent_protocol::messages::{
    ApiKind, CanonicalMessage, MAX_TOOL_RESULT_WIRE_BYTES_PER_TURN, OmittedBlock, ToolResultBlock,
};
use openagent_protocol::{
    AuthHeaderMode, ModelCapabilities, ModelPricingMeta, ProviderId, ProviderSourceKind,
};
use serde_json::Value;
use std::sync::Arc;

/// Maximum serialized outbound HTTP request body size accepted by the gateway client (8 MiB).
pub const MAX_OUTBOUND_REQUEST_BYTES: usize = 8 * 1024 * 1024;

/// Fidelity record describing whether tool results in a compiled request were encoded losslessly.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToolResultRepresentation {
    /// Tool result was encoded completely (including any inline images).
    Complete,
    /// One or more image parts in a tool result were omitted because the target API/model lacks support.
    PartialUnsupportedMedia {
        /// Originating tool call identifier.
        tool_call_id: String,
        /// Number of omitted image parts.
        omitted_images: usize,
        /// Human-readable omission reason.
        reason: String,
    },
}

/// Returns `true` when `model_id` identifies Gemini major version 3 or newer (`gemini-3*`, `models/gemini-3*`, etc.).
pub(crate) fn is_gemini_3_or_later(model_id: &str) -> bool {
    let trimmed = model_id
        .trim()
        .strip_prefix("models/")
        .unwrap_or_else(|| model_id.trim());
    let Some(rest) = trimmed
        .get(..7)
        .filter(|p| p.eq_ignore_ascii_case("gemini-"))
        .and_then(|_| trimmed.get(7..))
    else {
        return false;
    };
    let major_digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    major_digits.parse::<u32>().is_ok_and(|major| major >= 3)
}

/// Accumulates base64 image wire bytes for a compiled turn and enforces [`MAX_TOOL_RESULT_WIRE_BYTES_PER_TURN`].
pub(crate) fn track_turn_image_wire_bytes(
    total: &mut usize,
    tr: &ToolResultBlock,
) -> Result<(), CompileError> {
    let added = tr.content.image_wire_bytes();
    if added == 0 {
        return Ok(());
    }
    let next = total
        .checked_add(added)
        .ok_or_else(|| CompileError::MultimodalLimitExceeded {
            detail: "aggregate tool-result image wire bytes overflowed".to_owned(),
        })?;
    if next > MAX_TOOL_RESULT_WIRE_BYTES_PER_TURN {
        return Err(CompileError::MultimodalLimitExceeded {
            detail: format!(
                "aggregate tool-result image wire bytes ({next}) exceed per-turn cap ({MAX_TOOL_RESULT_WIRE_BYTES_PER_TURN})"
            ),
        });
    }
    *total = next;
    Ok(())
}

/// Applies `P8` downgrade handling for unsupported multimodal tool-result images.
#[allow(clippy::too_many_arguments)]
pub(crate) fn downgrade_multimodal_tool_result(
    tr: &ToolResultBlock,
    api_kind: ApiKind,
    target: &ProviderTarget,
    options: &CompileOptions,
    msg_idx: usize,
    block_idx: usize,
    reason: &str,
    omitted_blocks: &mut Vec<OmittedBlock>,
    representations: &mut Vec<ToolResultRepresentation>,
) -> Result<String, CompileError> {
    if options.require_lossless_tool_results {
        return Err(CompileError::UnsupportedMultimodalToolResult {
            api_kind,
            tool_call_id: tr.tool_call_id.as_str().to_owned(),
            detail: reason.to_owned(),
        });
    }
    let omitted_images = tr.content.image_count();
    representations.push(ToolResultRepresentation::PartialUnsupportedMedia {
        tool_call_id: tr.tool_call_id.as_str().to_owned(),
        omitted_images,
        reason: reason.to_owned(),
    });
    omitted_blocks.push(OmittedBlock {
        message_index: msg_idx,
        block_index: block_idx,
        provider_id: target.provider_id.clone(),
        api_kind,
        block_type: "tool_result_image".to_owned(),
        notice: format!(
            "omitted {omitted_images} image part(s) from tool result `{}`: {reason}",
            tr.tool_call_id.as_str()
        ),
    });
    Ok(tr.content.as_text().into_owned())
}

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

/// Complete execution target specification shared by main-agent and subagent calls.
#[derive(Clone, Debug)]
pub(crate) struct TargetSpec {
    /// Connection mode required for HTTPS/Bifrost endpoint binding (`I5`).
    pub(crate) source_kind: ProviderSourceKind,
    /// Explicit connection identifier when configured; `None` for legacy records (`P1`).
    pub(crate) connection_id: Option<String>,
    /// Resolved wire target metadata.
    pub(crate) target: ProviderTarget,
    /// Discovered model maximum output token limit (passed into Anthropic headroom).
    pub(crate) max_output_tokens: Option<u64>,
    /// Optional per-model micro-dollar pricing metadata.
    pub(crate) pricing: Option<ModelPricingMeta>,
    /// Redacted credential handle (`BearerToken` or `None`).
    pub(crate) credential: Credential,
}

#[cfg_attr(not(test), allow(dead_code))]
impl TargetSpec {
    /// Builds default [`CompileOptions`] aligned with this target, setting
    /// `stateless_responses: true` for [`ApiKind::OpenAiResponses`] (`D8`, `ER-I7`).
    pub(crate) fn compile_options(&self, stream: bool) -> CompileOptions {
        CompileOptions {
            stream,
            stateless_responses: self.target.api_kind == ApiKind::OpenAiResponses,
            connection_id: normalize_connection_id(self.connection_id.as_deref()),
            max_output_tokens: self.max_output_tokens,
            ..CompileOptions::default()
        }
    }
}

/// Cache/routing key identifying an outbound request wire profile.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) struct OutboundRequestProfileKey {
    /// Owning provider identifier.
    pub(crate) provider_id: ProviderId,
    /// Wire API family.
    pub(crate) api_kind: ApiKind,
    /// Canonical model identifier.
    pub(crate) model_id: String,
    /// Optional owning connection identifier.
    pub(crate) connection_id: Option<String>,
}

/// Effective wire profile derived from a [`TargetSpec`] for compilation and dispatch.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) struct OutboundRequestProfile {
    /// Stable profile identity key.
    pub(crate) key: OutboundRequestProfileKey,
    /// Whether `OpenAI` Responses requests must compile with `store: false`.
    pub(crate) stateless_responses: bool,
    /// Effective model capabilities for feature gating.
    pub(crate) capabilities: ModelCapabilities,
}

#[cfg_attr(not(test), allow(dead_code))]
impl OutboundRequestProfile {
    /// Derives the outbound request profile for `spec`.
    pub(crate) fn from_spec(spec: &TargetSpec) -> Self {
        Self {
            key: OutboundRequestProfileKey {
                provider_id: spec.target.provider_id.clone(),
                api_kind: spec.target.api_kind,
                model_id: spec.target.model_id.clone(),
                connection_id: normalize_connection_id(spec.connection_id.as_deref()),
            },
            stateless_responses: spec.target.api_kind == ApiKind::OpenAiResponses,
            capabilities: spec.target.capabilities,
        }
    }
}

/// Trims an optional connection ID, normalizing empty/whitespace values to `None`.
pub(crate) fn normalize_connection_id(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

/// Strict `P1` check governing replay of sensitive reasoning, encrypted payloads,
/// and thought signatures across turns.
///
/// Returns `true` **only** when:
/// - `source_connection_id` and `target_connection_id` are both `Some` non-empty
///   strings and equal verbatim (`(None, None)`, `(Some(_), None)`,
///   `(None, Some(_))`, and mismatched IDs all return `false`);
/// - `provider_id`, `api_kind`, and `model_id` match exactly.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn is_sensitive_replay_compatible(
    source_provider_id: &ProviderId,
    source_api_kind: ApiKind,
    source_connection_id: Option<&str>,
    source_model_id: Option<&str>,
    target: &TargetSpec,
) -> bool {
    let target_conn = target
        .connection_id
        .as_deref()
        .filter(|s| !s.trim().is_empty());
    let conn_match = matches!(
        (source_connection_id.filter(|s| !s.trim().is_empty()), target_conn),
        (Some(a), Some(b)) if a == b
    );
    if !conn_match {
        return false;
    }
    if source_provider_id.as_str() != target.target.provider_id.as_str()
        || source_api_kind != target.target.api_kind
    {
        return false;
    }
    source_model_id
        .filter(|s| !s.trim().is_empty())
        .is_some_and(|m| m == target.target.model_id)
}

/// Builds or clones+extends a [`ToolAliasMap`] without mutating a caller's borrow (`HR1-8`).
///
/// When `external` is `Some(map)`, returns a new `Arc<ToolAliasMap>` containing
/// `external ∪ options_tools ∪ historical ToolCall/ToolResult names`.
pub(crate) fn resolve_compile_aliases(
    external: Option<&ToolAliasMap>,
    options_tools: &[Value],
    messages: &[CanonicalMessage],
) -> Result<Arc<ToolAliasMap>, CompileError> {
    let map = match external {
        Some(existing) => existing
            .extended_with_tools_and_history(options_tools, messages)
            .map_err(|detail| CompileError::AliasCollision { detail })?,
        None => ToolAliasMap::build_from_tools_and_history(options_tools, messages),
    };
    Ok(Arc::new(map))
}

#[cfg(test)]
mod tests {
    use super::*;
    use openagent_protocol::ModelCapabilities;

    fn sample_spec(
        provider: &str,
        api_kind: ApiKind,
        model: &str,
        conn: Option<&str>,
    ) -> TargetSpec {
        TargetSpec {
            source_kind: ProviderSourceKind::Byok,
            connection_id: conn.map(str::to_owned),
            target: ProviderTarget {
                provider_id: ProviderId::new(provider),
                api_kind,
                base_url: "https://api.example.com/v1".to_owned(),
                auth_mode: AuthHeaderMode::Bearer,
                provider_preset: None,
                model_id: model.to_owned(),
                capabilities: ModelCapabilities::default(),
            },
            max_output_tokens: Some(4096),
            pricing: None,
            credential: Credential::None,
        }
    }

    #[test]
    fn target_spec_sets_stateless_responses_and_enforces_p1() {
        let p = ProviderId::new("openai");
        let spec_a = sample_spec("openai", ApiKind::OpenAiResponses, "gpt-4o", Some("conn-a"));
        let spec_b = sample_spec("openai", ApiKind::OpenAiResponses, "gpt-4o", Some("conn-b"));
        let spec_none = sample_spec("openai", ApiKind::OpenAiResponses, "gpt-4o", None);

        let opts = spec_a.compile_options(true);
        assert!(opts.stateless_responses);
        assert_eq!(opts.connection_id.as_deref(), Some("conn-a"));
        assert_eq!(opts.max_output_tokens, Some(4096));

        let profile = OutboundRequestProfile::from_spec(&spec_a);
        assert!(profile.stateless_responses);
        assert_eq!(profile.key.connection_id.as_deref(), Some("conn-a"));

        assert!(is_sensitive_replay_compatible(
            &p,
            ApiKind::OpenAiResponses,
            Some("conn-a"),
            Some("gpt-4o"),
            &spec_a
        ));
        assert!(!is_sensitive_replay_compatible(
            &p,
            ApiKind::OpenAiResponses,
            None,
            Some("gpt-4o"),
            &spec_none
        ));
        assert!(!is_sensitive_replay_compatible(
            &p,
            ApiKind::OpenAiResponses,
            Some("conn-a"),
            Some("gpt-4o"),
            &spec_none
        ));
        assert!(!is_sensitive_replay_compatible(
            &p,
            ApiKind::OpenAiResponses,
            None,
            Some("gpt-4o"),
            &spec_a
        ));
        assert!(!is_sensitive_replay_compatible(
            &p,
            ApiKind::OpenAiResponses,
            Some("conn-a"),
            Some("gpt-4o"),
            &spec_b
        ));
    }
}
