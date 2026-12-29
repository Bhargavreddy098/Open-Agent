//! Pre-I/O credential/URL/origin/header validation, inline error redaction, and
//! non-streaming payload guard tests for `GatewayClient` facades.

use super::{make_client, test_request};
use crate::gateway::client::{
    CancelToken, Credential, DecodeMode, DecodedCompletion, DiscoveryRequest, GatewayError,
    GatewayLimits,
};
use crate::gateway::tests::mock_http::{MockBehavior, MockServer};
use openagent_protocol::messages::ApiKind;
use openagent_protocol::{AuthHeaderMode, BearerToken, ProviderSourceKind};
use serde_json::json;
use std::time::Duration;

#[test]
fn require_credential_and_compiled_url_validated_before_io()
-> Result<(), Box<dyn std::error::Error>> {
    let mock = MockServer::start(vec![])?;
    let (rt, client) = make_client(GatewayLimits::default())?;
    let cancel = CancelToken::new();

    // Missing credential rejected before I/O.
    let discover_err = client.discover(
        DiscoveryRequest {
            provider_id: openagent_protocol::ProviderId::new("prov-sec"),
            provider_name: "Security Test".to_owned(),
            source_kind: ProviderSourceKind::SelfHostedGateway,
            api_kind: ApiKind::OpenAiChatCompletions,
            base_url: mock.base_url(),
            auth_mode: AuthHeaderMode::BifrostVirtualKey,
            credential: Credential::None,
            max_body_bytes: None,
        },
        &cancel,
    );
    assert!(matches!(discover_err, Err(GatewayError::Credential(_))));

    let missing_cred_complete = test_request(
        &mock.base_url(),
        ProviderSourceKind::SelfHostedGateway,
        AuthHeaderMode::BifrostVirtualKey,
        Credential::None,
        DecodeMode::Complete,
    );
    assert!(matches!(
        client.complete(missing_cred_complete, &cancel),
        Err(GatewayError::Credential(_))
    ));

    let missing_cred_stream = test_request(
        &mock.base_url(),
        ProviderSourceKind::SelfHostedGateway,
        AuthHeaderMode::BifrostVirtualKey,
        Credential::None,
        DecodeMode::Stream,
    );
    assert!(matches!(
        client.stream(missing_cred_stream, &cancel, |_| {}),
        Err(GatewayError::Credential(_))
    ));

    // Invalid `compiled.url` rejected even when `target.base_url` is valid.
    let mut bad_url_complete = test_request(
        &mock.base_url(),
        ProviderSourceKind::SelfHostedGateway,
        AuthHeaderMode::BifrostVirtualKey,
        Credential::Key(BearerToken::new("bf-valid-key")),
        DecodeMode::Complete,
    );
    bad_url_complete.compiled.url = "http://remote.example.com/v1/chat/completions".to_owned();
    assert!(matches!(
        client.complete(bad_url_complete, &cancel),
        Err(GatewayError::Endpoint(_))
    ));

    let mut bad_url_stream = test_request(
        &mock.base_url(),
        ProviderSourceKind::SelfHostedGateway,
        AuthHeaderMode::BifrostVirtualKey,
        Credential::Key(BearerToken::new("bf-valid-key")),
        DecodeMode::Stream,
    );
    bad_url_stream.compiled.url = "http://remote.example.com/v1/chat/completions".to_owned();
    assert!(matches!(
        client.stream(bad_url_stream, &cancel, |_| {}),
        Err(GatewayError::Endpoint(_))
    ));

    assert_eq!(mock.connection_count(), 0);
    assert!(rt.shutdown(Duration::from_secs(5)));
    Ok(())
}

