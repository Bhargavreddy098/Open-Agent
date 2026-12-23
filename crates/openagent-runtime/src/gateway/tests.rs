//! Golden compile, SSE decode, continuation, and cross-provider omission tests
//! for all 4 concrete gateway adapters.

use super::*;
use openagent_protocol::messages::{
    CanonicalRole, ContentBlock, OpaqueBlock, TextBlock, ToolCallBlock, ToolResultBlock,
};
use openagent_protocol::{MessageId, ToolCallId};
use serde_json::json;

fn target_for(provider_id: &str, api_kind: ApiKind, base_url: &str, model: &str) -> ProviderTarget {
    ProviderTarget {
        provider_id: ProviderId::new(provider_id),
        api_kind,
        base_url: base_url.to_owned(),
        auth_mode: match api_kind {
            ApiKind::AnthropicMessages => AuthHeaderMode::ApiKeyHeader,
            ApiKind::GeminiGenerateContent => AuthHeaderMode::GoogleApiKeyHeader,
            _ => AuthHeaderMode::Bearer,
        },
        provider_preset: None,
        model_id: model.to_owned(),
        capabilities: ModelCapabilities::conservative_for(api_kind, model),
    }
}

fn sample_anthropic_conversation(pid: &str) -> Vec<CanonicalMessage> {
    let thinking = OpaqueBlock::new(
        pid,
        ApiKind::AnthropicMessages,
        "thinking",
        json!({
            "type": "thinking",
            "thinking": "Let me inspect Cargo.toml",
            "signature": "sig_opaque_abc123"
        }),
    );
    vec![
        CanonicalMessage {
            id: MessageId::new("m1"),
            role: CanonicalRole::User,
            blocks: vec![ContentBlock::Text(TextBlock::new("Check workspace"))],
            extra: Default::default(),
        },
        CanonicalMessage {
            id: MessageId::new("m2"),
            role: CanonicalRole::Assistant,
            blocks: vec![
                ContentBlock::Opaque(thinking),
                ContentBlock::ToolCall(ToolCallBlock {
                    id: ToolCallId::new("call_1"),
                    name: "bash".to_owned(),
                    arguments: json!({ "command": "ls" }),
                    cache_control: None,
                    extra: Default::default(),
                }),
            ],
            extra: Default::default(),
        },
        CanonicalMessage {
            id: MessageId::new("m3"),
            role: CanonicalRole::Tool,
            blocks: vec![ContentBlock::ToolResult(ToolResultBlock {
                tool_call_id: ToolCallId::new("call_1"),
                content: "Cargo.toml".to_owned(),
                is_error: false,
                cache_control: None,
                extra: Default::default(),
            })],
            extra: Default::default(),
        },
    ]
}

#[test]
fn anthropic_preserves_signed_thinking_and_omits_on_openai_switch() {
    let stored = sample_anthropic_conversation("prov-ant");
    let ant = target_for(
        "prov-ant",
        ApiKind::AnthropicMessages,
        "https://api.anthropic.com",
        "claude-sonnet-4-20250514",
    );
    let opts = CompileOptions {
        system_prompt: "You are openagent.".to_owned(),
        stream: true,
        stream_reasoning: true,
        reasoning_effort: Some(EffortLevel::Medium),
        ..Default::default()
    };

    let compiled_ant = ProviderAdapter::for_api_kind(ant.api_kind)
        .compile(&ant, &stored, &opts)
        .expect("anthropic compile");
    assert_eq!(compiled_ant.url, "https://api.anthropic.com/v1/messages");
    assert!(compiled_ant.omitted_blocks.is_empty());
    assert_eq!(
        compiled_ant.body["messages"][1]["content"][0]["signature"],
        "sig_opaque_abc123"
    );
    assert_eq!(compiled_ant.headers[0].0, "anthropic-version");

    // Switching to OpenAI omits the Anthropic opaque block cleanly while leaving `stored` untouched.
    let oa = target_for(
        "prov-oa",
        ApiKind::OpenAiChatCompletions,
        "https://api.openai.com/v1",
        "gpt-4o",
    );
    let compiled_oa = ProviderAdapter::for_api_kind(oa.api_kind)
        .compile(&oa, &stored, &opts)
        .expect("openai compile");
    assert_eq!(
        compiled_oa.url,
        "https://api.openai.com/v1/chat/completions"
    );
    assert_eq!(compiled_oa.omitted_blocks.len(), 1);
    assert_eq!(stored[1].blocks.len(), 2);
}

