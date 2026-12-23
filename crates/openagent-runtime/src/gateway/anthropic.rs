//! Anthropic Messages (`/v1/messages`) adapter.

use crate::gateway::{
    CompileOptions, CompiledProviderRequest, FinishReason, NormalizedStreamEvent, NormalizedUsage,
    ProviderTarget, extract_function_tool, thinking_budget_for_effort,
};
use openagent_protocol::messages::{
    ApiKind, CanonicalMessage, CanonicalRole, ContentBlock, ImageSource, OpaqueBlock,
};
use serde_json::{Value, json};

const ANTHROPIC_VERSION: &str = "2023-06-01";
const DEFAULT_MAX_TOKENS: u64 = 4_096;

/// Compiles a canonical conversation into an Anthropic Messages API request.
pub fn compile_request(
    target: &ProviderTarget,
    messages: &[CanonicalMessage],
    options: &CompileOptions,
) -> CompiledProviderRequest {
    let trimmed = target.base_url.trim().trim_end_matches('/');
    let root = trimmed.strip_suffix("/v1").unwrap_or(trimmed);
    let url = format!("{root}/v1/messages");

    let mut wire_messages = Vec::new();
    for msg in messages {
        match msg.role {
            CanonicalRole::System => continue,
            CanonicalRole::User => {
                let mut content = Vec::new();
                for block in &msg.blocks {
                    match block {
                        ContentBlock::Text(t) => {
                            let mut obj = json!({ "type": "text", "text": t.text });
                            if let Some(cc) = &t.cache_control
                                && target.capabilities.prompt_caching
                            {
                                obj["cache_control"] =
                                    serde_json::to_value(cc).unwrap_or(Value::Null);
                            }
                            content.push(obj);
                        }
                        ContentBlock::Image(img) if target.capabilities.vision_input => {
                            let source = match &img.source {
                                ImageSource::Base64(b) => json!({
                                    "type": "base64",
                                    "media_type": b.media_type,
                                    "data": b.data,
                                }),
                                ImageSource::Url(u) => json!({
                                    "type": "url",
                                    "url": u.url,
                                }),
                            };
                            content.push(json!({ "type": "image", "source": source }));
                        }
                        ContentBlock::ToolResult(tr) => {
                            content.push(json!({
                                "type": "tool_result",
                                "tool_use_id": tr.tool_call_id.as_str(),
                                "content": tr.content,
                                "is_error": tr.is_error,
                            }));
                        }
                        _ => {}
                    }
                }
                if !content.is_empty() {
                    wire_messages.push(json!({ "role": "user", "content": content }));
                }
            }
            CanonicalRole::Assistant => {
                let mut content = Vec::new();
                for block in &msg.blocks {
                    match block {
                        ContentBlock::Opaque(ob)
                            if ob.api_kind == ApiKind::AnthropicMessages
                                && matches!(
                                    ob.block_type.as_str(),
                                    "thinking" | "redacted_thinking"
                                ) =>
                        {
                            content.push(ob.raw_json.clone());
                        }
                        ContentBlock::Text(t) => {
                            content.push(json!({ "type": "text", "text": t.text }));
                        }
                        ContentBlock::ToolCall(tc) => {
                            let input = if tc.arguments.is_object() {
                                tc.arguments.clone()
                            } else if let Some(s) = tc.arguments.as_str() {
                                serde_json::from_str(s).unwrap_or_else(|_| json!({}))
                            } else {
                                json!({})
                            };
                            content.push(json!({
                                "type": "tool_use",
                                "id": tc.id.as_str(),
                                "name": tc.name,
                                "input": input,
                            }));
                        }
                        _ => {}
                    }
                }
                if !content.is_empty() {
                    wire_messages.push(json!({ "role": "assistant", "content": content }));
                }
            }
            CanonicalRole::Tool => {
                let content: Vec<Value> = msg
                    .blocks
                    .iter()
                    .filter_map(|block| {
                        if let ContentBlock::ToolResult(tr) = block {
                            Some(json!({
                                "type": "tool_result",
                                "tool_use_id": tr.tool_call_id.as_str(),
                                "content": tr.content,
                                "is_error": tr.is_error,
                            }))
                        } else {
                            None
                        }
                    })
                    .collect();
                if !content.is_empty() {
                    wire_messages.push(json!({ "role": "user", "content": content }));
                }
            }
        }
    }

    let gen_params = options.generation.validated();
    let max_tokens = gen_params.max_output_tokens.unwrap_or(DEFAULT_MAX_TOKENS);
    let mut body = json!({
        "model": target.model_id,
        "max_tokens": max_tokens,
        "messages": wire_messages,
        "stream": options.stream,
    });
    if !options.system_prompt.trim().is_empty() {
        let mut sys_block = json!({ "type": "text", "text": options.system_prompt });
        if target.capabilities.prompt_caching {
            sys_block["cache_control"] = json!({ "type": "ephemeral" });
        }
        body["system"] = json!([sys_block]);
    }
    if !options.tools.is_empty() && target.capabilities.tools {
        let tools: Vec<Value> = options
            .tools
            .iter()
            .filter_map(|t| {
                let (name, desc, params) = extract_function_tool(t)?;
                Some(json!({
                    "name": name,
                    "description": desc,
                    "input_schema": params,
                }))
            })
            .collect();
        if !tools.is_empty() {
            body["tools"] = Value::Array(tools);
        }
    }
    if target.capabilities.reasoning
        && options.stream_reasoning
        && let Some(effort) = options.reasoning_effort.or(gen_params.reasoning_effort)
    {
        let budget =
            thinking_budget_for_effort(effort).min(max_tokens.saturating_sub(1).max(1_024));
        if max_tokens > budget {
            body["thinking"] = json!({
                "type": "enabled",
                "budget_tokens": budget,
            });
        }
    }
    if target.capabilities.supports_temperature
        && let Some(temp) = gen_params.temperature
        && body.get("thinking").is_none()
    {
        body["temperature"] = json!(temp);
    }
    if target.capabilities.supports_top_p
        && let Some(top_p) = gen_params.top_p
        && body.get("thinking").is_none()
    {
        body["top_p"] = json!(top_p);
    }
    if target.capabilities.supports_stop && !gen_params.stop_sequences.is_empty() {
        body["stop_sequences"] = json!(gen_params.stop_sequences);
    }

    CompiledProviderRequest {
        url,
        headers: vec![("anthropic-version".to_owned(), ANTHROPIC_VERSION.to_owned())],
        body,
        omitted_blocks: Vec::new(),
    }
}

