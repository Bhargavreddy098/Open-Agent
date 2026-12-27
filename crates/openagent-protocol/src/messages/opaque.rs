//! Wire API kinds, canonical roles, cache markers, and opaque provider blocks.

use super::compatibility::ProviderCompatibility;
use crate::ids::ProviderId;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::fmt;

/// Wire API family that produced or will consume canonical conversation state.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub enum ApiKind {
    /// `OpenAI` Chat Completions API (the legacy default provider wire format).
    #[default]
    #[serde(rename = "openai_chat_completions")]
    OpenAiChatCompletions,
    /// `Anthropic` Messages API.
    #[serde(rename = "anthropic_messages")]
    AnthropicMessages,
    /// `OpenAI` Responses API.
    #[serde(rename = "openai_responses")]
    OpenAiResponses,
    /// `Gemini` `generateContent` / `streamGenerateContent` API.
    #[serde(rename = "gemini_generate_content")]
    GeminiGenerateContent,
}

impl ApiKind {
    /// Returns the stable `snake_case` wire label.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AnthropicMessages => "anthropic_messages",
            Self::OpenAiResponses => "openai_responses",
            Self::OpenAiChatCompletions => "openai_chat_completions",
            Self::GeminiGenerateContent => "gemini_generate_content",
        }
    }
}

impl fmt::Display for ApiKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Author role of a canonical conversation message.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CanonicalRole {
    /// System or harness instruction message.
    System,
    /// User-authored input.
    User,
    /// Model output, including reasoning, text, and tool calls.
    Assistant,
    /// Tool result carrier role used by chat-style wire APIs.
    Tool,
}

/// Provider cache-control marker attached to a content block.
///
/// The marker type and any unknown keys round-trip verbatim in [`Self::extra`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CacheControl {
    /// Marker type such as `ephemeral`.
    #[serde(rename = "type")]
    pub cache_type: String,
    /// Unknown marker fields preserved verbatim.
    #[serde(flatten, default)]
    pub extra: BTreeMap<String, Value>,
}

impl CacheControl {
    /// Creates an ephemeral cache marker (`{"type":"ephemeral"}`).
    pub fn ephemeral() -> Self {
        Self::new("ephemeral")
    }

    /// Creates a cache marker with the given type label.
    pub fn new(cache_type: impl Into<String>) -> Self {
        Self {
            cache_type: cache_type.into(),
            extra: BTreeMap::new(),
        }
    }
}

/// A provider-specific content block preserved verbatim.
///
/// `raw_json` holds the complete provider block, including signatures,
/// encrypted payloads, cache markers, and unknown fields. Compatibility checks
/// compare `provider_id`, `api_kind`, and (when recorded) `connection_id` and
/// `model_id` before the block may be sent to a target provider.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpaqueBlock {
    /// Identifier of the provider that produced the block.
    pub provider_id: ProviderId,
    /// Wire API family that produced the block.
    pub api_kind: ApiKind,
    /// Optional owning connection identifier for replay provenance (Safeguard #6).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection_id: Option<String>,
    /// Optional originating model identifier for replay provenance (Safeguard #6).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_id: Option<String>,
    /// Provider block type such as `thinking` or `redacted_thinking`.
    pub block_type: String,
    /// Complete raw `JSON` block preserved without reconstruction.
    pub raw_json: Value,
}

impl OpaqueBlock {
    /// Creates an opaque block from its provider binding and raw `JSON` payload.
    pub fn new(
        provider_id: impl Into<ProviderId>,
        api_kind: ApiKind,
        block_type: impl Into<String>,
        raw_json: Value,
    ) -> Self {
        Self {
            provider_id: provider_id.into(),
            api_kind,
            connection_id: None,
            model_id: None,
            block_type: block_type.into(),
            raw_json,
        }
    }

    /// Attaches optional connection and model provenance identifiers (Safeguard #6).
    #[must_use]
    pub fn with_provenance(
        mut self,
        connection_id: Option<String>,
        model_id: Option<String>,
    ) -> Self {
        self.connection_id = connection_id;
        self.model_id = model_id;
        self
    }

    /// Returns `true` when this block may be sent to the target under `compatibility`.
    pub fn is_compatible_with(
        &self,
        target_provider_id: &ProviderId,
        target_api_kind: ApiKind,
        compatibility: &ProviderCompatibility,
    ) -> bool {
        compatibility.is_block_compatible(self, target_provider_id, target_api_kind)
    }

    /// Returns `true` when this block matches target provider, API kind, and provenance.
    pub fn is_compatible_with_provenance(
        &self,
        target: &super::compatibility::TargetProvenance<'_>,
        compatibility: &ProviderCompatibility,
    ) -> bool {
        compatibility.is_block_compatible_with_provenance(self, target)
    }