#[test]
fn complete_http_200_inline_error_returns_redacted_inline_err_all_api_kinds()
-> Result<(), Box<dyn std::error::Error>> {
    let opaque_secret = "opaque-inline-cred-9876";
    let cases = [
        (
            ApiKind::OpenAiChatCompletions,
            json!({ "error": { "message": format!("upstream failed {opaque_secret}") } }),
        ),
        (
            ApiKind::OpenAiResponses,
            json!({
                "type": "response.failed",
                "response": { "error": { "message": format!("upstream failed {opaque_secret}") } }
            }),
        ),
        (
            ApiKind::AnthropicMessages,
            json!({
                "type": "error",
                "error": { "message": format!("upstream failed {opaque_secret}") }
            }),
        ),
        (
            ApiKind::GeminiGenerateContent,
            json!({ "error": { "message": format!("upstream failed {opaque_secret}") } }),
        ),
    ];

    let behaviors = cases
        .iter()
        .map(|(_, body)| MockBehavior::Response {
            status: 200,
            headers: vec![("content-type".to_owned(), "application/json".to_owned())],
            body: body.to_string().into_bytes(),
        })
        .collect();

    let mock = MockServer::start(behaviors)?;
    let (rt, client) = make_client(GatewayLimits::default())?;
    let cancel = CancelToken::new();

    for (api_kind, _) in cases {
        let mut req = test_request(
            &mock.base_url(),
            ProviderSourceKind::SelfHostedGateway,
            AuthHeaderMode::BifrostVirtualKey,
            Credential::Key(BearerToken::new(opaque_secret)),
            DecodeMode::Complete,
        );
        req.target.api_kind = api_kind;
        let res = client.complete(req, &cancel);
        match res {
            Err(err @ GatewayError::Inline { .. }) => {
                let display = format!("{err}");
                let debug = format!("{err:?}");
                assert!(
                    !display.contains(opaque_secret),
                    "{api_kind:?} Display leaked opaque secret: {display}"
                );
                assert!(
                    !debug.contains(opaque_secret),
                    "{api_kind:?} Debug leaked opaque secret: {debug}"
                );
                assert!(!err.is_retryable_with_output(false));
                assert!(!err.is_retryable_with_output(true));
            }
            other => {
                return Err(format!(
                    "expected Err(GatewayError::Inline {{ .. }}) for {api_kind:?}, got {other:?}"
                )
                .into());
            }
        }
    }

    assert!(rt.shutdown(Duration::from_secs(5)));
    Ok(())
}

#[test]
fn origin_mismatch_rejected_before_io() -> Result<(), Box<dyn std::error::Error>> {
    let mock = MockServer::start(vec![])?;
    let (rt, client) = make_client(GatewayLimits::default())?;
    let cancel = CancelToken::new();

    let port = mock.addr().port();
    let mismatches = [
        // Different scheme (http vs https)
        (
            "https://api.example.com/v1".to_owned(),
            format!("http://127.0.0.1:{port}/v1/chat/completions"),
            ProviderSourceKind::SelfHostedGateway,
        ),
        // Different host (127.0.0.1 vs localhost)
        (
            mock.base_url(),
            format!("http://localhost:{port}/v1/chat/completions"),
            ProviderSourceKind::SelfHostedGateway,
        ),
        // Different host (https)
        (
            "https://api.openai.com/v1".to_owned(),
            "https://evil.example.com/v1/chat/completions".to_owned(),
            ProviderSourceKind::Byok,
        ),
        // Different port
        (
            mock.base_url(),
            format!(
                "http://127.0.0.1:{}/v1/chat/completions",
                port.wrapping_add(1)
            ),
            ProviderSourceKind::SelfHostedGateway,
        ),
    ];

    for (base_url, compiled_url, source_kind) in mismatches {
        let mut complete_req = test_request(
            &base_url,
            source_kind,
            AuthHeaderMode::Bearer,
            Credential::Key(BearerToken::new("origin-mismatch-secret")),
            DecodeMode::Complete,
        );
        complete_req.compiled.url.clone_from(&compiled_url);
        let c_res = client.complete(complete_req, &cancel);
        assert!(
            matches!(c_res, Err(GatewayError::Endpoint(_))),
            "complete must reject mismatched origin ({base_url} vs {compiled_url}), got {c_res:?}"
        );

        let mut stream_req = test_request(
            &base_url,
            source_kind,
            AuthHeaderMode::Bearer,
            Credential::Key(BearerToken::new("origin-mismatch-secret")),
            DecodeMode::Stream,
        );
        stream_req.compiled.url.clone_from(&compiled_url);
        let s_res = client.stream(stream_req, &cancel, |_| {});
        assert!(
            matches!(s_res, Err(GatewayError::Endpoint(_))),
            "stream must reject mismatched origin ({base_url} vs {compiled_url}), got {s_res:?}"
        );
    }

    assert_eq!(mock.connection_count(), 0);
    assert!(rt.shutdown(Duration::from_secs(5)));
    Ok(())
}

