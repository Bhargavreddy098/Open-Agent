//! Portable content blocks and block-local validation errors.

use super::opaque::{CacheControl, OpaqueBlock, OpaqueBlockError};
use crate::ids::ToolCallId;
use serde::de::{self, MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fmt;

/// A text content block.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TextBlock {
    /// UTF-8 text content.
    pub text: String,
    /// Optional `Gemini` `thoughtSignature` bound to this text part.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thought_signature: Option<String>,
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
    /// Creates a text block without a cache-control marker or signature.
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            thought_signature: None,
            cache_control: None,
            extra: BTreeMap::new(),
        }
    }

    /// Validates block-local invariants and rejects conflicting promoted metadata keys.
    pub fn validate(&self) -> Result<(), BlockValidationError> {
        validate_cache_control(self.cache_control.as_ref())?;
        validate_no_promoted_extra(
            &self.extra,
            &[
                ("text", "text"),
                ("thoughtSignature", "thoughtSignature"),
                ("thought_signature", "thoughtSignature"),
                ("cache_control", "cache_control"),
                ("cacheControl", "cache_control"),
            ],
        )?;
        if self
            .thought_signature
            .as_deref()
            .is_some_and(|s| s.trim().is_empty())
        {
            return Err(BlockValidationError::MetadataConflict {
                field: "thoughtSignature",
                detail: "thoughtSignature must not be empty or whitespace-only".to_owned(),
            });
        }
        Ok(())
    }
}

impl<'de> Deserialize<'de> for TextBlock {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct TextBlockVisitor;
        impl<'de> Visitor<'de> for TextBlockVisitor {
            type Value = TextBlock;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a TextBlock JSON object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut text: Option<String> = None;
                let mut thought_signature: Option<Option<String>> = None;
                let mut cache_control: Option<Option<CacheControl>> = None;
                let mut extra = BTreeMap::new();
                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "text" => set_once(&mut text, map.next_value()?, "text")?,
                        "thoughtSignature" => set_once(
                            &mut thought_signature,
                            map.next_value()?,
                            "thoughtSignature",
                        )?,
                        "cache_control" => {
                            set_once(&mut cache_control, map.next_value()?, "cache_control")?;
                        }
                        "thought_signature" | "cacheControl" => {
                            return Err(de::Error::custom(format!(
                                "conflicting alias key `{key}`; use canonical field name"
                            )));
                        }
                        _ => {
                            if extra.contains_key(&key) {
                                return Err(de::Error::custom(format!("duplicate field `{key}`")));
                            }
                            let value = map.next_value()?;
                            extra.insert(key, value);
                        }
                    }
                }
                let text = text.ok_or_else(|| de::Error::missing_field("text"))?;
                Ok(TextBlock {
                    text,
                    thought_signature: thought_signature.flatten(),
                    cache_control: cache_control.flatten(),
                    extra,
                })
            }
        }
        deserializer.deserialize_map(TextBlockVisitor)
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
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolCallBlock {
    /// Provider-stable tool call identifier, preserved across turns.
    pub id: ToolCallId,
    /// Tool name.
    pub name: String,
    /// Parsed `JSON` object arguments when valid, or `Value::Null` when `raw_arguments` is set.
    pub arguments: Value,
    /// Verbatim malformed/truncated/cancelled argument text (never coerced to `{}`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_arguments: Option<String>,
    /// Optional `Gemini` `thoughtSignature` bound to this `functionCall` part.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thought_signature: Option<String>,
    /// Optional `OpenAI` Responses item identifier (for example `fc_...`), distinct from `id`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_id: Option<String>,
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
    /// Creates a tool call block with parsed `JSON` arguments.
    pub fn new(id: impl Into<ToolCallId>, name: impl Into<String>, arguments: Value) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            arguments,
            raw_arguments: None,
            thought_signature: None,
            item_id: None,
            cache_control: None,
            extra: BTreeMap::new(),
        }
    }

    /// Creates a tool call block preserving verbatim malformed or truncated arguments.
    pub fn invalid_raw(
        id: impl Into<ToolCallId>,
        name: impl Into<String>,
        raw_arguments: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            arguments: Value::Null,
            raw_arguments: Some(raw_arguments.into()),
            thought_signature: None,
            item_id: None,
            cache_control: None,
            extra: BTreeMap::new(),
        }
    }

    /// Validates block-local invariants including `arguments`/`rawArguments` exclusivity.
    pub fn validate(&self) -> Result<(), BlockValidationError> {
        validate_cache_control(self.cache_control.as_ref())?;
        if self.id.as_str().trim().is_empty() {
            return Err(BlockValidationError::EmptyToolCallId);
        }
        if self.name.trim().is_empty() {
            return Err(BlockValidationError::EmptyToolName);
        }
        validate_no_promoted_extra(
            &self.extra,
            &[
                ("id", "id"),
                ("name", "name"),
                ("arguments", "arguments"),
                ("thoughtSignature", "thoughtSignature"),
                ("thought_signature", "thoughtSignature"),
                ("rawArguments", "rawArguments"),
                ("raw_arguments", "rawArguments"),
                ("itemId", "itemId"),
                ("item_id", "itemId"),
                ("cache_control", "cache_control"),
                ("cacheControl", "cache_control"),
            ],
        )?;
        match (&self.raw_arguments, &self.arguments) {
            (Some(_), Value::Null) | (None, Value::Object(_)) => {}
            _ => return Err(BlockValidationError::InvalidToolCallArgumentsState),
        }
        if self
            .thought_signature
            .as_deref()
            .is_some_and(|s| s.trim().is_empty())
        {
            return Err(BlockValidationError::MetadataConflict {
                field: "thoughtSignature",
                detail: "thoughtSignature must not be empty or whitespace-only".to_owned(),
            });
        }
        if self.item_id.as_deref().is_some_and(|s| s.trim().is_empty()) {
            return Err(BlockValidationError::MetadataConflict {
                field: "itemId",
                detail: "itemId must not be empty or whitespace-only".to_owned(),
            });
        }
        Ok(())
    }
}

