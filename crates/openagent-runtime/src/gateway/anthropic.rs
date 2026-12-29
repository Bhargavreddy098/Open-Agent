//! Anthropic Messages (`/v1/messages`) request compiler.

mod completion;
mod decode;

pub(crate) use completion::decode_completion_json;
pub(crate) use decode::AnthropicStreamDecoder;
pub use decode::decode_sse_json;

use crate::gateway::alias::ToolAliasMap;
use crate::gateway::schema::{extract_function_tool, normalize_schema_for_api};
use crate::gateway::target::{downgrade_multimodal_tool_result, track_turn_image_wire_bytes};
use crate::gateway::url::normalize_provider_root;
use crate::gateway::{
    CompileError, CompileOptions, CompiledProviderRequest, ProviderTarget, ReasoningMode,
    ToolChoice, ToolResultRepresentation, thinking_budget_for_effort,
};
use openagent_protocol::EffortLevel;
use openagent_protocol::messages::{
    ApiKind, CanonicalMessage, CanonicalRole, ContentBlock, ImageSource, OmittedBlock,
    ToolResultBlock, ToolResultContent, ToolResultPart,
};
use serde_json::{Value, json};

const ANTHROPIC_VERSION: &str = "2023-06-01";
const DEFAULT_MAX_TOKENS: u64 = 4_096;
/// D1 default non-thinking output headroom reserved above `budget_tokens`.
pub(crate) const MIN_OUTPUT_HEADROOM: u64 = 4_096;
/// D1 minimum intentional non-thinking output floor when explicit limit is tight.
const TIGHT_OUTPUT_FLOOR: u64 = 1_024;
/// Anthropic minimum valid `thinking.budget_tokens`.
const MIN_THINKING_BUDGET: u64 = 1_024;

