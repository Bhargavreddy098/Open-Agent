//! Tool result content blocks, multimodal parts, limits, and strict base64 checks.

use super::blocks::{
    BlockValidationError, set_once, validate_cache_control, validate_no_promoted_extra,
};
use super::opaque::CacheControl;
use crate::ids::ToolCallId;
use serde::de::{self, MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt;

/// Maximum number of parts permitted in a multimodal [`ToolResultContent::Blocks`] payload.
pub const MAX_TOOL_RESULT_PARTS: usize = 16;
/// Maximum number of image parts permitted in a single [`ToolResultBlock`].
pub const MAX_TOOL_RESULT_IMAGES: usize = 4;
/// Maximum decoded byte size permitted for a single inline tool-result image (1 MiB).
pub const MAX_TOOL_RESULT_DECODED_IMAGE_BYTES: usize = 1024 * 1024;
/// Maximum UTF-8 byte size permitted for text/metadata inside a [`ToolResultBlock`] (256 KiB).
pub const MAX_TOOL_RESULT_TEXT_BYTES: usize = 256 * 1024;
/// Maximum aggregate base64 wire byte size permitted across tool-result images in one turn (6 MiB).
pub const MAX_TOOL_RESULT_WIRE_BYTES_PER_TURN: usize = 6 * 1024 * 1024;

/// Strictly allowlisted MIME types for inline tool-result images (ASCII case-insensitive; no SVG).
pub const ALLOWED_TOOL_RESULT_IMAGE_MEDIA_TYPES: &[&str] =
    &["image/png", "image/jpeg", "image/webp", "image/gif"];

/// Placeholder inserted in text representations when an image tool-result part is omitted.
pub const OMITTED_IMAGE_TOOL_RESULT_PLACEHOLDER: &str = "[omitted unsupported image tool result]";

/// Returns `true` when `media_type` matches [`ALLOWED_TOOL_RESULT_IMAGE_MEDIA_TYPES`] (ASCII case-insensitive).
pub fn is_allowed_tool_result_image_media_type(media_type: &str) -> bool {
    ALLOWED_TOOL_RESULT_IMAGE_MEDIA_TYPES
        .iter()
        .any(|allowed| media_type.eq_ignore_ascii_case(allowed))
}

fn decode_base64_char(byte: u8) -> Option<u8> {
    match byte {
        b'A'..=b'Z' => Some(byte - b'A'),
        b'a'..=b'z' => Some(byte - b'a' + 26),
        b'0'..=b'9' => Some(byte - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

/// Validates standard RFC 4648 base64 strictly without allocating and returns exact decoded byte length.
///
/// # Errors
///
/// Returns a static diagnostic string (never echoing raw payload data) when empty,
/// whitespace-containing, misaligned, containing invalid characters, or carrying
/// misplaced or non-canonical padding bits.
pub fn validate_strict_base64_len(input: &str) -> Result<usize, &'static str> {
    let bytes = input.as_bytes();
    if bytes.is_empty() {
        return Err("base64 image payload is empty");
    }
    if bytes.len() % 4 != 0 {
        return Err("base64 image payload length is not a multiple of 4");
    }
    let chunk_count = bytes.len() / 4;
    let mut padding = 0usize;
    for (idx, chunk) in bytes.chunks_exact(4).enumerate() {
        let [b0, b1, b2, b3] = *chunk else {
            return Err("base64 image payload chunk is malformed");
        };
        let is_last = idx + 1 == chunk_count;
        let _c0 =
            decode_base64_char(b0).ok_or("base64 image payload contains invalid character")?;
        let c1 = decode_base64_char(b1).ok_or("base64 image payload contains invalid character")?;
        if b2 == b'=' {
            if !is_last || b3 != b'=' {
                return Err("base64 image payload has misplaced padding");
            }
            if c1 & 0x0F != 0 {
                return Err("base64 image payload has non-canonical padding bits");
            }
            padding = 2;
        } else {
            let c2 =
                decode_base64_char(b2).ok_or("base64 image payload contains invalid character")?;
            if b3 == b'=' {
                if !is_last {
                    return Err("base64 image payload has misplaced padding");
                }
                if c2 & 0x03 != 0 {
                    return Err("base64 image payload has non-canonical padding bits");
                }
                padding = 1;
            } else {
                let _c3 = decode_base64_char(b3)
                    .ok_or("base64 image payload contains invalid character")?;
            }
        }
    }
    let total = chunk_count
        .checked_mul(3)
        .ok_or("base64 decoded byte length overflowed")?;
    Ok(total - padding)
}

/// Validates a single inline image part's MIME allowlist, strict base64 encoding, and decoded byte cap.
fn validate_image_part(media_type: &str, data: &str) -> Result<usize, String> {
    if !is_allowed_tool_result_image_media_type(media_type) {
        return Err(format!(
            "unsupported tool result image media_type `{media_type}`"
        ));
    }
    let decoded = validate_strict_base64_len(data).map_err(str::to_owned)?;
    if decoded > MAX_TOOL_RESULT_DECODED_IMAGE_BYTES {
        return Err(format!(
            "decoded tool result image ({decoded} bytes) exceeds limit ({MAX_TOOL_RESULT_DECODED_IMAGE_BYTES} bytes)"
        ));
    }
    Ok(decoded)
}

/// Single tagged part inside [`ToolResultContent::Blocks`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ToolResultPart {
    /// UTF-8 text output part.
    Text {
        /// Text payload.
        text: String,
    },
    /// Inline base64 image part restricted to [`ALLOWED_TOOL_RESULT_IMAGE_MEDIA_TYPES`].
    Image {
        /// Allowlisted image MIME type (no SVG).
        media_type: String,
        /// Strict base64-encoded image bytes.
        data: String,
    },
}

impl<'de> Deserialize<'de> for ToolResultPart {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ToolResultPartVisitor;
        impl<'de> Visitor<'de> for ToolResultPartVisitor {
            type Value = ToolResultPart;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a ToolResultPart JSON object with type `text` or `image`")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut kind: Option<String> = None;
                let mut text: Option<String> = None;
                let mut media_type: Option<String> = None;
                let mut data: Option<String> = None;
                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "type" => set_once(&mut kind, map.next_value()?, "type")?,
                        "text" => set_once(&mut text, map.next_value()?, "text")?,
                        "media_type" => {
                            set_once(&mut media_type, map.next_value()?, "media_type")?;
                        }
                        "data" => set_once(&mut data, map.next_value()?, "data")?,
                        other => {
                            return Err(de::Error::custom(format!(
                                "unexpected field `{other}` in ToolResultPart"
                            )));
                        }
                    }
                }
                match kind.as_deref() {
                    Some("text") => {
                        if media_type.is_some() || data.is_some() {
                            return Err(de::Error::custom(
                                "text ToolResultPart must not include media_type or data",
                            ));
                        }
                        let text = text.ok_or_else(|| de::Error::missing_field("text"))?;
                        Ok(ToolResultPart::Text { text })
                    }
                    Some("image") => {
                        if text.is_some() {
                            return Err(de::Error::custom(
                                "image ToolResultPart must not include text",
                            ));
                        }
                        let media_type =
                            media_type.ok_or_else(|| de::Error::missing_field("media_type"))?;
                        let data = data.ok_or_else(|| de::Error::missing_field("data"))?;
                        validate_image_part(&media_type, &data).map_err(de::Error::custom)?;
                        Ok(ToolResultPart::Image { media_type, data })
                    }
                    Some(other) => Err(de::Error::custom(format!(
                        "unsupported ToolResultPart type `{other}`"
                    ))),
                    None => Err(de::Error::missing_field("type")),
                }
            }
        }
        deserializer.deserialize_map(ToolResultPartVisitor)
    }
}

