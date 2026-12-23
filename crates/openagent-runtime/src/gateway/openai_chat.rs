//! OpenAI Chat Completions (`/chat/completions`) adapter.

use crate::agent::normalize_api_base;
use crate::gateway::{
    CompileOptions, CompiledProviderRequest, FinishReason, NormalizedStreamEvent, NormalizedUsage,
    ProviderTarget,
};
use openagent_protocol::messages::{CanonicalMessage, CanonicalRole, ContentBlock, ImageSource};
use serde_json::{Value, json};

/// Compiles a canonical conversation into an OpenAI Chat Completions request.
pub fn compile_request(
    target: &ProviderTarget,
    messages: &[CanonicalMessage],
    options: &CompileOptions,
) -> CompiledProviderRequest {
    let url = format!("{}/chat/completions", normalize_api_base(&target.base_url));
    let mut wire_messages = Vec::with_capacity(messages.len() + 1);
    if !options.system_prompt.trim().is_empty() {
        wire_messages.push(json!({
            "role": "system",
            "content": options.system_prompt,
        }));
    }

    for msg in messages {
        match msg.role {
            CanonicalRole::System => continue,
            CanonicalRole::User => {
                let mut content_parts = Vec::new();
                for block in &msg.blocks {
                    match block {
                        ContentBlock::Text(t) => {
                            content_parts.push(json!({ "type": "text", "text": t.text }));
                        }
                        ContentBlock::Image(img) => {
                            if target.capabilities.vision_input {
                                let url = match &img.source {
                                    ImageSource::Url(u) => u.url.clone(),
                                    ImageSource::Base64(b) => {
                                        format!("data:{};base64,{}", b.media_type, b.data)
                                    }
                                };
                                content_parts.push(json!({
                                    "type": "image_url",
                                    "image_url": { "url": url }
                                }));
                            }
                        }
                        ContentBlock::ToolResult(tr) => {
                            wire_messages.push(json!({
                                "role": "tool",
                                "tool_call_id": tr.tool_call_id.as_str(),
                                "content": tr.content,
                            }));
                        }
                        _ => {}
                    }
                }
                if !content_parts.is_empty() {
                    if content_parts.len() == 1
                        && content_parts[0].get("type").and_then(Value::as_str) == Some("text")
                    {
                        wire_messages.push(json!({
                            "role": "user",
                            "content": content_parts[0]["text"],
                        }));
                    } else {
                        wire_messages.push(json!({
                            "role": "user",
                            "content": content_parts,
                        }));
                    }
                }
            }
            CanonicalRole::Assistant => {
                let mut text = String::new();
                let mut tool_calls = Vec::new();
                for block in &msg.blocks {
                    match block {
                        ContentBlock::Text(t) => text.push_str(&t.text),
                        ContentBlock::ToolCall(tc) => {
                            let args_str = if let Some(s) = tc.arguments.as_str() {
                                s.to_owned()
                            } else {
                                serde_json::to_string(&tc.arguments)
                                    .unwrap_or_else(|_| "{}".to_owned())
                            };
                            tool_calls.push(json!({
                                "id": tc.id.as_str(),
                                "type": "function",
                                "function": {
                                    "name": tc.name,
                                    "arguments": args_str,
                                }
                            }));
                        }
                        _ => {}
                    }
                }
                let mut obj = json!({
                    "role": "assistant",
                    "content": if text.is_empty() && !tool_calls.is_empty() {
                        Value::Null
                    } else {
                        Value::String(text)
                    },
                });
                if !tool_calls.is_empty() {
                    obj["tool_calls"] = Value::Array(tool_calls);
                }
                wire_messages.push(obj);
            }
            CanonicalRole::Tool => {
                for block in &msg.blocks {
                    if let ContentBlock::ToolResult(tr) = block {
                        wire_messages.push(json!({
                            "role": "tool",
                            "tool_call_id": tr.tool_call_id.as_str(),
                            "content": tr.content,
                        }));
                    }
                }
            }
        }
    }

    let gen_params = options.generation.validated();
    let mut body = json!({
        "model": target.model_id,
        "messages": wire_messages,
        "stream": options.stream,
    });
    if options.stream && target.capabilities.stream_usage {
        body["stream_options"] = json!({ "include_usage": true });
    }
    if !options.tools.is_empty() && target.capabilities.tools {
        body["tools"] = Value::Array(options.tools.clone());
        if target.capabilities.parallel_tool_calls {
            body["parallel_tool_calls"] = Value::Bool(options.enable_parallel_tool_calls);
        }
    }
    if target.capabilities.supports_temperature
        && let Some(temp) = gen_params.temperature
    {
        body["temperature"] = json!(temp);
    }
    if target.capabilities.supports_top_p
        && let Some(top_p) = gen_params.top_p
    {
        body["top_p"] = json!(top_p);
    }
    if let Some(max_out) = gen_params.max_output_tokens {
        body["max_tokens"] = json!(max_out);
    }
    if target.capabilities.supports_stop && !gen_params.stop_sequences.is_empty() {
        body["stop"] = json!(gen_params.stop_sequences);
    }
    if target.capabilities.reasoning
        && let Some(effort) = options.reasoning_effort.or(gen_params.reasoning_effort)
    {
        body["reasoning_effort"] = json!(match effort {
            openagent_protocol::EffortLevel::Low => "low",
            openagent_protocol::EffortLevel::Medium => "medium",
            openagent_protocol::EffortLevel::High => "high",
            _ => "medium",
        });
    }

    CompiledProviderRequest {
        url,
        headers: Vec::new(),
        body,
        omitted_blocks: Vec::new(),
    }
}

