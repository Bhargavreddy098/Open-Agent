//! Golden compile, SSE decode, continuation, streaming, fallback, and
//! cross-provider omission tests for all 4 concrete gateway adapters.

use super::*;
use openagent_protocol::messages::{
    CanonicalRole, ContentBlock, OpaqueBlock, TextBlock, ToolCallBlock, ToolResultBlock,
};
use openagent_protocol::{MessageId, ToolCallId};
use serde_json::json;
use std::collections::BTreeMap;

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
            extra: BTreeMap::default(),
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
                    extra: BTreeMap::default(),
                }),
            ],
            extra: BTreeMap::default(),
        },
        CanonicalMessage {
            id: MessageId::new("m3"),
            role: CanonicalRole::Tool,
            blocks: vec![ContentBlock::ToolResult(ToolResultBlock {
                tool_call_id: ToolCallId::new("call_1"),
                content: "Cargo.toml".to_owned(),
                is_error: false,
                cache_control: None,
                extra: BTreeMap::default(),
            })],
            extra: BTreeMap::default(),
        },
    ]
}

#[test]
fn anthropic_preserves_signed_thinking_and_omits_on_openai_switch() -> Result<(), String> {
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

    let compiled_ant = ProviderAdapter::for_api_kind(ant.api_kind).compile(&ant, &stored, &opts)?;
    assert_eq!(compiled_ant.url, "https://api.anthropic.com/v1/messages");
    assert_eq!(compiled_ant.omitted_blocks, Vec::<OmittedBlock>::new());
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
    let compiled_oa = ProviderAdapter::for_api_kind(oa.api_kind).compile(&oa, &stored, &opts)?;
    assert_eq!(
        compiled_oa.url,
        "https://api.openai.com/v1/chat/completions"
    );
    assert_eq!(compiled_oa.omitted_blocks.len(), 1);
    assert_eq!(stored[1].blocks.len(), 2);
    Ok(())
}

#[test]
fn responses_adapter_preserves_previous_response_id_and_reasoning_item() -> Result<(), String> {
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
        extra: BTreeMap::default(),
    }];
    let opts = CompileOptions {
        system_prompt: "System".to_owned(),
        stream: true,
        stream_reasoning: true,
        reasoning_effort: Some(EffortLevel::High),
        continuation: Some(cont),
        ..Default::default()
    };
    let req = ProviderAdapter::for_api_kind(target.api_kind).compile(&target, &stored, &opts)?;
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
    Ok(())
}

#[test]
fn gemini_adapter_encodes_without_query_key_and_decodes_thought_signature() -> Result<(), String> {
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
        extra: BTreeMap::default(),
    }];
    let req = ProviderAdapter::GeminiGenerateContent.compile(
        &target,
        &stored,
        &CompileOptions {
            stream: true,
            ..Default::default()
        },
    )?;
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
    Ok(())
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

#[test]
fn gateway_stream_strips_stream_options_and_falls_back_pre_delta() -> Result<(), String> {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::AtomicBool;

    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| format!("bind: {e}"))?;
    let addr = listener
        .local_addr()
        .map_err(|e| format!("local_addr: {e}"))?;
    let server = std::thread::spawn(move || {
        // Request 1: reject stream_options with HTTP 400.
        if let Ok((mut s, _)) = listener.accept() {
            let mut buf = [0u8; 4096];
            let _ = s.read(&mut buf);
            let body = r#"{"error":{"message":"unknown parameter stream_options"}}"#;
            let resp = format!(
                "HTTP/1.1 400 Bad Request\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = s.write_all(resp.as_bytes());
        }
        // Request 2: succeed with multi-byte UTF-8 streamed content + usage.
        if let Ok((mut s, _)) = listener.accept() {
            let mut buf = [0u8; 4096];
            let n = s.read(&mut buf).unwrap_or(0);
            let req_text = String::from_utf8_lossy(&buf[..n]);
            assert!(
                !req_text.contains("stream_options"),
                "retry must omit stream_options: {req_text}"
            );
            let sse = "data: {\"choices\":[{\"delta\":{\"content\":\"Hello — 🚀\"}}]}\n\ndata: {\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":4}}\n\ndata: [DONE]\n\n";
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{sse}",
                sse.len()
            );
            let _ = s.write_all(resp.as_bytes());
        }
    });

    let target = transport::ProviderFallbackTarget {
        target: target_for(
            "prov-local",
            ApiKind::OpenAiChatCompletions,
            &format!("http://{addr}/v1"),
            "test-model",
        ),
        api_key: Some("sk-test".to_owned()),
        pricing: Some(openagent_protocol::ModelPricingMeta {
            input_usd_micros_per_million: 2_000_000,
            cached_input_usd_micros_per_million: None,
            cache_write_usd_micros_per_million: None,
            output_usd_micros_per_million: 10_000_000,
        }),
    };
    let gw_cfg = transport::GatewayExecutionConfig {
        provider_id: target.target.provider_id.clone(),
        api_kind: ApiKind::OpenAiChatCompletions,
        stream_stall_timeout_secs: 5,
        ..Default::default()
    };
    let cancel = AtomicBool::new(false);
    let mut deltas = String::new();
    let out = transport::execute_gateway_stream(
        target,
        &[],
        &[CanonicalMessage {
            id: MessageId::new("u1"),
            role: CanonicalRole::User,
            blocks: vec![ContentBlock::Text(TextBlock::new("Hi"))],
            extra: BTreeMap::default(),
        }],
        "sys",
        &[],
        &gw_cfg,
        1,
        None,
        &cancel,
        |ev| {
            if let NormalizedStreamEvent::TextDelta(t) = ev {
                deltas.push_str(t);
            }
        },
    )?;
    let _ = server.join();
    assert_eq!(out.text, "Hello — 🚀");
    assert_eq!(deltas, "Hello — 🚀");
    assert_eq!(out.usage.input_tokens, 10);
    assert_eq!(out.usage.output_tokens, 4);
    let (micros, _) = transport::compute_cost_micros(
        &out.usage,
        out.served_pricing,
        &openagent_protocol::FreehandConfig::default(),
    );
    assert_eq!(micros, 60);
    Ok(())
}

