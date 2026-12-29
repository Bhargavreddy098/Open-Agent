use super::compact::msg_role;
use super::extract::extract_message_text;
use super::{DEFAULT_CONTEXT_LIMIT_TOKENS, MIN_CONTEXT_LIMIT_TOKENS};
use crate::tools::tool_definitions_json;
use openagent_protocol::{ChatMessage, ContextMetrics};
use serde_json::Value;

/// Default bounded token estimate charged per image block instead of base64 length.
pub const DEFAULT_IMAGE_TOKEN_ESTIMATE: u64 = 1_024;
/// Default output token reservation subtracted from the usable context window.
pub const DEFAULT_RESERVED_OUTPUT_TOKENS: u64 = 4_096;
/// Default reasoning token overhead subtracted from the usable context window.
pub const DEFAULT_REASONING_OVERHEAD_TOKENS: u64 = 1_024;

/// Token overheads subtracted from the model context window before proactive compaction.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ContextBudgetOverhead {
    /// Tokens consumed by the assembled system prompt.
    pub system_prompt_overhead: u64,
    /// Tokens reserved for the model's output completion.
    pub reserved_output_tokens: u64,
    /// Tokens consumed by serialized tool schemas.
    pub tool_schema_overhead: u64,
    /// Bounded overhead for multimodal image blocks (excluding raw base64 bytes).
    pub image_overhead: u64,
    /// Reserved overhead for reasoning/thinking tokens.
    pub reasoning_overhead: u64,
}

impl ContextBudgetOverhead {
    /// Returns the total overhead subtracted from the raw context window limit.
    #[must_use]
    pub const fn total(&self) -> u64 {
        self.system_prompt_overhead
            .saturating_add(self.reserved_output_tokens)
            .saturating_add(self.tool_schema_overhead)
            .saturating_add(self.image_overhead)
            .saturating_add(self.reasoning_overhead)
    }

    /// Returns the usable input token capacity after subtracting all overheads.
    #[must_use]
    pub const fn usable_limit(&self, window_limit: u64) -> u64 {
        window_limit.saturating_sub(self.total())
    }
}

/// Estimates transcript tokens while excluding raw base64 image payloads from
/// `chars.div_ceil(4)` and returning `(estimated_tokens, image_block_count)`.
#[must_use]
pub fn estimate_transcript_tokens_excluding_images(messages: &[Value]) -> (u64, u64) {
    let mut total_tokens = 0u64;
    let mut image_count = 0u64;
    for msg in messages {
        let (msg_tokens, msg_images) = estimate_value_tokens_excluding_images(msg);
        total_tokens = total_tokens.saturating_add(msg_tokens);
        image_count = image_count.saturating_add(msg_images);
    }
    (total_tokens, image_count)
}

fn is_base64_data_uri(value: &str) -> bool {
    let trimmed = value.trim_start();
    trimmed.starts_with("data:") && trimmed.contains(";base64,")
}

fn is_image_block_type(obj: &serde_json::Map<String, Value>) -> bool {
    matches!(
        obj.get("type").and_then(Value::as_str),
        Some("image" | "image_url" | "input_image")
    ) || obj.contains_key("inlineData")
        || obj.contains_key("inline_data")
}

