//! Gemini `generateContent` / `streamGenerateContent?alt=sse` adapter.

mod decode;

pub use decode::decode_sse_json;
pub(crate) use decode::{GeminiStreamDecoder, decode_completion_json};

use crate::gateway::alias::ToolAliasMap;
use crate::gateway::schema::{extract_function_tool, normalize_schema_for_api};
use crate::gateway::target::{
    downgrade_multimodal_tool_result, is_gemini_3_or_later, track_turn_image_wire_bytes,
};
use crate::gateway::url::normalize_provider_root;
use crate::gateway::{
    CompileError, CompileOptions, CompiledProviderRequest, ProviderTarget, ReasoningMode,
    ResponseFormat, ToolChoice, ToolResultRepresentation,
};
use openagent_protocol::EffortLevel;
use openagent_protocol::messages::{
    ApiKind, CanonicalMessage, CanonicalRole, ContentBlock, ImageSource, OmittedBlock,
    ToolResultContent, ToolResultPart,
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};

fn push_or_coalesce_gemini_turn(contents: &mut Vec<Value>, role: &str, parts: Vec<Value>) {
    if parts.is_empty() {
        return;
    }
    if let Some(last) = contents.last_mut()
        && last.get("role").and_then(Value::as_str) == Some(role)
        && let Some(existing) = last.get_mut("parts").and_then(Value::as_array_mut)
    {
        existing.extend(parts);
        return;
    }
    contents.push(json!({ "role": role, "parts": parts }));
}

