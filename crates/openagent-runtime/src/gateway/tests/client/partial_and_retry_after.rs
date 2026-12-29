//! Behavioral tests for Phase 4 Task 4.5.2: `max_extension_events` errors,
//! `PartialStreamSnapshot` preservation on `stream()` and `complete()`,
//! `Retry-After` capture before body drain, `TimeoutStage::Overall`
//! non-retryability, and single `CompletionResult.outcome.execution_eligibility`
//! ownership.

use crate::gateway::anthropic::AnthropicStreamDecoder;
use crate::gateway::client::{
    CancelToken, CompletionResult, Credential, DeadlineConfig, DecodeMode, DecodedCompletion,
    GatewayCallFailure, GatewayClient, GatewayError, GatewayEvent, GatewayLimits, GatewayRequest,
    GatewayRuntime,
};
use crate::gateway::decoder::{ToolBlockReason, ToolExecutionEligibility};
use crate::gateway::limits::{DecodeError, DecoderLimits};
use crate::gateway::openai_responses::ResponsesStreamDecoder;
use crate::gateway::tests::mock_http::{MockBehavior, MockServer};
use crate::gateway::{CompiledProviderRequest, NormalizedStreamEvent, ProviderTarget};
use openagent_protocol::messages::ApiKind;
use openagent_protocol::{AuthHeaderMode, ModelCapabilities, ProviderId, ProviderSourceKind};
use reqwest::StatusCode;
use serde_json::json;
use std::io::Write;
use std::net::TcpListener;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

fn target_for(api_kind: ApiKind, base_url: &str, model_id: &str) -> ProviderTarget {
    ProviderTarget {
        provider_id: ProviderId::new("prov-test"),
        api_kind,
        base_url: base_url.to_owned(),
        auth_mode: AuthHeaderMode::None,
        provider_preset: None,
        model_id: model_id.to_owned(),
        capabilities: ModelCapabilities::conservative_for(api_kind, model_id),
    }
}

fn request_for(
    api_kind: ApiKind,
    base_url: &str,
    model_id: &str,
    path: &str,
    mode: DecodeMode,
) -> GatewayRequest {
    let target = target_for(api_kind, base_url, model_id);
    GatewayRequest {
        source_kind: ProviderSourceKind::SelfHostedGateway,
        target,
        compiled: CompiledProviderRequest {
            url: format!("{base_url}{path}"),
            headers: Vec::new(),
            body: json!({
                "model": model_id,
                "stream": matches!(mode, DecodeMode::Stream),
                "messages": [{ "role": "user", "content": "hi" }],
            }),
            omitted_blocks: Vec::new(),
            tool_result_representations: Vec::new(),
            aliases: Arc::default(),
            connection_id: None,
        },
        credential: Credential::None,
        mode,
        deadlines: DeadlineConfig::default(),
        retain_raw_body: false,
    }
}

fn make_client(
    limits: GatewayLimits,
) -> Result<(Arc<GatewayRuntime>, Arc<GatewayClient>), GatewayError> {
    let rt = GatewayRuntime::new()?;
    let client = GatewayClient::new(Arc::clone(&rt), limits);
    Ok((rt, client))
}