    /// Validates provider-required opaque payload fields.
    ///
    /// Known provider block types enforce their required opaque fields:
    ///
    /// - `Anthropic` `thinking` requires a string `thinking` field and a
    ///   non-empty string `signature` field. A missing or empty signature is
    ///   refused with [`OpaqueBlockError::MissingThinkingSignature`].
    /// - `Anthropic` `redacted_thinking` requires a non-empty string `data` field.
    /// - `OpenAI` Responses `reasoning` requires a non-empty string `id` field.
    /// - `Gemini` `thought` requires boolean `thought: true` and either a
    ///   non-empty string `text` or a non-empty string `thoughtSignature`;
    ///   if `thoughtSignature` is present, it must be a non-empty string.
    /// - `Gemini` `thought_signature` requires a non-empty string
    ///   `thoughtSignature` field.
    /// - When `connection_id` or `model_id` is `Some(...)`, it must not be
    ///   empty or whitespace-only.
    ///
    /// Unknown block types are accepted as long as `provider_id` and
    /// `block_type` are non-empty, so future provider blocks round-trip without
    /// being rejected or rewritten.
    pub fn validate(&self) -> Result<(), OpaqueBlockError> {
        if self.provider_id.as_str().trim().is_empty() {
            return Err(OpaqueBlockError::EmptyProviderId);
        }
        if self.block_type.trim().is_empty() {
            return Err(OpaqueBlockError::EmptyBlockType);
        }
        if self
            .connection_id
            .as_deref()
            .is_some_and(|s| s.trim().is_empty())
        {
            return Err(OpaqueBlockError::EmptyField("connection_id"));
        }
        if self
            .model_id
            .as_deref()
            .is_some_and(|s| s.trim().is_empty())
        {
            return Err(OpaqueBlockError::EmptyField("model_id"));
        }
        match (self.api_kind, self.block_type.as_str()) {
            (ApiKind::AnthropicMessages, "thinking") => {
                let payload = require_payload_object(&self.raw_json)?;
                require_string_field(payload, "thinking")?;
                match payload.get("signature") {
                    Some(Value::String(signature)) if !signature.trim().is_empty() => Ok(()),
                    None | Some(Value::String(_)) => {
                        Err(OpaqueBlockError::MissingThinkingSignature)
                    }
                    Some(_) => Err(OpaqueBlockError::InvalidFieldType("signature")),
                }
            }
            (ApiKind::AnthropicMessages, "redacted_thinking") => {
                let payload = require_payload_object(&self.raw_json)?;
                require_non_empty_string_field(payload, "data")
            }
            (ApiKind::OpenAiResponses, "reasoning") => {
                let payload = require_payload_object(&self.raw_json)?;
                require_non_empty_string_field(payload, "id")
            }
            (ApiKind::GeminiGenerateContent, "thought") => {
                let payload = require_payload_object(&self.raw_json)?;
                match payload.get("thought") {
                    Some(Value::Bool(true)) => {}
                    Some(_) => return Err(OpaqueBlockError::InvalidFieldType("thought")),
                    None => return Err(OpaqueBlockError::MissingField("thought")),
                }
                let has_non_empty_text = match payload.get("text") {
                    Some(Value::String(text)) => !text.trim().is_empty(),
                    Some(_) => return Err(OpaqueBlockError::InvalidFieldType("text")),
                    None => false,
                };
                if payload.contains_key("thoughtSignature") {
                    require_non_empty_string_field(payload, "thoughtSignature")?;
                }
                if has_non_empty_text {
                    Ok(())
                } else {
                    require_non_empty_string_field(payload, "thoughtSignature")
                }
            }
            (ApiKind::GeminiGenerateContent, "thought_signature") => {
                let payload = require_payload_object(&self.raw_json)?;
                require_non_empty_string_field(payload, "thoughtSignature")
            }
            _ => Ok(()),
        }
    }
}

/// Validation failure for an [`OpaqueBlock`] payload.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OpaqueBlockError {
    /// `provider_id` is empty.
    EmptyProviderId,
    /// `block_type` is empty.
    EmptyBlockType,
    /// The block requires an object payload but `raw_json` is another `JSON` type.
    PayloadNotObject,
    /// A required payload field is absent.
    MissingField(&'static str),
    /// A required payload field has the wrong `JSON` type.
    InvalidFieldType(&'static str),
    /// A required payload field holds an empty string.
    EmptyField(&'static str),
    /// An `Anthropic` `thinking` block is missing a non-empty `signature`.
    MissingThinkingSignature,
}

impl fmt::Display for OpaqueBlockError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyProviderId => f.write_str("opaque block provider_id is empty"),
            Self::EmptyBlockType => f.write_str("opaque block block_type is empty"),
            Self::PayloadNotObject => f.write_str("opaque block raw_json must be a JSON object"),
            Self::MissingField(field) => {
                write!(
                    f,
                    "opaque block raw_json is missing required field `{field}`"
                )
            }
            Self::InvalidFieldType(field) => {
                write!(
                    f,
                    "opaque block raw_json field `{field}` has the wrong JSON type"
                )
            }
            Self::EmptyField(field) => {
                write!(f, "opaque block raw_json field `{field}` must not be empty")
            }
            Self::MissingThinkingSignature => {
                f.write_str("thinking block is missing its required signature")
            }
        }
    }
}

impl std::error::Error for OpaqueBlockError {}

fn require_payload_object(raw_json: &Value) -> Result<&Map<String, Value>, OpaqueBlockError> {
    raw_json
        .as_object()
        .ok_or(OpaqueBlockError::PayloadNotObject)
}

fn require_field<'a>(
    payload: &'a Map<String, Value>,
    field: &'static str,
) -> Result<&'a Value, OpaqueBlockError> {
    payload
        .get(field)
        .ok_or(OpaqueBlockError::MissingField(field))
}

fn require_string_field<'a>(
    payload: &'a Map<String, Value>,
    field: &'static str,
) -> Result<&'a str, OpaqueBlockError> {
    match require_field(payload, field)? {
        Value::String(value) => Ok(value.as_str()),
        _ => Err(OpaqueBlockError::InvalidFieldType(field)),
    }
}

fn require_non_empty_string_field(
    payload: &Map<String, Value>,
    field: &'static str,
) -> Result<(), OpaqueBlockError> {
    if require_string_field(payload, field)?.trim().is_empty() {
        Err(OpaqueBlockError::EmptyField(field))
    } else {
        Ok(())
    }
}