fn resolve_anthropic_thinking(
    target: &ProviderTarget,
    options: &CompileOptions,
    gen_max_output: Option<u64>,
) -> Result<(u64, Option<Value>, Option<Value>), CompileError> {
    let explicit_limit = gen_max_output.or(options.max_output_tokens.filter(|&v| v > 0));
    let model_cap = options.max_output_tokens.filter(|&v| v > 0);
    if let (Some(explicit_max), Some(cap)) = (gen_max_output, model_cap)
        && explicit_max > cap
    {
        return Err(CompileError::ConflictingOptions(format!(
            "explicit max_tokens ({explicit_max}) exceeds model max_output_tokens cap ({cap})"
        )));
    }

    let (enabled, strict_mode, effort, explicit_budget) = match &options.reasoning_mode {
        Some(ReasoningMode::Disabled) => (false, true, None, None),
        Some(ReasoningMode::Enabled {
            effort,
            budget_tokens,
        }) => (
            true,
            true,
            (*effort)
                .or(options.reasoning_effort)
                .or(options.generation.reasoning_effort),
            *budget_tokens,
        ),
        None => {
            let eff = options
                .reasoning_effort
                .or(options.generation.reasoning_effort);
            (
                eff.is_some() && target.capabilities.reasoning,
                false,
                eff,
                None,
            )
        }
    };

    if !enabled {
        return Ok((explicit_limit.unwrap_or(DEFAULT_MAX_TOKENS), None, None));
    }
    if !target.capabilities.reasoning {
        if strict_mode {
            return Err(CompileError::ConflictingOptions(
                "explicit ReasoningMode::Enabled requested on non-reasoning model".to_owned(),
            ));
        }
        return Ok((explicit_limit.unwrap_or(DEFAULT_MAX_TOKENS), None, None));
    }
    if matches!(
        options.tool_choice,
        Some(ToolChoice::Required | ToolChoice::Named(_))
    ) {
        return Err(CompileError::ConflictingOptions(
            "Anthropic extended thinking cannot be combined with forced tool_choice (required/named)"
                .to_owned(),
        ));
    }
    if target.capabilities.adaptive_thinking {
        if explicit_budget.is_some() {
            return Err(CompileError::ConflictingOptions(
                "Anthropic adaptive thinking cannot be combined with explicit budget_tokens"
                    .to_owned(),
            ));
        }
        let eff_str = match effort.unwrap_or(EffortLevel::Medium) {
            EffortLevel::Low => "low",
            EffortLevel::High => "high",
            _ => "medium",
        };
        let max_tokens = explicit_limit.unwrap_or(DEFAULT_MAX_TOKENS.max(MIN_OUTPUT_HEADROOM));
        return Ok((
            max_tokens,
            Some(json!({ "type": "adaptive" })),
            Some(json!({ "effort": eff_str })),
        ));
    }

    let desired_budget = explicit_budget
        .unwrap_or_else(|| thinking_budget_for_effort(effort.unwrap_or(EffortLevel::Medium)));
    if desired_budget < MIN_THINKING_BUDGET {
        if strict_mode {
            return Err(CompileError::ConflictingOptions(format!(
                "thinking budget_tokens ({desired_budget}) below minimum {MIN_THINKING_BUDGET}"
            )));
        }
        return Ok((explicit_limit.unwrap_or(DEFAULT_MAX_TOKENS), None, None));
    }

    let needed_default = desired_budget
        .checked_add(MIN_OUTPUT_HEADROOM)
        .ok_or_else(|| {
            CompileError::ConflictingOptions(
                "thinking budget_tokens + MIN_OUTPUT_HEADROOM overflows u64".to_owned(),
            )
        })?;
    let min_required = desired_budget
        .checked_add(TIGHT_OUTPUT_FLOOR)
        .ok_or_else(|| {
            CompileError::ConflictingOptions(
                "thinking budget_tokens + output floor overflows u64".to_owned(),
            )
        })?;

    let (max_tokens, final_budget) = match gen_max_output {
        None => {
            let max_out = model_cap.map_or(needed_default, |cap| cap.min(needed_default));
            if max_out >= min_required {
                (max_out, desired_budget)
            } else if strict_mode {
                return Err(CompileError::ConflictingOptions(format!(
                    "model max_output_tokens ({max_out}) cannot satisfy thinking budget ({desired_budget}) + {TIGHT_OUTPUT_FLOOR} output floor"
                )));
            } else if max_out >= TIGHT_OUTPUT_FLOOR.saturating_add(MIN_THINKING_BUDGET) {
                (max_out, max_out.saturating_sub(TIGHT_OUTPUT_FLOOR))
            } else {
                return Ok((max_out, None, None));
            }
        }
        Some(explicit_max) => {
            if let Some(cap) = model_cap
                && explicit_max > cap
            {
                return Err(CompileError::ConflictingOptions(format!(
                    "explicit max_tokens ({explicit_max}) exceeds model max_output_tokens cap ({cap})"
                )));
            }
            if explicit_max >= needed_default || explicit_max >= min_required {
                (explicit_max, desired_budget)
            } else if strict_mode {
                return Err(CompileError::ConflictingOptions(format!(
                    "explicit max_tokens ({explicit_max}) cannot satisfy thinking budget ({desired_budget}) + {TIGHT_OUTPUT_FLOOR} output floor"
                )));
            } else if explicit_max >= MIN_THINKING_BUDGET.saturating_add(TIGHT_OUTPUT_FLOOR) {
                (
                    explicit_max,
                    explicit_max.saturating_sub(TIGHT_OUTPUT_FLOOR),
                )
            } else {
                return Ok((explicit_max, None, None));
            }
        }
    };

    Ok((
        max_tokens,
        Some(json!({ "type": "enabled", "budget_tokens": final_budget })),
        None,
    ))
}

fn push_or_coalesce_turn(wire_messages: &mut Vec<Value>, role: &str, mut blocks: Vec<Value>) {
    if blocks.is_empty() {
        return;
    }
    if role == "user" {
        let (mut tool_results, other): (Vec<Value>, Vec<Value>) = blocks
            .into_iter()
            .partition(|b| b.get("type").and_then(Value::as_str) == Some("tool_result"));
        tool_results.extend(other);
        blocks = tool_results;
    }
    if let Some(last) = wire_messages.last_mut()
        && last.get("role").and_then(Value::as_str) == Some(role)
        && let Some(existing) = last.get_mut("content").and_then(Value::as_array_mut)
    {
        if role == "user" {
            let (mut trs, mut rest): (Vec<Value>, Vec<Value>) = existing
                .drain(..)
                .partition(|b| b.get("type").and_then(Value::as_str) == Some("tool_result"));
            let (new_trs, new_rest): (Vec<Value>, Vec<Value>) = blocks
                .into_iter()
                .partition(|b| b.get("type").and_then(Value::as_str) == Some("tool_result"));
            trs.extend(new_trs);
            rest.extend(new_rest);
            trs.extend(rest);
            *existing = trs;
        } else {
            existing.extend(blocks);
        }
        return;
    }
    wire_messages.push(json!({ "role": role, "content": blocks }));
}

