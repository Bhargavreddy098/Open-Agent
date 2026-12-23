//! Canonical conversation messages, opaque provider blocks, and continuation state (refactor-plan Phase 5).
//!
//! The canonical transcript stores portable content blocks (text, image, tool
//! call, tool result, and plain reasoning) alongside [`OpaqueBlock`] values
//! that preserve provider-specific payloads verbatim. Opaque blocks are bound
//! to the provider and API kind that produced them; [`ProviderCompatibility`]
//! controls when they may be forwarded to another target, and
//! [`prepare_conversation_for_provider`] omits incompatible blocks with typed
//! [`OmittedBlock`] notices while leaving the stored messages untouched.
//!
//! Provider-signed or encrypted reasoning (for example `Anthropic` `thinking`
//! blocks with signatures, `redacted_thinking` blocks, or `OpenAI` Responses
//! reasoning items) must be stored as [`OpaqueBlock`] values so signatures,
//! encrypted payloads, and unknown fields survive round trips without being
//! reconstructed. [`validate_replay`] refuses malformed provider state instead
//! of silently stripping required fields.

use crate::ids::{MessageId, ProviderId, ToolCallId};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};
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
/// compare both `provider_id` and `api_kind` before the block may be sent to a
/// target provider.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpaqueBlock {
    /// Identifier of the provider that produced the block.
    pub provider_id: ProviderId,
    /// Wire API family that produced the block.
    pub api_kind: ApiKind,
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
            block_type: block_type.into(),
            raw_json,
        }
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

    /// Validates provider-required opaque payload fields.
    ///
    /// Known provider block types enforce their required opaque fields:
    ///
    /// - `Anthropic` `thinking` requires a string `thinking` field and a
    ///   non-empty string `signature` field. A missing or empty signature is
    ///   refused with [`OpaqueBlockError::MissingThinkingSignature`].
    /// - `Anthropic` `redacted_thinking` requires a non-empty string `data` field.
    /// - `OpenAI` Responses `reasoning` requires a non-empty string `id` field.
    ///
    /// Unknown block types are accepted as long as `provider_id` and
    /// `block_type` are non-empty, so future provider blocks round-trip without
    /// being rejected or rewritten.
    pub fn validate(&self) -> Result<(), OpaqueBlockError> {
        if self.provider_id.is_empty() {
            return Err(OpaqueBlockError::EmptyProviderId);
        }
        if self.block_type.trim().is_empty() {
            return Err(OpaqueBlockError::EmptyBlockType);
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
                require_non_empty_string_field(payload, "thought")
            }
            (ApiKind::GeminiGenerateContent, "thought_signature") => {
                let payload = require_payload_object(&self.raw_json)?;
                require_non_empty_string_field(payload, "thought_signature")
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

/// A text content block.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextBlock {
    /// UTF-8 text content.
    pub text: String,
    /// Optional provider cache-control marker preserved on replay.
    #[serde(
        rename = "cache_control",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub cache_control: Option<CacheControl>,
    /// Unknown block fields preserved verbatim.
    #[serde(flatten, default)]
    pub extra: BTreeMap<String, Value>,
}

impl TextBlock {
    /// Creates a text block without a cache-control marker.
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            cache_control: None,
            extra: BTreeMap::new(),
        }
    }
}

/// URL image source.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UrlImageSource {
    /// Image URL.
    pub url: String,
    /// Unknown source fields preserved verbatim.
    #[serde(flatten, default)]
    pub extra: BTreeMap<String, Value>,
}

impl UrlImageSource {
    /// Creates a URL image source.
    pub fn new(url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            extra: BTreeMap::new(),
        }
    }
}

/// Inline base64 image source.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Base64ImageSource {
    /// Media type such as `image/png`.
    #[serde(rename = "media_type")]
    pub media_type: String,
    /// Base64-encoded image bytes.
    pub data: String,
    /// Unknown source fields preserved verbatim.
    #[serde(flatten, default)]
    pub extra: BTreeMap<String, Value>,
}

impl Base64ImageSource {
    /// Creates an inline base64 image source.
    pub fn new(media_type: impl Into<String>, data: impl Into<String>) -> Self {
        Self {
            media_type: media_type.into(),
            data: data.into(),
            extra: BTreeMap::new(),
        }
    }
}

/// Source of an image content block.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ImageSource {
    /// Remote image referenced by URL.
    Url(UrlImageSource),
    /// Inline base64-encoded image bytes with a media type.
    Base64(Base64ImageSource),
}

/// An image content block.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageBlock {
    /// Image source (`url` or `base64` with media type).
    pub source: ImageSource,
    /// Optional provider cache-control marker preserved on replay.
    #[serde(
        rename = "cache_control",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub cache_control: Option<CacheControl>,
    /// Unknown block fields preserved verbatim.
    #[serde(flatten, default)]
    pub extra: BTreeMap<String, Value>,
}

impl ImageBlock {
    /// Creates an image block from a source.
    pub fn new(source: ImageSource) -> Self {
        Self {
            source,
            cache_control: None,
            extra: BTreeMap::new(),
        }
    }

    /// Creates an image block with a URL source.
    pub fn from_url(url: impl Into<String>) -> Self {
        Self::new(ImageSource::Url(UrlImageSource::new(url)))
    }

    /// Creates an image block with inline base64 data and a media type.
    pub fn from_base64(media_type: impl Into<String>, data: impl Into<String>) -> Self {
        Self::new(ImageSource::Base64(Base64ImageSource::new(
            media_type, data,
        )))
    }
}

/// A tool call block with a provider-stable tool call identifier.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolCallBlock {
    /// Provider-stable tool call identifier, preserved across turns.
    pub id: ToolCallId,
    /// Tool name.
    pub name: String,
    /// `JSON` arguments sent by the model, preserved verbatim.
    pub arguments: Value,
    /// Optional provider cache-control marker preserved on replay.
    #[serde(
        rename = "cache_control",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub cache_control: Option<CacheControl>,
    /// Unknown block fields preserved verbatim.
    #[serde(flatten, default)]
    pub extra: BTreeMap<String, Value>,
}

impl ToolCallBlock {
    /// Creates a tool call block.
    pub fn new(id: impl Into<ToolCallId>, name: impl Into<String>, arguments: Value) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            arguments,
            cache_control: None,
            extra: BTreeMap::new(),
        }
    }
}

/// A tool result block addressed to a prior tool call identifier.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolResultBlock {
    /// Identifier of the tool call this block answers.
    pub tool_call_id: ToolCallId,
    /// Result text returned to the model.
    pub content: String,
    /// Whether the tool invocation failed.
    #[serde(default)]
    pub is_error: bool,
    /// Optional provider cache-control marker preserved on replay.
    #[serde(
        rename = "cache_control",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub cache_control: Option<CacheControl>,
    /// Unknown block fields preserved verbatim.
    #[serde(flatten, default)]
    pub extra: BTreeMap<String, Value>,
}

