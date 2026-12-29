//! Safe retry and pre-delta fallback routing across `(provider_id, model_id)` targets.

use openagent_protocol::{FallbackReason, ModelConfig, ModelRouteTarget, ProviderConnection};
use std::collections::BTreeSet;
use std::time::Duration;

/// Maximum wait honored from a provider `Retry-After` header.
pub const MAX_RETRY_AFTER: Duration = Duration::from_secs(30);

/// Decision returned after a failed provider attempt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RouteDecision {
    /// Retry the same target after waiting `delay`.
    RetrySame {
        /// Backoff delay before retrying.
        delay: Duration,
    },
    /// Advance to the next fallback target in the route chain.
    Fallback(FallbackReason),
    /// Do not retry or fall back (either output was already emitted or no
    /// fallback targets remain).
    HardStop,
}

/// Resolves an ordered, deduplicated list of enabled `(provider_id, model_id)` targets.
pub fn resolve_route_chain(
    primary: &ModelRouteTarget,
    fallbacks: &[ModelRouteTarget],
    providers: &[ProviderConnection],
) -> Vec<ModelRouteTarget> {
    let mut seen = BTreeSet::new();
    let mut chain = Vec::new();
    for target in std::iter::once(primary).chain(fallbacks.iter()) {
        if target.provider_id.is_empty() || target.model_id.trim().is_empty() {
            continue;
        }
        let enabled = providers
            .iter()
            .any(|p| p.id == target.provider_id && p.enabled);
        if !enabled {
            continue;
        }
        let key = (
            target.provider_id.as_str().to_owned(),
            target.model_id.clone(),
        );
        if seen.insert(key) {
            chain.push(target.clone());
        }
    }
    chain
}

/// Classifies an HTTP status code into a retryable/fallback reason.
pub const fn classify_http_failure(status: u16) -> Option<(FallbackReason, bool)> {
    match status {
        429 => Some((FallbackReason::RateLimited, true)),
        500..=599 => Some((FallbackReason::ServerError, true)),
        401 | 403 => Some((FallbackReason::AuthOrMissingKey, false)),
        404 | 410 => Some((FallbackReason::ModelUnavailable, false)),
        _ => None,
    }
}

/// Parses an HTTP `Retry-After` header using canonical RFC 9110 rules without
/// clamping down to [`MAX_RETRY_AFTER`].
pub fn parse_retry_after(header_value: Option<&str>) -> Option<Duration> {
    let raw = header_value?;
    crate::gateway::recovery_types::parse_retry_after(&[raw], std::time::SystemTime::now())
}

/// Evaluates whether a failed request may retry or fail over.
///
/// **Invariant:** once `emitted_any_output` is `true` (any text, reasoning,
/// opaque block, or tool-call delta reached the caller), this ALWAYS returns
/// [`RouteDecision::HardStop`].
///
/// Server `Retry-After` values are treated as strict minimum delays (`P4`): if
/// `retry_after > MAX_RETRY_AFTER`, retry is declined rather than clamped.
#[allow(clippy::fn_params_excessive_bools)]
pub fn decide_after_failure(
    emitted_any_output: bool,
    attempt_index: u32,
    max_retries: u32,
    reason: FallbackReason,
    retryable: bool,
    retry_after: Option<Duration>,
    has_next_fallback: bool,
) -> RouteDecision {
    if emitted_any_output {
        return RouteDecision::HardStop;
    }
    if retryable && attempt_index < max_retries {
        let base_ms = 500_u64.saturating_mul(1_u64 << attempt_index.min(4));
        let local_delay = Duration::from_millis(base_ms).min(MAX_RETRY_AFTER);
        let delay = match retry_after {
            Some(server) if server > MAX_RETRY_AFTER => None,
            Some(server) => Some(server.max(local_delay)),
            None => Some(local_delay),
        };
        if let Some(delay) = delay {
            return RouteDecision::RetrySame { delay };
        }
    }
    if has_next_fallback {
        RouteDecision::Fallback(reason)
    } else {
        RouteDecision::HardStop
    }
}