#[test]
fn responses_adapter_preserves_previous_response_id_and_reasoning_item() {
    let target = target_for(
        "prov-oa",
        ApiKind::OpenAiResponses,
        "https://api.openai.com/v1",
        "o3-mini",
    );
    let mut cont = ContinuationState::new(
        "run-1",
        target.provider_id.clone(),
        ApiKind::OpenAiResponses,
    );
    cont.response_ids.push("resp_prev_99".to_owned());
    let stored = vec![CanonicalMessage {
        id: MessageId::new("m1"),
        role: CanonicalRole::User,
        blocks: vec![ContentBlock::Text(TextBlock::new("Continue"))],
        extra: Default::default(),
    }];
    let opts = CompileOptions {
        system_prompt: "System".to_owned(),
        stream: true,
        stream_reasoning: true,
        reasoning_effort: Some(EffortLevel::High),
        continuation: Some(cont),
        ..Default::default()
    };
    let req = ProviderAdapter::for_api_kind(target.api_kind)
        .compile(&target, &stored, &opts)
        .expect("responses compile");
    assert_eq!(req.url, "https://api.openai.com/v1/responses");
    assert_eq!(req.body["previous_response_id"], "resp_prev_99");
    assert_eq!(req.body["reasoning"]["effort"], "high");

    let events = ProviderAdapter::OpenAiResponses.decode_sse_frame(
        &target,
        Some("response.completed"),
        &json!({
            "type": "response.completed",
            "response": {
                "id": "resp_next_100",
                "usage": {
                    "input_tokens": 120,
                    "output_tokens": 45,
                    "input_tokens_details": { "cached_tokens": 20 },
                    "output_tokens_details": { "reasoning_tokens": 15 }
                }
            }
        })
        .to_string(),
    );
    assert!(events.iter().any(|e| matches!(
        e,
        NormalizedStreamEvent::ContinuationUpdate { response_id } if response_id == "resp_next_100"
    )));
    assert!(events.iter().any(|e| matches!(
        e,
        NormalizedStreamEvent::Usage(u) if u.cached_read_tokens == 20 && u.reasoning_tokens == 15
    )));
}

#[test]
fn gemini_adapter_encodes_without_query_key_and_decodes_thought_signature() {
    let target = target_for(
        "prov-gm",
        ApiKind::GeminiGenerateContent,
        "https://generativelanguage.googleapis.com",
        "gemini-2.5-flash",
    );
    let stored = vec![CanonicalMessage {
        id: MessageId::new("m1"),
        role: CanonicalRole::User,
        blocks: vec![ContentBlock::Text(TextBlock::new("Hello Gemini"))],
        extra: Default::default(),
    }];
    let req = ProviderAdapter::GeminiGenerateContent
        .compile(
            &target,
            &stored,
            &CompileOptions {
                stream: true,
                ..Default::default()
            },
        )
        .expect("gemini compile");
    assert_eq!(
        req.url,
        "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.5-flash:streamGenerateContent?alt=sse"
    );
    assert!(!req.url.contains("key="));

    let events = ProviderAdapter::GeminiGenerateContent.decode_sse_frame(
        &target,
        None,
        &json!({
            "candidates": [{
                "content": {
                    "parts": [{
                        "text": "Thinking...",
                        "thought": true,
                        "thoughtSignature": "gem_sig_42"
                    }]
                },
                "finishReason": "STOP"
            }],
            "usageMetadata": {
                "promptTokenCount": 50,
                "candidatesTokenCount": 12,
                "cachedContentTokenCount": 10,
                "thoughtsTokenCount": 8
            }
        })
        .to_string(),
    );
    assert!(events.iter().any(|e| matches!(
        e,
        NormalizedStreamEvent::OpaqueBlockComplete(ob) if ob.block_type == "thought_signature"
    )));
    assert!(events.iter().any(|e| matches!(
        e,
        NormalizedStreamEvent::Usage(u) if u.cached_read_tokens == 10 && u.reasoning_tokens == 8
    )));
}

#[test]
fn adapter_rejects_mismatched_continuation_state() {
    let target = target_for(
        "prov-oa",
        ApiKind::OpenAiResponses,
        "https://api.openai.com/v1",
        "gpt-4o",
    );
    let mut wrong_cont = ContinuationState::new("run-1", "prov-other", ApiKind::OpenAiResponses);
    wrong_cont.response_ids.push("resp_1".to_owned());
    let res = ProviderAdapter::OpenAiResponses.compile(
        &target,
        &[],
        &CompileOptions {
            continuation: Some(wrong_cont),
            ..Default::default()
        },
    );
    assert!(res.is_err());
}