impl ToolResultBlock {
    /// Creates a successful tool result block.
    pub fn new(tool_call_id: impl Into<ToolCallId>, content: impl Into<String>) -> Self {
        Self {
            tool_call_id: tool_call_id.into(),
            content: content.into(),
            is_error: false,
            cache_control: None,
            extra: BTreeMap::new(),
        }
    }
}

/// Plain, provider-neutral reasoning text block.
///
/// Provider-signed or encrypted reasoning (such as `Anthropic` thinking
/// signatures, redacted thinking, or `OpenAI` Responses reasoning items) must
/// be stored as [`OpaqueBlock`] so provider state remains verbatim.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReasoningBlock {
    /// Visible reasoning text.
    pub text: String,
    /// Unknown block fields preserved verbatim.
    #[serde(flatten, default)]
    pub extra: BTreeMap<String, Value>,
}

impl ReasoningBlock {
    /// Creates a plain reasoning block.
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            extra: BTreeMap::new(),
        }
    }
}

/// A canonical content block inside a conversation message.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ContentBlock {
    /// Text content.
    Text(TextBlock),
    /// Image content with a URL or base64 source.
    Image(ImageBlock),
    /// Tool call content.
    ToolCall(ToolCallBlock),
    /// Tool result content.
    ToolResult(ToolResultBlock),
    /// Plain reasoning text content.
    Reasoning(ReasoningBlock),
    /// Provider-bound opaque block preserved verbatim.
    Opaque(OpaqueBlock),
}

impl ContentBlock {
    /// Validates block-local required fields and opaque provider rules.
    pub fn validate(&self) -> Result<(), BlockValidationError> {
        match self {
            Self::Text(block) => validate_cache_control(block.cache_control.as_ref()),
            Self::Image(block) => {
                validate_cache_control(block.cache_control.as_ref())?;
                match &block.source {
                    ImageSource::Url(source) => {
                        if source.url.trim().is_empty() {
                            Err(BlockValidationError::EmptyImageField("url"))
                        } else {
                            Ok(())
                        }
                    }
                    ImageSource::Base64(source) => {
                        if source.media_type.trim().is_empty() {
                            return Err(BlockValidationError::EmptyImageField("media_type"));
                        }
                        if source.data.trim().is_empty() {
                            return Err(BlockValidationError::EmptyImageField("data"));
                        }
                        Ok(())
                    }
                }
            }
            Self::ToolCall(block) => {
                validate_cache_control(block.cache_control.as_ref())?;
                if block.id.is_empty() {
                    return Err(BlockValidationError::EmptyToolCallId);
                }
                if block.name.trim().is_empty() {
                    return Err(BlockValidationError::EmptyToolName);
                }
                Ok(())
            }
            Self::ToolResult(block) => {
                validate_cache_control(block.cache_control.as_ref())?;
                if block.tool_call_id.is_empty() {
                    return Err(BlockValidationError::EmptyToolResultId);
                }
                Ok(())
            }
            Self::Reasoning(_) => Ok(()),
            Self::Opaque(block) => block.validate().map_err(BlockValidationError::Opaque),
        }
    }
}

fn validate_cache_control(
    cache_control: Option<&CacheControl>,
) -> Result<(), BlockValidationError> {
    if let Some(marker) = cache_control {
        if marker.cache_type.trim().is_empty() {
            return Err(BlockValidationError::EmptyCacheControlType);
        }
    }
    Ok(())
}

/// Validation failure for a single [`ContentBlock`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BlockValidationError {
    /// A tool call block has an empty tool call identifier.
    EmptyToolCallId,
    /// A tool call block has an empty tool name.
    EmptyToolName,
    /// A tool result block has an empty tool call identifier.
    EmptyToolResultId,
    /// An image source field must not be empty (`url`, `media_type`, or `data`).
    EmptyImageField(&'static str),
    /// A cache-control marker has an empty type.
    EmptyCacheControlType,
    /// An opaque block failed provider validation.
    Opaque(OpaqueBlockError),
}

impl fmt::Display for BlockValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyToolCallId => f.write_str("tool call id is empty"),
            Self::EmptyToolName => f.write_str("tool call name is empty"),
            Self::EmptyToolResultId => f.write_str("tool result tool_call_id is empty"),
            Self::EmptyImageField(field) => write!(f, "image source field `{field}` is empty"),
            Self::EmptyCacheControlType => f.write_str("cache control type is empty"),
            Self::Opaque(error) => write!(f, "opaque block invalid: {error}"),
        }
    }
}

impl std::error::Error for BlockValidationError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        if let Self::Opaque(error) = self {
            Some(error)
        } else {
            None
        }
    }
}

/// A canonical conversation message with ordered content blocks.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CanonicalMessage {
    /// Stable message identifier.
    pub id: MessageId,
    /// Author role.
    pub role: CanonicalRole,
    /// Ordered content blocks.
    pub blocks: Vec<ContentBlock>,
    /// Unknown message-level fields preserved verbatim.
    #[serde(flatten, default)]
    pub extra: BTreeMap<String, Value>,
}

impl CanonicalMessage {
    /// Creates a canonical message from its identifier, role, and blocks.
    pub fn new(id: impl Into<MessageId>, role: CanonicalRole, blocks: Vec<ContentBlock>) -> Self {
        Self {
            id: id.into(),
            role,
            blocks,
            extra: BTreeMap::new(),
        }
    }

    /// Validates required fields and opaque provider state on every block.
    pub fn validate(&self) -> Result<(), MessageValidationError> {
        if self.id.is_empty() {
            return Err(MessageValidationError::EmptyMessageId);
        }
        let mut tool_call_ids = BTreeSet::new();
        for (block_index, block) in self.blocks.iter().enumerate() {
            block
                .validate()
                .map_err(|error| MessageValidationError::Block { block_index, error })?;
            if let ContentBlock::ToolCall(call) = block {
                if !tool_call_ids.insert(call.id.as_str()) {
                    return Err(MessageValidationError::DuplicateToolCallId {
                        tool_call_id: call.id.as_str().to_owned(),
                    });
                }
            }
        }
        Ok(())
    }
}

/// Validation failure for a [`CanonicalMessage`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MessageValidationError {
    /// The message identifier is empty.
    EmptyMessageId,
    /// A content block failed validation.
    Block {
        /// Index of the failing block in [`CanonicalMessage::blocks`].
        block_index: usize,
        /// Underlying block-local validation error.
        error: BlockValidationError,
    },
    /// Two tool call blocks in the message reuse an identifier.
    DuplicateToolCallId {
        /// Duplicated tool call identifier.
        tool_call_id: String,
    },
}

impl fmt::Display for MessageValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyMessageId => f.write_str("message id is empty"),
            Self::Block { block_index, error } => {
                write!(f, "message block {block_index} invalid: {error}")
            }
            Self::DuplicateToolCallId { tool_call_id } => {
                write!(f, "message reuses tool call id `{tool_call_id}`")
            }
        }
    }
}

impl std::error::Error for MessageValidationError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        if let Self::Block { error, .. } = self {
            Some(error)
        } else {
            None
        }
    }
}