#[test]
fn anthropic_and_responses_return_limit_exceeded_on_max_extension_events()
-> Result<(), Box<dyn std::error::Error>> {
    let max_ext = 3usize;
    let limits = DecoderLimits {
        max_extension_events: max_ext,
        ..DecoderLimits::default()
    };

    let mut anthropic = AnthropicStreamDecoder::new(
        target_for(
            ApiKind::AnthropicMessages,
            "http://127.0.0.1:8080",
            "claude-test",
        ),
        limits.clone(),
    );
    for i in 0..max_ext {
        let ev_name = format!("vendor.custom_{i}");
        let body = format!(r#"{{"type":"{ev_name}"}}"#);
        let events = anthropic.push_frame(Some(&ev_name), &body)?;
        assert_eq!(
            events,
            vec![NormalizedStreamEvent::ExtensionEvent { name: ev_name }]
        );
    }
    let overflow_anthropic =
        anthropic.push_frame(Some("vendor.overflow"), r#"{"type":"vendor.overflow"}"#);
    assert_eq!(
        overflow_anthropic,
        Err(DecodeError::LimitExceeded {
            limit: "max_extension_events",
            max: max_ext,
        })
    );

    let mut responses = ResponsesStreamDecoder::new(
        target_for(
            ApiKind::OpenAiResponses,
            "http://127.0.0.1:8080",
            "gpt-test",
        ),
        limits,
    );
    for i in 0..max_ext {
        let ev_name = format!("response.vendor_custom_{i}");
        let body = format!(r#"{{"type":"{ev_name}"}}"#);
        let events = responses.push_frame(Some(&ev_name), &body)?;
        assert_eq!(
            events,
            vec![NormalizedStreamEvent::ExtensionEvent { name: ev_name }]
        );
    }
    let overflow_responses = responses.push_frame(
        Some("response.vendor_overflow"),
        r#"{"type":"response.vendor_overflow"}"#,
    );
    assert_eq!(
        overflow_responses,
        Err(DecodeError::LimitExceeded {
            limit: "max_extension_events",
            max: max_ext,
        })
    );
    Ok(())
}

#[test]
fn stream_and_complete_inline_error_preserve_partial_snapshot()
-> Result<(), Box<dyn std::error::Error>> {
    let stream_frames = vec![
        format!(
            "event: message_start\ndata: {}\n\n",
            json!({
                "type": "message_start",
                "message": {
                    "id": "msg_stream_partial",
                    "usage": { "input_tokens": 11, "output_tokens": 0 }
                }
            })
        )
        .into_bytes(),
        format!(
            "event: content_block_start\ndata: {}\n\n",
            json!({
                "type": "content_block_start",
                "index": 0,
                "content_block": { "type": "thinking", "thinking": "" }
            })
        )
        .into_bytes(),
        format!(
            "event: content_block_delta\ndata: {}\n\n",
            json!({
                "type": "content_block_delta",
                "index": 0,
                "delta": { "type": "thinking_delta", "thinking": "step-one " }
            })
        )
        .into_bytes(),
        format!(
            "event: content_block_stop\ndata: {}\n\n",
            json!({ "type": "content_block_stop", "index": 0 })
        )
        .into_bytes(),
        format!(
            "event: content_block_start\ndata: {}\n\n",
            json!({
                "type": "content_block_start",
                "index": 1,
                "content_block": { "type": "text", "text": "" }
            })
        )
        .into_bytes(),
        format!(
            "event: content_block_delta\ndata: {}\n\n",
            json!({
                "type": "content_block_delta",
                "index": 1,
                "delta": { "type": "text_delta", "text": "hello partial" }
            })
        )
        .into_bytes(),
        format!(
            "event: message_delta\ndata: {}\n\n",
            json!({
                "type": "message_delta",
                "delta": {},
                "usage": { "output_tokens": 7 }
            })
        )
        .into_bytes(),
        format!(
            "event: error\ndata: {}\n\n",
            json!({
                "type": "error",
                "error": { "type": "overloaded_error", "message": "upstream overloaded" }
            })
        )
        .into_bytes(),
    ];
    let expected_stream_bytes: u64 = stream_frames.iter().map(|f| f.len() as u64).sum();

    let complete_body = json!({
        "id": "msg_complete_partial",
        "type": "message",
        "content": [
            { "type": "thinking", "thinking": "complete-think" },
            { "type": "text", "text": "complete-partial" }
        ],
        "usage": { "input_tokens": 13, "output_tokens": 5 },
        "error": { "type": "overloaded_error", "message": "complete overloaded" }
    })
    .to_string()
    .into_bytes();
    let expected_complete_bytes = complete_body.len() as u64;

    let mock = MockServer::start(vec![
        MockBehavior::SseFrames {
            frames: stream_frames,
            frame_delay: Duration::ZERO,
            close_after: true,
        },
        MockBehavior::Response {
            status: 200,
            headers: vec![("content-type".to_owned(), "application/json".to_owned())],
            body: complete_body,
        },
    ])?;
    let (rt, client) = make_client(GatewayLimits::default())?;
    let cancel = CancelToken::new();

    let mut saw_text = String::new();
    let stream_res = client.stream_with_partial(
        request_for(
            ApiKind::AnthropicMessages,
            &mock.base_url(),
            "claude-test",
            "/v1/messages",
            DecodeMode::Stream,
        ),
        &cancel,
        std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        |ev| {
            if let GatewayEvent::Provider(NormalizedStreamEvent::TextDelta(t)) = ev {
                saw_text.push_str(t);
            }
        },
    );
    assert_eq!(saw_text, "hello partial");
    let stream_fail: GatewayCallFailure = match stream_res {
        Err(fail) => fail,
        Ok(ok) => return Err(format!("expected stream inline error, got {ok:?}").into()),
    };
    assert!(matches!(stream_fail.error, GatewayError::Inline { .. }));
    assert_eq!(stream_fail.partial.text, "hello partial");
    assert_eq!(stream_fail.partial.reasoning, "step-one ");
    assert_eq!(stream_fail.partial.usage.input_tokens, Some(11));
    assert_eq!(stream_fail.partial.usage.output_tokens, Some(7));
    assert_eq!(
        stream_fail.partial.response_id.as_deref(),
        Some("msg_stream_partial")
    );
    assert_eq!(stream_fail.partial.bytes_received, expected_stream_bytes);
    assert!(stream_fail.partial.replay_unsafe_boundary_crossed);
    assert_eq!(
        stream_fail.partial.execution_eligibility,
        ToolExecutionEligibility::Blocked(ToolBlockReason::ProviderError)
    );

    let complete_res = client.complete_with_partial(
        request_for(
            ApiKind::AnthropicMessages,
            &mock.base_url(),
            "claude-test",
            "/v1/messages",
            DecodeMode::Complete,
        ),
        &cancel,
        std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
    );
    let complete_fail: GatewayCallFailure = match complete_res {
        Err(fail) => fail,
        Ok(ok) => return Err(format!("expected complete inline error, got {ok:?}").into()),
    };
    assert!(matches!(complete_fail.error, GatewayError::Inline { .. }));
    assert_eq!(complete_fail.partial.text, "complete-partial");
    assert_eq!(complete_fail.partial.reasoning, "complete-think");
    assert_eq!(complete_fail.partial.usage.input_tokens, Some(13));
    assert_eq!(complete_fail.partial.usage.output_tokens, Some(5));
    assert_eq!(
        complete_fail.partial.response_id.as_deref(),
        Some("msg_complete_partial")
    );
    assert_eq!(
        complete_fail.partial.bytes_received,
        expected_complete_bytes
    );
    assert!(complete_fail.partial.replay_unsafe_boundary_crossed);
    assert_eq!(
        complete_fail.partial.execution_eligibility,
        ToolExecutionEligibility::Blocked(ToolBlockReason::ProviderError)
    );

    assert!(rt.shutdown(Duration::from_secs(5)));
    Ok(())
}

#[test]
fn status_error_captures_retry_after_header_before_draining_body()
-> Result<(), Box<dyn std::error::Error>> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let addr = listener.local_addr()?;
    let server = thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut req_buf = [0u8; 4096];
            let _ = std::io::Read::read(&mut stream, &mut req_buf);
            let _ = stream.write_all(
                b"HTTP/1.1 429 Too Many Requests\r\nRetry-After: 7\r\nContent-Type: text/plain\r\nContent-Length: 2048\r\nConnection: close\r\n\r\n",
            );
            let _ = stream.flush();
            thread::sleep(Duration::from_millis(250));
        }
    });

    let limits = GatewayLimits {
        idle_timeout: Duration::from_millis(120),
        ..GatewayLimits::default()
    };
    let (rt, client) = make_client(limits)?;
    let res = client.complete(
        request_for(
            ApiKind::OpenAiChatCompletions,
            &format!("http://{addr}"),
            "gpt-test",
            "/chat/completions",
            DecodeMode::Complete,
        ),
        &CancelToken::new(),
    );
    match res {
        Err(GatewayError::Status {
            code,
            retry_after_raw,
            ..
        }) => {
            assert_eq!(code, StatusCode::TOO_MANY_REQUESTS);
            assert_eq!(retry_after_raw.as_deref(), Some("7"));
        }
        other => {
            return Err(format!("expected Status(429) with Retry-After, got {other:?}").into());
        }
    }
    let _ = server.join();
    assert!(rt.shutdown(Duration::from_secs(5)));
    Ok(())
}