fn estimate_value_tokens_excluding_images(value: &Value) -> (u64, u64) {
    match value {
        Value::Null | Value::Bool(_) => (1, 0),
        Value::Number(n) => (estimate_tokens(&n.to_string()), 0),
        Value::String(s) => {
            if is_base64_data_uri(s) {
                (0, 1)
            } else {
                (estimate_tokens(s), 0)
            }
        }
        Value::Array(items) => items.iter().fold((0u64, 0u64), |(tok, img), item| {
            let (t, i) = estimate_value_tokens_excluding_images(item);
            (tok.saturating_add(t), img.saturating_add(i))
        }),
        Value::Object(map) => {
            let is_img_obj = is_image_block_type(map);
            let mut tokens = 2u64;
            let mut images = u64::from(is_img_obj);
            for (k, v) in map {
                tokens = tokens.saturating_add(estimate_tokens(k));
                // Exclude raw base64 media payloads from `chars.div_ceil(4)`.
                if is_img_obj
                    && matches!(
                        k.as_str(),
                        "image_url" | "source" | "inlineData" | "inline_data" | "data" | "b64_json"
                    )
                {
                    if let Value::Object(inner) = v {
                        for (ik, iv) in inner {
                            if matches!(ik.as_str(), "url" | "data" | "b64_json")
                                && iv
                                    .as_str()
                                    .is_some_and(|s| is_base64_data_uri(s) || s.len() >= 128)
                            {
                                continue;
                            }
                            let (t, _) = estimate_value_tokens_excluding_images(iv);
                            tokens = tokens.saturating_add(t);
                        }
                    }
                    continue;
                }
                if k == "b64_json" && v.is_string() {
                    continue;
                }
                let (t, i) = estimate_value_tokens_excluding_images(v);
                tokens = tokens.saturating_add(t);
                // Avoid double-counting if a child string also held a data URI inside an image obj.
                if !is_img_obj {
                    images = images.saturating_add(i);
                }
            }
            (tokens, images)
        }
    }
}

/// Fast character-based token estimate (~4 chars per token).
#[must_use]
pub fn estimate_tokens(text: &str) -> u64 {
    let chars = text.chars().count() as u64;
    chars.div_ceil(4)
}

/// Estimates request overhead tokens for a system prompt and serialized JSON tool definitions.
#[must_use]
pub fn estimate_request_overhead_tokens(system_prompt: &str, tool_definitions: &Value) -> u64 {
    let tool_tokens = serde_json::to_string(tool_definitions)
        .map_or(0, |serialized| estimate_tokens(&serialized));
    estimate_tokens(system_prompt).saturating_add(tool_tokens)
}

/// Computes a structured context utilization breakdown for the current session.
///
/// Uses actual serialized built-in tool definitions instead of a fixed constant overhead,
/// and honors `limit_tokens` (falling back to `128_000` only when `0`).
#[must_use]
pub fn compute_context_metrics(
    system_prompt: &str,
    memory_and_skills: &str,
    messages: &[ChatMessage],
    limit_tokens: u64,
) -> ContextMetrics {
    let tool_defs = tool_definitions_json();
    let system_tokens = estimate_request_overhead_tokens(system_prompt, &tool_defs);
    let memory_tokens = estimate_tokens(memory_and_skills);
    let (message_tokens, tool_tokens) = estimate_chat_messages_tokens(messages);

    ContextMetrics {
        system_tokens,
        memory_tokens,
        message_tokens,
        tool_tokens,
        limit_tokens: normalize_limit_tokens(limit_tokens),
    }
}

/// Computes context utilization metrics for a Freehand session from the serialized
/// tool schemas, optional raw `transcript.json`, fallback UI messages, and optional
/// provider-reported `last_context_tokens`.
///
/// When `provider_last_context_tokens > 0`, the returned buckets are proportionally
/// scaled so [`ContextMetrics::total_tokens`] equals `provider_last_context_tokens`.
#[must_use]
pub fn compute_freehand_context_metrics(
    system_prompt: &str,
    memory_and_skills: &str,
    tool_schemas_json: &str,
    transcript_json: Option<&str>,
    messages: &[ChatMessage],
    provider_last_context_tokens: u64,
    limit_tokens: u64,
) -> ContextMetrics {
    let tools_overhead = estimate_tokens(tool_schemas_json);
    let memory_tokens = estimate_tokens(memory_and_skills);

    let (system_tokens, message_tokens, tool_tokens) = if let Some(raw) = transcript_json {
        match serde_json::from_str::<Value>(raw)
            .ok()
            .and_then(|value| value.as_array().cloned())
        {
            Some(items) => {
                let (mut sys_tokens, msg_tokens, tool_tokens, sys_text) =
                    estimate_transcript_tokens(&items);
                let trimmed_mem = memory_and_skills.trim();
                if !trimmed_mem.is_empty() && sys_text.contains(trimmed_mem) {
                    sys_tokens = sys_tokens.saturating_sub(memory_tokens);
                }
                (
                    sys_tokens.saturating_add(tools_overhead),
                    msg_tokens,
                    tool_tokens,
                )
            }
            None => (
                estimate_tokens(system_prompt).saturating_add(tools_overhead),
                estimate_tokens(raw),
                0,
            ),
        }
    } else {
        let (msg_tokens, tool_tokens) = estimate_chat_messages_tokens(messages);
        (
            estimate_tokens(system_prompt).saturating_add(tools_overhead),
            msg_tokens,
            tool_tokens,
        )
    };

    let mut metrics = ContextMetrics {
        system_tokens,
        memory_tokens,
        message_tokens,
        tool_tokens,
        limit_tokens: normalize_limit_tokens(limit_tokens),
    };
    scale_to_provider_total(&mut metrics, provider_last_context_tokens);
    metrics
}