/// Replay validation failure for a canonical conversation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReplayValidationError {
    /// A message in the conversation failed local validation.
    Message {
        /// Index of the failing message in the conversation.
        message_index: usize,
        /// Underlying message validation error.
        error: MessageValidationError,
    },
    /// Two tool calls in the conversation reuse a tool call identifier.
    DuplicateToolCallId {
        /// Duplicated tool call identifier.
        tool_call_id: String,
    },
    /// A tool result references a tool call that has not appeared earlier.
    MissingToolCallForResult {
        /// Referenced tool call identifier.
        tool_call_id: String,
    },
}

impl fmt::Display for ReplayValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Message {
                message_index,
                error,
            } => write!(f, "message {message_index} invalid: {error}"),
            Self::DuplicateToolCallId { tool_call_id } => {
                write!(f, "conversation reuses tool call id `{tool_call_id}`")
            }
            Self::MissingToolCallForResult { tool_call_id } => {
                write!(
                    f,
                    "tool result references unknown tool call `{tool_call_id}`"
                )
            }
        }
    }
}

impl std::error::Error for ReplayValidationError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        if let Self::Message { error, .. } = self {
            Some(error)
        } else {
            None
        }
    }
}

/// Validates canonical messages for replay to a provider.
///
/// Every message is checked for required block fields, opaque provider fields
/// (including `Anthropic` thinking signatures), unique tool call identifiers,
/// and tool result references that point at an earlier tool call. Missing
/// provider-required state is refused with a typed error instead of being
/// stripped or reconstructed.
pub fn validate_replay(messages: &[CanonicalMessage]) -> Result<(), ReplayValidationError> {
    let mut seen_calls = BTreeSet::new();
    for (message_index, message) in messages.iter().enumerate() {
        message
            .validate()
            .map_err(|error| ReplayValidationError::Message {
                message_index,
                error,
            })?;
        for block in &message.blocks {
            match block {
                ContentBlock::ToolCall(call) => {
                    if !seen_calls.insert(call.id.as_str()) {
                        return Err(ReplayValidationError::DuplicateToolCallId {
                            tool_call_id: call.id.as_str().to_owned(),
                        });
                    }
                }
                ContentBlock::ToolResult(result) => {
                    if !seen_calls.contains(result.tool_call_id.as_str()) {
                        return Err(ReplayValidationError::MissingToolCallForResult {
                            tool_call_id: result.tool_call_id.as_str().to_owned(),
                        });
                    }
                }
                ContentBlock::Text(_)
                | ContentBlock::Image(_)
                | ContentBlock::Reasoning(_)
                | ContentBlock::Opaque(_) => {}
            }
        }
    }
    Ok(())
}

/// An explicit rule allowing opaque blocks from one provider/API to reach another.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompatibilityRule {
    /// Provider that produced the opaque block.
    pub source_provider_id: ProviderId,
    /// API kind that produced the opaque block.
    pub source_api_kind: ApiKind,
    /// Target provider allowed to receive the block.
    pub target_provider_id: ProviderId,
    /// Target API kind allowed to receive the block.
    pub target_api_kind: ApiKind,
}

impl CompatibilityRule {
    /// Creates an explicit source-to-target opaque block compatibility rule.
    pub fn new(
        source_provider_id: impl Into<ProviderId>,
        source_api_kind: ApiKind,
        target_provider_id: impl Into<ProviderId>,
        target_api_kind: ApiKind,
    ) -> Self {
        Self {
            source_provider_id: source_provider_id.into(),
            source_api_kind,
            target_provider_id: target_provider_id.into(),
            target_api_kind,
        }
    }
}

/// Declared opaque block compatibility between provider/API pairs.
///
/// A block is always compatible with its own exact provider and API kind. Any
/// other target requires an explicit [`CompatibilityRule`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderCompatibility {
    /// Explicit cross-provider or cross-API compatibility rules.
    #[serde(default)]
    pub rules: BTreeSet<CompatibilityRule>,
}

impl ProviderCompatibility {
    /// Returns an empty rule set that allows only same-provider, same-API blocks.
    pub fn none() -> Self {
        Self::default()
    }

    /// Builds a rule set from explicit compatibility rules.
    pub fn with_rules(rules: impl IntoIterator<Item = CompatibilityRule>) -> Self {
        Self {
            rules: rules.into_iter().collect(),
        }
    }

    /// Adds an explicit compatibility rule.
    pub fn declare(&mut self, rule: CompatibilityRule) {
        self.rules.insert(rule);
    }

    /// Returns `true` when the source provider/API may send opaque blocks to the target.
    pub fn is_compatible(
        &self,
        source_provider_id: &ProviderId,
        source_api_kind: ApiKind,
        target_provider_id: &ProviderId,
        target_api_kind: ApiKind,
    ) -> bool {
        if source_provider_id.as_str() == target_provider_id.as_str()
            && source_api_kind == target_api_kind
        {
            return true;
        }
        self.rules.iter().any(|rule| {
            rule.source_provider_id.as_str() == source_provider_id.as_str()
                && rule.source_api_kind == source_api_kind
                && rule.target_provider_id.as_str() == target_provider_id.as_str()
                && rule.target_api_kind == target_api_kind
        })
    }

    /// Returns `true` when `block` may be sent to the target provider/API.
    pub fn is_block_compatible(
        &self,
        block: &OpaqueBlock,
        target_provider_id: &ProviderId,
        target_api_kind: ApiKind,
    ) -> bool {
        self.is_compatible(
            &block.provider_id,
            block.api_kind,
            target_provider_id,
            target_api_kind,
        )
    }

    /// Prepares stored messages for the target provider/API using these rules.
    pub fn prepare_conversation(
        &self,
        stored_messages: &[CanonicalMessage],
        target_provider_id: &ProviderId,
        target_api_kind: ApiKind,
    ) -> PreparedConversation {
        prepare_conversation_for_provider(
            stored_messages,
            target_provider_id,
            target_api_kind,
            self,
        )
    }
}

/// Visible notice for an opaque block omitted from a provider request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OmittedBlock {
    /// Index of the message in the stored conversation.
    pub message_index: usize,
    /// Index of the omitted block in the stored message's `blocks`.
    pub block_index: usize,
    /// Provider that produced the omitted block.
    pub provider_id: ProviderId,
    /// API kind that produced the omitted block.
    pub api_kind: ApiKind,
    /// Provider block type that was omitted.
    pub block_type: String,
    /// Human-readable notice suitable for display or diagnostics.
    pub notice: String,
}

/// Result of preparing stored canonical messages for a target provider/API.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreparedConversation {
    /// Messages safe to send to the target provider, in original order.
    pub messages: Vec<CanonicalMessage>,
    /// Visible notices for incompatible opaque blocks removed from the request.
    pub omitted: Vec<OmittedBlock>,
}

impl PreparedConversation {
    /// Returns `true` when at least one opaque block was omitted.
    pub fn has_omissions(&self) -> bool {
        !self.omitted.is_empty()
    }

    /// Consumes the prepared conversation and returns its messages.
    pub fn into_messages(self) -> Vec<CanonicalMessage> {
        self.messages
    }
}