#[test]
fn compiled_headers_denylist_rejected_and_legit_headers_allowed()
-> Result<(), Box<dyn std::error::Error>> {
    let ok_body = json!({
        "id": "chatcmpl-hdr-ok",
        "choices": [{
            "index": 0,
            "message": { "role": "assistant", "content": "ok" },
            "finish_reason": "stop",
        }],
    })
    .to_string()
    .into_bytes();
    let mock = MockServer::start(vec![
        MockBehavior::Response {
            status: 200,
            headers: vec![("content-type".to_owned(), "application/json".to_owned())],
            body: ok_body,
        },
        MockBehavior::SseFrames {
            frames: vec![b"data: [DONE]\n\n".to_vec()],
            frame_delay: Duration::ZERO,
            close_after: true,
        },
    ])?;
    let (rt, client) = make_client(GatewayLimits::default())?;
    let cancel = CancelToken::new();

    let denied_headers = [
        ("Authorization", "Bearer spoofed-val-1111"),
        ("authorization", "Bearer spoofed-val-1112"),
        ("  Authorization  ", "Bearer spoofed-val-1113"),
        ("Proxy-Authorization", "Basic spoofed-val-1114"),
        ("x-bf-vk", "spoofed-val-1115"),
        ("X-BF-VK", "spoofed-val-1116"),
        ("x-api-key", "spoofed-val-1117"),
        ("x-goog-api-key", "spoofed-val-1118"),
        ("Cookie", "session=spoofed-val-1119"),
        ("Set-Cookie", "session=spoofed-val-1120"),
        ("Host", "evil.example.com"),
        ("Content-Length", "999"),
        ("Transfer-Encoding", "chunked"),
        ("Connection", "keep-alive"),
        ("TE", "trailers"),
        ("Trailer", "X-Foo"),
        ("Upgrade", "h2c"),
        ("Expect", "100-continue"),
        ("Content-Type", "text/plain"),
    ];

    for (name, val) in denied_headers {
        let mut complete_req = test_request(
            &mock.base_url(),
            ProviderSourceKind::SelfHostedGateway,
            AuthHeaderMode::None,
            Credential::None,
            DecodeMode::Complete,
        );
        complete_req
            .compiled
            .headers
            .push((name.to_owned(), val.to_owned()));
        let c_res = client.complete(complete_req, &cancel);
        assert!(
            matches!(
                c_res,
                Err(GatewayError::Credential(_) | GatewayError::Protocol(_))
            ),
            "complete must reject header {name:?}, got {c_res:?}"
        );
        if let Err(err) = c_res {
            assert!(
                !format!("{err}").contains(val),
                "error leaked denied header value for {name:?}: {err}"
            );
        }

        let mut stream_req = test_request(
            &mock.base_url(),
            ProviderSourceKind::SelfHostedGateway,
            AuthHeaderMode::None,
            Credential::None,
            DecodeMode::Stream,
        );
        stream_req
            .compiled
            .headers
            .push((name.to_owned(), val.to_owned()));
        let s_res = client.stream(stream_req, &cancel, |_| {});
        assert!(
            matches!(
                s_res,
                Err(GatewayError::Credential(_) | GatewayError::Protocol(_))
            ),
            "stream must reject header {name:?}, got {s_res:?}"
        );
    }

    assert_eq!(mock.connection_count(), 0);

    // Legitimate provider headers remain allowed for both complete and stream.
    let legit = vec![
        ("anthropic-version".to_owned(), "2023-06-01".to_owned()),
        ("openai-beta".to_owned(), "assistants=v2".to_owned()),
        ("x-request-id".to_owned(), "req-legit-42".to_owned()),
    ];
    let mut ok_complete = test_request(
        &mock.base_url(),
        ProviderSourceKind::SelfHostedGateway,
        AuthHeaderMode::None,
        Credential::None,
        DecodeMode::Complete,
    );
    ok_complete.compiled.headers.clone_from(&legit);
    assert!(client.complete(ok_complete, &cancel).is_ok());

    let mut ok_stream = test_request(
        &mock.base_url(),
        ProviderSourceKind::SelfHostedGateway,
        AuthHeaderMode::None,
        Credential::None,
        DecodeMode::Stream,
    );
    ok_stream.compiled.headers = legit;
    assert!(client.stream(ok_stream, &cancel, |_| {}).is_ok());

    assert_eq!(mock.connection_count(), 2);
    assert!(rt.shutdown(Duration::from_secs(5)));
    Ok(())
}