#[allow(clippy::too_many_arguments)]
fn encode_anthropic_tool_result(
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
    let content_val = match &tr.content {
        ToolResultContent::Text(s) => {
            representations.push(ToolResultRepresentation::Complete);
            Value::String(s.clone())
        }
        ToolResultContent::Blocks(parts) => {
            if tr.content.has_images() && !target.capabilities.vision_input {
                let downgraded = downgrade_multimodal_tool_result(
                    tr,
                    ApiKind::AnthropicMessages,
                    target,
                    options,
                    msg_idx,
                    block_idx,
                    "target model does not advertise vision_input capability",
                    omitted_blocks,
                    representations,
                )?;
                Value::String(downgraded)
            } else {
                representations.push(ToolResultRepresentation::Complete);
                let arr: Vec<Value> = parts
                    .iter()
                    .map(|p| match p {
                        ToolResultPart::Text { text } => json!({ "type": "text", "text": text }),
                        ToolResultPart::Image { media_type, data } => json!({
                            "type": "image",
                            "source": {
                                "type": "base64",
                                "media_type": media_type,
                                "data": data,
                            }
                        }),
                    })
                    .collect();
                Value::Array(arr)
            }
        }
    };
    let mut obj = json!({
        "type": "tool_result",
        "tool_use_id": tr.tool_call_id.as_str(),
        "content": content_val,
        "is_error": tr.is_error,
    });
    if !tr.is_error
        && let Some(cc) = &tr.cache_control
        && target.capabilities.prompt_caching
        && let Ok(cc_val) = serde_json::to_value(cc)
    {
        obj["cache_control"] = cc_val;
    }
    Ok(obj)
}

