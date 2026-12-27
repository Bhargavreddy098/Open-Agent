use super::super::*;
use super::target_for;
use openagent_protocol::MessageId;
use openagent_protocol::messages::{CanonicalRole, ContentBlock, TextBlock};
use std::collections::BTreeMap;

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
    assert_eq!(out.usage.input_tokens, Some(10));
    assert_eq!(out.usage.output_tokens, Some(4));
    let (micros, _) = transport::compute_cost_micros(
        &out.usage,
        out.served_pricing,
        &openagent_protocol::FreehandConfig::default(),
    );
    assert_eq!(micros, 60);
    Ok(())
}

#[test]
fn openai_chat_cached_tokens_not_double_billed() {
    let events = openai_chat::decode_sse_json(&serde_json::json!({
        "choices": [],
        "usage": {
            "prompt_tokens": 1000,
            "completion_tokens": 300,
            "prompt_tokens_details": { "cached_tokens": 400 },
            "completion_tokens_details": { "reasoning_tokens": 180 }
        }
    }));
    let usage = events.iter().find_map(|e| match e {
        NormalizedStreamEvent::Usage(u) => Some(u),
        _ => None,
    });
    assert!(usage.is_some());
    if let Some(u) = usage {
        assert_eq!(
            u.input_tokens,
            Some(600),
            "expected uncached input_tokens = 1000 - 400 = 600, got {:?}",
            u.input_tokens
        );
        assert_eq!(u.cached_read_tokens, Some(400));
        assert_eq!(u.output_tokens, Some(300));
        assert_eq!(u.reasoning_tokens, Some(180));
        assert_eq!(u.context_input_tokens(), 1000);
    }
}

#[test]
fn anthropic_merge_preserves_message_start_raw_json_keys() {
    let mut u = NormalizedUsage {
        input_tokens: Some(50),
        output_tokens: None,
        cached_read_tokens: Some(1200),
        cache_write_tokens: Some(300),
        reasoning_tokens: None,
        total_tokens_reported: None,
        raw_json: serde_json::json!({ "input_tokens": 50, "cache_read_input_tokens": 1200 }),
    };
    let delta = NormalizedUsage {
        input_tokens: None,
        output_tokens: Some(140),
        cached_read_tokens: None,
        cache_write_tokens: None,
        reasoning_tokens: None,
        total_tokens_reported: None,
        raw_json: serde_json::json!({ "output_tokens": 140 }),
    };
    u.merge_from(&delta);
    assert_eq!(
        u.raw_json.get("input_tokens"),
        Some(&serde_json::json!(50)),
        "merge_from wiped message_start raw_json keys: {}",
        u.raw_json
    );
    assert_eq!(
        u.raw_json.get("output_tokens"),
        Some(&serde_json::json!(140))
    );
    assert_eq!(u.context_input_tokens(), 1550);
    assert_eq!(u.output_tokens, Some(140));
}

#[test]
fn gemini_thoughts_added_to_billable_output_without_double_count() {
    let target = target_for(
        "prov-gm",
        ApiKind::GeminiGenerateContent,
        "https://generativelanguage.googleapis.com",
        "gemini-2.5-flash",
    );
    let events = gemini::decode_sse_json(
        &target,
        &serde_json::json!({
            "candidates": [{ "content": { "parts": [{ "text": "ok" }] }, "finishReason": "STOP" }],
            "usageMetadata": {
                "promptTokenCount": 500,
                "cachedContentTokenCount": 100,
                "candidatesTokenCount": 80,
                "thoughtsTokenCount": 120
            }
        }),
    );
    let usage = events.iter().find_map(|e| match e {
        NormalizedStreamEvent::Usage(u) => Some(u),
        _ => None,
    });
    assert!(usage.is_some());
    if let Some(u) = usage {
        assert_eq!(
            u.input_tokens,
            Some(400),
            "expected uncached prompt 500 - 100 = 400"
        );
        assert_eq!(
            u.output_tokens,
            Some(200),
            "expected billable output 80 + 120 = 200"
        );
        assert_eq!(u.reasoning_tokens, Some(120));
        assert_eq!(u.context_input_tokens(), 500);
    }
}

