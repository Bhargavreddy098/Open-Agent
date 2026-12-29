//! Request, credential, decode-mode, and per-request deadline value types.

use super::limits::GatewayLimits;
use crate::gateway::{CompiledProviderRequest, ProviderTarget};
use openagent_protocol::messages::ApiKind;
use openagent_protocol::{AuthHeaderMode, BearerToken, ProviderId, ProviderSourceKind};
use std::fmt;
use std::time::Duration;

/// Redacted credential passed into a gateway request.
///
/// Intentionally omits `Display`, `Serialize`, and `Deserialize`, and formats
/// identically for every variant in `Debug` so neither logs nor state snapshots
/// can reveal whether or what token was supplied.
#[derive(Clone, PartialEq, Eq)]
pub(crate) enum Credential {
    /// No credential attached to the request.
    None,
    /// Bearer or header API token wrapped in [`BearerToken`].
    Key(BearerToken),
}

impl fmt::Debug for Credential {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Credential(***)")
    }
}

impl Credential {
    /// Returns the trimmed raw secret slice when present and non-empty.
    pub(crate) fn expose_secret(&self) -> Option<&str> {
        match self {
            Self::None => None,
            Self::Key(token) => {
                let trimmed = token.expose_secret().trim();
                (!trimmed.is_empty()).then_some(trimmed)
            }
        }
    }
}

/// Wire response decoding mode for a provider completion request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DecodeMode {
    /// Buffer and decode a single complete JSON response body.
    Complete,
    /// Stream and decode incremental Server-Sent Events frames.
    Stream,
}

/// Optional per-request deadline overrides falling back to [`GatewayLimits`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct DeadlineConfig {
    /// Optional override for first-byte timeout.
    pub(crate) first_byte_timeout: Option<Duration>,
    /// Optional override for streaming idle timeout.
    pub(crate) idle_timeout: Option<Duration>,
    /// Optional override for the overall request deadline.
    pub(crate) overall_deadline: Option<Duration>,
}

impl DeadlineConfig {
    /// Resolves the effective first-byte timeout against `limits`.
    pub(crate) fn resolve_first_byte(&self, limits: &GatewayLimits) -> Duration {
        self.first_byte_timeout.unwrap_or(limits.first_byte_timeout)
    }

    /// Resolves the effective idle timeout against `limits`.
    pub(crate) fn resolve_idle(&self, limits: &GatewayLimits) -> Duration {
        self.idle_timeout.unwrap_or(limits.idle_timeout)
    }

    /// Resolves the effective overall request deadline against `limits`.
    pub(crate) fn resolve_overall(&self, limits: &GatewayLimits) -> Option<Duration> {
        self.overall_deadline.or(limits.overall_deadline)
    }
}

fn redact_url_for_debug(raw: &str) -> String {
    if let Ok(mut parsed) = reqwest::Url::parse(raw) {
        let had_query = parsed.query().is_some();
        let had_fragment = parsed.fragment().is_some();
        let _ = parsed.set_username("");
        let _ = parsed.set_password(None);
        parsed.set_query(None);
        parsed.set_fragment(None);
        let mut out = parsed.to_string();
        if had_query {
            out.push_str("?<redacted>");
        }
        if had_fragment {
            out.push_str("#<redacted>");
        }
        return crate::secrets::redact_secrets(&out);
    }

    let (prefix, suffix) = match raw.find(['?', '#']) {
        Some(idx) => {
            let marker = if raw.as_bytes().get(idx) == Some(&b'?') {
                "?<redacted>"
            } else {
                "#<redacted>"
            };
            (&raw[..idx], marker)
        }
        None => (raw, ""),
    };
    let sanitized = if let Some((scheme, rest)) = prefix.split_once("://") {
        let authority_end = rest.find('/').unwrap_or(rest.len());
        let (authority, path) = rest.split_at(authority_end);
        if let Some((_, host)) = authority.rsplit_once('@') {
            format!("{scheme}://***@{host}{path}")
        } else {
            prefix.to_owned()
        }
    } else {
        prefix.to_owned()
    };
    crate::secrets::redact_secrets(&format!("{sanitized}{suffix}"))
}

/// Fully assembled inference request submitted to the gateway client.
#[derive(Clone)]
pub(crate) struct GatewayRequest {
    /// Provider ownership/source classification.
    pub(crate) source_kind: ProviderSourceKind,
    /// Resolved provider target and model metadata.
    pub(crate) target: ProviderTarget,
    /// Compiled URL, non-secret headers, JSON body, and omitted opaque blocks.
    pub(crate) compiled: CompiledProviderRequest,
    /// Redacted authentication credential (never embedded in `compiled.headers`).
    pub(crate) credential: Credential,
    /// Whether to decode a complete body or stream SSE frames.
    pub(crate) mode: DecodeMode,
    /// Per-request timeout overrides inheriting from [`GatewayLimits`] when `None`.
    pub(crate) deadlines: DeadlineConfig,
    /// Whether to retain the raw response body in the outcome (defaults to `false`).
    pub(crate) retain_raw_body: bool,
}

impl fmt::Debug for GatewayRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let redacted_headers: Vec<(&str, &str)> = self
            .compiled
            .headers
            .iter()
            .map(|(k, _)| (k.as_str(), "***"))
            .collect();
        f.debug_struct("GatewayRequest")
            .field("source_kind", &self.source_kind)
            .field("provider_id", &self.target.provider_id)
            .field("api_kind", &self.target.api_kind)
            .field("model_id", &self.target.model_id)
            .field("auth_mode", &self.target.auth_mode)
            .field("base_url", &redact_url_for_debug(&self.target.base_url))
            .field("compiled_url", &redact_url_for_debug(&self.compiled.url))
            .field("compiled_headers", &redacted_headers)
            .field("compiled_body", &"<redacted json body>")
            .field("omitted_blocks_len", &self.compiled.omitted_blocks.len())
            .field("credential", &self.credential)
            .field("mode", &self.mode)
            .field("deadlines", &self.deadlines)
            .field("retain_raw_body", &self.retain_raw_body)
            .finish()
    }
}

/// Model-discovery request submitted to the gateway client.
#[derive(Clone)]
pub(crate) struct DiscoveryRequest {
    /// Stable provider identifier threaded onto discovered models and spans.
    pub(crate) provider_id: ProviderId,
    /// Provider display name threaded onto discovered models and spans.
    pub(crate) provider_name: String,
    /// Provider ownership/source classification.
    pub(crate) source_kind: ProviderSourceKind,
    /// Wire API family used to select the discovery endpoint and decoder.
    pub(crate) api_kind: ApiKind,
    /// Provider base URL before normalization.
    pub(crate) base_url: String,
    /// Authentication header mode for the discovery request.
    pub(crate) auth_mode: AuthHeaderMode,
    /// Redacted authentication credential.
    pub(crate) credential: Credential,
    /// Optional response body cap overriding [`GatewayLimits::max_complete_body_bytes`].
    pub(crate) max_body_bytes: Option<usize>,
}

impl fmt::Debug for DiscoveryRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DiscoveryRequest")
            .field("provider_id", &self.provider_id)
            .field("provider_name", &self.provider_name)
            .field("source_kind", &self.source_kind)
            .field("api_kind", &self.api_kind)
            .field("base_url", &redact_url_for_debug(&self.base_url))
            .field("auth_mode", &self.auth_mode)
            .field("credential", &self.credential)
            .field("max_body_bytes", &self.max_body_bytes)
            .finish()
    }
}