#[test]
fn retry_after_header_rejects_conflicting_and_non_ascii_duplicates()
-> Result<(), Box<dyn std::error::Error>> {
    use crate::gateway::client::error::extract_retry_after_raw;
    use reqwest::header::{HeaderMap, HeaderValue, RETRY_AFTER};

    let mut single = HeaderMap::new();
    single.append(RETRY_AFTER, HeaderValue::from_static(" 12 "));
    assert_eq!(extract_retry_after_raw(&single).as_deref(), Some("12"));

    let mut identical = HeaderMap::new();
    identical.append(RETRY_AFTER, HeaderValue::from_static("7"));
    identical.append(RETRY_AFTER, HeaderValue::from_static(" 7 "));
    assert_eq!(extract_retry_after_raw(&identical).as_deref(), Some("7"));

    let mut conflicting = HeaderMap::new();
    conflicting.append(RETRY_AFTER, HeaderValue::from_static("7"));
    conflicting.append(RETRY_AFTER, HeaderValue::from_static("9"));
    assert_eq!(extract_retry_after_raw(&conflicting), None);

    let mut non_ascii = HeaderMap::new();
    non_ascii.append(RETRY_AFTER, HeaderValue::from_bytes(b"7\x80")?);
    assert_eq!(extract_retry_after_raw(&non_ascii), None);

    assert_eq!(extract_retry_after_raw(&HeaderMap::new()), None);
    Ok(())
}