/// Decodes one parsed OpenAI Chat Completions JSON chunk.
pub fn decode_sse_json(payload: &Value) -> Vec<NormalizedStreamEvent> {
    let mut events = Vec::new();
    if let Some(err) = payload.get("error") {
        let msg = err
            .get("message")
            .and_then(Value::as_str)
            .map_or_else(|| err.to_string(), str::to_owned);
        events.push(NormalizedStreamEvent::Error(msg));
        return events;
    }

    if let Some(choices) = payload.get("choices").and_then(Value::as_array) {
        for choice in choices {
            let delta = choice.get("delta").unwrap_or(choice);
            if let Some(reason) = delta
                .get("reasoning_content")
                .or_else(|| delta.get("reasoning"))
                .and_then(Value::as_str)
                && !reason.is_empty()
            {
                events.push(NormalizedStreamEvent::ReasoningDelta(reason.to_owned()));
            }
            if let Some(content) = delta.get("content").and_then(Value::as_str)
                && !content.is_empty()
            {
                events.push(NormalizedStreamEvent::TextDelta(content.to_owned()));
            }
            if let Some(tcs) = delta.get("tool_calls").and_then(Value::as_array) {
                for tc in tcs {
                    let index = tc
                        .get("index")
                        .and_then(Value::as_u64)
                        .and_then(|v| usize::try_from(v).ok())
                        .unwrap_or(0);
                    let id = tc.get("id").and_then(Value::as_str).map(str::to_owned);
                    let name = tc
                        .pointer("/function/name")
                        .and_then(Value::as_str)
                        .map(str::to_owned);
                    let arguments_delta = tc
                        .pointer("/function/arguments")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned();
                    events.push(NormalizedStreamEvent::ToolCallDelta {
                        index,
                        id,
                        name,
                        arguments_delta,
                    });
                }
            }
            if let Some(finish) = choice.get("finish_reason").and_then(Value::as_str) {
                let mapped = match finish {
                    "stop" => FinishReason::Stop,
                    "tool_calls" | "function_call" => FinishReason::ToolCalls,
                    "length" => FinishReason::Length,
                    "content_filter" => FinishReason::ContentFilter,
                    _ => FinishReason::Other,
                };
                events.push(NormalizedStreamEvent::Finish(mapped));
            }
        }
    }

    if let Some(usage) = payload.get("usage")
        && usage.is_object()
    {
        let input = usage
            .get("prompt_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let output = usage
            .get("completion_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let cached = usage
            .pointer("/prompt_tokens_details/cached_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let reasoning = usage
            .pointer("/completion_tokens_details/reasoning_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        events.push(NormalizedStreamEvent::Usage(NormalizedUsage {
            input_tokens: input,
            output_tokens: output,
            cached_read_tokens: cached,
            cache_write_tokens: 0,
            reasoning_tokens: reasoning,
            raw_json: usage.clone(),
        }));
    }

    events
}