/// Decodes one parsed Anthropic Messages SSE event.
pub fn decode_sse_json(
    target: &ProviderTarget,
    event_name: Option<&str>,
    payload: &Value,
) -> Vec<NormalizedStreamEvent> {
    let kind = event_name
        .or_else(|| payload.get("type").and_then(Value::as_str))
        .unwrap_or("");
    let mut events = Vec::new();

    match kind {
        "message_start" => {
            if let Some(usage) = payload.pointer("/message/usage")
                && usage.is_object()
            {
                events.push(NormalizedStreamEvent::Usage(parse_anthropic_usage(usage)));
            }
        }
        "content_block_start" => {
            let index = payload
                .get("index")
                .and_then(Value::as_u64)
                .and_then(|v| usize::try_from(v).ok())
                .unwrap_or(0);
            if let Some(block) = payload.get("content_block") {
                match block.get("type").and_then(Value::as_str) {
                    Some("tool_use") => {
                        let id = block.get("id").and_then(Value::as_str).map(str::to_owned);
                        let name = block.get("name").and_then(Value::as_str).map(str::to_owned);
                        events.push(NormalizedStreamEvent::ToolCallDelta {
                            index,
                            id,
                            name,
                            arguments_delta: String::new(),
                        });
                    }
                    Some("redacted_thinking") => {
                        events.push(NormalizedStreamEvent::OpaqueBlockComplete(
                            OpaqueBlock::new(
                                target.provider_id.clone(),
                                ApiKind::AnthropicMessages,
                                "redacted_thinking",
                                block.clone(),
                            ),
                        ));
                    }
                    _ => {}
                }
            }
        }
        "content_block_delta" => {
            let index = payload
                .get("index")
                .and_then(Value::as_u64)
                .and_then(|v| usize::try_from(v).ok())
                .unwrap_or(0);
            if let Some(delta) = payload.get("delta") {
                match delta.get("type").and_then(Value::as_str) {
                    Some("text_delta") => {
                        if let Some(text) = delta.get("text").and_then(Value::as_str)
                            && !text.is_empty()
                        {
                            events.push(NormalizedStreamEvent::TextDelta(text.to_owned()));
                        }
                    }
                    Some("thinking_delta") => {
                        if let Some(thinking) = delta.get("thinking").and_then(Value::as_str)
                            && !thinking.is_empty()
                        {
                            events.push(NormalizedStreamEvent::ReasoningDelta(thinking.to_owned()));
                        }
                    }
                    Some("input_json_delta") => {
                        if let Some(partial) = delta.get("partial_json").and_then(Value::as_str) {
                            events.push(NormalizedStreamEvent::ToolCallDelta {
                                index,
                                id: None,
                                name: None,
                                arguments_delta: partial.to_owned(),
                            });
                        }
                    }
                    _ => {}
                }
            }
        }
        "message_delta" => {
            if let Some(usage) = payload.get("usage")
                && usage.is_object()
            {
                events.push(NormalizedStreamEvent::Usage(parse_anthropic_usage(usage)));
            }
            if let Some(reason) = payload
                .pointer("/delta/stop_reason")
                .and_then(Value::as_str)
            {
                let mapped = match reason {
                    "end_turn" | "stop_sequence" => FinishReason::Stop,
                    "tool_use" => FinishReason::ToolCalls,
                    "max_tokens" => FinishReason::Length,
                    _ => FinishReason::Other,
                };
                events.push(NormalizedStreamEvent::Finish(mapped));
            }
        }
        "error" => {
            let msg = payload
                .pointer("/error/message")
                .and_then(Value::as_str)
                .map_or_else(|| payload.to_string(), str::to_owned);
            events.push(NormalizedStreamEvent::Error(msg));
        }
        _ => {}
    }

    events
}

fn parse_anthropic_usage(usage: &Value) -> NormalizedUsage {
    NormalizedUsage {
        input_tokens: usage
            .get("input_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0),
        output_tokens: usage
            .get("output_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0),
        cached_read_tokens: usage
            .get("cache_read_input_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0),
        cache_write_tokens: usage
            .get("cache_creation_input_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0),
        reasoning_tokens: 0,
        raw_json: usage.clone(),
    }
}