#[test]
fn validate_compiled_headers_rejects_malformed_header_names_pre_io()
-> Result<(), Box<dyn std::error::Error>> {
    let mock = MockServer::start(vec![])?;
    let (rt, client) = make_client(GatewayLimits::default())?;
    let cancel = CancelToken::new();

    let bad_names = [
        "bad header secret-name",
        "bad\r\nX-Injected: secret-val",
        "",
        "x:colon",
    ];
    for name in bad_names {
        let mut req = test_request(
            &mock.base_url(),
            ProviderSourceKind::SelfHostedGateway,
            AuthHeaderMode::None,
            Credential::None,
            DecodeMode::Complete,
        );
        req.compiled
            .headers
            .push((name.to_owned(), "secret-hdr-val-999".to_owned()));
        let res = client.complete(req, &cancel);
        assert!(
            matches!(res, Err(GatewayError::Protocol(_))),
            "expected Protocol error for malformed header name {name:?}, got {res:?}"
        );
        if let Err(err) = res {
            let display = format!("{err}");
            assert!(
                !display.contains("secret-hdr-val-999"),
                "error leaked header value: {display}"
            );
            assert!(
                !display.contains("secret-name"),
                "error echoed invalid header name: {display}"
            );
            assert!(
                !display.contains("X-Injected"),
                "error echoed invalid header name: {display}"
            );
        }
    }

    assert_eq!(mock.connection_count(), 0);
    assert!(rt.shutdown(Duration::from_secs(5)));
    Ok(())
}

#[test]
fn complete_openai_message_plus_top_level_error_returns_inline_error()
-> Result<(), Box<dyn std::error::Error>> {
    let opaque_secret = "opaque-combo-err-3344";
    let body = json!({
        "id": "chatcmpl-combo",
        "choices": [{
            "index": 0,
            "message": { "role": "assistant", "content": "partial" },
            "finish_reason": "stop",
        }],
        "error": {
            "message": format!("upstream failed {opaque_secret}")
        }
    })
    .to_string()
    .into_bytes();

    let mock = MockServer::start(vec![MockBehavior::Response {
        status: 200,
        headers: vec![("content-type".to_owned(), "application/json".to_owned())],
        body,
    }])?;
    let (rt, client) = make_client(GatewayLimits::default())?;
    let cancel = CancelToken::new();
    let req = test_request(
        &mock.base_url(),
        ProviderSourceKind::SelfHostedGateway,
        AuthHeaderMode::BifrostVirtualKey,
        Credential::Key(BearerToken::new(opaque_secret)),
        DecodeMode::Complete,
    );

    let res = client.complete(req, &cancel);
    match res {
        Err(GatewayError::Inline { message: msg, .. }) => {
            assert!(
                !msg.contains(opaque_secret),
                "Inline error leaked opaque secret: {msg}"
            );
        }
        other => {
            return Err(
                format!("expected Err(GatewayError::Inline {{ .. }}), got {other:?}").into(),
            );
        }
    }

    assert!(rt.shutdown(Duration::from_secs(5)));
    Ok(())
}

#[test]
fn complete_normalizes_non_streaming_provider_payloads() -> Result<(), Box<dyn std::error::Error>> {
    let cases = [
        (
            "anthropic_non_streaming",
            ApiKind::AnthropicMessages,
            json!({
                "id": "msg_1",
                "type": "message",
                "content": [{ "type": "text", "text": "hello" }],
            }),
        ),
        (
            "openai_responses_non_streaming",
            ApiKind::OpenAiResponses,
            json!({
                "id": "resp_1",
                "output": [{
                    "type": "message",
                    "content": [{ "type": "output_text", "text": "hello" }],
                }],
            }),
        ),
        (
            "gemini_non_streaming",
            ApiKind::GeminiGenerateContent,
            json!({
                "candidates": [{
                    "content": { "parts": [{ "text": "hello" }] },
                    "finishReason": "STOP",
                }],
            }),
        ),
        (
            "openai_chat_mixed_message_and_role_only_delta",
            ApiKind::OpenAiChatCompletions,
            json!({
                "choices": [{
                    "finish_reason": "stop",
                    "message": { "role": "assistant", "content": "hello" },
                    "delta": { "role": "assistant" },
                }],
            }),
        ),
        (
            "openai_chat_mixed_message_and_null_content_delta",
            ApiKind::OpenAiChatCompletions,
            json!({
                "choices": [{
                    "finish_reason": "stop",
                    "message": { "role": "assistant", "content": "hello" },
                    "delta": { "content": null },
                }],
            }),
        ),
        (
            "openai_chat_mixed_message_and_function_call_delta",
            ApiKind::OpenAiChatCompletions,
            json!({
                "choices": [{
                    "finish_reason": "stop",
                    "message": { "role": "assistant", "content": "hello" },
                    "delta": { "function_call": { "name": "fn_x", "arguments": "{}" } },
                }],
            }),
        ),
    ];

    let behaviors = cases
        .iter()
        .map(|(_, _, body)| MockBehavior::Response {
            status: 200,
            headers: vec![("content-type".to_owned(), "application/json".to_owned())],
            body: body.to_string().into_bytes(),
        })
        .collect();
    let mock = MockServer::start(behaviors)?;
    let (rt, client) = make_client(GatewayLimits::default())?;
    let cancel = CancelToken::new();

    for (label, api_kind, _) in cases {
        let mut req = test_request(
            &mock.base_url(),
            ProviderSourceKind::SelfHostedGateway,
            AuthHeaderMode::None,
            Credential::None,
            DecodeMode::Complete,
        );
        req.target.api_kind = api_kind;
        let out = client.complete(req, &cancel)?;
        match out.decoded {
            DecodedCompletion::Normalized(res) => {
                assert_eq!(
                    res.text, "hello",
                    "case {label}: expected normalized text \"hello\", got {res:?}",
                );
            }
            other @ DecodedCompletion::Unrecognized { .. } => {
                return Err(format!("case {label}: expected Normalized, got {other:?}").into());
            }
        }
        assert!(
            out.raw_body.is_none(),
            "case {label}: expected raw_body None when retain_raw_body is false"
        );
    }

    assert!(rt.shutdown(Duration::from_secs(5)));
    Ok(())
}