#[test]
fn usage_distinguishes_unknown_zero_cache_only_and_saturates_underflow() {
    let empty = NormalizedUsage::default();
    assert!(!empty.has_any_tokens());
    assert_eq!(empty.context_input_tokens(), 0);

    let cache_only = NormalizedUsage {
        input_tokens: Some(0),
        cached_read_tokens: Some(2_000),
        output_tokens: Some(0),
        ..Default::default()
    };
    assert!(cache_only.has_any_tokens());
    assert_eq!(cache_only.context_input_tokens(), 2_000);

    let bad_sub = openai_chat::decode_sse_json(&serde_json::json!({
        "choices": [],
        "usage": {
            "prompt_tokens": 100,
            "prompt_tokens_details": { "cached_tokens": 250 }
        }
    }));
    let u = bad_sub.iter().find_map(|e| match e {
        NormalizedStreamEvent::Usage(u) => Some(u),
        _ => None,
    });
    assert_eq!(u.and_then(|x| x.input_tokens), Some(0));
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

#[test]
fn convert_preserves_user_images_and_reasoning() {
    let msgs = vec![
        serde_json::json!({
            "role": "user",
            "content": [
                { "type": "text", "text": "" },
                { "type": "image_url", "image_url": { "url": "data:image/png;base64,iVBORw0=", "detail": "high" } }
            ]
        }),
        serde_json::json!({
            "role": "assistant",
            "reasoning_content": "step by step",
            "content": "answer"
        }),
    ];
    let canon = transport::openai_messages_to_canonical(&msgs);
    assert_eq!(canon.len(), 2);
    // E-03: empty user text dropped; image preserved.
    assert!(
        canon[0]
            .blocks
            .iter()
            .any(|b| matches!(b, ContentBlock::Image(_))),
        "expected user image preserved, got {:?}",
        canon[0].blocks
    );
    assert!(
        !canon[0]
            .blocks
            .iter()
            .any(|b| matches!(b, ContentBlock::Text(t) if t.text.is_empty())),
        "empty user text must be skipped (E-03): {:?}",
        canon[0].blocks
    );
    assert!(
        canon[1]
            .blocks
            .iter()
            .any(|b| matches!(b, ContentBlock::Reasoning(r) if r.text == "step by step")),
        "expected assistant reasoning preserved, got {:?}",
        canon[1].blocks
    );
}

#[test]
fn convert_preserves_malformed_tool_args_as_raw_arguments() {
    let msgs = vec![serde_json::json!({
        "role": "assistant",
        "tool_calls": [{
            "id": "call_bad",
            "type": "function",
            "function": { "name": "bash", "arguments": "{truncated" }
        }]
    })];
    let canon = transport::openai_messages_to_canonical(&msgs);
    assert_eq!(canon.len(), 1);
    let tc = canon[0].blocks.iter().find_map(|b| match b {
        ContentBlock::ToolCall(tc) => Some(tc),
        _ => None,
    });
    assert!(tc.is_some());
    if let Some(tc) = tc {
        assert_eq!(
            tc.raw_arguments.as_deref(),
            Some("{truncated"),
            "malformed arguments must be kept in raw_arguments, not coerced to {{}}: {tc:?}"
        );
        assert!(tc.arguments.is_null());
    }
}

#[test]
fn blocking_transport_eof_without_terminal_returns_err() -> Result<(), String> {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::AtomicBool;

    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| format!("bind: {e}"))?;
    let addr = listener
        .local_addr()
        .map_err(|e| format!("local_addr: {e}"))?;
    let server = std::thread::spawn(move || {
        if let Ok((mut s, _)) = listener.accept() {
            let mut buf = [0u8; 4096];
            let _ = s.read(&mut buf);
            let sse = "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"partial\"}}]}\n\n";
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{sse}",
                sse.len()
            );
            let _ = s.write_all(resp.as_bytes());
        }
    });
    let target = transport::ProviderFallbackTarget {
        target: target_for(
            "prov-eof",
            ApiKind::OpenAiChatCompletions,
            &format!("http://{addr}/v1"),
            "m1",
        ),
        api_key: Some("sk-test".to_owned()),
        pricing: None,
    };
    let gw_cfg = transport::GatewayExecutionConfig {
        provider_id: target.target.provider_id.clone(),
        api_kind: ApiKind::OpenAiChatCompletions,
        stream_stall_timeout_secs: 5,
        ..Default::default()
    };
    let cancel = AtomicBool::new(false);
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
    let _ = server.join();
    assert!(
        res.is_err(),
        "EOF without finish_reason or [DONE] must fail, got {res:?}"
    );
    Ok(())
}

