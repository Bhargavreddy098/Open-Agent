//! Canonical message conversion, micro-dollar cost computation, and HTTP client builder.

use super::canonical::{output_blocks_to_canonical, parse_transcript_tool_call};
use crate::billing::{self, CostBasis};
use crate::gateway::NormalizedUsage;
use openagent_protocol::messages::{
    ApiKind, Base64ImageSource, CanonicalMessage, CanonicalRole, ContentBlock, ImageBlock,
    ImageSource, MAX_TOOL_RESULT_DECODED_IMAGE_BYTES, MAX_TOOL_RESULT_IMAGES,
    MAX_TOOL_RESULT_PARTS, MAX_TOOL_RESULT_TEXT_BYTES, OpaqueBlock, ReasoningBlock, RefusalBlock,
    TextBlock, ToolResultBlock, ToolResultContent, ToolResultPart, UrlImageSource,
    is_allowed_tool_result_image_media_type, validate_strict_base64_len,
};
use openagent_protocol::{FreehandConfig, MessageId, ModelPricingMeta, ProviderId, ToolCallId};
use serde_json::Value;
use std::collections::BTreeMap;
use std::time::Duration;

/// Maximum serialized JSON byte length preserved for a single tool result (D2).
pub(crate) const MAX_TOOL_RESULT_SERIALIZED_BYTES: usize = 256 * 1024;
const OMITTED_MULTIMODAL_IMAGE_PLACEHOLDER: &str = "[omitted multimodal image payload]";

/// Non-fatal diagnostic emitted while converting transcript JSON to canonical IR.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConversionDiagnostic {
    /// A tool result contained multimodal image content unsupported in Phase 3 (D2, R4).
    UnsupportedMultimodalToolResult {
        /// Identifier of the tool call whose result contained image content.
        tool_call_id: String,
    },
    /// A structured tool result exceeded [`MAX_TOOL_RESULT_SERIALIZED_BYTES`].
    ToolResultTruncated {
        /// Identifier of the tool call whose result was capped.
        tool_call_id: String,
        /// Original serialized byte count before capping.
        original_bytes: usize,
    },
    /// A structured tool result exceeded [`MAX_TOOL_RESULT_SERIALIZED_BYTES`] and was NOT truncated into invalid JSON (D2).
    StructuredToolResultLimitExceeded {
        /// Identifier of the tool call whose structured result exceeded the cap.
        tool_call_id: String,
        /// Original serialized byte count.
        original_bytes: usize,
    },
    /// A structured tool result exceeded maximum JSON inspection depth (D2).
    ToolResultDepthExceeded {
        /// Identifier of the tool call whose result hit the depth limit.
        tool_call_id: String,
    },
    /// One or more persisted `canonical_blocks` failed to deserialize or validate; fell back cleanly.
    CorruptCanonicalBlocksFallback {
        /// Zero-based index of the assistant message in the transcript.
        message_index: usize,
    },
    /// One or more persisted `output_blocks` failed to deserialize; fell back to flat fields.
    CorruptOutputBlocksFallback {
        /// Zero-based index of the assistant message in the transcript.
        message_index: usize,
    },
    /// Untagged historical `reasoning_details` lacked known owning provider provenance and was omitted.
    UntaggedReasoningDetailsOmitted {
        /// Zero-based index of the assistant message in the transcript.
        message_index: usize,
    },
    /// A multimodal tool result array failed strict `ToolResultPart` parsing or validation.
    InvalidMultimodalToolResult {
        /// Identifier of the tool call whose multimodal result was malformed.
        tool_call_id: String,
        /// Human-readable validation failure reason (never containing raw base64 payloads).
        reason: String,
    },
    /// One or more persisted flat `opaque_blocks` elements failed deserialization and were omitted.
    CorruptOpaqueBlockOmitted {
        /// Zero-based index of the assistant message in the transcript.
        message_index: usize,
    },
}