/// Checked Anthropic Messages API request compiler.
pub(crate) fn compile_request_checked(
    target: &ProviderTarget,
    messages: &[CanonicalMessage],
    options: &CompileOptions,
    aliases: Option<&ToolAliasMap>,
) -> Result<CompiledProviderRequest, CompileError> {
    let root = normalize_provider_root(&target.base_url);
    let url = format!("{root}/v1/messages");

    if let Some(format) = &options.response_format
        && !matches!(format, crate::gateway::ResponseFormat::Text)
    {
        return Err(CompileError::UnsupportedFeature {
            api_kind: ApiKind::AnthropicMessages,
            feature: "response_format",
            detail: "Anthropic Messages adapter does not support structured output response_format"
                .to_owned(),
        });
    }

    let gen_params = options.generation.validated();
    let (max_tokens, thinking_cfg, output_cfg) =
        resolve_anthropic_thinking(target, options, gen_params.max_output_tokens)?;

    let mut wire_messages = Vec::new();
    let mut omitted_blocks = Vec::new();
    let mut tool_result_representations = Vec::new();
    let mut turn_image_wire_bytes = 0usize;
    for (msg_idx, msg) in messages.iter().enumerate() {
        match msg.role {
            CanonicalRole::System => {}
            CanonicalRole::User => {
                let mut content = Vec::new();
                for (block_idx, block) in msg.blocks.iter().enumerate() {
                    match block {
                        ContentBlock::Text(t) if !t.text.is_empty() => {
                            let mut obj = json!({ "type": "text", "text": t.text });
                            if let Some(cc) = &t.cache_control
                                && target.capabilities.prompt_caching
                                && let Ok(cc_val) = serde_json::to_value(cc)
                            {
                                obj["cache_control"] = cc_val;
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
                            let tr_obj = encode_anthropic_tool_result(
                                tr,
                                target,
                                options,
                                msg_idx,
                                block_idx,
                                &mut turn_image_wire_bytes,
                                &mut omitted_blocks,
                                &mut tool_result_representations,
                            )?;
                            content.push(tr_obj);
                        }
                        ContentBlock::Refusal(r) => {
                            if !r.refusal.is_empty() {
                                omitted_blocks.push(refusal_omission(msg_idx, block_idx, target));
                            }
                        }
                        ContentBlock::Text(_)
                        | ContentBlock::Image(_)
                        | ContentBlock::ToolCall(_)
                        | ContentBlock::Reasoning(_)
                        | ContentBlock::Opaque(_) => {}
                    }
                }
                push_or_coalesce_turn(&mut wire_messages, "user", content);
            }
            CanonicalRole::Assistant => {
                let mut content = Vec::new();
                for (block_idx, block) in msg.blocks.iter().enumerate() {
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
                        ContentBlock::Text(t) if !t.text.is_empty() => {
                            content.push(json!({ "type": "text", "text": t.text }));
                        }
                        ContentBlock::Refusal(r) => {
                            if !r.refusal.is_empty() {
                                omitted_blocks.push(refusal_omission(msg_idx, block_idx, target));
                            }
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
                            content.push(json!({
                                "type": "tool_use",
                                "id": tc.id.as_str(),
                                "name": wire_name,
                                "input": tc.arguments.clone(),
                            }));
                        }
                        ContentBlock::Text(_)
                        | ContentBlock::Image(_)
                        | ContentBlock::ToolResult(_)
                        | ContentBlock::Reasoning(_)
                        | ContentBlock::Opaque(_) => {}
                    }
                }
                push_or_coalesce_turn(&mut wire_messages, "assistant", content);
            }
            CanonicalRole::Tool => {
                let mut content = Vec::new();
                for (block_idx, block) in msg.blocks.iter().enumerate() {
                    match block {
                        ContentBlock::ToolResult(tr) => {
                            let obj = encode_anthropic_tool_result(
                                tr,
                                target,
                                options,
                                msg_idx,
                                block_idx,
                                &mut turn_image_wire_bytes,
                                &mut omitted_blocks,
                                &mut tool_result_representations,
                            )?;
                            content.push(obj);
                        }
                        ContentBlock::Refusal(r) => {
                            if !r.refusal.is_empty() {
                                omitted_blocks.push(refusal_omission(msg_idx, block_idx, target));
                            }
                        }
                        ContentBlock::Text(_)
                        | ContentBlock::Image(_)
                        | ContentBlock::ToolCall(_)
                        | ContentBlock::Reasoning(_)
                        | ContentBlock::Opaque(_) => {}
                    }
                }
                push_or_coalesce_turn(&mut wire_messages, "user", content);
            }
        }
    }

    if let Some(first_role) = wire_messages
        .first()
        .and_then(|m| m.get("role"))
        .and_then(Value::as_str)
        && first_role != "user"
    {
        return Err(CompileError::InvalidRoleOrder(format!(
            "Anthropic messages must begin with `user`, found `{first_role}`"
        )));
    }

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
            let normalized =
                normalize_schema_for_api(name, &params, ApiKind::AnthropicMessages, false)?;
            tools.push(json!({
                "name": wire_name,
                "description": desc,
                "input_schema": normalized,
            }));
        }
        body["tools"] = Value::Array(tools);
        if let Some(choice) = &options.tool_choice {
            body["tool_choice"] = match choice {
                ToolChoice::Auto => json!({ "type": "auto" }),
                ToolChoice::None => json!({ "type": "none" }),
                ToolChoice::Required => json!({ "type": "any" }),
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
                    json!({ "type": "tool", "name": wire_name })
                }
            };
        }
    }
    if let Some(thinking) = thinking_cfg {
        body["thinking"] = thinking;
    }
    if let Some(out_cfg) = output_cfg {
        body["output_config"] = out_cfg;
    }
    if target.capabilities.supports_temperature
        && let Some(temp) = gen_params.temperature
        && body.get("thinking").is_none()
    {
        body["temperature"] = json!(temp.clamp(0.0, 1.0));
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

    let mut headers = vec![("anthropic-version".to_owned(), ANTHROPIC_VERSION.to_owned())];
    if !options.anthropic_beta.is_empty() {
        let joined = options
            .anthropic_beta
            .iter()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(",");
        if !joined.is_empty() {
            headers.push(("anthropic-beta".to_owned(), joined));
        }
    }

    Ok(CompiledProviderRequest {
        url,
        headers,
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
) -> OmittedBlock {
    OmittedBlock {
        message_index,
        block_index,
        provider_id: target.provider_id.clone(),
        api_kind: ApiKind::AnthropicMessages,
        block_type: "refusal".to_owned(),
        notice:
            "refusal block omitted: Anthropic Messages API does not accept refusal replay blocks"
                .to_owned(),
    }
}

/// Compiles a canonical conversation into an Anthropic Messages API request.
#[cfg_attr(not(test), allow(dead_code))]
pub fn compile_request(
    target: &ProviderTarget,
    messages: &[CanonicalMessage],
    options: &CompileOptions,
) -> CompiledProviderRequest {
    compile_request_checked(target, messages, options, None).unwrap_or_else(|_| {
        CompiledProviderRequest {
            url: format!("{}/v1/messages", normalize_provider_root(&target.base_url)),
            headers: vec![("anthropic-version".to_owned(), ANTHROPIC_VERSION.to_owned())],
            body: json!({
                "model": target.model_id,
                "max_tokens": DEFAULT_MAX_TOKENS,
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