#[test]
fn convert_multimodal_tool_result_emits_diagnostic_and_redacts_base64() {
    let msgs = vec![serde_json::json!({
        "role": "tool",
        "tool_call_id": "call_img",
        "name": "screenshot",
        "content": [
            { "type": "text", "text": "captured screen" },
            { "type": "image_url", "image_url": { "url": "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAA==" } }
        ]
    })];
    let res = transport::openai_messages_to_canonical_with_diagnostics(&msgs);
    assert_eq!(res.messages.len(), 1);
    assert!(
        res.diagnostics.iter().any(|d| matches!(
            d,
            transport::ConversionDiagnostic::UnsupportedMultimodalToolResult { .. }
        )),
        "expected UnsupportedMultimodalToolResult diagnostic, got {:?}",
        res.diagnostics
    );
    let tr = res.messages[0].blocks.iter().find_map(|b| match b {
        ContentBlock::ToolResult(t) => Some(t),
        _ => None,
    });
    assert!(tr.is_some());
    if let Some(tr) = tr {
        assert!(tr.content.contains("captured screen"), "{}", tr.content);
        assert!(
            tr.content.contains("omitted multimodal image payload"),
            "expected placeholder, got {}",
            tr.content
        );
        assert!(
            !tr.content.contains("iVBORw0KGgoAAAANSUhEUgAAAA=="),
            "raw base64 image payload must not leak into text: {}",
            tr.content
        );
    }
}

#[test]
fn gemini_discovery_follows_next_page_token_bounded() -> Result<(), String> {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| format!("bind: {e}"))?;
    let addr = listener
        .local_addr()
        .map_err(|e| format!("local_addr: {e}"))?;
    let server = std::thread::spawn(move || {
        // Page 1 returns a nextPageToken.
        if let Ok((mut s, _)) = listener.accept() {
            let mut buf = [0u8; 4096];
            let _ = s.read(&mut buf);
            let body = r#"{"models":[{"name":"models/gemini-2.5-flash","supportedGenerationMethods":["generateContent"]}],"nextPageToken":"page2"}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = s.write_all(resp.as_bytes());
        }
        // Page 2 confirms pageToken=page2 and finishes.
        if let Ok((mut s, _)) = listener.accept() {
            let mut buf = [0u8; 4096];
            let n = s.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]);
            assert!(req.contains("pageToken=page2"), "missing pageToken: {req}");
            let body = r#"{"models":[{"name":"models/gemini-2.5-pro","supportedGenerationMethods":["generateContent"]}]}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = s.write_all(resp.as_bytes());
        }
    });

    let models = discovery::discover_provider_models(
        "Gemini",
        &openagent_protocol::ProviderId::new("prov-gm"),
        &format!("http://{addr}"),
        ApiKind::GeminiGenerateContent,
        Some("gm-key"),
        openagent_protocol::AuthHeaderMode::GoogleApiKeyHeader,
    )?;
    let _ = server.join();
    let ids: Vec<&str> = models.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids, vec!["gemini-2.5-flash", "gemini-2.5-pro"]);
    Ok(())
}