/// Output of [`openai_messages_to_canonical_with_diagnostics`].
#[derive(Clone, Debug, PartialEq)]
pub struct ConversionResult {
    /// Converted canonical messages.
    pub messages: Vec<CanonicalMessage>,
    /// Explicit diagnostics for unsupported or capped content.
    pub diagnostics: Vec<ConversionDiagnostic>,
}

/// Converts OpenAI-shaped transcript v2 JSON messages into [`CanonicalMessage`] values.
///
/// Strips `system`/`developer` roles (enforcing the untrusted transcript boundary)
/// and preserves images, reasoning, `rawArguments`, `itemId`, `thoughtSignature`,
/// ordered `output_blocks`, tool call IDs, and tool results losslessly.
pub fn openai_messages_to_canonical(messages: &[Value]) -> Vec<CanonicalMessage> {
    openai_messages_to_canonical_for_provider(messages, None).messages
}

/// Converts OpenAI-shaped transcript v2 JSON messages into [`CanonicalMessage`]
/// values while returning explicit [`ConversionDiagnostic`]s (D2, R4, E-03).
pub fn openai_messages_to_canonical_with_diagnostics(messages: &[Value]) -> ConversionResult {
    openai_messages_to_canonical_for_provider(messages, None)
}

/// Fallible variant of [`openai_messages_to_canonical_for_provider`] enforcing
/// D2: oversized structured JSON tool results return an explicit error instead
/// of being truncated into invalid JSON.
pub(crate) fn try_openai_messages_to_canonical_for_provider(
    messages: &[Value],
    owner_provider_id: Option<&ProviderId>,
) -> Result<ConversionResult, String> {
    let res = openai_messages_to_canonical_for_provider(messages, owner_provider_id);
    for diag in &res.diagnostics {
        match diag {
            ConversionDiagnostic::StructuredToolResultLimitExceeded {
                tool_call_id,
                original_bytes,
            } => {
                return Err(format!(
                    "Structured tool result for `{tool_call_id}` ({original_bytes} bytes) exceeds maximum allowed limit of {MAX_TOOL_RESULT_SERIALIZED_BYTES} bytes"
                ));
            }
            ConversionDiagnostic::InvalidMultimodalToolResult {
                tool_call_id,
                reason,
            } => {
                return Err(format!(
                    "Invalid multimodal tool result for `{tool_call_id}`: {reason}"
                ));
            }
            _ => {}
        }
    }
    Ok(res)
}

