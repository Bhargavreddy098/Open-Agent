//! `OpenAI` Responses (`/responses`) request compiler.

mod completion;
mod decode;

pub(crate) use completion::decode_completion_json;
pub(crate) use decode::ResponsesStreamDecoder;
pub use decode::decode_sse_json;

use crate::gateway::alias::ToolAliasMap;
use crate::gateway::schema::extract_function_tool;
use crate::gateway::url::normalize_openai_base;
use crate::gateway::{
    CompileError, CompileOptions, CompiledProviderRequest, ProviderTarget, ReasoningMode,
    ResponseFormat, ToolChoice,
};
use openagent_protocol::EffortLevel;
use openagent_protocol::messages::{
    ApiKind, CanonicalMessage, CanonicalRole, ContentBlock, ImageSource,
};
use serde_json::{Value, json};

/// Checked `OpenAI` Responses API request compiler (Q1 stateless replay).
pub(crate) fn compile_request_checked(
    target: &ProviderTarget,
    messages: &[CanonicalMessage],
    options: &CompileOptions,
    aliases: Option<&ToolAliasMap>,
) -> Result<CompiledProviderRequest, CompileError> {
    let active_cont = options
        .continuation
        .as_ref()
        .filter(|c| !c.response_ids.is_empty());
    let has_assistant_history = messages.iter().any(|m| m.role == CanonicalRole::Assistant);
    if active_cont.is_some() && has_assistant_history {
        return Err(CompileError::ConflictingOptions(
            "cannot combine previous_response_id continuation with full assistant transcript replay (Q1)"
                .to_owned(),
        ));
    }
    if active_cont.is_some() && options.stateless_responses {
        return Err(CompileError::ConflictingOptions(
            "cannot combine stateless_responses=true with previous_response_id continuation (Q1)"
                .to_owned(),
        ));
    }

    let url = format!("{}/responses", normalize_openai_base(&target.base_url));
    let mut input_items = Vec::new();

    for (msg_idx, msg) in messages.iter().enumerate() {
        match msg.role {
            CanonicalRole::System => {}
            CanonicalRole::User => {
                let mut content = Vec::new();
                for block in &msg.blocks {
                    match block {
                        ContentBlock::Text(t) if !t.text.is_empty() => {
                            content.push(json!({ "type": "input_text", "text": t.text }));
                        }
                        ContentBlock::Image(img) if target.capabilities.vision_input => {
                            let img_url = match &img.source {
                                ImageSource::Url(u) => u.url.clone(),
                                ImageSource::Base64(b) => {
                                    format!("data:{};base64,{}", b.media_type, b.data)
                                }
                            };
                            let mut part = json!({ "type": "input_image", "image_url": img_url });
                            if let Some(detail) = img.extra.get("detail") {
                                part["detail"] = detail.clone();
                            }
                            content.push(part);
                        }
                        ContentBlock::ToolResult(tr) => {
                            if !content.is_empty() {
                                input_items.push(json!({
                                    "type": "message",
                                    "role": "user",
                                    "content": std::mem::take(&mut content),
                                }));
                            }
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
                    input_items.push(json!({
                        "type": "message",
                        "role": "user",
                        "content": content,
                    }));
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
                            if !text_parts.is_empty() {
                                input_items.push(json!({
                                    "type": "message",
                                    "role": "assistant",
                                    "content": std::mem::take(&mut text_parts),
                                }));
                            }
                            input_items.push(ob.raw_json.clone());
                        }
                        ContentBlock::Text(t) if !t.text.is_empty() => {
                            text_parts.push(json!({ "type": "output_text", "text": t.text }));
                        }
                        ContentBlock::ToolCall(tc) => {
                            if tc.raw_arguments.is_some() {
                                return Err(CompileError::InvalidToolDefinition {
                                    index: msg_idx,
                                    reason: format!(
                                        "cannot replay ToolCall `{}` carrying invalid rawArguments",
                                        tc.name
                                    ),
                                });
                            }
                            if !text_parts.is_empty() {
                                input_items.push(json!({
                                    "type": "message",
                                    "role": "assistant",
                                    "content": std::mem::take(&mut text_parts),
                                }));
                            }
                            let wire_name = match aliases {
                                Some(m) => m.try_to_wire(tc.name.trim()).map_err(|err| {
                                    CompileError::InvalidToolDefinition {
                                        index: msg_idx,
                                        reason: err.to_string(),
                                    }
                                })?,
                                None => tc.name.as_str(),
                            };
                            let args_str = serde_json::to_string(&tc.arguments)
                                .unwrap_or_else(|_| "{}".to_owned());
                            let mut fc_obj = json!({
                                "type": "function_call",
                                "call_id": tc.id.as_str(),
                                "name": wire_name,
                                "arguments": args_str,
                            });
                            if let Some(item_id) = &tc.item_id {
                                fc_obj["id"] = json!(item_id);
                            }
                            input_items.push(fc_obj);
                        }
                        _ => {}
                    }
                }
                if !text_parts.is_empty() {
                    input_items.push(json!({
                        "type": "message",
                        "role": "assistant",
                        "content": text_parts,
                    }));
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
    if let Some(cont) = active_cont
        && let Some(prev_id) = cont.response_ids.last()
    {
        body["previous_response_id"] = json!(prev_id);
    } else {
        // Q1: stateless replay uses `store: false`.
        body["store"] = Value::Bool(false);
    }
    // R3: encrypted reasoning replay metadata is independent of UI `stream_reasoning`.
    if target.capabilities.reasoning && active_cont.is_none() {
        body["include"] = json!(["reasoning.encrypted_content"]);
    }
    if !options.tools.is_empty() && target.capabilities.tools {
        let mut tools = Vec::with_capacity(options.tools.len());
        for (idx, t) in options.tools.iter().enumerate() {
            let Some((name, desc, params)) = extract_function_tool(t) else {
                return Err(CompileError::InvalidToolDefinition {
                    index: idx,
                    reason: "tool definition missing valid name or object parameters".to_owned(),
                });
            };
            let wire_name = match aliases {
                Some(m) => m.try_to_wire(name.trim()).map_err(|err| {
                    CompileError::InvalidToolDefinition {
                        index: idx,
                        reason: err.to_string(),
                    }
                })?,
                None => name,
            };
            tools.push(json!({
                "type": "function",
                "name": wire_name,
                "description": desc,
                "parameters": params,
            }));
        }
        body["tools"] = Value::Array(tools);
        if target.capabilities.parallel_tool_calls {
            body["parallel_tool_calls"] = Value::Bool(options.enable_parallel_tool_calls);
        }
        if let Some(choice) = &options.tool_choice {
            body["tool_choice"] = match choice {
                ToolChoice::Auto => json!("auto"),
                ToolChoice::None => json!("none"),
                ToolChoice::Required => json!("required"),
                ToolChoice::Named(name) => {
                    let trimmed = name.trim();
                    let wire_name = match aliases {
                        Some(m) => m.try_to_wire(trimmed).map_err(|err| {
                            CompileError::InvalidToolDefinition {
                                index: 0,
                                reason: err.to_string(),
                            }
                        })?,
                        None => trimmed,
                    };
                    json!({ "type": "function", "name": wire_name })
                }
            };
        }
    }
    if let Some(format) = &options.response_format {
        body["text"] = json!({
            "format": match format {
                ResponseFormat::Text => json!({ "type": "text" }),
                ResponseFormat::JsonObject => json!({ "type": "json_object" }),
                ResponseFormat::JsonSchema { name, schema, strict } => json!({
                    "type": "json_schema",
                    "name": name,
                    "schema": schema,
                    "strict": strict,
                }),
            }
        });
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
        let effort_opt = match &options.reasoning_mode {
            Some(ReasoningMode::Disabled) => None,
            Some(ReasoningMode::Enabled { effort, .. }) => effort
                .or(options.reasoning_effort)
                .or(gen_params.reasoning_effort),
            None => options.reasoning_effort.or(gen_params.reasoning_effort),
        };
        if let Some(effort) = effort_opt {
            reasoning_obj.insert(
                "effort".to_owned(),
                json!(match effort {
                    EffortLevel::Low => "low",
                    EffortLevel::High => "high",
                    _ => "medium",
                }),
            );
        }
        if options.stream_reasoning
            && !matches!(options.reasoning_mode, Some(ReasoningMode::Disabled))
        {
            reasoning_obj.insert("summary".to_owned(), json!("auto"));
        }
        if !reasoning_obj.is_empty() {
            body["reasoning"] = Value::Object(reasoning_obj);
        }
    }

    Ok(CompiledProviderRequest {
        url,
        headers: Vec::new(),
        body,
        omitted_blocks: Vec::new(),
        aliases: std::sync::Arc::default(),
        connection_id: None,
    })
}

/// Compiles a canonical conversation into an `OpenAI` Responses API request.
#[cfg_attr(not(test), allow(dead_code))]
pub fn compile_request(
    target: &ProviderTarget,
    messages: &[CanonicalMessage],
    options: &CompileOptions,
) -> CompiledProviderRequest {
    compile_request_checked(target, messages, options, None).unwrap_or_else(|_| {
        CompiledProviderRequest {
            url: format!("{}/responses", normalize_openai_base(&target.base_url)),
            headers: Vec::new(),
            body: json!({
                "model": target.model_id,
                "input": [],
                "stream": options.stream,
            }),
            omitted_blocks: Vec::new(),
            aliases: std::sync::Arc::default(),
            connection_id: None,
        }
    })
}