fn normalize_limit_tokens(limit_tokens: u64) -> u64 {
    if limit_tokens == 0 {
        DEFAULT_CONTEXT_LIMIT_TOKENS
    } else {
        limit_tokens.max(MIN_CONTEXT_LIMIT_TOKENS)
    }
}

fn estimate_chat_messages_tokens(messages: &[ChatMessage]) -> (u64, u64) {
    let mut message_tokens = 0u64;
    let mut tool_tokens = 0u64;

    for msg in messages {
        message_tokens = message_tokens.saturating_add(estimate_tokens(&msg.content));
        if let Some(reason) = &msg.reasoning {
            message_tokens = message_tokens.saturating_add(estimate_tokens(reason));
        }
        for tc in &msg.tool_calls {
            if let Some(res) = &tc.result {
                tool_tokens = tool_tokens.saturating_add(estimate_tokens(res));
            }
            if let Some(err) = &tc.error {
                tool_tokens = tool_tokens.saturating_add(estimate_tokens(err));
            }
        }
    }

    (message_tokens, tool_tokens)
}

fn estimate_transcript_tokens(messages: &[Value]) -> (u64, u64, u64, String) {
    let mut sys_tokens = 0u64;
    let mut msg_tokens = 0u64;
    let mut tool_tokens = 0u64;
    let mut sys_text = String::new();

    for message in messages {
        let (base_tokens, image_count) = estimate_value_tokens_excluding_images(message);
        let serialized_tokens =
            base_tokens.saturating_add(image_count.saturating_mul(DEFAULT_IMAGE_TOKEN_ESTIMATE));
        match msg_role(message) {
            Some("system") => {
                sys_tokens = sys_tokens.saturating_add(serialized_tokens);
                let text = extract_message_text(message);
                if !text.is_empty() {
                    if !sys_text.is_empty() {
                        sys_text.push('\n');
                    }
                    sys_text.push_str(&text);
                }
            }
            Some("tool") => {
                tool_tokens = tool_tokens.saturating_add(serialized_tokens);
            }
            _ => {
                msg_tokens = msg_tokens.saturating_add(serialized_tokens);
            }
        }
    }

    (sys_tokens, msg_tokens, tool_tokens, sys_text)
}

fn scale_to_provider_total(metrics: &mut ContextMetrics, provider_total: u64) {
    if provider_total == 0 {
        return;
    }
    let est_total = metrics.total_tokens();
    if est_total == 0 {
        metrics.message_tokens = provider_total;
        return;
    }
    let total_u128 = u128::from(est_total);
    let target_u128 = u128::from(provider_total);
    let sys =
        u64::try_from((u128::from(metrics.system_tokens) * target_u128) / total_u128).unwrap_or(0);
    let mem =
        u64::try_from((u128::from(metrics.memory_tokens) * target_u128) / total_u128).unwrap_or(0);
    let msg =
        u64::try_from((u128::from(metrics.message_tokens) * target_u128) / total_u128).unwrap_or(0);
    let tool =
        u64::try_from((u128::from(metrics.tool_tokens) * target_u128) / total_u128).unwrap_or(0);
    let assigned = sys
        .saturating_add(mem)
        .saturating_add(msg)
        .saturating_add(tool);
    let remainder = provider_total.saturating_sub(assigned);

    metrics.system_tokens = sys;
    metrics.memory_tokens = mem;
    metrics.message_tokens = msg.saturating_add(remainder);
    metrics.tool_tokens = tool;
}