impl<'de> Deserialize<'de> for ToolCallBlock {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ToolCallBlockVisitor;
        impl<'de> Visitor<'de> for ToolCallBlockVisitor {
            type Value = ToolCallBlock;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a ToolCallBlock JSON object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut id: Option<ToolCallId> = None;
                let mut name: Option<String> = None;
                let mut arguments: Option<Value> = None;
                let mut raw_arguments: Option<Option<String>> = None;
                let mut thought_signature: Option<Option<String>> = None;
                let mut item_id: Option<Option<String>> = None;
                let mut cache_control: Option<Option<CacheControl>> = None;
                let mut extra = BTreeMap::new();
                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "id" => set_once(&mut id, map.next_value()?, "id")?,
                        "name" => set_once(&mut name, map.next_value()?, "name")?,
                        "arguments" => set_once(&mut arguments, map.next_value()?, "arguments")?,
                        "rawArguments" => {
                            set_once(&mut raw_arguments, map.next_value()?, "rawArguments")?;
                        }
                        "thoughtSignature" => set_once(
                            &mut thought_signature,
                            map.next_value()?,
                            "thoughtSignature",
                        )?,
                        "itemId" => set_once(&mut item_id, map.next_value()?, "itemId")?,
                        "cache_control" => {
                            set_once(&mut cache_control, map.next_value()?, "cache_control")?;
                        }
                        "raw_arguments" | "thought_signature" | "item_id" | "cacheControl" => {
                            return Err(de::Error::custom(format!(
                                "conflicting alias key `{key}`; use camelCase"
                            )));
                        }
                        _ => {
                            if extra.contains_key(&key) {
                                return Err(de::Error::custom(format!("duplicate field `{key}`")));
                            }
                            let value = map.next_value()?;
                            extra.insert(key, value);
                        }
                    }
                }
                let arguments = arguments.ok_or_else(|| de::Error::missing_field("arguments"))?;
                let raw_arguments = raw_arguments.flatten();
                if raw_arguments.is_some() && !arguments.is_null() {
                    return Err(de::Error::custom(
                        "ToolCallBlock cannot carry both `rawArguments` and non-null `arguments`",
                    ));
                }
                Ok(ToolCallBlock {
                    id: id.ok_or_else(|| de::Error::missing_field("id"))?,
                    name: name.ok_or_else(|| de::Error::missing_field("name"))?,
                    arguments,
                    raw_arguments,
                    thought_signature: thought_signature.flatten(),
                    item_id: item_id.flatten(),
                    cache_control: cache_control.flatten(),
                    extra,
                })
            }
        }
        deserializer.deserialize_map(ToolCallBlockVisitor)
    }
}