#[test]
fn gateway_stream_aborts_on_stall_timeout() -> Result<(), String> {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::AtomicBool;
    use std::time::{Duration, Instant};

    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| format!("bind: {e}"))?;
    let addr = listener
        .local_addr()
        .map_err(|e| format!("local_addr: {e}"))?;
    let server = std::thread::spawn(move || {
        if let Ok((mut s, _)) = listener.accept() {
            let mut buf = [0u8; 4096];
            let _ = s.read(&mut buf);
            let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: 4096\r\nConnection: close\r\n\r\ndata: {\"choices\":[{\"delta\":{\"content\":\"part\"}}]}\n\n";
            let _ = s.write_all(head.as_bytes());
            let _ = s.flush();
            std::thread::sleep(Duration::from_millis(2_500));
        }
    });

    let target = transport::ProviderFallbackTarget {
        target: target_for(
            "prov-stall",
            ApiKind::OpenAiChatCompletions,
            &format!("http://{addr}/v1"),
            "stall-model",
        ),
        api_key: Some("sk-test".to_owned()),
        pricing: None,
    };
    let gw_cfg = transport::GatewayExecutionConfig {
        provider_id: target.target.provider_id.clone(),
        api_kind: ApiKind::OpenAiChatCompletions,
        stream_stall_timeout_secs: 1,
        ..Default::default()
    };
    let cancel = AtomicBool::new(false);
    let started = Instant::now();
    let res = transport::execute_gateway_stream(
        target,
        &[],
        &[CanonicalMessage {
            id: MessageId::new("u1"),
            role: CanonicalRole::User,
            blocks: vec![ContentBlock::Text(TextBlock::new("Hi"))],
            extra: BTreeMap::default(),
        }],
        "sys",
        &[],
        &gw_cfg,
        0,
        None,
        &cancel,
        |_| {},
    );
    let elapsed = started.elapsed();
    let _ = server.join();
    let err = res.err().unwrap_or_default();
    assert!(err.contains("stalled"), "{err}");
    assert!(elapsed < Duration::from_millis(2_200), "took {elapsed:?}");
    Ok(())
}

#[test]
fn gateway_stream_falls_back_to_secondary_on_503() -> Result<(), String> {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::AtomicBool;

    let l1 = TcpListener::bind("127.0.0.1:0").map_err(|e| format!("bind l1: {e}"))?;
    let a1 = l1.local_addr().map_err(|e| format!("a1: {e}"))?;
    let s1 = std::thread::spawn(move || {
        if let Ok((mut s, _)) = l1.accept() {
            let mut buf = [0u8; 4096];
            let _ = s.read(&mut buf);
            let _ = s.write_all(
                b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 2\r\nConnection: close\r\n\r\nno",
            );
        }
    });
    let l2 = TcpListener::bind("127.0.0.1:0").map_err(|e| format!("bind l2: {e}"))?;
    let a2 = l2.local_addr().map_err(|e| format!("a2: {e}"))?;
    let s2 = std::thread::spawn(move || {
        if let Ok((mut s, _)) = l2.accept() {
            let mut buf = [0u8; 4096];
            let _ = s.read(&mut buf);
            let sse = "data: {\"choices\":[{\"delta\":{\"content\":\"from-backup\"}}]}\n\ndata: [DONE]\n\n";
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{sse}",
                sse.len()
            );
            let _ = s.write_all(resp.as_bytes());
        }
    });

    let primary = transport::ProviderFallbackTarget {
        target: target_for(
            "prov-1",
            ApiKind::OpenAiChatCompletions,
            &format!("http://{a1}/v1"),
            "m1",
        ),
        api_key: Some("sk-1".to_owned()),
        pricing: None,
    };
    let backup = transport::ProviderFallbackTarget {
        target: target_for(
            "prov-2",
            ApiKind::OpenAiChatCompletions,
            &format!("http://{a2}/v1"),
            "m2",
        ),
        api_key: Some("sk-2".to_owned()),
        pricing: None,
    };
    let gw_cfg = transport::GatewayExecutionConfig {
        provider_id: primary.target.provider_id.clone(),
        api_kind: ApiKind::OpenAiChatCompletions,
        stream_stall_timeout_secs: 5,
        ..Default::default()
    };
    let cancel = AtomicBool::new(false);
    let out = transport::execute_gateway_stream(
        primary,
        &[backup],
        &[CanonicalMessage {
            id: MessageId::new("u1"),
            role: CanonicalRole::User,
            blocks: vec![ContentBlock::Text(TextBlock::new("Hi"))],
            extra: BTreeMap::default(),
        }],
        "sys",
        &[],
        &gw_cfg,
        0,
        None,
        &cancel,
        |_| {},
    )?;
    let _ = s1.join();
    let _ = s2.join();
    assert_eq!(out.text, "from-backup");
    assert_eq!(out.served_by.provider_id.as_str(), "prov-2");
    assert_eq!(out.fallback_notices.len(), 1);
    Ok(())
}
