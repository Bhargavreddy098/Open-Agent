//! Gemini `generateContent` / `streamGenerateContent?alt=sse` adapter.

use crate::gateway::{
    CompileOptions, CompiledProviderRequest, FinishReason, NormalizedStreamEvent, NormalizedUsage,
    ProviderTarget, extract_function_tool,
};
use openagent_protocol::messages::{
    ApiKind, CanonicalMessage, CanonicalRole, ContentBlock, ImageSource, OpaqueBlock,
};
use serde_json::{Value, json};

/// Compiles a canonical conversation into a Gemini `generateContent` request.
///
/// Uses header authentication (`x-goog-api-key`) applied separately by
/// `apply_auth` — never embeds API keys in URL query strings.
pub fn compile_request(
    target: &ProviderTarget,
    messages: &[CanonicalMessage],
    options: &CompileOptions,
) -> CompiledProviderRequest {
    let trimmed = target.base_url.trim().trim_end_matches('/');
    let root = trimmed
        .strip_suffix("/v1beta")
        .or_else(|| trimmed.strip_suffix("/v1"))
        .unwrap_or(trimmed);
    let model = target
        .model_id
        .strip_prefix("models/")
        .unwrap_or(&target.model_id);
    let url = if options.stream {
        format!("{root}/v1beta/models/{model}:streamGenerateContent?alt=sse")
    } else {
        format!("{root}/v1beta/models/{model}:generateContent")
    };

    let mut contents = Vec::new();
    for msg in messages {
        match msg.role {
            CanonicalRole::System => continue,
            CanonicalRole::User | CanonicalRole::Tool => {
                let mut parts = Vec::new();
                for block in &msg.blocks {
                    match block {
                        ContentBlock::Text(t) => parts.push(json!({ "text": t.text })),
                        ContentBlock::Image(img) if target.capabilities.vision_input => {
                            if let ImageSource::Base64(b) = &img.source {
                                parts.push(json!({
                                    "inlineData": {
                                        "mimeType": b.media_type,
                                        "data": b.data,
                                    }
                                }));
                            }
                        }
                        ContentBlock::ToolResult(tr) => {
                            parts.push(json!({
                                "functionResponse": {
                                    "name": tr.tool_call_id.as_str(),
                                    "response": {
                                        "content": tr.content,
                                        "isError": tr.is_error,
                                    }
                                }
                            }));
                        }
                        _ => {}
                    }
                }
                if !parts.is_empty() {
                    contents.push(json!({ "role": "user", "parts": parts }));
                }
            }
            CanonicalRole::Assistant => {
                let mut parts = Vec::new();
                for block in &msg.blocks {
                    match block {
                        ContentBlock::Opaque(ob)
                            if ob.api_kind == ApiKind::GeminiGenerateContent =>
                        {
                            parts.push(ob.raw_json.clone());
                        }
                        ContentBlock::Text(t) => parts.push(json!({ "text": t.text })),
                        ContentBlock::ToolCall(tc) => {
                            let args = if tc.arguments.is_object() {
                                tc.arguments.clone()
                            } else if let Some(s) = tc.arguments.as_str() {
                                serde_json::from_str(s).unwrap_or_else(|_| json!({}))
                            } else {
                                json!({})
                            };
                            parts.push(json!({
                                "functionCall": {
                                    "name": tc.name,
                                    "args": args,
                                }
                            }));
                        }
                        _ => {}
                    }
                }
                if !parts.is_empty() {
                    contents.push(json!({ "role": "model", "parts": parts }));
                }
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
        let decls: Vec<Value> = options
            .tools
            .iter()
            .filter_map(|t| {
                let (name, desc, params) = extract_function_tool(t)?;
                Some(json!({
                    "name": name,
                    "description": desc,
                    "parameters": params,
                }))
            })
            .collect();
        if !decls.is_empty() {
            body["tools"] = json!([{ "functionDeclarations": decls }]);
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
    if let Some(max_out) = gen_params.max_output_tokens {
        gen_cfg.insert("maxOutputTokens".to_owned(), json!(max_out));
    }
    if target.capabilities.supports_stop && !gen_params.stop_sequences.is_empty() {
        gen_cfg.insert("stopSequences".to_owned(), json!(gen_params.stop_sequences));
    }
    if !gen_cfg.is_empty() {
        body["generationConfig"] = Value::Object(gen_cfg);
    }

    CompiledProviderRequest {
        url,
        headers: Vec::new(),
        body,
        omitted_blocks: Vec::new(),
    }
}

/// Decodes one parsed Gemini `streamGenerateContent` JSON chunk.
pub fn decode_sse_json(target: &ProviderTarget, payload: &Value) -> Vec<NormalizedStreamEvent> {
    let mut events = Vec::new();
    if let Some(err) = payload.get("error") {
        let msg = err
            .get("message")
            .and_then(Value::as_str)
            .map_or_else(|| err.to_string(), str::to_owned);
        events.push(NormalizedStreamEvent::Error(msg));
        return events;
    }

    if let Some(candidates) = payload.get("candidates").and_then(Value::as_array) {
        let mut fc_index = 0usize;
        for cand in candidates {
            if let Some(parts) = cand.pointer("/content/parts").and_then(Value::as_array) {
                for part in parts {
                    let is_thought = part
                        .get("thought")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    if let Some(sig) = part.get("thoughtSignature").and_then(Value::as_str)
                        && !sig.is_empty()
                    {
                        events.push(NormalizedStreamEvent::OpaqueBlockComplete(
                            OpaqueBlock::new(
                                target.provider_id.clone(),
                                ApiKind::GeminiGenerateContent,
                                "thought_signature",
                                part.clone(),
                            ),
                        ));
                    }
                    if let Some(text) = part.get("text").and_then(Value::as_str)
                        && !text.is_empty()
                    {
                        if is_thought {
                            events.push(NormalizedStreamEvent::ReasoningDelta(text.to_owned()));
                        } else {
                            events.push(NormalizedStreamEvent::TextDelta(text.to_owned()));
                        }
                    }
                    if let Some(fc) = part.get("functionCall") {
                        let name = fc
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_owned();
                        let args = fc.get("args").cloned().unwrap_or_else(|| json!({}));
                        let id = format!("gemini-fc-{fc_index}-{name}");
                        events.push(NormalizedStreamEvent::ToolCallComplete {
                            index: fc_index,
                            id,
                            name,
                            arguments: args,
                        });
                        fc_index += 1;
                    }
                }
            }
            if let Some(reason) = cand.get("finishReason").and_then(Value::as_str) {
                let mapped = match reason {
                    "STOP" => FinishReason::Stop,
                    "MAX_TOKENS" => FinishReason::Length,
                    "SAFETY" | "RECITATION" => FinishReason::ContentFilter,
                    _ => FinishReason::Other,
                };
                events.push(NormalizedStreamEvent::Finish(mapped));
            }
        }
    }

    if let Some(usage) = payload.get("usageMetadata")
        && usage.is_object()
    {
        events.push(NormalizedStreamEvent::Usage(NormalizedUsage {
            input_tokens: usage
                .get("promptTokenCount")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            output_tokens: usage
                .get("candidatesTokenCount")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            cached_read_tokens: usage
                .get("cachedContentTokenCount")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            cache_write_tokens: 0,
            reasoning_tokens: usage
                .get("thoughtsTokenCount")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            raw_json: usage.clone(),
        }));
    }

    events
}