/// Computes the effective context window limit for a `(provider_id, model_id)` pair.
pub fn resolve_context_limit(
    models: &[ModelConfig],
    provider_id: &str,
    model_id: &str,
    gateway_fallback: u32,
) -> u64 {
    if let Some(m) = models
        .iter()
        .find(|m| m.provider_id.as_str() == provider_id && m.id == model_id)
    {
        return m.effective_context_limit(gateway_fallback);
    }
    if gateway_fallback > 0 {
        u64::from(gateway_fallback)
    } else {
        128_000
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openagent_protocol::{AuthHeaderMode, CredentialSource, ProviderId, messages::ApiKind};

    fn prov(id: &str, enabled: bool) -> ProviderConnection {
        ProviderConnection {
            id: ProviderId::new(id),
            connection_id: Some(id.to_owned()),
            name: id.to_owned(),
            base_url: "https://example.com/v1".to_owned(),
            api_kind: ApiKind::OpenAiChatCompletions,
            provider_preset: None,
            source_kind: openagent_protocol::ProviderSourceKind::Byok,
            auth_header_mode: AuthHeaderMode::Bearer,
            enabled,
            has_api_key: true,
            masked_api_key: None,
            credential_source: CredentialSource::Keychain,
        }
    }

    #[test]
    fn route_chain_deduplicates_and_skips_disabled() {
        let providers = vec![prov("p1", true), prov("p2", false), prov("p3", true)];
        let primary = ModelRouteTarget::new(ProviderId::new("p1"), "m1");
        let fallbacks = vec![
            ModelRouteTarget::new(ProviderId::new("p1"), "m1"),
            ModelRouteTarget::new(ProviderId::new("p2"), "m2"),
            ModelRouteTarget::new(ProviderId::new("p3"), "m3"),
        ];
        let chain = resolve_route_chain(&primary, &fallbacks, &providers);
        assert_eq!(chain.len(), 2);
        assert_eq!(chain[0].provider_id.as_str(), "p1");
        assert_eq!(chain[1].provider_id.as_str(), "p3");
    }

    #[test]
    fn post_delta_failure_always_hard_stops() {
        assert_eq!(
            decide_after_failure(true, 0, 3, FallbackReason::ServerError, true, None, true,),
            RouteDecision::HardStop
        );
    }

    #[test]
    fn retries_429_respects_retry_after_and_declines_over_cap() {
        let over_cap = parse_retry_after(Some("120"));
        assert_eq!(over_cap, Some(Duration::from_secs(120)));
        assert_eq!(
            decide_after_failure(
                false,
                0,
                2,
                FallbackReason::RateLimited,
                true,
                over_cap,
                true,
            ),
            RouteDecision::Fallback(FallbackReason::RateLimited)
        );
        assert_eq!(
            decide_after_failure(
                false,
                0,
                2,
                FallbackReason::RateLimited,
                true,
                over_cap,
                false,
            ),
            RouteDecision::HardStop
        );

        let retry = decide_after_failure(
            false,
            0,
            2,
            FallbackReason::RateLimited,
            true,
            parse_retry_after(Some("25")),
            true,
        );
        assert_eq!(
            retry,
            RouteDecision::RetrySame {
                delay: Duration::from_secs(25)
            }
        );

        let fb = decide_after_failure(false, 2, 2, FallbackReason::RateLimited, true, None, true);
        assert_eq!(fb, RouteDecision::Fallback(FallbackReason::RateLimited));
    }

    #[test]
    fn auth_failure_skips_retry_and_falls_back_immediately() {
        let Some((reason, retryable)) = classify_http_failure(401) else {
            return assert_eq!(
                classify_http_failure(401),
                Some((FallbackReason::AuthOrMissingKey, false))
            );
        };
        assert!(!retryable);
        assert_eq!(
            decide_after_failure(false, 0, 3, reason, retryable, None, true),
            RouteDecision::Fallback(FallbackReason::AuthOrMissingKey)
        );
    }

    #[test]
    fn router_does_not_cross_match_same_model_id_across_providers() {
        let model_a = ModelConfig {
            id: "shared-model".to_owned(),
            name: "Shared A".to_owned(),
            provider: "Provider A".to_owned(),
            provider_id: ProviderId::new("prov-a"),
            context_length: Some(32_000),
            max_output_tokens: None,
            context_limit_override: None,
            capabilities: openagent_protocol::ModelCapabilities::default(),
            pricing: None,
            is_favorite: false,
        };
        let models = vec![model_a];
        // Same provider matches model context length.
        assert_eq!(
            resolve_context_limit(&models, "prov-a", "shared-model", 64_000),
            32_000
        );
        // Different provider with the same model_id must NOT inherit prov-a's limit.
        assert_eq!(
            resolve_context_limit(&models, "prov-b", "shared-model", 64_000),
            64_000
        );
        // With zero fallback, falls back to 128_000 default rather than prov-a's 32_000.
        assert_eq!(
            resolve_context_limit(&models, "prov-b", "shared-model", 0),
            128_000
        );
    }
}