/// Checked Gemini `generateContent` request compiler (Q2, Q6, Q8).
///
/// Uses header authentication (`x-goog-api-key`) applied separately by
/// `apply_auth` — never embeds API keys in URL query strings.
pub(crate) fn compile_request_checked(
    target: &ProviderTarget,
    messages: &[CanonicalMessage],
    options: &CompileOptions,
    aliases: Option<&ToolAliasMap>,
) -> Result<CompiledProviderRequest, CompileError> {
    let root = normalize_provider_root(&target.base_url);
    let model = target
        .model_id
        .strip_prefix("models/")
        .unwrap_or(&target.model_id);
    let url = if options.stream {
        format!("{root}/v1beta/models/{model}:streamGenerateContent?alt=sse")
    } else {
        format!("{root}/v1beta/models/{model}:generateContent")
    };

    // Build tool_call_id -> declared function name map for Q8 resolution.
    let mut call_names: BTreeMap<String, String> = BTreeMap::new();
    for msg in messages {
        if msg.role == CanonicalRole::Assistant {
            for block in &msg.blocks {
                if let ContentBlock::ToolCall(tc) = block {
                    call_names.insert(tc.id.as_str().to_owned(), tc.name.clone());
                }
            }
        }
    }

    let mut contents = Vec::new();
    let mut omitted_blocks = Vec::new();
    let mut tool_result_representations = Vec::new();
    let mut turn_image_wire_bytes = 0usize;
    for (msg_idx, msg) in messages.iter().enumerate() {
        match msg.role {
            CanonicalRole::System => {}
            CanonicalRole::User | CanonicalRole::Tool => {
                let mut parts = Vec::new();
                for (block_idx, block) in msg.blocks.iter().enumerate() {
                    match block {
                        ContentBlock::Text(t) if !t.text.is_empty() => {
                            parts.push(json!({ "text": t.text }));
                        }
                        ContentBlock::Image(img) if target.capabilities.vision_input => {
                            match &img.source {
                                ImageSource::Base64(b) => {
                                    parts.push(json!({
                                        "inlineData": {
                                            "mimeType": b.media_type,
                                            "data": b.data,
                                        }
                                    }));
                                }
                                ImageSource::Url(_) => {
                                    // F-02: never silently drop remote image URLs.
                                    return Err(CompileError::UnsupportedFeature {
                                        api_kind: ApiKind::GeminiGenerateContent,
                                        feature: "image_url",
                                        detail: "Gemini native adapter requires inline base64 image data".to_owned(),
                                    });
                                }
                            }
                        }
                        ContentBlock::ToolResult(tr) => {
                            // Q8: resolve declared function name; never substitute tool_call_id!
                            let orig_name = match (
                                tr.tool_name.as_deref(),
                                call_names.get(tr.tool_call_id.as_str()).map(String::as_str),
                            ) {
                                (Some(explicit), Some(expected)) if explicit != expected => {
                                    return Err(CompileError::ToolNameMismatch {
                                        tool_call_id: tr.tool_call_id.as_str().to_owned(),
                                        expected: expected.to_owned(),
                                        actual: explicit.to_owned(),
                                    });
                                }
                                (Some(explicit), _) if !explicit.trim().is_empty() => explicit,
                                (_, Some(expected)) => expected,
                                _ => {
                                    return Err(CompileError::UnresolvedToolName {
                                        tool_call_id: tr.tool_call_id.as_str().to_owned(),
                                    });
                                }
                            };
                            let wire_name = match aliases {
                                Some(m) => m.try_to_wire(orig_name.trim()).map_err(|err| {
                                    CompileError::InvalidToolDefinition {
                                        index: msg_idx,
                                        reason: err.to_string(),
                                    }
                                })?,
                                None => orig_name,
                            };
                            track_turn_image_wire_bytes(&mut turn_image_wire_bytes, tr)?;
                            let fr = if tr.content.has_images() {
                                if is_gemini_3_or_later(&target.model_id)
                                    && target.capabilities.vision_input
                                {
                                    tool_result_representations
                                        .push(ToolResultRepresentation::Complete);
                                    let inline_parts: Vec<Value> = match &tr.content {
                                        ToolResultContent::Blocks(ps) => ps
                                            .iter()
                                            .filter_map(|p| match p {
                                                ToolResultPart::Image { media_type, data } => {
                                                    Some(json!({
                                                        "inlineData": {
                                                            "mimeType": media_type,
                                                            "data": data,
                                                        }
                                                    }))
                                                }
                                                ToolResultPart::Text { .. } => None,
                                            })
                                            .collect(),
                                        ToolResultContent::Text(_) => Vec::new(),
                                    };
                                    json!({
                                        "name": wire_name,
                                        "response": {
                                            "content": tr.content.text_only(),
                                            "isError": tr.is_error,
                                        },
                                        "parts": inline_parts,
                                    })
                                } else {
                                    let reason = if is_gemini_3_or_later(&target.model_id) {
                                        "target model does not advertise vision_input capability"
                                    } else {
                                        "Gemini multimodal functionResponse.parts requires Gemini 3+"
                                    };
                                    let downgraded = downgrade_multimodal_tool_result(
                                        tr,
                                        ApiKind::GeminiGenerateContent,
                                        target,
                                        options,
                                        msg_idx,
                                        block_idx,
                                        reason,
                                        &mut omitted_blocks,
                                        &mut tool_result_representations,
                                    )?;
                                    json!({
                                        "name": wire_name,
                                        "response": {
                                            "content": downgraded,
                                            "isError": tr.is_error,
                                        }
                                    })
                                }
                            } else {
                                tool_result_representations
                                    .push(ToolResultRepresentation::Complete);
                                json!({
                                    "name": wire_name,
                                    "response": {
                                        "content": tr.content.text_only(),
                                        "isError": tr.is_error,
                                    }
                                })
                            };
                            parts.push(json!({ "functionResponse": fr }));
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
                // C-07: coalesce consecutive user/tool turns.
                push_or_coalesce_gemini_turn(&mut contents, "user", parts);
            }
            CanonicalRole::Assistant => {
                let mut parts = Vec::new();
                // Q2 legacy dedup: remember inline thoughtSignatures already emitted on this turn.
                let mut inline_sigs: HashSet<String> = HashSet::new();
                for block in &msg.blocks {
                    match block {
                        ContentBlock::Text(t) => {
                            if let Some(sig) = &t.thought_signature
                                && !sig.trim().is_empty()
                            {
                                inline_sigs.insert(sig.clone());
                            }
                        }
                        ContentBlock::ToolCall(tc) => {
                            if let Some(sig) = &tc.thought_signature
                                && !sig.trim().is_empty()
                            {
                                inline_sigs.insert(sig.clone());
                            }
                        }
                        ContentBlock::Image(_)
                        | ContentBlock::ToolResult(_)
                        | ContentBlock::Reasoning(_)
                        | ContentBlock::Refusal(_)
                        | ContentBlock::Opaque(_) => {}
                    }
                }
                for (block_idx, block) in msg.blocks.iter().enumerate() {
                    match block {
                        ContentBlock::Opaque(ob)
                            if ob.api_kind == ApiKind::GeminiGenerateContent =>
                        {
                            // Skip legacy sibling thought_signature OpaqueBlock if already owned inline.
                            if ob.block_type == "thought_signature"
                                && let Some(sig) =
                                    ob.raw_json.get("thoughtSignature").and_then(Value::as_str)
                                && inline_sigs.contains(sig)
                            {
                                continue;
                            }
                            parts.push(ob.raw_json.clone());
                        }
                        ContentBlock::Text(t) => {
                            let valid_sig = t
                                .thought_signature
                                .as_deref()
                                .filter(|s| !s.trim().is_empty());
                            if !t.text.is_empty() || valid_sig.is_some() {
                                let mut part = json!({ "text": t.text });
                                if let Some(sig) = valid_sig {
                                    part["thoughtSignature"] = json!(sig);
                                }
                                parts.push(part);
                            }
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
                            let mut part = json!({
                                "functionCall": {
                                    "name": wire_name,
                                    "args": tc.arguments.clone(),
                                }
                            });
                            if let Some(sig) = tc
                                .thought_signature
                                .as_deref()
                                .filter(|s| !s.trim().is_empty())
                            {
                                part["thoughtSignature"] = json!(sig);
                            }
                            parts.push(part);
                        }
                        ContentBlock::Image(_)
                        | ContentBlock::ToolResult(_)
                        | ContentBlock::Reasoning(_)
                        | ContentBlock::Opaque(_) => {}
                    }
                }
                push_or_coalesce_gemini_turn(&mut contents, "model", parts);
            }
        }
    }

    let mut body = json!({ "contents": contents });
    if !options.system_prompt.trim().is_empty() {
        body["systemInstruction"] = json!({
            "parts": [{ "text": options.system_prompt }]
        });
    }
    if !options.tools.is_empty() && target.capabilities.tools {
        let mut decls = Vec::with_capacity(options.tools.len());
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
            // Q6: normalize schema (bounded local $ref expansion, caps, and strict OpenAPI translation when needed).
            let normalized = normalize_schema_for_api(
                name,
                &params,
                ApiKind::GeminiGenerateContent,
                target.capabilities.supports_parameters_json_schema,
            )?;
            if target.capabilities.supports_parameters_json_schema {
                decls.push(json!({
                    "name": wire_name,
                    "description": desc,
                    "parametersJsonSchema": normalized,
                }));
            } else {
                decls.push(json!({
                    "name": wire_name,
                    "description": desc,
                    "parameters": normalized,
                }));
            }
        }
        body["tools"] = json!([{ "functionDeclarations": decls }]);
        if let Some(choice) = &options.tool_choice {
            body["toolConfig"] = json!({
                "functionCallingConfig": match choice {
                    ToolChoice::Auto => json!({ "mode": "AUTO" }),
                    ToolChoice::None => json!({ "mode": "NONE" }),
                    ToolChoice::Required => json!({ "mode": "ANY" }),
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
                        json!({ "mode": "ANY", "allowedFunctionNames": [wire_name] })
                    }
                }
            });
        }
    }
    let gen_params = options.generation.validated();
    let mut gen_cfg = serde_json::Map::new();
    if target.capabilities.supports_temperature
        && let Some(temp) = gen_params.temperature
    {
        gen_cfg.insert("temperature".to_owned(), json!(temp));
    }
    if target.capabilities.supports_top_p
        && let Some(top_p) = gen_params.top_p
    {
        gen_cfg.insert("topP".to_owned(), json!(top_p));
    }
    if let Some(max_out) = gen_params
        .max_output_tokens
        .or(options.max_output_tokens)
        .filter(|&v| v > 0)
    {
        gen_cfg.insert("maxOutputTokens".to_owned(), json!(max_out));
    }
    if target.capabilities.supports_stop && !gen_params.stop_sequences.is_empty() {
        gen_cfg.insert("stopSequences".to_owned(), json!(gen_params.stop_sequences));
    }
    if let Some(format) = &options.response_format {
        match format {
            ResponseFormat::Text => {}
            ResponseFormat::JsonObject => {
                gen_cfg.insert("responseMimeType".to_owned(), json!("application/json"));
            }
            ResponseFormat::JsonSchema { name, schema, .. } => {
                gen_cfg.insert("responseMimeType".to_owned(), json!("application/json"));
                let translated =
                    normalize_schema_for_api(name, schema, ApiKind::GeminiGenerateContent, false)?;
                gen_cfg.insert("responseSchema".to_owned(), translated);
            }
        }
    }
    // R3: wire thinkingConfig is driven strictly by reasoning_mode, never UI stream_reasoning.
    match &options.reasoning_mode {
        Some(ReasoningMode::Disabled) => {
            if target.capabilities.reasoning {
                gen_cfg.insert("thinkingConfig".to_owned(), json!({ "thinkingBudget": 0 }));
            }
        }
        Some(ReasoningMode::Enabled {
            effort,
            budget_tokens,
        }) => {
            if !target.capabilities.reasoning {
                return Err(CompileError::ConflictingOptions(
                    "explicit ReasoningMode::Enabled requested on non-reasoning Gemini model"
                        .to_owned(),
                ));
            }
            let budget = budget_tokens.unwrap_or_else(|| match effort {
                Some(EffortLevel::Low) => 1_024,
                Some(EffortLevel::High) => 16_384,
                _ => 4_096,
            });
            let mut tc = json!({ "thinkingBudget": budget });
            if options.stream_reasoning {
                tc["includeThoughts"] = Value::Bool(true);
            }
            gen_cfg.insert("thinkingConfig".to_owned(), tc);
        }
        None => {}
    }
    if !gen_cfg.is_empty() {
        body["generationConfig"] = Value::Object(gen_cfg);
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
) -> OmittedBlock {
    OmittedBlock {
        message_index,
        block_index,
        provider_id: target.provider_id.clone(),
        api_kind: ApiKind::GeminiGenerateContent,
        block_type: "refusal".to_owned(),
        notice:
            "refusal block omitted: Gemini generateContent API does not accept refusal replay parts"
                .to_owned(),
    }
}

/// Compiles a canonical conversation into a Gemini `generateContent` request.
pub fn compile_request(
    target: &ProviderTarget,
    messages: &[CanonicalMessage],
    options: &CompileOptions,
) -> CompiledProviderRequest {
    compile_request_checked(target, messages, options, None).unwrap_or_else(|_| {
        let root = normalize_provider_root(&target.base_url);
        let model = target
            .model_id
            .strip_prefix("models/")
            .unwrap_or(&target.model_id);
        let url = if options.stream {
            format!("{root}/v1beta/models/{model}:streamGenerateContent?alt=sse")
        } else {
            format!("{root}/v1beta/models/{model}:generateContent")
        };
        CompiledProviderRequest {
            url,
            headers: Vec::new(),
            body: json!({ "contents": [] }),
            omitted_blocks: Vec::new(),
            tool_result_representations: Vec::new(),
            aliases: std::sync::Arc::default(),
            connection_id: None,
        }
    })
}