/// Prepares stored canonical messages for a target provider/API.
///
/// Opaque blocks whose `provider_id` and `api_kind` match the target, or whose
/// source-to-target pair is declared in `compatibility`, are forwarded
/// verbatim. Other opaque blocks are omitted from the prepared copy and
/// reported in [`PreparedConversation::omitted`]. The stored messages are not
/// modified, so switching back to the original provider restores every
/// omitted block exactly as stored.
pub fn prepare_conversation_for_provider(
    stored_messages: &[CanonicalMessage],
    target_provider_id: &ProviderId,
    target_api_kind: ApiKind,
    compatibility: &ProviderCompatibility,
) -> PreparedConversation {
    let mut prepared_messages = Vec::with_capacity(stored_messages.len());
    let mut omitted = Vec::new();
    for (message_index, message) in stored_messages.iter().enumerate() {
        let mut kept_blocks = Vec::with_capacity(message.blocks.len());
        for (block_index, block) in message.blocks.iter().enumerate() {
            if let ContentBlock::Opaque(opaque) = block {
                if !compatibility.is_block_compatible(opaque, target_provider_id, target_api_kind) {
                    omitted.push(OmittedBlock {
                        message_index,
                        block_index,
                        provider_id: opaque.provider_id.clone(),
                        api_kind: opaque.api_kind,
                        block_type: opaque.block_type.clone(),
                        notice: omission_notice(opaque, target_provider_id, target_api_kind),
                    });
                    continue;
                }
            }
            kept_blocks.push(block.clone());
        }
        prepared_messages.push(CanonicalMessage {
            id: message.id.clone(),
            role: message.role,
            blocks: kept_blocks,
            extra: message.extra.clone(),
        });
    }
    PreparedConversation {
        messages: prepared_messages,
        omitted,
    }
}

fn omission_notice(
    opaque: &OpaqueBlock,
    target_provider_id: &ProviderId,
    target_api_kind: ApiKind,
) -> String {
    format!(
        "omitted opaque `{}` block from provider `{}` ({}) because target provider `{}` ({}) is not declared compatible",
        opaque.block_type, opaque.provider_id, opaque.api_kind, target_provider_id, target_api_kind
    )
}

/// Per-run provider continuation state preserved verbatim across turns.
///
/// Stores response identifiers, an optional continuation token, encrypted
/// reasoning contexts, and arbitrary provider state values. Values are never
/// decoded, reconstructed, or forwarded to a different provider/API without
/// matching [`ContinuationState::ensure_compatible`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContinuationState {
    /// Run identifier this continuation state belongs to.
    pub run_id: String,
    /// Provider that issued the continuation state.
    pub provider_id: ProviderId,
    /// Wire API family that issued the continuation state.
    pub api_kind: ApiKind,
    /// Provider-issued response identifiers in arrival order.
    #[serde(default)]
    pub response_ids: Vec<String>,
    /// Optional provider continuation token preserved verbatim.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continuation_token: Option<String>,
    /// Encrypted reasoning contexts preserved as raw `JSON` values.
    #[serde(default)]
    pub encrypted_reasoning: Vec<Value>,
    /// Arbitrary provider state values preserved verbatim.
    #[serde(default)]
    pub provider_state: BTreeMap<String, Value>,
    /// Unknown top-level fields preserved verbatim.
    #[serde(flatten, default)]
    pub extra: BTreeMap<String, Value>,
}

impl ContinuationState {
    /// Creates an empty continuation state for a run and provider/API pair.
    pub fn new(
        run_id: impl Into<String>,
        provider_id: impl Into<ProviderId>,
        api_kind: ApiKind,
    ) -> Self {
        Self {
            run_id: run_id.into(),
            provider_id: provider_id.into(),
            api_kind,
            response_ids: Vec::new(),
            continuation_token: None,
            encrypted_reasoning: Vec::new(),
            provider_state: BTreeMap::new(),
            extra: BTreeMap::new(),
        }
    }

    /// Returns `true` when this state belongs to the given provider and API kind.
    pub fn is_for(&self, provider_id: &ProviderId, api_kind: ApiKind) -> bool {
        self.provider_id.as_str() == provider_id.as_str() && self.api_kind == api_kind
    }

    /// Validates required continuation state fields.
    pub fn validate(&self) -> Result<(), ContinuationStateError> {
        if self.run_id.trim().is_empty() {
            return Err(ContinuationStateError::EmptyRunId);
        }
        if self.provider_id.is_empty() {
            return Err(ContinuationStateError::EmptyProviderId);
        }
        if let Some((index, _)) = self
            .response_ids
            .iter()
            .enumerate()
            .find(|(_, id)| id.trim().is_empty())
        {
            return Err(ContinuationStateError::EmptyResponseId { index });
        }
        if self
            .continuation_token
            .as_deref()
            .is_some_and(|token| token.trim().is_empty())
        {
            return Err(ContinuationStateError::EmptyContinuationToken);
        }
        Ok(())
    }

    /// Validates this state and refuses use with a different provider or API kind.
    pub fn ensure_compatible(
        &self,
        target_provider_id: &ProviderId,
        target_api_kind: ApiKind,
    ) -> Result<(), ContinuationStateError> {
        self.validate()?;
        if self.is_for(target_provider_id, target_api_kind) {
            Ok(())
        } else {
            Err(ContinuationStateError::ProviderMismatch {
                stored_provider_id: self.provider_id.clone(),
                stored_api_kind: self.api_kind,
                target_provider_id: target_provider_id.clone(),
                target_api_kind,
            })
        }
    }
}

/// Validation failure for [`ContinuationState`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ContinuationStateError {
    /// The run identifier is empty.
    EmptyRunId,
    /// The provider identifier is empty.
    EmptyProviderId,
    /// A response identifier at `index` is empty.
    EmptyResponseId {
        /// Index of the empty response identifier.
        index: usize,
    },
    /// A continuation token is present but empty.
    EmptyContinuationToken,
    /// The state belongs to a different provider or API kind than the target.
    ProviderMismatch {
        /// Provider stored on the continuation state.
        stored_provider_id: ProviderId,
        /// API kind stored on the continuation state.
        stored_api_kind: ApiKind,
        /// Provider attempting to consume the state.
        target_provider_id: ProviderId,
        /// API kind attempting to consume the state.
        target_api_kind: ApiKind,
    },
}

impl fmt::Display for ContinuationStateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyRunId => f.write_str("continuation state run_id is empty"),
            Self::EmptyProviderId => f.write_str("continuation state provider_id is empty"),
            Self::EmptyResponseId { index } => {
                write!(f, "continuation state response_ids[{index}] is empty")
            }
            Self::EmptyContinuationToken => {
                f.write_str("continuation state continuation_token is empty")
            }
            Self::ProviderMismatch {
                stored_provider_id,
                stored_api_kind,
                target_provider_id,
                target_api_kind,
            } => write!(
                f,
                "continuation state belongs to provider `{stored_provider_id}` ({stored_api_kind}), not `{target_provider_id}` ({target_api_kind})"
            ),
        }
    }
}