#[test]
fn gateway_stream_retries_inline_error_pre_delta_when_retryable_hint() -> Result<(), String> {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::AtomicBool;

    let l1 = TcpListener::bind("127.0.0.1:0").map_err(|e| format!("bind l1: {e}"))?;
    let a1 = l1.local_addr().map_err(|e| format!("a1: {e}"))?;
    let s1 = std::thread::spawn(move || {
        if let Ok((mut s, _)) = l1.accept() {
            let mut buf = [0u8; 4096];
            let _ = s.read(&mut buf);
            let sse = "data: {\"error\":{\"message\":\"overloaded\",\"type\":\"overloaded_error\",\"code\":\"overloaded\"}}\n\n";
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{sse}",
                sse.len()
            );
            let _ = s.write_all(resp.as_bytes());
        }
    });
    let l2 = TcpListener::bind("127.0.0.1:0").map_err(|e| format!("bind l2: {e}"))?;
    let a2 = l2.local_addr().map_err(|e| format!("a2: {e}"))?;
    let s2 = std::thread::spawn(move || {
        if let Ok((mut s, _)) = l2.accept() {
            let mut buf = [0u8; 4096];
            let _ = s.read(&mut buf);
            let sse = "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":3,\"output_tokens\":0}}}\n\nevent: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\nevent: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"recovered\"}}\n\nevent: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":0}\n\nevent: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":1}}\n\nevent: message_stop\ndata: {\"type\":\"message_stop\"}\n\n";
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
            ApiKind::AnthropicMessages,
            &format!("http://{a1}"),
            "claude-sonnet-4-5",
        ),
        api_key: Some("sk-1".to_owned()),
        pricing: None,
    };
    let backup = transport::ProviderFallbackTarget {
        target: target_for(
            "prov-2",
            ApiKind::AnthropicMessages,
            &format!("http://{a2}"),
            "claude-sonnet-4-5",
        ),
        api_key: Some("sk-2".to_owned()),
        pricing: None,
    };
    let gw_cfg = transport::GatewayExecutionConfig {
        provider_id: primary.target.provider_id.clone(),
        api_kind: ApiKind::AnthropicMessages,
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
    assert_eq!(out.text, "recovered");
    assert_eq!(out.served_by.provider_id.as_str(), "prov-2");
    assert_eq!(out.fallback_notices.len(), 1);
    Ok(())
}

#[test]
fn gemini_single_part_thought_signature_preserved_in_output_blocks() -> Result<(), String> {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::AtomicBool;

    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| format!("bind: {e}"))?;
    let addr = listener
        .local_addr()
        .map_err(|e| format!("local_addr: {e}"))?;
    let server = std::thread::spawn(move || {
        if let Ok((mut s, _)) = listener.accept() {
            let mut buf = [0u8; 4096];
            let _ = s.read(&mut buf);
            let sse = "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"answer\",\"thoughtSignature\":\"sig_abc\"}]},\"finishReason\":\"STOP\"}]}\n\n";
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{sse}",
                sse.len()
            );
            let _ = s.write_all(resp.as_bytes());
        }
    });

    let target = transport::ProviderFallbackTarget {
        target: target_for(
            "prov-gm",
            ApiKind::GeminiGenerateContent,
            &format!("http://{addr}"),
            "gemini-2.5-pro",
        ),
        api_key: Some("gm-key".to_owned()),
        pricing: None,
    };
    let gw_cfg = transport::GatewayExecutionConfig {
        provider_id: target.target.provider_id.clone(),
        api_kind: ApiKind::GeminiGenerateContent,
        stream_stall_timeout_secs: 5,
        ..Default::default()
    };
    let cancel = AtomicBool::new(false);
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
        0,
        None,
        &cancel,
        |_| {},
    )?;
    let _ = server.join();
    assert_eq!(out.text, "answer");
    assert_eq!(
        out.execution_eligibility,
        decoder::ToolExecutionEligibility::Eligible
    );
    let has_sig = out.output_blocks.iter().any(|b| match b {
        accumulate::OutputBlock::Text {
            text,
            thought_signature,
        } => text == "answer" && thought_signature.as_deref() == Some("sig_abc"),
        _ => false,
    });
    assert!(
        has_sig,
        "expected Text output block with thoughtSignature sig_abc, got {:?}",
        out.output_blocks
    );
    Ok(())
}