/// A tool result block addressed to a prior tool call identifier.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolResultBlock {
    /// Identifier of the tool call this block answers.
    pub tool_call_id: ToolCallId,
    /// Optional declared function name matching the originating [`ToolCallBlock::name`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_name: Option<String>,
    /// Result text returned to the model (`String`-only in Phase 3; R4).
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
            tool_name: None,
            content: content.into(),
            is_error: false,
            cache_control: None,
            extra: BTreeMap::new(),
        }
    }

    /// Validates block-local invariants and rejects conflicting promoted metadata keys.
    pub fn validate(&self) -> Result<(), BlockValidationError> {
        validate_cache_control(self.cache_control.as_ref())?;
        if self.tool_call_id.as_str().trim().is_empty() {
            return Err(BlockValidationError::EmptyToolResultId);
        }
        validate_no_promoted_extra(
            &self.extra,
            &[
                ("toolCallId", "toolCallId"),
                ("tool_call_id", "toolCallId"),
                ("toolName", "toolName"),
                ("tool_name", "toolName"),
                ("content", "content"),
                ("isError", "isError"),
                ("is_error", "isError"),
                ("cache_control", "cache_control"),
                ("cacheControl", "cache_control"),
            ],
        )?;
        if self
            .tool_name
            .as_deref()
            .is_some_and(|s| s.trim().is_empty())
        {
            return Err(BlockValidationError::MetadataConflict {
                field: "toolName",
                detail: "toolName must not be empty or whitespace-only".to_owned(),
            });
        }
        Ok(())
    }
}

impl<'de> Deserialize<'de> for ToolResultBlock {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ToolResultBlockVisitor;
        impl<'de> Visitor<'de> for ToolResultBlockVisitor {
            type Value = ToolResultBlock;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a ToolResultBlock JSON object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut tool_call_id: Option<ToolCallId> = None;
                let mut tool_name: Option<Option<String>> = None;
                let mut content: Option<String> = None;
                let mut is_error: Option<bool> = None;
                let mut cache_control: Option<Option<CacheControl>> = None;
                let mut extra = BTreeMap::new();
                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "toolCallId" => {
                            set_once(&mut tool_call_id, map.next_value()?, "toolCallId")?;
                        }
                        "toolName" => set_once(&mut tool_name, map.next_value()?, "toolName")?,
                        "content" => set_once(&mut content, map.next_value()?, "content")?,
                        "isError" => set_once(&mut is_error, map.next_value()?, "isError")?,
                        "cache_control" => {
                            set_once(&mut cache_control, map.next_value()?, "cache_control")?;
                        }
                        "tool_name" | "tool_call_id" | "is_error" | "cacheControl" => {
                            return Err(de::Error::custom(format!(
                                "conflicting alias key `{key}`; use canonical field name"
                            )));
                        }
                        _ => {
                            if extra.contains_key(&key) {
                                return Err(de::Error::custom(format!("duplicate field `{key}`")));
                            }
                            let value = map.next_value()?;
                            extra.insert(key, value);
                        }
                    }
                }
                Ok(ToolResultBlock {
                    tool_call_id: tool_call_id
                        .ok_or_else(|| de::Error::missing_field("toolCallId"))?,
                    tool_name: tool_name.flatten(),
                    content: content.ok_or_else(|| de::Error::missing_field("content"))?,
                    is_error: is_error.unwrap_or(false),
                    cache_control: cache_control.flatten(),
                    extra,
                })
            }
        }
        deserializer.deserialize_map(ToolResultBlockVisitor)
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
            Self::Text(block) => block.validate(),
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
            Self::ToolCall(block) => block.validate(),
            Self::ToolResult(block) => block.validate(),
            Self::Reasoning(_) => Ok(()),
            Self::Opaque(block) => block.validate().map_err(BlockValidationError::Opaque),
        }
    }
}

fn set_once<T, E: de::Error>(slot: &mut Option<T>, value: T, field: &'static str) -> Result<(), E> {
    if slot.is_some() {
        return Err(de::Error::duplicate_field(field));
    }
    *slot = Some(value);
    Ok(())
}

fn validate_no_promoted_extra(
    extra: &BTreeMap<String, Value>,
    forbidden: &[(&str, &'static str)],
) -> Result<(), BlockValidationError> {
    for &(key, field) in forbidden {
        if extra.contains_key(key) {
            return Err(BlockValidationError::MetadataConflict {
                field,
                detail: format!("reserved metadata key `{key}` must not appear in extra"),
            });
        }
    }
    Ok(())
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
    /// Promoted metadata key conflicts with `extra`, is empty, or disagrees with an alias.
    MetadataConflict {
        /// Canonical promoted field name.
        field: &'static str,
        /// Human-readable conflict description.
        detail: String,
    },
    /// `ToolCallBlock.arguments` and `raw_arguments` violate exclusivity (`Some(_)` requires `Null`; `None` requires `Object`).
    InvalidToolCallArgumentsState,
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
            Self::MetadataConflict { field, detail } => {
                write!(f, "metadata conflict on `{field}`: {detail}")
            }
            Self::InvalidToolCallArgumentsState => f.write_str(
                "tool call must have either object `arguments` without `rawArguments` or null `arguments` with `rawArguments`",
            ),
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