/// Converts OpenAI-shaped transcript v2 JSON messages into [`CanonicalMessage`]
/// values, attributing untagged historical `reasoning_details` to `owner_provider_id`
/// only when supplied by the caller (never inventing hardcoded `"openai-chat"` provenance).
pub(crate) fn openai_messages_to_canonical_for_provider(
    messages: &[Value],
    owner_provider_id: Option<&ProviderId>,
) -> ConversionResult {
    let mut out = Vec::with_capacity(messages.len());
    let mut diagnostics = Vec::new();
    for (idx, msg) in messages.iter().enumerate() {
        let role_str = msg.get("role").and_then(Value::as_str).unwrap_or("");
        let id = MessageId::new(format!("t-{idx}"));
        match role_str {
            "user" => {
                let mut blocks = Vec::new();
                if let Some(text) = msg.get("content").and_then(Value::as_str) {
                    // E-03: skip empty user text blocks.
                    if !text.is_empty() {
                        blocks.push(ContentBlock::Text(TextBlock::new(text)));
                    }
                } else if let Some(arr) = msg.get("content").and_then(Value::as_array) {
                    for part in arr {
                        if let Some(img_block) = parse_user_image_part(part) {
                            blocks.push(ContentBlock::Image(img_block));
                        } else if let Some(t) = part.get("text").and_then(Value::as_str)
                            && !t.is_empty()
                        {
                            blocks.push(ContentBlock::Text(TextBlock::new(t)));
                        }
                    }
                }
                if !blocks.is_empty() {
                    out.push(CanonicalMessage {
                        id,
                        role: CanonicalRole::User,
                        blocks,
                        extra: BTreeMap::new(),
                    });
                }
            }
            "assistant" => {
                let mut blocks = Vec::new();
                // Task 4.6.1: precedence `canonical_blocks` -> `output_blocks` -> flat fields.
                let used_canonical = if let Some(raw_canonical) =
                    msg.get("canonical_blocks").and_then(Value::as_array)
                    && !raw_canonical.is_empty()
                {
                    let mut canonical_blocks = Vec::with_capacity(raw_canonical.len());
                    let mut corrupt = false;
                    for cb_val in raw_canonical {
                        let Ok(cb) = serde_json::from_value::<ContentBlock>(cb_val.clone()) else {
                            corrupt = true;
                            break;
                        };
                        if cb.validate().is_err() {
                            corrupt = true;
                            break;
                        }
                        canonical_blocks.push(cb);
                    }
                    if corrupt {
                        diagnostics.push(ConversionDiagnostic::CorruptCanonicalBlocksFallback {
                            message_index: idx,
                        });
                        false
                    } else {
                        blocks = canonical_blocks;
                        true
                    }
                } else {
                    false
                };
                // R-C3: prefer persisted ordered `output_blocks`, falling back cleanly on corrupt elements.
                let used_ordered = if used_canonical {
                    true
                } else if let Some(raw_ordered) = msg.get("output_blocks").and_then(Value::as_array)
                    && !raw_ordered.is_empty()
                {
                    let mut parsed_output = Vec::with_capacity(raw_ordered.len());
                    let mut corrupt = false;
                    for ob_val in raw_ordered {
                        let Ok(ob) = serde_json::from_value::<
                            crate::gateway::accumulate::OutputBlock,
                        >(ob_val.clone()) else {
                            corrupt = true;
                            break;
                        };
                        parsed_output.push(ob);
                    }
                    if corrupt {
                        diagnostics.push(ConversionDiagnostic::CorruptOutputBlocksFallback {
                            message_index: idx,
                        });
                        false
                    } else {
                        // Legacy `output_blocks` carries no connection/model provenance.
                        blocks = output_blocks_to_canonical(&parsed_output, None, None);
                        true
                    }
                } else {
                    false
                };
                if !used_ordered {
                    if let Some(raw_opaque) = msg.get("opaque_blocks").and_then(Value::as_array) {
                        for ob_val in raw_opaque {
                            match serde_json::from_value::<OpaqueBlock>(ob_val.clone()) {
                                Ok(ob) => blocks.push(ContentBlock::Opaque(ob)),
                                Err(err) => {
                                    tracing::warn!(
                                        message_index = idx,
                                        %err,
                                        "omitting corrupt flat opaque_blocks entry"
                                    );
                                    diagnostics.push(
                                        ConversionDiagnostic::CorruptOpaqueBlockOmitted {
                                            message_index: idx,
                                        },
                                    );
                                }
                            }
                        }
                    }
                    if let Some(reason) = msg
                        .get("reasoning_content")
                        .or_else(|| msg.get("reasoning"))
                        .and_then(Value::as_str)
                        && !reason.is_empty()
                    {
                        blocks.push(ContentBlock::Reasoning(ReasoningBlock::new(reason)));
                    }
                    if let Some(details) = msg.get("reasoning_details").and_then(Value::as_array)
                        && !details.is_empty()
                    {
                        if let Some(owner) =
                            owner_provider_id.filter(|p| !p.as_str().trim().is_empty())
                        {
                            for item in details {
                                blocks.push(ContentBlock::Opaque(OpaqueBlock::new(
                                    owner.clone(),
                                    ApiKind::OpenAiChatCompletions,
                                    "reasoning_details",
                                    item.clone(),
                                )));
                            }
                        } else {
                            diagnostics.push(
                                ConversionDiagnostic::UntaggedReasoningDetailsOmitted {
                                    message_index: idx,
                                },
                            );
                        }
                    }
                    if let Some(text) = msg.get("content").and_then(Value::as_str)
                        && !text.is_empty()
                    {
                        blocks.push(ContentBlock::Text(TextBlock::new(text)));
                    }
                    if let Some(refusal) = msg.get("refusal").and_then(Value::as_str)
                        && !refusal.trim().is_empty()
                    {
                        blocks.push(ContentBlock::Refusal(RefusalBlock::new(refusal)));
                    }
                    if let Some(tcs) = msg.get("tool_calls").and_then(Value::as_array) {
                        for tc in tcs {
                            if let Some(block) = parse_transcript_tool_call(tc) {
                                blocks.push(ContentBlock::ToolCall(block));
                            }
                        }
                    }
                }
                if !blocks.is_empty() {
                    out.push(CanonicalMessage {
                        id,
                        role: CanonicalRole::Assistant,
                        blocks,
                        extra: BTreeMap::new(),
                    });
                }
            }
            "tool" => {
                let tc_id = msg
                    .get("tool_call_id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                let content =
                    convert_tool_result_content(&tc_id, msg.get("content"), &mut diagnostics);
                let tool_name = msg
                    .get("name")
                    .or_else(|| msg.get("toolName"))
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .map(str::to_owned);
                out.push(CanonicalMessage {
                    id,
                    role: CanonicalRole::Tool,
                    blocks: vec![ContentBlock::ToolResult(ToolResultBlock {
                        tool_call_id: ToolCallId::new(tc_id),
                        tool_name,
                        content,
                        is_error: msg
                            .get("is_error")
                            .or_else(|| msg.get("isError"))
                            .and_then(Value::as_bool)
                            .unwrap_or(false),
                        cache_control: None,
                        extra: BTreeMap::new(),
                    })],
                    extra: BTreeMap::new(),
                });
            }
            _ => {}
        }
    }
    ConversionResult {
        messages: out,
        diagnostics,
    }
}

fn parse_user_image_part(part: &Value) -> Option<ImageBlock> {
    let kind = part.get("type").and_then(Value::as_str)?;
    let (url_str, detail) = match kind {
        "image_url" => {
            let obj = part.get("image_url")?;
            let url = obj
                .as_str()
                .or_else(|| obj.get("url").and_then(Value::as_str))?;
            let detail = obj.get("detail").cloned();
            (url, detail)
        }
        "input_image" => {
            let url = part.get("image_url").and_then(Value::as_str)?;
            (url, part.get("detail").cloned())
        }
        "image" => {
            let src = part.get("source")?;
            if src.get("type").and_then(Value::as_str) == Some("base64") {
                let media_type = src.get("media_type").and_then(Value::as_str)?.to_owned();
                let data = src.get("data").and_then(Value::as_str)?.to_owned();
                return Some(ImageBlock {
                    source: ImageSource::Base64(Base64ImageSource {
                        media_type,
                        data,
                        extra: BTreeMap::new(),
                    }),
                    cache_control: None,
                    extra: BTreeMap::new(),
                });
            }
            let url = src.get("url").and_then(Value::as_str)?;
            (url, None)
        }
        _ => return None,
    };
    let source = if let Some(rest) = url_str.strip_prefix("data:")
        && let Some((meta, data)) = rest.split_once(";base64,")
    {
        ImageSource::Base64(Base64ImageSource {
            media_type: meta.to_owned(),
            data: data.to_owned(),
            extra: BTreeMap::new(),
        })
    } else {
        ImageSource::Url(UrlImageSource {
            url: url_str.to_owned(),
            extra: BTreeMap::new(),
        })
    };
    let mut extra = BTreeMap::new();
    if let Some(d) = detail {
        extra.insert("detail".to_owned(), d);
    }
    Some(ImageBlock {
        source,
        cache_control: None,
        extra,
    })
}

const TRUNCATED_SUFFIX: &str = "...[truncated]";
const MAX_JSON_REDACTION_DEPTH: usize = 64;

fn cap_serialized_string(
    tool_call_id: &str,
    serialized: String,
    diagnostics: &mut Vec<ConversionDiagnostic>,
) -> String {
    if serialized.len() <= MAX_TOOL_RESULT_SERIALIZED_BYTES {
        return serialized;
    }
    diagnostics.push(ConversionDiagnostic::ToolResultTruncated {
        tool_call_id: tool_call_id.to_owned(),
        original_bytes: serialized.len(),
    });
    let mut cut = MAX_TOOL_RESULT_SERIALIZED_BYTES.saturating_sub(TRUNCATED_SUFFIX.len());
    while cut > 0 && !serialized.is_char_boundary(cut) {
        cut -= 1;
    }
    let mut capped = serialized[..cut].to_owned();
    capped.push_str(TRUNCATED_SUFFIX);
    capped
}

fn is_image_data_uri(s: &str) -> bool {
    let Some(rest) = s
        .get(..11)
        .filter(|p| p.eq_ignore_ascii_case("data:image/"))
        .and_then(|_| s.get(11..))
    else {
        return false;
    };
    if let Some((_meta, data)) = rest.split_once(',') {
        !data.is_empty()
    } else {
        false
    }
}

enum MultimodalParseOutcome {
    Parsed(ToolResultContent),
    NotMultimodal,
    Malformed(String),
}

fn reject_unexpected_keys(
    obj: &serde_json::Map<String, Value>,
    allowed: &[&str],
    context: &str,
) -> Result<(), String> {
    for key in obj.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(format!("unexpected field `{key}` in {context}"));
        }
    }
    Ok(())
}

