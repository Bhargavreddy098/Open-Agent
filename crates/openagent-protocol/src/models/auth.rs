//! Authentication tokens, header modes, credentials, and provider connection records.

use crate::ids::ProviderId;
use crate::messages::ApiKind;
use serde::{Deserialize, Serialize};
use std::fmt;

/// Bearer authentication token redacted from debug output to prevent secret leaks.
#[derive(Clone, PartialEq, Eq)]
pub struct BearerToken(String);

impl BearerToken {
    /// Wraps a raw bearer token string.
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// Exposes the raw token for authenticated HTTP authorization headers.
    pub fn expose_secret(&self) -> &str {
        &self.0
    }

    /// Returns `true` when the token is empty.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Debug for BearerToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("BearerToken(***)")
    }
}

/// Connection mode distinguishing direct BYOK providers, self-hosted gateways,
/// and optional organization-managed backends.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ProviderSourceKind {
    /// Direct user-configured provider (`OpenAI`, Anthropic, Gemini, `OpenRouter`, Custom).
    #[default]
    Byok,
    /// Direct self-hosted gateway such as a local Bifrost container (`x-bf-vk` or Bearer).
    SelfHostedGateway,
    /// Optional organization-managed backend proxy (development-only until hardened).
    ManagedBackend,
}

/// Authentication header strategy used when contacting an LLM gateway or provider.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
pub enum AuthHeaderMode {
    /// Standard `Authorization: Bearer <key>`.
    #[default]
    #[serde(rename = "bearer")]
    Bearer,
    /// Bifrost virtual key `x-bf-vk`.
    #[serde(rename = "x-bf-vk")]
    BifrostVirtualKey,
    /// Anthropic-style `x-api-key`.
    #[serde(rename = "x-api-key")]
    ApiKeyHeader,
    /// Google-style `x-goog-api-key` header used by Gemini.
    #[serde(rename = "x-goog-api-key")]
    GoogleApiKeyHeader,
    /// No authorization header.
    #[serde(rename = "none")]
    None,
}

impl AuthHeaderMode {
    /// Returns the default authentication header mode for a direct provider wire API.
    pub const fn default_for_api_kind(api_kind: ApiKind) -> Self {
        match api_kind {
            ApiKind::AnthropicMessages => Self::ApiKeyHeader,
            ApiKind::GeminiGenerateContent => Self::GoogleApiKeyHeader,
            ApiKind::OpenAiChatCompletions | ApiKind::OpenAiResponses => Self::Bearer,
        }
    }
}

/// Source of a provider's active credential (never contains raw secret text).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum CredentialSource {
    /// Stored in the OS keychain (`keyring`).
    Keychain,
    /// Loaded from an explicit environment variable (e.g. `BIFROST_VIRTUAL_KEY`).
    Env {
        /// Environment variable name providing the credential.
        var_name: String,
    },
    /// Held in session-only memory because the OS keychain is unavailable.
    SessionMemory,
    /// No credential is currently configured.
    #[default]
    None,
}

impl CredentialSource {
    /// Returns a concise, secret-free label for display in Settings.
    pub fn label(&self) -> String {
        match self {
            Self::Keychain => "OS keychain".to_owned(),
            Self::Env { var_name } => format!("Env: {var_name}"),
            Self::SessionMemory => "Session memory".to_owned(),
            Self::None => "Not configured".to_owned(),
        }
    }
}

/// Masked provider connection returned by the backend (never contains raw keys).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderConnection {
    /// Provider identifier.
    pub id: ProviderId,
    /// Optional stable connection identifier for replay provenance (`P1`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection_id: Option<String>,
    /// Display name.
    pub name: String,
    /// OpenAI-compatible base URL.
    pub base_url: String,
    /// Wire API family used when contacting this provider.
    #[serde(default)]
    pub api_kind: ApiKind,
    /// Optional preset label used to render provider-specific defaults (for
    /// example `Bifrost Local`, `OpenAI`, `Anthropic`, `Gemini`, `OpenRouter`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_preset: Option<String>,
    /// Connection mode (`byok`, `self_hosted_gateway`, or `managed_backend`).
    #[serde(default)]
    pub source_kind: ProviderSourceKind,
    /// Auth header mode.
    #[serde(default)]
    pub auth_header_mode: AuthHeaderMode,
    /// Whether the provider is enabled.
    #[serde(default)]
    pub enabled: bool,
    /// Whether a secret key is stored in the OS keychain or matched env var.
    #[serde(default)]
    pub has_api_key: bool,
    /// Masked representation of the stored key.
    #[serde(default)]
    pub masked_api_key: Option<String>,
    /// Where the active credential comes from (never contains raw secret text).
    #[serde(default)]
    pub credential_source: CredentialSource,
}

