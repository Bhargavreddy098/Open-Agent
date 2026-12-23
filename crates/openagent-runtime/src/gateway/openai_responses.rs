//! OpenAI Responses (`/responses`) adapter.

use crate::agent::normalize_api_base;
use crate::gateway::{
    CompileOptions, CompiledProviderRequest, FinishReason, NormalizedStreamEvent, NormalizedUsage,
    ProviderTarget, extract_function_tool,
};
use openagent_protocol::messages::{
    ApiKind, CanonicalMessage, CanonicalRole, ContentBlock, ImageSource, OpaqueBlock,
};
use serde_json::{Value, json};

/// Compiles a canonical conversation into an OpenAI Responses API request.
pub fn compile_request(
    target: &ProviderTarget,
    messages: &[CanonicalMessage],
    options: &CompileOptions,
) -> CompiledProviderRequest {
    let url = format!("{}/responses", normalize_api_base(&target.base_url));
    let mut input_items = Vec::new();

    for msg in messages {
        match msg.role {
            CanonicalRole::System => continue,
            CanonicalRole::User => {
                let mut content = Vec::new();
                for block in &msg.blocks {
                    match block {
                        ContentBlock::Text(t) => {
                            content.push(json!({ "type": "input_text", "text": t.text }));
                        }
                        ContentBlock::Image(img) if target.capabilities.vision_input => {
                            let url = match &img.source {
                                ImageSource::Url(u) => u.url.clone(),
                                ImageSource::Base64(b) => {
                                    format!("data:{};base64,{}", b.media_type, b.data)
                                }
                            };
                            content.push(json!({ "type": "input_image", "image_url": url }));
                        }
                        ContentBlock::ToolResult(tr) => {
                            input_items.push(json!({
                                "type": "function_call_output",
                                "call_id": tr.tool_call_id.as_str(),
                                "output": tr.content,
                            }));
                        }
                        _ => {}
                    }
                }
                if !content.is_empty() {
                    input_items.push(json!({ "role": "user", "content": content }));
                }
            }
            CanonicalRole::Assistant => {
                let mut text_parts = Vec::new();
                for block in &msg.blocks {
                    match block {
                        ContentBlock::Opaque(ob)
                            if ob.api_kind == ApiKind::OpenAiResponses
                                && ob.block_type == "reasoning" =>
                        {
                            // Flush any preceding text before opaque reasoning item to keep order.
                            if !text_parts.is_empty() {
                                input_items.push(json!({
                                    "role": "assistant",
                                    "content": std::mem::take(&mut text_parts),
                                }));
                            }
                            input_items.push(ob.raw_json.clone());
                        }
                        ContentBlock::Text(t) => {
                            text_parts.push(json!({ "type": "output_text", "text": t.text }));
                        }
                        ContentBlock::ToolCall(tc) => {
                            if !text_parts.is_empty() {
                                input_items.push(json!({
                                    "role": "assistant",
                                    "content": std::mem::take(&mut text_parts),
                                }));
                            }
                            let args_str = if let Some(s) = tc.arguments.as_str() {
                                s.to_owned()
                            } else {
                                serde_json::to_string(&tc.arguments)
                                    .unwrap_or_else(|_| "{}".to_owned())
                            };
                            input_items.push(json!({
                                "type": "function_call",
                                "call_id": tc.id.as_str(),
                                "name": tc.name,
                                "arguments": args_str,
                            }));
                        }
                        _ => {}
                    }
                }
                if !text_parts.is_empty() {
                    input_items.push(json!({ "role": "assistant", "content": text_parts }));
                }
            }
            CanonicalRole::Tool => {
                for block in &msg.blocks {
                    if let ContentBlock::ToolResult(tr) = block {
                        input_items.push(json!({
                            "type": "function_call_output",
                            "call_id": tr.tool_call_id.as_str(),
                            "output": tr.content,
                        }));
                    }
                }
            }
        }
    }

    let gen_params = options.generation.validated();
    let mut body = json!({
        "model": target.model_id,
        "input": input_items,
        "stream": options.stream,
    });
    if !options.system_prompt.trim().is_empty() {
        body["instructions"] = json!(options.system_prompt);
    }
    if let Some(cont) = &options.continuation
        && let Some(prev_id) = cont.response_ids.last()
    {
        body["previous_response_id"] = json!(prev_id);
    }
    if !options.tools.is_empty() && target.capabilities.tools {
        let tools: Vec<Value> = options
            .tools
            .iter()
            .filter_map(|t| {
                let (name, desc, params) = extract_function_tool(t)?;
                Some(json!({
                    "type": "function",
                    "name": name,
                    "description": desc,
                    "parameters": params,
                }))
            })
            .collect();
        if !tools.is_empty() {
            body["tools"] = Value::Array(tools);
            if target.capabilities.parallel_tool_calls {
                body["parallel_tool_calls"] = Value::Bool(options.enable_parallel_tool_calls);
            }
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
        body["max_output_tokens"] = json!(max_out);
    }
    if target.capabilities.reasoning {
        let mut reasoning_obj = serde_json::Map::new();
        if let Some(effort) = options.reasoning_effort.or(gen_params.reasoning_effort) {
            reasoning_obj.insert(
                "effort".to_owned(),
                json!(match effort {
                    openagent_protocol::EffortLevel::Low => "low",
                    openagent_protocol::EffortLevel::Medium => "medium",
                    openagent_protocol::EffortLevel::High => "high",
                    _ => "medium",
                }),
            );
        }
        if options.stream_reasoning {
            reasoning_obj.insert("summary".to_owned(), json!("auto"));
        }
        if !reasoning_obj.is_empty() {
            body["reasoning"] = Value::Object(reasoning_obj);
        }
    }

    CompiledProviderRequest {
        url,
        headers: Vec::new(),
        body,
        omitted_blocks: Vec::new(),
    }
}

/// Decodes one parsed OpenAI Responses SSE event.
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
        "response.output_text.delta" => {
            if let Some(delta) = payload.get("delta").and_then(Value::as_str)
                && !delta.is_empty()
            {
                events.push(NormalizedStreamEvent::TextDelta(delta.to_owned()));
            }
        }
        "response.reasoning_summary_text.delta" => {
            if let Some(delta) = payload.get("delta").and_then(Value::as_str)
                && !delta.is_empty()
            {
                events.push(NormalizedStreamEvent::ReasoningDelta(delta.to_owned()));
            }
        }
        "response.output_item.done" => {
            if let Some(item) = payload.get("item") {
                match item.get("type").and_then(Value::as_str) {
                    Some("reasoning") => {
                        events.push(NormalizedStreamEvent::OpaqueBlockComplete(
                            OpaqueBlock::new(
                                target.provider_id.clone(),
                                ApiKind::OpenAiResponses,
                                "reasoning",
                                item.clone(),
                            ),
                        ));
                    }
                    Some("function_call") => {
                        let call_id = item
                            .get("call_id")
                            .or_else(|| item.get("id"))
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_owned();
                        let name = item
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_owned();
                        let args_val = item.get("arguments").map_or_else(
                            || json!({}),
                            |v| {
                                if let Some(s) = v.as_str() {
                                    serde_json::from_str(s).unwrap_or_else(|_| json!({}))
                                } else {
                                    v.clone()
                                }
                            },
                        );
                        let index = payload
                            .get("output_index")
                            .and_then(Value::as_u64)
                            .and_then(|v| usize::try_from(v).ok())
                            .unwrap_or(0);
                        events.push(NormalizedStreamEvent::ToolCallComplete {
                            index,
                            id: call_id,
                            name,
                            arguments: args_val,
                        });
                    }
                    _ => {}
                }
            }
        }
        "response.completed" => {
            if let Some(resp) = payload.get("response") {
                if let Some(id) = resp.get("id").and_then(Value::as_str)
                    && !id.is_empty()
                {
                    events.push(NormalizedStreamEvent::ContinuationUpdate {
                        response_id: id.to_owned(),
                    });
                }
                if let Some(usage) = resp.get("usage")
                    && usage.is_object()
                {
                    events.push(NormalizedStreamEvent::Usage(parse_responses_usage(usage)));
                }
            }
            events.push(NormalizedStreamEvent::Finish(FinishReason::Stop));
        }
        "response.failed" | "error" => {
            let msg = payload
                .pointer("/response/error/message")
                .or_else(|| payload.pointer("/error/message"))
                .or_else(|| payload.get("message"))
                .and_then(Value::as_str)
                .map_or_else(|| payload.to_string(), str::to_owned);
            events.push(NormalizedStreamEvent::Error(msg));
        }
        _ => {}
    }

    events
}

fn parse_responses_usage(usage: &Value) -> NormalizedUsage {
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
            .pointer("/input_tokens_details/cached_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0),
        cache_write_tokens: 0,
        reasoning_tokens: usage
            .pointer("/output_tokens_details/reasoning_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0),
        raw_json: usage.clone(),
    }
}