#[test]
fn complete_rejects_done_sentinel_and_invalid_json() -> Result<(), Box<dyn std::error::Error>> {
    let mock = MockServer::start(vec![
        MockBehavior::Response {
            status: 200,
            headers: vec![("content-type".to_owned(), "application/json".to_owned())],
            body: b"[DONE]".to_vec(),
        },
        MockBehavior::Response {
            status: 200,
            headers: vec![("content-type".to_owned(), "application/json".to_owned())],
            body: b"{not valid json".to_vec(),
        },
    ])?;
    let (rt, client) = make_client(GatewayLimits::default())?;
    let cancel = CancelToken::new();

    for label in ["done_sentinel", "invalid_json"] {
        let req = test_request(
            &mock.base_url(),
            ProviderSourceKind::SelfHostedGateway,
            AuthHeaderMode::None,
            Credential::None,
            DecodeMode::Complete,
        );
        let res = client.complete(req, &cancel);
        assert!(
            matches!(res, Err(GatewayError::Protocol(_))),
            "{label}: expected GatewayError::Protocol, got {res:?}"
        );
    }

    assert!(rt.shutdown(Duration::from_secs(5)));
    Ok(())
}

#[test]
fn mismatched_decode_mode_rejected_before_io() -> Result<(), Box<dyn std::error::Error>> {
    let mock = MockServer::start(vec![])?;
    let (rt, client) = make_client(GatewayLimits::default())?;
    let cancel = CancelToken::new();

    let wrong_complete = test_request(
        &mock.base_url(),
        ProviderSourceKind::SelfHostedGateway,
        AuthHeaderMode::None,
        Credential::None,
        DecodeMode::Stream,
    );
    assert!(
        matches!(
            client.complete(wrong_complete, &cancel),
            Err(GatewayError::Protocol(_))
        ),
        "complete() must reject DecodeMode::Stream"
    );

    let wrong_stream = test_request(
        &mock.base_url(),
        ProviderSourceKind::SelfHostedGateway,
        AuthHeaderMode::None,
        Credential::None,
        DecodeMode::Complete,
    );
    assert!(
        matches!(
            client.stream(wrong_stream, &cancel, |_| {}),
            Err(GatewayError::Protocol(_))
        ),
        "stream() must reject DecodeMode::Complete"
    );

    let wrong_spawn_raw = test_request(
        &mock.base_url(),
        ProviderSourceKind::SelfHostedGateway,
        AuthHeaderMode::None,
        Credential::None,
        DecodeMode::Complete,
    );
    assert!(
        matches!(
            client.spawn_stream_raw(wrong_spawn_raw, &cancel),
            Err(GatewayError::Protocol(_))
        ),
        "spawn_stream_raw() must reject DecodeMode::Complete"
    );

    assert_eq!(mock.connection_count(), 0);
    assert_eq!(
        client.admission().available_slots(),
        client.limits().max_concurrent_requests
    );
    assert!(rt.shutdown(Duration::from_secs(5)));
    Ok(())
}