fn parse_strict_image_data_uri(uri: &str) -> Result<(String, String), String> {
    let rest = uri
        .get(..5)
        .filter(|p| p.eq_ignore_ascii_case("data:"))
        .and_then(|_| uri.get(5..))
        .ok_or_else(|| "remote image URLs are forbidden in tool results".to_owned())?;
    let (media_type, data) = rest
        .split_once(";base64,")
        .ok_or_else(|| "tool image data URI must use base64 encoding".to_owned())?;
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
    Ok((media_type.to_ascii_lowercase(), data.to_owned()))
}

fn validate_image_media_and_data(media_type: &str, data: &str) -> Result<(String, String), String> {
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
    Ok((media_type.to_ascii_lowercase(), data.to_owned()))
}

fn looks_like_multimodal_tool_array(arr: &[Value]) -> bool {
    arr.iter().any(|item| {
        item.get("type").and_then(Value::as_str).is_some_and(|t| {
            matches!(
                t,
                "text" | "input_text" | "image" | "image_url" | "input_image"
            )
        })
    })
}

fn parse_multimodal_tool_result_array(arr: &[Value]) -> MultimodalParseOutcome {
    if arr.is_empty() || !looks_like_multimodal_tool_array(arr) {
        return MultimodalParseOutcome::NotMultimodal;
    }
    if arr.len() > MAX_TOOL_RESULT_PARTS {
        return MultimodalParseOutcome::Malformed(format!(
            "tool result part count ({}) exceeds limit ({MAX_TOOL_RESULT_PARTS})",
            arr.len()
        ));
    }
    let mut parts = Vec::with_capacity(arr.len());
    let mut image_count = 0usize;
    let mut text_bytes = 0usize;
    for item in arr {
        let Some(obj) = item.as_object() else {
            return MultimodalParseOutcome::Malformed(
                "tool result part entry must be a JSON object".to_owned(),
            );
        };
        let Some(kind) = obj.get("type").and_then(Value::as_str) else {
            return MultimodalParseOutcome::Malformed(
                "tool result part entry missing string `type`".to_owned(),
            );
        };
        match kind {
            "text" | "input_text" => {
                if let Err(reason) =
                    reject_unexpected_keys(obj, &["type", "text"], "text ToolResultPart")
                {
                    return MultimodalParseOutcome::Malformed(reason);
                }
                let Some(text) = obj.get("text").and_then(Value::as_str) else {
                    return MultimodalParseOutcome::Malformed(
                        "text ToolResultPart missing string `text`".to_owned(),
                    );
                };
                text_bytes = text_bytes.saturating_add(text.len());
                if text_bytes > MAX_TOOL_RESULT_TEXT_BYTES {
                    return MultimodalParseOutcome::Malformed(format!(
                        "aggregate text ({text_bytes} bytes) exceeds limit ({MAX_TOOL_RESULT_TEXT_BYTES} bytes)"
                    ));
                }
                parts.push(ToolResultPart::Text {
                    text: text.to_owned(),
                });
            }
            "image" => {
                image_count += 1;
                if image_count > MAX_TOOL_RESULT_IMAGES {
                    return MultimodalParseOutcome::Malformed(format!(
                        "image count ({image_count}) exceeds limit ({MAX_TOOL_RESULT_IMAGES})"
                    ));
                }
                let (mt, d) = if let Some(src_val) = obj.get("source") {
                    if let Err(reason) =
                        reject_unexpected_keys(obj, &["type", "source"], "image ToolResultPart")
                    {
                        return MultimodalParseOutcome::Malformed(reason);
                    }
                    let Some(src) = src_val.as_object() else {
                        return MultimodalParseOutcome::Malformed(
                            "image ToolResultPart `source` must be an object".to_owned(),
                        );
                    };
                    if let Err(reason) = reject_unexpected_keys(
                        src,
                        &["type", "media_type", "data"],
                        "image ToolResultPart.source",
                    ) {
                        return MultimodalParseOutcome::Malformed(reason);
                    }
                    if src.get("type").and_then(Value::as_str) != Some("base64") {
                        return MultimodalParseOutcome::Malformed(
                            "image ToolResultPart.source must have type `base64`".to_owned(),
                        );
                    }
                    let (Some(mt), Some(d)) = (
                        src.get("media_type").and_then(Value::as_str),
                        src.get("data").and_then(Value::as_str),
                    ) else {
                        return MultimodalParseOutcome::Malformed(
                            "image ToolResultPart.source missing `media_type` or `data`".to_owned(),
                        );
                    };
                    (mt, d)
                } else {
                    if let Err(reason) = reject_unexpected_keys(
                        obj,
                        &["type", "media_type", "data"],
                        "image ToolResultPart",
                    ) {
                        return MultimodalParseOutcome::Malformed(reason);
                    }
                    let (Some(mt), Some(d)) = (
                        obj.get("media_type").and_then(Value::as_str),
                        obj.get("data").and_then(Value::as_str),
                    ) else {
                        return MultimodalParseOutcome::Malformed(
                            "image ToolResultPart missing `media_type` or `data`".to_owned(),
                        );
                    };
                    (mt, d)
                };
                match validate_image_media_and_data(mt, d) {
                    Ok((media_type, data)) => {
                        parts.push(ToolResultPart::Image { media_type, data });
                    }
                    Err(reason) => return MultimodalParseOutcome::Malformed(reason),
                }
            }
            "image_url" | "input_image" => {
                if let Err(reason) =
                    reject_unexpected_keys(obj, &["type", "image_url"], "image_url ToolResultPart")
                {
                    return MultimodalParseOutcome::Malformed(reason);
                }
                image_count += 1;
                if image_count > MAX_TOOL_RESULT_IMAGES {
                    return MultimodalParseOutcome::Malformed(format!(
                        "image count ({image_count}) exceeds limit ({MAX_TOOL_RESULT_IMAGES})"
                    ));
                }
                let uri = match obj.get("image_url") {
                    Some(Value::String(s)) => s.as_str(),
                    Some(Value::Object(inner)) => {
                        if let Err(reason) =
                            reject_unexpected_keys(inner, &["url"], "ToolResultPart.image_url")
                        {
                            return MultimodalParseOutcome::Malformed(reason);
                        }
                        let Some(u) = inner.get("url").and_then(Value::as_str) else {
                            return MultimodalParseOutcome::Malformed(
                                "image_url object missing string `url`".to_owned(),
                            );
                        };
                        u
                    }
                    _ => {
                        return MultimodalParseOutcome::Malformed(
                            "image_url ToolResultPart missing valid `image_url` field".to_owned(),
                        );
                    }
                };
                match parse_strict_image_data_uri(uri) {
                    Ok((media_type, data)) => {
                        parts.push(ToolResultPart::Image { media_type, data });
                    }
                    Err(reason) => return MultimodalParseOutcome::Malformed(reason),
                }
            }
            other => {
                return MultimodalParseOutcome::Malformed(format!(
                    "unsupported ToolResultPart type `{other}`"
                ));
            }
        }
    }
    let content = ToolResultContent::Blocks(parts);
    if let Err(err) = content.validate() {
        return MultimodalParseOutcome::Malformed(err.to_string());
    }
    MultimodalParseOutcome::Parsed(content)
}