/// Content carried by a [`ToolResultBlock`] (Option A: legacy bare string or tagged parts array).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToolResultContent {
    /// Legacy bare-string tool result serialized directly as a JSON string.
    Text(String),
    /// Structured multimodal tool result serialized as a JSON array of [`ToolResultPart`].
    Blocks(Vec<ToolResultPart>),
}

impl ToolResultContent {
    /// Returns a text representation without ever leaking base64 image payloads.
    pub fn as_text(&self) -> Cow<'_, str> {
        match self {
            Self::Text(s) => Cow::Borrowed(s),
            Self::Blocks(parts) => {
                if parts.len() == 1
                    && let ToolResultPart::Text { text } = &parts[0]
                {
                    return Cow::Borrowed(text);
                }
                let mut out = String::new();
                for part in parts {
                    if !out.is_empty() {
                        out.push('\n');
                    }
                    match part {
                        ToolResultPart::Text { text } => out.push_str(text),
                        ToolResultPart::Image { .. } => {
                            out.push_str(OMITTED_IMAGE_TOOL_RESULT_PLACEHOLDER);
                        }
                    }
                }
                Cow::Owned(out)
            }
        }
    }

    /// Returns only the concatenated text parts without image omission placeholders.
    pub fn text_only(&self) -> Cow<'_, str> {
        match self {
            Self::Text(s) => Cow::Borrowed(s),
            Self::Blocks(parts) => {
                let mut out = String::new();
                for part in parts {
                    if let ToolResultPart::Text { text } = part {
                        if !out.is_empty() {
                            out.push('\n');
                        }
                        out.push_str(text);
                    }
                }
                Cow::Owned(out)
            }
        }
    }

    /// Returns `true` when this content holds no text or parts.
    pub fn is_empty(&self) -> bool {
        match self {
            Self::Text(s) => s.is_empty(),
            Self::Blocks(parts) => parts.is_empty(),
        }
    }

    /// Returns the number of [`ToolResultPart::Image`] parts.
    pub fn image_count(&self) -> usize {
        match self {
            Self::Text(_) => 0,
            Self::Blocks(parts) => parts
                .iter()
                .filter(|p| matches!(p, ToolResultPart::Image { .. }))
                .count(),
        }
    }

    /// Returns `true` when at least one [`ToolResultPart::Image`] part is present.
    pub fn has_images(&self) -> bool {
        self.image_count() > 0
    }

    /// Returns aggregate UTF-8 text byte count across text parts (separate from image bytes).
    pub fn text_bytes(&self) -> usize {
        match self {
            Self::Text(s) => s.len(),
            Self::Blocks(parts) => parts
                .iter()
                .map(|p| match p {
                    ToolResultPart::Text { text } => text.len(),
                    ToolResultPart::Image { .. } => 0,
                })
                .sum(),
        }
    }

    /// Returns aggregate raw base64 wire byte length across all image parts.
    pub fn image_wire_bytes(&self) -> usize {
        match self {
            Self::Text(_) => 0,
            Self::Blocks(parts) => parts
                .iter()
                .map(|p| match p {
                    ToolResultPart::Text { .. } => 0,
                    ToolResultPart::Image { data, .. } => data.len(),
                })
                .sum(),
        }
    }

    /// Validates part count, image count, MIME allowlist, base64 encoding, and byte caps.
    ///
    /// # Errors
    ///
    /// Returns [`BlockValidationError::InvalidToolResultContent`] if any limit or invariant fails.
    pub fn validate(&self) -> Result<(), BlockValidationError> {
        match self {
            Self::Text(s) => {
                if s.len() > MAX_TOOL_RESULT_TEXT_BYTES {
                    return Err(BlockValidationError::InvalidToolResultContent {
                        detail: format!(
                            "text content ({} bytes) exceeds limit ({MAX_TOOL_RESULT_TEXT_BYTES} bytes)",
                            s.len()
                        ),
                    });
                }
                Ok(())
            }
            Self::Blocks(parts) => {
                if parts.is_empty() {
                    return Err(BlockValidationError::InvalidToolResultContent {
                        detail: "multimodal tool result array must not be empty".to_owned(),
                    });
                }
                if parts.len() > MAX_TOOL_RESULT_PARTS {
                    return Err(BlockValidationError::InvalidToolResultContent {
                        detail: format!(
                            "tool result part count ({}) exceeds limit ({MAX_TOOL_RESULT_PARTS})",
                            parts.len()
                        ),
                    });
                }
                let mut image_count = 0usize;
                let mut text_bytes = 0usize;
                let mut image_wire_bytes = 0usize;
                for part in parts {
                    match part {
                        ToolResultPart::Text { text } => {
                            text_bytes = text_bytes.saturating_add(text.len());
                            if text_bytes > MAX_TOOL_RESULT_TEXT_BYTES {
                                return Err(BlockValidationError::InvalidToolResultContent {
                                    detail: format!(
                                        "aggregate text ({text_bytes} bytes) exceeds limit ({MAX_TOOL_RESULT_TEXT_BYTES} bytes)"
                                    ),
                                });
                            }
                        }
                        ToolResultPart::Image { media_type, data } => {
                            image_count += 1;
                            if image_count > MAX_TOOL_RESULT_IMAGES {
                                return Err(BlockValidationError::InvalidToolResultContent {
                                    detail: format!(
                                        "image count ({image_count}) exceeds limit ({MAX_TOOL_RESULT_IMAGES})"
                                    ),
                                });
                            }
                            validate_image_part(media_type, data).map_err(|detail| {
                                BlockValidationError::InvalidToolResultContent { detail }
                            })?;
                            image_wire_bytes = image_wire_bytes.saturating_add(data.len());
                            if image_wire_bytes > MAX_TOOL_RESULT_WIRE_BYTES_PER_TURN {
                                return Err(BlockValidationError::InvalidToolResultContent {
                                    detail: format!(
                                        "aggregate image wire bytes ({image_wire_bytes}) exceed per-turn cap ({MAX_TOOL_RESULT_WIRE_BYTES_PER_TURN})"
                                    ),
                                });
                            }
                        }
                    }
                }
                Ok(())
            }
        }
    }
}

