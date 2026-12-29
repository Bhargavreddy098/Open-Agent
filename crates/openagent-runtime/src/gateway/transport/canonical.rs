//! Shared `OutputBlock` / flat-transcript -> canonical [`ContentBlock`] builders
//! used by both `transport::convert` (reader) and FREEHAND transcript writers.

use crate::gateway::ToolCallArguments;
use crate::gateway::accumulate::OutputBlock;
use crate::gateway::target::normalize_connection_id;
use openagent_protocol::ToolCallId;
use openagent_protocol::messages::{
    ContentBlock, OpaqueBlock, ReasoningBlock, RefusalBlock, TextBlock, ToolCallBlock,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn normalize_non_empty(raw: Option<&str>) -> Option<String> {
    normalize_connection_id(raw)
}

/// Converts ordered [`OutputBlock`] values into validated canonical [`ContentBlock`]s,
/// preserving exact block order, `thoughtSignature`, `rawArguments`, `itemId`,
/// opaque blocks, refusal blocks, and explicit provenance when supplied.
///
/// Reader fallback variant: invalid blocks are skipped without failing the whole
/// message. Writers must use [`output_blocks_to_canonical_checked`] so invalid
/// non-empty blocks never get silently dropped on replay.
///
/// Never invents provenance: `connection_id` and `model_id` are attached only when
/// explicitly passed as non-empty strings.
pub(crate) fn output_blocks_to_canonical(
    blocks: &[OutputBlock],
    connection_id: Option<&str>,
    model_id: Option<&str>,
) -> Vec<ContentBlock> {
    convert_output_blocks(blocks, connection_id, model_id).0
}

/// Strict writer variant of [`output_blocks_to_canonical`]: returns `None` and emits
/// `tracing::warn!` if any non-empty block fails canonical validation so callers skip
/// emitting `canonical_blocks` and readers cleanly fall back to `output_blocks` or flat
/// fields. Legitimately empty `Text` (without signature), empty `Reasoning`, and
/// whitespace-only `Refusal` blocks are simply omitted without failing.
pub(crate) fn output_blocks_to_canonical_checked(
    blocks: &[OutputBlock],
    connection_id: Option<&str>,
    model_id: Option<&str>,
) -> Option<Vec<ContentBlock>> {
    let (out, dropped) = convert_output_blocks(blocks, connection_id, model_id);
    if dropped > 0 {
        tracing::warn!(
            dropped_blocks = dropped,
            "skipping canonical_blocks because one or more non-empty output blocks failed validation"
        );
        return None;
    }
    Some(out)
}

fn convert_output_blocks(
    blocks: &[OutputBlock],
    connection_id: Option<&str>,
    model_id: Option<&str>,
) -> (Vec<ContentBlock>, usize) {
    let conn = normalize_non_empty(connection_id);
    let model = normalize_non_empty(model_id);
    let mut out = Vec::with_capacity(blocks.len());
    let mut dropped = 0usize;
    for ob in blocks {
        let candidate = match ob {
            OutputBlock::Text {
                text,
                thought_signature,
            } => {
                let sig = normalize_non_empty(thought_signature.as_deref());
                if text.is_empty() && sig.is_none() {
                    continue;
                }
                ContentBlock::Text(TextBlock {
                    text: text.clone(),
                    thought_signature: sig,
                    connection_id: conn.clone(),
                    model_id: model.clone(),
                    cache_control: None,
                    extra: BTreeMap::new(),
                })
            }
            OutputBlock::Reasoning(text) => {
                if text.is_empty() {
                    continue;
                }
                ContentBlock::Reasoning(ReasoningBlock::new(text.clone()))
            }
            OutputBlock::ToolCall(tc) => {
                let (arguments, raw_arguments) = match &tc.arguments {
                    ToolCallArguments::Parsed(val @ Value::Object(_)) => (val.clone(), None),
                    ToolCallArguments::Parsed(other) => (Value::Null, Some(other.to_string())),
                    ToolCallArguments::InvalidRaw { raw, .. } => (Value::Null, Some(raw.clone())),
                };
                ContentBlock::ToolCall(ToolCallBlock {
                    id: ToolCallId::new(tc.id.clone()),
                    name: tc.name.clone(),
                    arguments,
                    raw_arguments,
                    thought_signature: normalize_non_empty(tc.thought_signature.as_deref()),
                    connection_id: conn.clone(),
                    model_id: model.clone(),
                    item_id: normalize_non_empty(tc.item_id.as_deref()),
                    cache_control: None,
                    extra: BTreeMap::new(),
                })
            }
            OutputBlock::Opaque(opaque) => ContentBlock::Opaque(opaque.clone()),
            OutputBlock::Refusal(text) => {
                if text.trim().is_empty() {
                    continue;
                }
                ContentBlock::Refusal(RefusalBlock::new(text.clone()))
            }
        };
        if let Err(err) = candidate.validate() {
            tracing::warn!(%err, "canonical output block failed validation");
            dropped = dropped.saturating_add(1);
        } else {
            out.push(candidate);
        }
    }
    (out, dropped)
}

/// Synthesizes validated canonical [`ContentBlock`]s from flat transcript fields
/// (for legacy SSE turns with empty `output_blocks` and subagent `/chat/completions` turns).
///
/// Order: `Opaque` -> `Reasoning` -> `Text` -> `ToolCall`s. Never coerces invalid
/// tool-call JSON to `{}` and never invents provenance when arguments are `None`/blank.
/// Returns `None` (with `tracing::warn!`) if any opaque block or tool call fails
/// validation so callers skip emitting `canonical_blocks` and readers fall back to flat fields.
pub(crate) fn synthesize_flat_canonical_blocks(
    opaque_blocks: &[OpaqueBlock],
    reasoning: &str,
    content: &str,
    tool_calls: &[Value],
    connection_id: Option<&str>,
    model_id: Option<&str>,
) -> Option<Vec<ContentBlock>> {
    let conn = normalize_non_empty(connection_id);
    let model = normalize_non_empty(model_id);
    let mut out = Vec::with_capacity(
        opaque_blocks.len()
            + usize::from(!reasoning.is_empty())
            + usize::from(!content.is_empty())
            + tool_calls.len(),
    );
    let mut dropped = 0usize;
    for opaque in opaque_blocks {
        let candidate = ContentBlock::Opaque(opaque.clone());
        if let Err(err) = candidate.validate() {
            tracing::warn!(%err, "canonical opaque block failed validation");
            dropped = dropped.saturating_add(1);
        } else {
            out.push(candidate);
        }
    }
    if !reasoning.is_empty() {
        out.push(ContentBlock::Reasoning(ReasoningBlock::new(reasoning)));
    }
    if !content.is_empty() {
        out.push(ContentBlock::Text(
            TextBlock::new(content).with_signature_provenance(conn.clone(), model.clone()),
        ));
    }
    for tc in tool_calls {
        if let Some(block) =
            parse_transcript_tool_call_with_provenance(tc, conn.as_deref(), model.as_deref())
        {
            out.push(ContentBlock::ToolCall(block));
        } else {
            tracing::warn!("canonical tool call failed validation during flat synthesis");
            dropped = dropped.saturating_add(1);
        }
    }
    if dropped > 0 {
        tracing::warn!(
            dropped_blocks = dropped,
            "skipping canonical_blocks because one or more flat transcript blocks failed validation"
        );
        return None;
    }
    Some(out)
}

/// Serializes and inserts non-empty `canonical_blocks` into an assistant transcript JSON object,
/// logging a warning if serialization fails rather than silently dropping the error.
pub(crate) fn insert_canonical_blocks(msg: &mut Value, blocks: Option<Vec<ContentBlock>>) {
    let Some(blocks) = blocks.filter(|b| !b.is_empty()) else {
        return;
    };
    match serde_json::to_value(&blocks) {
        Ok(val) => {
            if let Some(obj) = msg.as_object_mut() {
                obj.insert("canonical_blocks".to_owned(), val);
            }
        }
        Err(err) => {
            tracing::warn!("failed to serialize canonical_blocks: {err}");
        }
    }
}

pub(super) fn parse_transcript_tool_call(tc: &Value) -> Option<ToolCallBlock> {
    parse_transcript_tool_call_with_provenance(tc, None, None)
}

fn parse_transcript_tool_call_with_provenance(
    tc: &Value,
    connection_id: Option<&str>,
    model_id: Option<&str>,
) -> Option<ToolCallBlock> {
    let tc_id = tc
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let name = tc
        .pointer("/function/name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    if tc_id.trim().is_empty() || name.trim().is_empty() {
        return None;
    }
    let thought_signature = normalize_non_empty(
        tc.get("thoughtSignature")
            .or_else(|| tc.get("thought_signature"))
            .and_then(Value::as_str),
    );
    let item_id = normalize_non_empty(
        tc.get("itemId")
            .or_else(|| tc.get("item_id"))
            .and_then(Value::as_str),
    );
    let explicit_raw = tc
        .get("rawArguments")
        .or_else(|| tc.get("raw_arguments"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    let (arguments, raw_arguments) = if let Some(raw) = explicit_raw {
        (Value::Null, Some(raw))
    } else {
        match tc.pointer("/function/arguments") {
            None => (json!({}), None),
            Some(v @ Value::Object(_)) => (v.clone(), None),
            Some(Value::String(s)) => {
                let trimmed = s.trim();
                if trimmed.is_empty() {
                    (json!({}), None)
                } else {
                    match serde_json::from_str::<Value>(trimmed) {
                        Ok(obj @ Value::Object(_)) => (obj, None),
                        _ => (Value::Null, Some(s.clone())),
                    }
                }
            }
            Some(other) => (Value::Null, Some(other.to_string())),
        }
    };
    let block = ToolCallBlock {
        id: ToolCallId::new(tc_id),
        name,
        arguments,
        raw_arguments,
        thought_signature,
        connection_id: normalize_non_empty(connection_id),
        model_id: normalize_non_empty(model_id),
        item_id,
        cache_control: None,
        extra: BTreeMap::new(),
    };
    block.validate().ok().map(|()| block)
}