fn convert_tool_result_content(
    tool_call_id: &str,
    content_opt: Option<&Value>,
    diagnostics: &mut Vec<ConversionDiagnostic>,
) -> ToolResultContent {
    if let Some(Value::Array(arr)) = content_opt {
        match parse_multimodal_tool_result_array(arr) {
            MultimodalParseOutcome::Parsed(blocks) => return blocks,
            MultimodalParseOutcome::NotMultimodal => {}
            MultimodalParseOutcome::Malformed(reason) => {
                diagnostics.push(ConversionDiagnostic::InvalidMultimodalToolResult {
                    tool_call_id: tool_call_id.to_owned(),
                    reason,
                });
            }
        }
    }
    ToolResultContent::Text(serialize_tool_result_content(
        tool_call_id,
        content_opt,
        diagnostics,
    ))
}

fn serialize_tool_result_content(
    tool_call_id: &str,
    content_opt: Option<&Value>,
    diagnostics: &mut Vec<ConversionDiagnostic>,
) -> String {
    let Some(content) = content_opt else {
        return String::new();
    };
    if let Some(s) = content.as_str() {
        if is_image_data_uri(s) {
            diagnostics.push(ConversionDiagnostic::UnsupportedMultimodalToolResult {
                tool_call_id: tool_call_id.to_owned(),
            });
            return OMITTED_MULTIMODAL_IMAGE_PLACEHOLDER.to_owned();
        }
        return cap_serialized_string(tool_call_id, s.to_owned(), diagnostics);
    }
    let mut saw_multimodal_image = false;
    let mut depth_exceeded = false;
    let sanitized =
        redact_multimodal_images(content, &mut saw_multimodal_image, &mut depth_exceeded);
    if saw_multimodal_image {
        diagnostics.push(ConversionDiagnostic::UnsupportedMultimodalToolResult {
            tool_call_id: tool_call_id.to_owned(),
        });
    }
    if depth_exceeded {
        diagnostics.push(ConversionDiagnostic::ToolResultDepthExceeded {
            tool_call_id: tool_call_id.to_owned(),
        });
    }
    let serialized = match serde_json::to_string(&sanitized) {
        Ok(s) => s,
        Err(err) => {
            return format!("[tool result serialization error: {err}]");
        }
    };
    // D2: NEVER truncate or blank structured JSON into invalid JSON or empty string.
    if serialized.len() > MAX_TOOL_RESULT_SERIALIZED_BYTES {
        diagnostics.push(ConversionDiagnostic::StructuredToolResultLimitExceeded {
            tool_call_id: tool_call_id.to_owned(),
            original_bytes: serialized.len(),
        });
    }
    serialized
}

