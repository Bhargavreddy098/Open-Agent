//! `OpenAI` Chat Completions (`/chat/completions`) request compiler.

mod decode;

pub use decode::decode_sse_json;
pub(crate) use decode::{ChatStreamDecoder, decode_completion_json};

use crate::agent::parse_endpoint_url;
use crate::gateway::alias::ToolAliasMap;
use crate::gateway::schema::{
    extract_function_tool, normalize_schema_for_api, validate_openai_strict_schema,
};
use crate::gateway::target::{downgrade_multimodal_tool_result, track_turn_image_wire_bytes};
use crate::gateway::url::normalize_openai_base;
use crate::gateway::{
    CompileError, CompileOptions, CompiledProviderRequest, ProviderTarget, ReasoningMode,
    ResponseFormat, ToolChoice, ToolResultRepresentation,
};
use openagent_protocol::EffortLevel;
use openagent_protocol::messages::{
    ApiKind, CanonicalMessage, CanonicalRole, ContentBlock, ImageSource, OmittedBlock,
    ToolResultBlock,
};
use serde_json::{Value, json};

/// Returns `true` when `target` is verified to expect the `developer` role
/// instead of `system` (exact `api.openai.com` host check + reasoning family).
fn should_use_developer_role(target: &ProviderTarget) -> bool {
    if target.capabilities.uses_developer_role {
        return true;
    }
    let is_exact_openai = parse_endpoint_url(&target.base_url).is_ok_and(|u| {
        u.host_str().is_some_and(|h| {
            h.trim_end_matches('.')
                .eq_ignore_ascii_case("api.openai.com")
        })
    });
    if !is_exact_openai {
        return false;
    }
    let lower = target.model_id.to_ascii_lowercase();
    lower.starts_with("o1")
        || lower.starts_with("o3")
        || lower.starts_with("o4")
        || lower.contains("gpt-5")
}

#[allow(clippy::too_many_arguments)]
fn encode_chat_tool_result(
    tr: &ToolResultBlock,
    target: &ProviderTarget,
    options: &CompileOptions,
    msg_idx: usize,
    block_idx: usize,
    turn_image_wire_bytes: &mut usize,
    omitted_blocks: &mut Vec<OmittedBlock>,
    representations: &mut Vec<ToolResultRepresentation>,
) -> Result<Value, CompileError> {
    track_turn_image_wire_bytes(turn_image_wire_bytes, tr)?;
    let content = if tr.content.has_images() {
        downgrade_multimodal_tool_result(
            tr,
            ApiKind::OpenAiChatCompletions,
            target,
            options,
            msg_idx,
            block_idx,
            "OpenAI Chat Completions does not support image parts inside role: tool messages",
            omitted_blocks,
            representations,
        )?
    } else {
        representations.push(ToolResultRepresentation::Complete);
        tr.content.text_only().into_owned()
    };
    Ok(json!({
        "role": "tool",
        "tool_call_id": tr.tool_call_id.as_str(),
        "content": content,
    }))
}