impl std::error::Error for ContinuationStateError {}

#[cfg(test)]
mod tests {
    use super::*;

    const GOLDEN_CONVERSATION: &str = r#"[
        {
            "id": "msg_user_1",
            "role": "user",
            "metadata": { "traceId": "trace-golden-001" },
            "blocks": [
                {
                    "type": "text",
                    "text": "Inspect the attached diagram and run the test suite.",
                    "cache_control": { "type": "ephemeral", "ttl": "1h" },
                    "annotations": [{ "type": "citation", "index": 0, "note": "vendor extension" }]
                },
                {
                    "type": "image",
                    "source": {
                        "type": "base64",
                        "media_type": "image/png",
                        "data": "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAusB9Y9ZQmcAAAAASUVORK5CYII=",
                        "vendorSourceTag": "vision-v2"
                    },
                    "cache_control": { "type": "ephemeral" }
                },
                {
                    "type": "image",
                    "source": {
                        "type": "url",
                        "url": "https://example.com/diagram.png",
                        "detail": "high"
                    }
                }
            ]
        },
        {
            "id": "msg_assistant_1",
            "role": "assistant",
            "blocks": [
                {
                    "type": "reasoning",
                    "text": "I should inspect the workspace before launching tests.",
                    "summaryFormat": "paragraph"
                },
                {
                    "type": "opaque",
                    "providerId": "anthropic-primary",
                    "apiKind": "anthropic_messages",
                    "blockType": "thinking",
                    "rawJson": {
                        "type": "thinking",
                        "thinking": "The tool call needs the workspace test command.",
                        "signature": "EqQBCgIYAhIM1gbcDa9GJwZA2b3hGgxBdjrkzLoky3dl1pkiOpaqueSignature==",
                        "vendorMeta": { "signatureVersion": 4 }
                    }
                },
                {
                    "type": "opaque",
                    "providerId": "anthropic-primary",
                    "apiKind": "anthropic_messages",
                    "blockType": "redacted_thinking",
                    "rawJson": {
                        "type": "redacted_thinking",
                        "data": "EmwKAhgBEgy3vaRedactedCiphertextPayload"
                    }
                },
                {
                    "type": "opaque",
                    "providerId": "openai-primary",
                    "apiKind": "openai_responses",
                    "blockType": "reasoning",
                    "rawJson": {
                        "id": "rs_68c3d4f5e6a7b8c9",
                        "type": "reasoning",
                        "summary": [],
                        "encrypted_content": "gAAAAABnOpenAiReasoningCiphertext"
                    }
                },
                {
                    "type": "tool_call",
                    "id": "toolu_01AbCdEf123456",
                    "name": "bash",
                    "arguments": { "command": "cargo test -j 1 --workspace", "timeout": 120 },
                    "providerItemId": "fc_001"
                }
            ]
        },
        {
            "id": "msg_tool_1",
            "role": "tool",
            "blocks": [
                {
                    "type": "tool_result",
                    "toolCallId": "toolu_01AbCdEf123456",
                    "content": "test result: ok. 42 passed; 0 failed",
                    "isError": false,
                    "cache_control": { "type": "ephemeral" },
                    "providerResultMeta": { "latencyMs": 812 }
                },
                {
                    "type": "opaque",
                    "providerId": "anthropic-primary",
                    "apiKind": "anthropic_messages",
                    "blockType": "server_tool_use",
                    "rawJson": {
                        "type": "server_tool_use",
                        "id": "srvtoolu_01UnknownBlock",
                        "name": "web_search",
                        "input": { "query": "rust canonical messages" }
                    }
                }
            ]
        }
    ]"#;

    fn to_json<T: Serialize>(value: &T) -> Result<String, String> {
        serde_json::to_string(value).map_err(|error| error.to_string())
    }

    fn from_json<T: serde::de::DeserializeOwned>(json: &str) -> Result<T, String> {
        serde_json::from_str(json).map_err(|error| error.to_string())
    }

    fn golden_conversation() -> Result<Vec<CanonicalMessage>, String> {
        from_json(GOLDEN_CONVERSATION)
    }

    fn find_opaque<'a>(message: &'a CanonicalMessage, block_type: &str) -> Option<&'a OpaqueBlock> {
        message.blocks.iter().find_map(|block| match block {
            ContentBlock::Opaque(opaque) if opaque.block_type == block_type => Some(opaque),
            _ => None,
        })
    }

    fn find_tool_call_id(message: &CanonicalMessage) -> Option<&ToolCallId> {
        message.blocks.iter().find_map(|block| match block {
            ContentBlock::ToolCall(call) => Some(&call.id),
            _ => None,
        })
    }

    fn find_tool_result_id(message: &CanonicalMessage) -> Option<&ToolCallId> {
        message.blocks.iter().find_map(|block| match block {
            ContentBlock::ToolResult(result) => Some(&result.tool_call_id),
            _ => None,
        })
    }

    #[test]
    fn golden_conversation_round_trips_losslessly() -> Result<(), String> {
        let parsed = golden_conversation()?;
        assert_eq!(parsed.len(), 3);
        validate_replay(&parsed).map_err(|error| error.to_string())?;

        let original_value: Value = from_json(GOLDEN_CONVERSATION)?;
        let serialized = to_json(&parsed)?;
        let serialized_value: Value = from_json(&serialized)?;
        assert_eq!(original_value, serialized_value);

        let reparsed: Vec<CanonicalMessage> = from_json(&serialized)?;
        assert_eq!(to_json(&reparsed)?, serialized);
        assert_eq!(reparsed, parsed);

        let Some(user) = parsed.first() else {
            return Err("missing user message".to_owned());
        };
        assert_eq!(
            user.extra
                .get("metadata")
                .and_then(|value| value.get("traceId"))
                .and_then(Value::as_str),
            Some("trace-golden-001")
        );
        let Some(ContentBlock::Text(text)) = user.blocks.first() else {
            return Err("missing text block".to_owned());
        };
        assert_eq!(
            text.cache_control
                .as_ref()
                .map(|marker| marker.cache_type.as_str()),
            Some("ephemeral")
        );
        assert_eq!(
            text.cache_control
                .as_ref()
                .and_then(|marker| marker.extra.get("ttl"))
                .and_then(Value::as_str),
            Some("1h")
        );
        assert_eq!(
            text.extra
                .get("annotations")
                .and_then(Value::as_array)
                .map(Vec::len),
            Some(1)
        );

        let Some(ContentBlock::Image(image)) = user.blocks.get(1) else {
            return Err("missing base64 image block".to_owned());
        };
        let ImageSource::Base64(base64) = &image.source else {
            return Err("expected base64 image source".to_owned());
        };
        assert_eq!(base64.media_type, "image/png");
        assert_eq!(
            base64.extra.get("vendorSourceTag").and_then(Value::as_str),
            Some("vision-v2")
        );

        let Some(assistant) = parsed.get(1) else {
            return Err("missing assistant message".to_owned());
        };
        let Some(thinking) = find_opaque(assistant, "thinking") else {
            return Err("missing thinking block".to_owned());
        };
        assert_eq!(thinking.provider_id, ProviderId::from("anthropic-primary"));
        assert_eq!(thinking.api_kind, ApiKind::AnthropicMessages);
        assert_eq!(
            thinking.raw_json.get("signature").and_then(Value::as_str),
            Some("EqQBCgIYAhIM1gbcDa9GJwZA2b3hGgxBdjrkzLoky3dl1pkiOpaqueSignature==")
        );
        assert_eq!(
            thinking
                .raw_json
                .get("vendorMeta")
                .and_then(|value| value.get("signatureVersion"))
                .and_then(Value::as_u64),
            Some(4)
        );

        let Some(redacted) = find_opaque(assistant, "redacted_thinking") else {
            return Err("missing redacted_thinking block".to_owned());
        };
        assert_eq!(
            redacted.raw_json.get("data").and_then(Value::as_str),
            Some("EmwKAhgBEgy3vaRedactedCiphertextPayload")
        );

        let Some(reasoning_item) = find_opaque(assistant, "reasoning") else {
            return Err("missing OpenAI reasoning item".to_owned());
        };
        assert_eq!(
            reasoning_item.provider_id,
            ProviderId::from("openai-primary")
        );
        assert_eq!(reasoning_item.api_kind, ApiKind::OpenAiResponses);
        assert_eq!(
            reasoning_item
                .raw_json
                .get("encrypted_content")
                .and_then(Value::as_str),
            Some("gAAAAABnOpenAiReasoningCiphertext")
        );

        let Some(reparsed_assistant) = reparsed.get(1) else {
            return Err("missing reparsed assistant message".to_owned());
        };
        let Some(reparsed_thinking) = find_opaque(reparsed_assistant, "thinking") else {
            return Err("missing reparsed thinking block".to_owned());
        };
        assert_eq!(
            to_json(&reparsed_thinking.raw_json)?,
            to_json(&thinking.raw_json)?
        );

        let Some(call_id) = find_tool_call_id(assistant) else {
            return Err("missing tool call".to_owned());
        };
        let Some(tool) = parsed.get(2) else {
            return Err("missing tool message".to_owned());
        };
        let Some(result_id) = find_tool_result_id(tool) else {
            return Err("missing tool result".to_owned());
        };
        assert_eq!(call_id, result_id);
        assert_eq!(call_id.as_str(), "toolu_01AbCdEf123456");
        assert!(find_opaque(tool, "server_tool_use").is_some());
        Ok(())
    }

    #[test]
    fn provider_switch_omits_incompatible_opaque_and_restores_on_switch_back() -> Result<(), String>
    {
        let stored = golden_conversation()?;
        let compatibility = ProviderCompatibility::none();
        let openai = ProviderId::from("openai-primary");
        let anthropic = ProviderId::from("anthropic-primary");

        let openai_prepared = prepare_conversation_for_provider(
            &stored,
            &openai,
            ApiKind::OpenAiResponses,
            &compatibility,
        );
        assert!(openai_prepared.has_omissions());
        assert_eq!(openai_prepared.omitted.len(), 3);
        let Some(first_omission) = openai_prepared.omitted.first() else {
            return Err("missing first omission notice".to_owned());
        };
        assert_eq!(first_omission.message_index, 1);
        assert_eq!(first_omission.block_index, 1);
        assert_eq!(first_omission.provider_id, anthropic);
        assert_eq!(first_omission.api_kind, ApiKind::AnthropicMessages);
        assert_eq!(first_omission.block_type, "thinking");
        assert!(first_omission.notice.contains("omitted"));
        let Some(prepared_assistant) = openai_prepared.messages.get(1) else {
            return Err("missing prepared assistant message".to_owned());
        };
        assert!(find_opaque(prepared_assistant, "thinking").is_none());
        assert!(find_opaque(prepared_assistant, "redacted_thinking").is_none());
        assert!(find_opaque(prepared_assistant, "reasoning").is_some());
        assert!(find_tool_call_id(prepared_assistant).is_some());
        let Some(prepared_tool) = openai_prepared.messages.get(2) else {
            return Err("missing prepared tool message".to_owned());
        };
        assert!(find_opaque(prepared_tool, "server_tool_use").is_none());

        let Some(stored_tool) = stored.get(2) else {
            return Err("missing stored tool message".to_owned());
        };
        assert!(find_opaque(stored_tool, "server_tool_use").is_some());

        let anthropic_prepared = prepare_conversation_for_provider(
            &stored,
            &anthropic,
            ApiKind::AnthropicMessages,
            &compatibility,
        );
        assert_eq!(anthropic_prepared.omitted.len(), 1);
        let Some(omitted_reasoning) = anthropic_prepared.omitted.first() else {
            return Err("missing reasoning omission notice".to_owned());
        };
        assert_eq!(omitted_reasoning.block_type, "reasoning");
        assert_eq!(
            omitted_reasoning.provider_id,
            ProviderId::from("openai-primary")
        );
        let Some(restored_assistant) = anthropic_prepared.messages.get(1) else {
            return Err("missing restored assistant message".to_owned());
        };
        assert!(find_opaque(restored_assistant, "thinking").is_some());
        assert!(find_opaque(restored_assistant, "redacted_thinking").is_some());
        assert!(find_opaque(restored_assistant, "reasoning").is_none());
        let Some(stored_assistant) = stored.get(1) else {
            return Err("missing stored assistant message".to_owned());
        };
        let Some(stored_thinking) = find_opaque(stored_assistant, "thinking") else {
            return Err("missing stored thinking block".to_owned());
        };
        let Some(restored_thinking) = find_opaque(restored_assistant, "thinking") else {
            return Err("missing restored thinking block".to_owned());
        };
        assert_eq!(
            to_json(&restored_thinking.raw_json)?,
            to_json(&stored_thinking.raw_json)?
        );

        let chat_prepared = prepare_conversation_for_provider(
            &stored,
            &openai,
            ApiKind::OpenAiChatCompletions,
            &compatibility,
        );
        assert_eq!(chat_prepared.omitted.len(), 4);
        assert!(chat_prepared.messages.iter().all(|message| {
            message
                .blocks
                .iter()
                .all(|block| !matches!(block, ContentBlock::Opaque(_)))
        }));

        let proxy = ProviderId::from("proxy-provider");
        let mut declared = ProviderCompatibility::none();
        declared.declare(CompatibilityRule::new(
            "anthropic-primary",
            ApiKind::AnthropicMessages,
            proxy.clone(),
            ApiKind::OpenAiResponses,
        ));
        let encoded_rules = to_json(&declared)?;
        let decoded_rules: ProviderCompatibility = from_json(&encoded_rules)?;
        assert_eq!(decoded_rules, declared);
        assert!(decoded_rules.is_compatible(
            &anthropic,
            ApiKind::AnthropicMessages,
            &proxy,
            ApiKind::OpenAiResponses
        ));
        let proxy_prepared =
            declared.prepare_conversation(&stored, &proxy, ApiKind::OpenAiResponses);
        assert_eq!(proxy_prepared.omitted.len(), 1);
        let Some(proxy_assistant) = proxy_prepared.messages.get(1) else {
            return Err("missing proxy assistant message".to_owned());
        };
        assert!(find_opaque(proxy_assistant, "thinking").is_some());
        assert!(find_opaque(proxy_assistant, "reasoning").is_none());
        let Some(proxy_tool) = proxy_prepared.messages.get(2) else {
            return Err("missing proxy tool message".to_owned());
        };
        assert!(find_opaque(proxy_tool, "server_tool_use").is_some());
        Ok(())
    }

    #[test]
    fn replay_validation_refuses_missing_provider_required_fields() {
        let missing_signature = OpaqueBlock::new(
            "anthropic-primary",
            ApiKind::AnthropicMessages,
            "thinking",
            serde_json::json!({ "type": "thinking", "thinking": "unsigned thought" }),
        );
        assert_eq!(
            missing_signature.validate(),
            Err(OpaqueBlockError::MissingThinkingSignature)
        );
        let message = CanonicalMessage::new(
            "msg_bad_thinking",
            CanonicalRole::Assistant,
            vec![ContentBlock::Opaque(missing_signature)],
        );
        let message_error = MessageValidationError::Block {
            block_index: 0,
            error: BlockValidationError::Opaque(OpaqueBlockError::MissingThinkingSignature),
        };
        assert_eq!(message.validate(), Err(message_error.clone()));
        let replay_error = validate_replay(std::slice::from_ref(&message));
        assert_eq!(
            replay_error,
            Err(ReplayValidationError::Message {
                message_index: 0,
                error: message_error,
            })
        );

        let empty_signature = OpaqueBlock::new(
            "anthropic-primary",
            ApiKind::AnthropicMessages,
            "thinking",
            serde_json::json!({
                "type": "thinking",
                "thinking": "empty signature",
                "signature": "   "
            }),
        );
        assert_eq!(
            empty_signature.validate(),
            Err(OpaqueBlockError::MissingThinkingSignature)
        );

        let wrong_signature_type = OpaqueBlock::new(
            "anthropic-primary",
            ApiKind::AnthropicMessages,
            "thinking",
            serde_json::json!({
                "type": "thinking",
                "thinking": "non-string signature",
                "signature": 42
            }),
        );
        assert_eq!(
            wrong_signature_type.validate(),
            Err(OpaqueBlockError::InvalidFieldType("signature"))
        );

        let missing_thinking = OpaqueBlock::new(
            "anthropic-primary",
            ApiKind::AnthropicMessages,
            "thinking",
            serde_json::json!({ "type": "thinking", "signature": "sig" }),
        );
        assert_eq!(
            missing_thinking.validate(),
            Err(OpaqueBlockError::MissingField("thinking"))
        );

        let missing_redacted_data = OpaqueBlock::new(
            "anthropic-primary",
            ApiKind::AnthropicMessages,
            "redacted_thinking",
            serde_json::json!({ "type": "redacted_thinking" }),
        );
        assert_eq!(
            missing_redacted_data.validate(),
            Err(OpaqueBlockError::MissingField("data"))
        );

        let empty_redacted_data = OpaqueBlock::new(
            "anthropic-primary",
            ApiKind::AnthropicMessages,
            "redacted_thinking",
            serde_json::json!({ "type": "redacted_thinking", "data": "" }),
        );
        assert_eq!(
            empty_redacted_data.validate(),
            Err(OpaqueBlockError::EmptyField("data"))
        );

        let missing_reasoning_id = OpaqueBlock::new(
            "openai-primary",
            ApiKind::OpenAiResponses,
            "reasoning",
            serde_json::json!({ "type": "reasoning", "encrypted_content": "abc" }),
        );
        assert_eq!(
            missing_reasoning_id.validate(),
            Err(OpaqueBlockError::MissingField("id"))
        );

        let non_object_payload = OpaqueBlock::new(
            "anthropic-primary",
            ApiKind::AnthropicMessages,
            "thinking",
            serde_json::json!("not-an-object"),
        );
        assert_eq!(
            non_object_payload.validate(),
            Err(OpaqueBlockError::PayloadNotObject)
        );
    }

    #[test]
    fn block_validation_reports_typed_errors() {
        let empty_call_id = ContentBlock::ToolCall(ToolCallBlock::new(
            "",
            "bash",
            serde_json::json!({ "command": "pwd" }),
        ));
        assert_eq!(
            empty_call_id.validate(),
            Err(BlockValidationError::EmptyToolCallId)
        );
        let empty_call_name =
            ContentBlock::ToolCall(ToolCallBlock::new("call_1", "   ", serde_json::json!({})));
        assert_eq!(
            empty_call_name.validate(),
            Err(BlockValidationError::EmptyToolName)
        );
        let empty_result_id = ContentBlock::ToolResult(ToolResultBlock::new("", "ok"));
        assert_eq!(
            empty_result_id.validate(),
            Err(BlockValidationError::EmptyToolResultId)
        );

        let empty_url = ContentBlock::Image(ImageBlock::from_url("   "));
        assert_eq!(
            empty_url.validate(),
            Err(BlockValidationError::EmptyImageField("url"))
        );
        let empty_media_type = ContentBlock::Image(ImageBlock::from_base64("", "AAAA"));
        assert_eq!(
            empty_media_type.validate(),
            Err(BlockValidationError::EmptyImageField("media_type"))
        );
        let empty_data = ContentBlock::Image(ImageBlock::from_base64("image/png", ""));
        assert_eq!(
            empty_data.validate(),
            Err(BlockValidationError::EmptyImageField("data"))
        );

        let bad_cache_marker = ContentBlock::Text(TextBlock {
            text: "cached".to_owned(),
            cache_control: Some(CacheControl::new("  ")),
            extra: BTreeMap::new(),
        });
        assert_eq!(
            bad_cache_marker.validate(),
            Err(BlockValidationError::EmptyCacheControlType)
        );

        let empty_message_id = CanonicalMessage::new("", CanonicalRole::User, Vec::new());
        assert_eq!(
            empty_message_id.validate(),
            Err(MessageValidationError::EmptyMessageId)
        );
    }

    #[test]
    fn replay_validation_checks_tool_call_and_result_ids() -> Result<(), String> {
        let call = ContentBlock::ToolCall(ToolCallBlock::new(
            "call_1",
            "bash",
            serde_json::json!({ "command": "pwd" }),
        ));
        let result = ContentBlock::ToolResult(ToolResultBlock::new("call_1", "/workspace"));
        let messages = [
            CanonicalMessage::new("msg_1", CanonicalRole::Assistant, vec![call.clone()]),
            CanonicalMessage::new("msg_2", CanonicalRole::Tool, vec![result]),
        ];
        validate_replay(&messages).map_err(|error| error.to_string())?;

        let duplicate = [
            CanonicalMessage::new("msg_a", CanonicalRole::Assistant, vec![call.clone()]),
            CanonicalMessage::new("msg_b", CanonicalRole::Assistant, vec![call]),
        ];
        assert_eq!(
            validate_replay(&duplicate),
            Err(ReplayValidationError::DuplicateToolCallId {
                tool_call_id: "call_1".to_owned(),
            })
        );

        let missing_call = [CanonicalMessage::new(
            "msg_missing",
            CanonicalRole::Tool,
            vec![ContentBlock::ToolResult(ToolResultBlock::new(
                "call_missing",
                "ok",
            ))],
        )];
        assert_eq!(
            validate_replay(&missing_call),
            Err(ReplayValidationError::MissingToolCallForResult {
                tool_call_id: "call_missing".to_owned(),
            })
        );

        let duplicate_in_one_message = CanonicalMessage::new(
            "msg_dup",
            CanonicalRole::Assistant,
            vec![
                ContentBlock::ToolCall(ToolCallBlock::new("call_1", "bash", serde_json::json!({}))),
                ContentBlock::ToolCall(ToolCallBlock::new("call_1", "bash", serde_json::json!({}))),
            ],
        );
        assert_eq!(
            duplicate_in_one_message.validate(),
            Err(MessageValidationError::DuplicateToolCallId {
                tool_call_id: "call_1".to_owned(),
            })
        );
        Ok(())
    }

    #[test]
    fn unknown_block_type_and_fields_survive_verbatim() -> Result<(), String> {
        let fixture = r#"{
            "type": "opaque",
            "providerId": "custom-provider",
            "apiKind": "anthropic_messages",
            "blockType": "future_block_v9",
            "rawJson": {
                "type": "future_block_v9",
                "payload": [1, 2, 3],
                "nested": { "keep": "verbatim" },
                "signature": "opaque-signature-not-inspected"
            }
        }"#;
        let block: ContentBlock = from_json(fixture)?;
        let ContentBlock::Opaque(opaque) = &block else {
            return Err("expected opaque block".to_owned());
        };
        assert_eq!(opaque.validate(), Ok(()));
        assert_eq!(
            opaque.raw_json.get("signature").and_then(Value::as_str),
            Some("opaque-signature-not-inspected")
        );
        assert_eq!(
            opaque
                .raw_json
                .get("nested")
                .and_then(|value| value.get("keep"))
                .and_then(Value::as_str),
            Some("verbatim")
        );

        let serialized = to_json(&block)?;
        let original_value: Value = from_json(fixture)?;
        let serialized_value: Value = from_json(&serialized)?;
        assert_eq!(original_value, serialized_value);
        let reparsed: ContentBlock = from_json(&serialized)?;
        assert_eq!(to_json(&reparsed)?, serialized);
        assert_eq!(reparsed, block);
        Ok(())
    }

    #[test]
    fn continuation_state_round_trips_provider_state_losslessly() -> Result<(), String> {
        let fixture = r#"{
            "runId": "run_golden_01",
            "providerId": "anthropic-primary",
            "apiKind": "anthropic_messages",
            "responseIds": ["msg_01ABC", "msg_01DEF"],
            "continuationToken": "cont_tok_golden_abc123",
            "encryptedReasoning": [
                { "provider": "anthropic", "ciphertext": "EqQBCgIYAh...", "version": 1 }
            ],
            "providerState": {
                "cacheControl": { "type": "ephemeral", "ttl": "1h" },
                "previousResponseId": "resp_prev_42",
                "arbitraryNested": [1, 2, { "keep": true, "label": "verbatim" }]
            },
            "unknownTopLevel": { "mustSurvive": true }
        }"#;
        let state: ContinuationState = from_json(fixture)?;
        assert_eq!(state.run_id, "run_golden_01");
        assert_eq!(state.provider_id, ProviderId::from("anthropic-primary"));
        assert_eq!(state.api_kind, ApiKind::AnthropicMessages);
        assert_eq!(state.response_ids.len(), 2);
        assert_eq!(
            state.response_ids.first().map(String::as_str),
            Some("msg_01ABC")
        );
        assert_eq!(
            state.response_ids.get(1).map(String::as_str),
            Some("msg_01DEF")
        );
        assert_eq!(
            state.continuation_token.as_deref(),
            Some("cont_tok_golden_abc123")
        );
        assert_eq!(
            state
                .extra
                .get("unknownTopLevel")
                .and_then(|value| value.get("mustSurvive"))
                .and_then(Value::as_bool),
            Some(true)
        );
        assert_eq!(
            state
                .provider_state
                .get("cacheControl")
                .and_then(|value| value.get("ttl"))
                .and_then(Value::as_str),
            Some("1h")
        );
        assert_eq!(
            state
                .provider_state
                .get("arbitraryNested")
                .and_then(Value::as_array)
                .map(Vec::len),
            Some(3)
        );
        assert_eq!(state.encrypted_reasoning.len(), 1);
        state.validate().map_err(|error| error.to_string())?;

        let original_value: Value = from_json(fixture)?;
        let serialized = to_json(&state)?;
        let serialized_value: Value = from_json(&serialized)?;
        assert_eq!(original_value, serialized_value);
        let reparsed: ContinuationState = from_json(&serialized)?;
        assert_eq!(to_json(&reparsed)?, serialized);
        assert_eq!(reparsed, state);

        let anthropic = ProviderId::from("anthropic-primary");
        state
            .ensure_compatible(&anthropic, ApiKind::AnthropicMessages)
            .map_err(|error| error.to_string())?;
        assert!(state.is_for(&anthropic, ApiKind::AnthropicMessages));
        assert!(!state.is_for(&anthropic, ApiKind::OpenAiResponses));
        Ok(())
    }

    #[test]
    fn continuation_state_reports_mismatch_and_invalid_fields() -> Result<(), String> {
        let mut state =
            ContinuationState::new("run_1", "anthropic-primary", ApiKind::AnthropicMessages);
        state.response_ids.push("msg_1".to_owned());
        state.validate().map_err(|error| error.to_string())?;

        let openai = ProviderId::from("openai-primary");
        assert_eq!(
            state.ensure_compatible(&openai, ApiKind::OpenAiResponses),
            Err(ContinuationStateError::ProviderMismatch {
                stored_provider_id: ProviderId::from("anthropic-primary"),
                stored_api_kind: ApiKind::AnthropicMessages,
                target_provider_id: openai.clone(),
                target_api_kind: ApiKind::OpenAiResponses,
            })
        );

        let mut empty_run = state.clone();
        empty_run.run_id = "   ".to_owned();
        assert_eq!(
            empty_run.validate(),
            Err(ContinuationStateError::EmptyRunId)
        );

        let mut empty_response = state.clone();
        empty_response.response_ids = vec!["msg_1".to_owned(), String::new()];
        assert_eq!(
            empty_response.validate(),
            Err(ContinuationStateError::EmptyResponseId { index: 1 })
        );

        let mut empty_token = state;
        empty_token.continuation_token = Some("  ".to_owned());
        assert_eq!(
            empty_token.validate(),
            Err(ContinuationStateError::EmptyContinuationToken)
        );
        Ok(())
    }
}