impl From<String> for ToolResultContent {
    fn from(value: String) -> Self {
        Self::Text(value)
    }
}

impl From<&str> for ToolResultContent {
    fn from(value: &str) -> Self {
        Self::Text(value.to_owned())
    }
}

impl Serialize for ToolResultContent {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Text(s) => serializer.serialize_str(s),
            Self::Blocks(parts) => parts.serialize(serializer),
        }
    }
}

impl<'de> Deserialize<'de> for ToolResultContent {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ToolResultContentVisitor;
        impl<'de> Visitor<'de> for ToolResultContentVisitor {
            type Value = ToolResultContent;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a string or non-empty array of tool result parts")
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                Ok(ToolResultContent::Text(v.to_owned()))
            }
            fn visit_string<E: de::Error>(self, v: String) -> Result<Self::Value, E> {
                Ok(ToolResultContent::Text(v))
            }
            fn visit_seq<A: de::SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut parts = Vec::new();
                while let Some(part) = seq.next_element::<ToolResultPart>()? {
                    if parts.len() >= MAX_TOOL_RESULT_PARTS {
                        return Err(de::Error::custom(format!(
                            "tool result part count exceeds limit ({MAX_TOOL_RESULT_PARTS})"
                        )));
                    }
                    parts.push(part);
                }
                let content = ToolResultContent::Blocks(parts);
                content.validate().map_err(de::Error::custom)?;
                Ok(content)
            }
        }
        deserializer.deserialize_any(ToolResultContentVisitor)
    }
}

/// A tool result block addressed to a prior tool call identifier.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolResultBlock {
    /// Identifier of the tool call this block answers.
    pub tool_call_id: ToolCallId,
    /// Optional declared function name matching the originating [`ToolCallBlock::name`](super::blocks::ToolCallBlock::name).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_name: Option<String>,
    /// Result content returned to the model (legacy bare string or multimodal parts array).
    pub content: ToolResultContent,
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
    pub fn new(tool_call_id: impl Into<ToolCallId>, content: impl Into<ToolResultContent>) -> Self {
        Self {
            tool_call_id: tool_call_id.into(),
            tool_name: None,
            content: content.into(),
            is_error: false,
            cache_control: None,
            extra: BTreeMap::new(),
        }
    }

    /// Validates block-local invariants, content limits, and rejects conflicting promoted metadata keys.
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
        self.content.validate()?;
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
                let mut content: Option<ToolResultContent> = None;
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