fn is_image_payload_object(map: &serde_json::Map<String, Value>) -> bool {
    if map.get("inlineData").is_some_and(Value::is_object)
        || map.get("inline_data").is_some_and(Value::is_object)
    {
        return true;
    }
    if map.get("type").and_then(Value::as_str) == Some("base64")
        && map
            .get("media_type")
            .and_then(Value::as_str)
            .is_some_and(|m| m.get(..6).is_some_and(|p| p.eq_ignore_ascii_case("image/")))
        && map.contains_key("data")
    {
        return true;
    }
    let kind = map.get("type").and_then(Value::as_str);
    matches!(kind, Some("image" | "image_url" | "input_image"))
        && (map.contains_key("source")
            || map.contains_key("image_url")
            || map.contains_key("url")
            || map.contains_key("data"))
}

fn redact_multimodal_images(val: &Value, saw_image: &mut bool, depth_exceeded: &mut bool) -> Value {
    fn redact_inner(
        val: &Value,
        depth: usize,
        saw_image: &mut bool,
        depth_exceeded: &mut bool,
    ) -> Value {
        if depth >= MAX_JSON_REDACTION_DEPTH {
            *depth_exceeded = true;
            return Value::String("[nested content omitted]".to_owned());
        }
        match val {
            Value::String(s) if is_image_data_uri(s) => {
                *saw_image = true;
                Value::String(OMITTED_MULTIMODAL_IMAGE_PLACEHOLDER.to_owned())
            }
            Value::Array(arr) => Value::Array(
                arr.iter()
                    .map(|item| redact_inner(item, depth + 1, saw_image, depth_exceeded))
                    .collect(),
            ),
            Value::Object(map) => {
                if is_image_payload_object(map) {
                    *saw_image = true;
                    return Value::String(OMITTED_MULTIMODAL_IMAGE_PLACEHOLDER.to_owned());
                }
                Value::Object(
                    map.iter()
                        .map(|(k, v)| {
                            (
                                k.clone(),
                                redact_inner(v, depth + 1, saw_image, depth_exceeded),
                            )
                        })
                        .collect(),
                )
            }
            other => other.clone(),
        }
    }
    redact_inner(val, 0, saw_image, depth_exceeded)
}