#[test]
fn completion_result_has_single_execution_eligibility_source()
-> Result<(), Box<dyn std::error::Error>> {
    let body = json!({
        "id": "chatcmpl-single-elig",
        "choices": [{
            "index": 0,
            "message": { "role": "assistant", "content": "ok" },
            "finish_reason": "stop"
        }]
    })
    .to_string()
    .into_bytes();
    let mock = MockServer::start(vec![MockBehavior::Response {
        status: 200,
        headers: vec![("content-type".to_owned(), "application/json".to_owned())],
        body,
    }])?;
    let (rt, client) = make_client(GatewayLimits::default())?;
    let out = client.complete(
        request_for(
            ApiKind::OpenAiChatCompletions,
            &mock.base_url(),
            "gpt-test",
            "/chat/completions",
            DecodeMode::Complete,
        ),
        &CancelToken::new(),
    )?;
    match out.decoded {
        DecodedCompletion::Normalized(res) => {
            // Exhaustive destructure guarantees no duplicate `execution_eligibility` field.
            let CompletionResult {
                outcome,
                blocks: _,
                text,
                reasoning: _,
                tool_calls: _,
                opaque_blocks: _,
                refusal: _,
            } = res;
            assert_eq!(
                outcome.execution_eligibility,
                ToolExecutionEligibility::Eligible
            );
            assert_eq!(text, "ok");
        }
        other @ DecodedCompletion::Unrecognized { .. } => {
            return Err(format!("expected Normalized completion, got {other:?}").into());
        }
    }
    assert!(rt.shutdown(Duration::from_secs(5)));
    Ok(())
}

#[test]
fn imp5_complete_parse_errors_preserve_bytes_received_and_omitted_blocks()
-> Result<(), Box<dyn std::error::Error>> {
    use openagent_protocol::ProviderId;
    use openagent_protocol::messages::OmittedBlock;

    let omitted = OmittedBlock {
        message_index: 1,
        block_index: 0,
        provider_id: ProviderId::new("anthropic"),
        api_kind: ApiKind::AnthropicMessages,
        block_type: "thinking".to_owned(),
        notice: "omitted prior block".to_owned(),
    };
    let oversized_body = format!("{{\"ok\":\"{}\"}}", "x".repeat(4096));
    let cases: [(&str, Vec<u8>); 5] = [
        ("invalid_utf8", vec![0xFF, 0xFE, 0xFD, 0x80]),
        ("invalid_json", b"{not valid json".to_vec()),
        ("done_sentinel", b"  [DONE]  ".to_vec()),
        ("json_array", b"[1,2,3]".to_vec()),
        ("oversized_json", oversized_body.into_bytes()),
    ];

    let behaviors = cases
        .iter()
        .map(|(_, body)| MockBehavior::Response {
            status: 200,
            headers: vec![("content-type".to_owned(), "application/json".to_owned())],
            body: body.clone(),
        })
        .collect();
    let mock = MockServer::start(behaviors)?;
    let mut limits = GatewayLimits::default();
    limits.decoder.max_temp_json_bytes = 256;
    let (rt, client) = make_client(limits)?;
    let cancel = CancelToken::new();

    for (label, body) in &cases {
        let mut req = request_for(
            ApiKind::OpenAiChatCompletions,
            &mock.base_url(),
            "gpt-test",
            "/chat/completions",
            DecodeMode::Complete,
        );
        req.compiled.omitted_blocks = vec![omitted.clone()];
        let fail = match client.complete_with_partial(
            req,
            &cancel,
            std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        ) {
            Err(f) => f,
            Ok(ok) => return Err(format!("{label}: expected error, got {ok:?}").into()),
        };
        assert_eq!(
            fail.partial.bytes_received,
            body.len() as u64,
            "IMP-5 {label}: bytes_received must match HTTP response body length"
        );
        assert_eq!(
            fail.partial.omitted_blocks,
            vec![omitted.clone()],
            "IMP-5 {label}: omitted_blocks must be preserved on parse error"
        );
        assert!(
            matches!(
                fail.partial.execution_eligibility,
                ToolExecutionEligibility::Blocked(_)
            ),
            "IMP-5 {label}: execution_eligibility must be Blocked, got {:?}",
            fail.partial.execution_eligibility
        );
    }

    assert!(rt.shutdown(Duration::from_secs(5)));
    Ok(())
}