/// Checked `OpenAI` Chat Completions request compiler.
pub(crate) fn compile_request_checked(
    target: &ProviderTarget,
    messages: &[CanonicalMessage],
    options: &CompileOptions,
    aliases: Option<&ToolAliasMap>,
) -> Result<CompiledProviderRequest, CompileError> {
    let url = format!(
        "{}/chat/completions",
        normalize_openai_base(&target.base_url)
    );
    let mut wire_messages = Vec::with_capacity(messages.len() + 1);
    let mut omitted_blocks = Vec::new();
    let mut tool_result_representations = Vec::new();
    let mut turn_image_wire_bytes = 0usize;
    if !options.system_prompt.trim().is_empty() {
        let sys_role = if should_use_developer_role(target) {
            "developer"
        } else {
            "system"
        };
        wire_messages.push(json!({
            "role": sys_role,
            "content": options.system_prompt,
        }));
    }

    for (msg_idx, msg) in messages.iter().enumerate() {
        match msg.role {
            CanonicalRole::System => {}
            CanonicalRole::User => {
                let mut content_parts = Vec::new();
                for (block_idx, block) in msg.blocks.iter().enumerate() {
                    match block {
                        ContentBlock::Text(t) if !t.text.is_empty() => {
                            content_parts.push(json!({ "type": "text", "text": t.text }));
                        }
                        ContentBlock::Image(img) if target.capabilities.vision_input => {
                            let img_url = match &img.source {
                                ImageSource::Url(u) => u.url.clone(),
                                ImageSource::Base64(b) => {
                                    format!("data:{};base64,{}", b.media_type, b.data)
                                }
                            };
                            let mut image_obj = json!({ "url": img_url });
                            if let Some(detail) = img.extra.get("detail") {
                                image_obj["detail"] = detail.clone();
                            }
                            content_parts.push(json!({
                                "type": "image_url",
                                "image_url": image_obj
                            }));
                        }
                        ContentBlock::ToolResult(tr) => {
                            flush_user_parts(&mut content_parts, &mut wire_messages);
                            let tool_msg = encode_chat_tool_result(
                                tr,
                                target,
                                options,
                                msg_idx,
                                block_idx,
                                &mut turn_image_wire_bytes,
                                &mut omitted_blocks,
                                &mut tool_result_representations,
                            )?;
                            wire_messages.push(tool_msg);
                        }
                        ContentBlock::Refusal(r) => {
                            if !r.refusal.is_empty() {
                                omitted_blocks.push(refusal_omission(
                                    msg_idx,
                                    block_idx,
                                    target,
                                    "refusal block omitted: OpenAI Chat Completions only accepts refusal on assistant messages",
                                ));
                            }
                        }
                        ContentBlock::Text(_)
                        | ContentBlock::Image(_)
                        | ContentBlock::Reasoning(_)
                        | ContentBlock::ToolCall(_)
                        | ContentBlock::Opaque(_) => {}
                    }
                }
                flush_user_parts(&mut content_parts, &mut wire_messages);
            }
            CanonicalRole::Assistant => {
                let mut text = String::new();
                let mut refusal_text = String::new();
                let mut reasoning_text = String::new();
                let mut reasoning_details = Vec::new();
                let mut tool_calls = Vec::new();
                for block in &msg.blocks {
                    match block {
                        ContentBlock::Text(t) => text.push_str(&t.text),
                        ContentBlock::Refusal(r) => refusal_text.push_str(&r.refusal),
                        ContentBlock::Reasoning(r) => reasoning_text.push_str(&r.text),
                        ContentBlock::Opaque(ob)
                            if ob.api_kind == ApiKind::OpenAiChatCompletions
                                && ob.block_type == "reasoning_details" =>
                        {
                            reasoning_details.push(ob.raw_json.clone());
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
                            tool_calls.push(json!({
                                "id": tc.id.as_str(),
                                "type": "function",
                                "function": {
                                    "name": wire_name,
                                    "arguments": args_str,
                                }
                            }));
                        }
                        ContentBlock::Image(_)
                        | ContentBlock::ToolResult(_)
                        | ContentBlock::Opaque(_) => {}
                    }
                }
                // E-02: omit assistant turns emptied after foreign/reasoning omission.
                if text.is_empty()
                    && refusal_text.is_empty()
                    && tool_calls.is_empty()
                    && reasoning_details.is_empty()
                {
                    continue;
                }
                let mut obj = json!({
                    "role": "assistant",
                    "content": if text.is_empty() && (!tool_calls.is_empty() || !refusal_text.is_empty()) {
                        Value::Null
                    } else {
                        Value::String(text)
                    },
                });
                if !refusal_text.is_empty() {
                    obj["refusal"] = Value::String(refusal_text);
                }
                if !tool_calls.is_empty() {
                    obj["tool_calls"] = Value::Array(tool_calls);
                }
                if target.capabilities.supports_reasoning_content_replay
                    && !reasoning_text.is_empty()
                {
                    obj["reasoning_content"] = Value::String(reasoning_text);
                }
                if !reasoning_details.is_empty() {
                    obj["reasoning_details"] = Value::Array(reasoning_details);
                }
                wire_messages.push(obj);
            }
            CanonicalRole::Tool => {
                for (block_idx, block) in msg.blocks.iter().enumerate() {
                    match block {
                        ContentBlock::ToolResult(tr) => {
                            let tool_msg = encode_chat_tool_result(
                                tr,
                                target,
                                options,
                                msg_idx,
                                block_idx,
                                &mut turn_image_wire_bytes,
                                &mut omitted_blocks,
                                &mut tool_result_representations,
                            )?;
                            wire_messages.push(tool_msg);
                        }
                        ContentBlock::Refusal(r) => {
                            if !r.refusal.is_empty() {
                                omitted_blocks.push(refusal_omission(
                                    msg_idx,
                                    block_idx,
                                    target,
                                    "refusal block omitted: OpenAI Chat Completions only accepts refusal on assistant messages",
                                ));
                            }
                        }
                        ContentBlock::Text(_)
                        | ContentBlock::Image(_)
                        | ContentBlock::ToolCall(_)
                        | ContentBlock::Reasoning(_)
                        | ContentBlock::Opaque(_) => {}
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
        let mut tools = Vec::with_capacity(options.tools.len());
        for (idx, tool) in options.tools.iter().enumerate() {
            let Some((name, desc, params)) = extract_function_tool(tool) else {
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
            let normalized =
                normalize_schema_for_api(name, &params, ApiKind::OpenAiChatCompletions, false)?;
            let mut fn_obj = json!({
                "name": wire_name,
                "description": desc,
                "parameters": normalized,
            });
            if let Some(strict) = tool.get("function").unwrap_or(tool).get("strict") {
                if strict.as_bool() == Some(true) {
                    validate_openai_strict_schema(name, &normalized)?;
                }
                fn_obj["strict"] = strict.clone();
            }
            tools.push(json!({
                "type": "function",
                "function": fn_obj,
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
                    json!({ "type": "function", "function": { "name": wire_name } })
                }
            };
        }
    }
    if let Some(format) = &options.response_format {
        body["response_format"] = match format {
            ResponseFormat::Text => json!({ "type": "text" }),
            ResponseFormat::JsonObject => json!({ "type": "json_object" }),
            ResponseFormat::JsonSchema {
                name,
                schema,
                strict,
            } => {
                let normalized =
                    normalize_schema_for_api(name, schema, ApiKind::OpenAiChatCompletions, false)?;
                if *strict {
                    validate_openai_strict_schema(name, &normalized)?;
                }
                json!({
                    "type": "json_schema",
                    "json_schema": {
                        "name": name,
                        "schema": normalized,
                        "strict": strict,
                    }
                })
            }
        };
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
        if target.capabilities.uses_max_completion_tokens {
            body["max_completion_tokens"] = json!(max_out);
        } else {
            body["max_tokens"] = json!(max_out);
        }
    }
    if target.capabilities.supports_stop && !gen_params.stop_sequences.is_empty() {
        body["stop"] = json!(gen_params.stop_sequences);
    }
    // R3: wire reasoning enablement is independent of UI `stream_reasoning`.
    let effort_opt = match &options.reasoning_mode {
        Some(ReasoningMode::Disabled) => None,
        Some(ReasoningMode::Enabled { effort, .. }) => effort
            .or(options.reasoning_effort)
            .or(gen_params.reasoning_effort),
        None => options.reasoning_effort.or(gen_params.reasoning_effort),
    };
    if target.capabilities.reasoning
        && let Some(effort) = effort_opt
    {
        body["reasoning_effort"] = json!(match effort {
            EffortLevel::Low => "low",
            EffortLevel::High => "high",
            _ => "medium",
        });
    }

    Ok(CompiledProviderRequest {
        url,
        headers: Vec::new(),
        body,
        omitted_blocks,
        tool_result_representations,
        aliases: std::sync::Arc::default(),
        connection_id: None,
    })
}

fn refusal_omission(
    message_index: usize,
    block_index: usize,
    target: &ProviderTarget,
    notice: &str,
) -> OmittedBlock {
    OmittedBlock {
        message_index,
        block_index,
        provider_id: target.provider_id.clone(),
        api_kind: ApiKind::OpenAiChatCompletions,
        block_type: "refusal".to_owned(),
        notice: notice.to_owned(),
    }
}

fn flush_user_parts(content_parts: &mut Vec<Value>, wire_messages: &mut Vec<Value>) {
    if content_parts.is_empty() {
        return;
    }
    if content_parts.len() == 1
        && content_parts[0].get("type").and_then(Value::as_str) == Some("text")
    {
        wire_messages.push(json!({
            "role": "user",
            "content": content_parts[0]["text"],
        }));
        content_parts.clear();
    } else {
        wire_messages.push(json!({
            "role": "user",
            "content": std::mem::take(content_parts),
        }));
    }
}

/// Compiles a canonical conversation into an `OpenAI` Chat Completions request.
#[cfg_attr(not(test), allow(dead_code))]
pub fn compile_request(
    target: &ProviderTarget,
    messages: &[CanonicalMessage],
    options: &CompileOptions,
) -> CompiledProviderRequest {
    compile_request_checked(target, messages, options, None).unwrap_or_else(|_| {
        CompiledProviderRequest {
            url: format!(
                "{}/chat/completions",
                normalize_openai_base(&target.base_url)
            ),
            headers: Vec::new(),
            body: json!({
                "model": target.model_id,
                "messages": [],
                "stream": options.stream,
            }),
            omitted_blocks: Vec::new(),
            tool_result_representations: Vec::new(),
            aliases: std::sync::Arc::default(),
            connection_id: None,
        }
    })
}