/// Computes integer micro-dollar request cost and explicit [`CostBasis`].
///
/// Uses inclusive `context_input_tokens()` so cached tokens are never double-subtracted
/// before Phase 5 introduces separate cache-read/write pricing rates.
pub fn compute_cost_micros(
    usage: &NormalizedUsage,
    model_pricing: Option<ModelPricingMeta>,
    freehand: &FreehandConfig,
) -> (i64, CostBasis) {
    let prompt = i64::try_from(usage.context_input_tokens()).unwrap_or(i64::MAX);
    let completion = i64::try_from(usage.output_tokens.unwrap_or(0)).unwrap_or(i64::MAX);
    if let Some(meta) = model_pricing
        && meta.is_valid()
    {
        let pricing = billing::ModelPricing::new(
            meta.input_usd_micros_per_million,
            meta.output_usd_micros_per_million,
        );
        if let Ok(priced) = billing::priced_cost(Some(&pricing), prompt, completion) {
            return (priced.cost_usd_micros, priced.basis);
        }
    }
    let has_global = freehand.input_usd_per_mtok.is_finite()
        && freehand.output_usd_per_mtok.is_finite()
        && freehand.input_usd_per_mtok >= 0.0
        && freehand.output_usd_per_mtok >= 0.0
        && (freehand.input_usd_per_mtok > 0.0 || freehand.output_usd_per_mtok > 0.0);
    if has_global {
        let in_raw = (freehand.input_usd_per_mtok * 1_000_000.0).round();
        let out_raw = (freehand.output_usd_per_mtok * 1_000_000.0).round();
        #[allow(clippy::cast_precision_loss)]
        let max_i64 = i64::MAX as f64;
        if in_raw.is_finite() && out_raw.is_finite() && in_raw < max_i64 && out_raw < max_i64 {
            #[allow(clippy::cast_possible_truncation)]
            let in_micros = in_raw as i64;
            #[allow(clippy::cast_possible_truncation)]
            let out_micros = out_raw as i64;
            let pricing = billing::ModelPricing::new(in_micros, out_micros);
            if let Ok(priced) = billing::priced_cost(Some(&pricing), prompt, completion) {
                return (priced.cost_usd_micros, priced.basis);
            }
        }
    }
    (0, CostBasis::MissingPricingExplicitZero)
}

/// Builds a streaming HTTP client using only a connect timeout.
pub fn build_gateway_client(timeout_ms: u64) -> Result<reqwest::blocking::Client, String> {
    let connect_timeout = Duration::from_millis(timeout_ms.clamp(5_000, 30_000));
    reqwest::blocking::Client::builder()
        .connect_timeout(connect_timeout)
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .build()
        .map_err(|e| format!("Failed to initialize gateway HTTP client: {e}"))
}