impl ProviderConnection {
    /// Infers the effective connection mode, staying backward-compatible with
    /// legacy `store.json` records created before `sourceKind` existed.
    pub fn effective_source_kind(&self) -> ProviderSourceKind {
        if self.id.as_str() == "managed"
            || self
                .provider_preset
                .as_deref()
                .is_some_and(|p| p.trim().eq_ignore_ascii_case("managed gateway"))
        {
            return ProviderSourceKind::ManagedBackend;
        }
        if self.auth_header_mode == AuthHeaderMode::BifrostVirtualKey
            || self.provider_preset.as_deref().is_some_and(|p| {
                let lower = p.trim().to_ascii_lowercase();
                lower == "bifrost local" || lower == "self-hosted bifrost"
            })
        {
            return ProviderSourceKind::SelfHostedGateway;
        }
        self.source_kind
    }
}

/// Payload sent when adding or updating a provider connection.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderSaveRequest {
    name: String,
    base_url: String,
    /// Wire API family used when contacting this provider.
    #[serde(default)]
    pub api_kind: ApiKind,
    /// Optional preset label used to render provider-specific defaults.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_preset: Option<String>,
    /// Connection mode requested by the caller.
    #[serde(default)]
    source_kind: ProviderSourceKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    api_key: Option<String>,
    auth_header_mode: AuthHeaderMode,
}

impl ProviderSaveRequest {
    /// Creates a new provider save request.
    pub fn new(
        name: impl Into<String>,
        base_url: impl Into<String>,
        api_kind: ApiKind,
        auth_header_mode: AuthHeaderMode,
    ) -> Self {
        Self {
            name: name.into(),
            base_url: base_url.into(),
            api_kind,
            provider_preset: None,
            source_kind: ProviderSourceKind::Byok,
            api_key: None,
            auth_header_mode,
        }
    }

    /// Attaches an explicit connection mode.
    #[must_use]
    pub const fn with_source_kind(mut self, source_kind: ProviderSourceKind) -> Self {
        self.source_kind = source_kind;
        self
    }

    /// Attaches an optional preset label (for example `Self-hosted Bifrost`).
    #[must_use]
    pub fn with_provider_preset(mut self, preset: impl Into<String>) -> Self {
        self.provider_preset = Some(preset.into());
        self
    }

    /// Attaches an API key that will be redacted in [`fmt::Debug`].
    #[must_use]
    pub fn with_api_key(mut self, key: impl Into<String>) -> Self {
        let value = key.into();
        if !value.trim().is_empty() {
            self.api_key = Some(value);
        }
        self
    }

    /// Returns the provider display name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Returns the provider base URL.
    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    /// Returns the wire API family.
    pub const fn api_kind(&self) -> ApiKind {
        self.api_kind
    }

    /// Returns the optional preset label.
    pub fn provider_preset(&self) -> Option<&str> {
        self.provider_preset.as_deref()
    }

    /// Returns the connection mode.
    pub const fn source_kind(&self) -> ProviderSourceKind {
        self.source_kind
    }

    /// Returns the raw API key, when supplied.
    pub fn api_key(&self) -> Option<&str> {
        self.api_key.as_deref()
    }

    /// Returns the explicit authentication header mode.
    pub const fn auth_header_mode(&self) -> AuthHeaderMode {
        self.auth_header_mode
    }
}

impl fmt::Debug for ProviderSaveRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProviderSaveRequest")
            .field("name", &self.name)
            .field("base_url", &self.base_url)
            .field("api_kind", &self.api_kind)
            .field("provider_preset", &self.provider_preset)
            .field("source_kind", &self.source_kind)
            .field("api_key", &self.api_key.as_ref().map(|_| "***"))
            .field("auth_header_mode", &self.auth_header_mode)
            .finish()
    }
}
