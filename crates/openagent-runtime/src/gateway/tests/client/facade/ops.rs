//! Re-entrancy, `complete`, `probe`, `discover`, and pre-I/O validation tests.

use super::{make_client, test_request};
use crate::gateway::client::{
    CancelToken, Credential, DecodeMode, DecodedCompletion, DiscoveryRequest, GatewayError,
    GatewayLimits, ProbeOutcome,
};
use crate::gateway::tests::mock_http::{MockBehavior, MockMilestone, MockServer};
use openagent_protocol::messages::ApiKind;
use openagent_protocol::{AuthHeaderMode, BearerToken, ProviderId, ProviderSourceKind};
use serde_json::json;
use std::time::Duration;

#[test]
fn reentrant_call_returns_reentrant_error() -> Result<(), Box<dyn std::error::Error>> {
    let (rt, client) = make_client(GatewayLimits::default())?;
    let local_rt = tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .enable_time()
        .build()?;
    let cancel = CancelToken::new();

    local_rt.block_on(async {
        let probe_res = client.probe(
            DiscoveryRequest {
                provider_id: ProviderId::new("prov-reent"),
                provider_name: "Reentrant".to_owned(),
                source_kind: ProviderSourceKind::SelfHostedGateway,
                api_kind: ApiKind::OpenAiChatCompletions,
                base_url: "http://127.0.0.1:1/v1".to_owned(),
                auth_mode: AuthHeaderMode::None,
                credential: Credential::None,
                max_body_bytes: None,
            },
            &cancel,
        );
        assert_eq!(probe_res, Err(GatewayError::ReentrantCall));

        let discover_res = client.discover(
            DiscoveryRequest {
                provider_id: ProviderId::new("prov-reent"),
                provider_name: "Reentrant".to_owned(),
                source_kind: ProviderSourceKind::SelfHostedGateway,
                api_kind: ApiKind::OpenAiChatCompletions,
                base_url: "http://127.0.0.1:1/v1".to_owned(),
                auth_mode: AuthHeaderMode::None,
                credential: Credential::None,
                max_body_bytes: None,
            },
            &cancel,
        );
        assert_eq!(discover_res, Err(GatewayError::ReentrantCall));

        let req = test_request(
            "http://127.0.0.1:1/v1",
            ProviderSourceKind::SelfHostedGateway,
            AuthHeaderMode::None,
            Credential::None,
            DecodeMode::Complete,
        );
        assert_eq!(
            client.complete(req, &cancel),
            Err(GatewayError::ReentrantCall)
        );

        let stream_req = test_request(
            "http://127.0.0.1:1/v1",
            ProviderSourceKind::SelfHostedGateway,
            AuthHeaderMode::None,
            Credential::None,
            DecodeMode::Stream,
        );
        assert_eq!(
            client.stream(stream_req, &cancel, |_| {}),
            Err(GatewayError::ReentrantCall)
        );
    });

    assert!(rt.shutdown(Duration::from_secs(5)));
    Ok(())
}

#[test]
fn complete_normalizes_valid_chat_message_payload() -> Result<(), Box<dyn std::error::Error>> {
    let body = json!({
        "id": "chatcmpl-nonstream",
        "choices": [{
            "index": 0,
            "message": { "role": "assistant", "content": "hello" },
            "finish_reason": "stop",
        }],
    })
    .to_string()
    .into_bytes();

    let mock = MockServer::start(vec![MockBehavior::Response {
        status: 200,
        headers: vec![("content-type".to_owned(), "application/json".to_owned())],
        body: body.clone(),
    }])?;
    let (rt, client) = make_client(GatewayLimits::default())?;
    let cancel = CancelToken::new();
    let mut req = test_request(
        &mock.base_url(),
        ProviderSourceKind::SelfHostedGateway,
        AuthHeaderMode::None,
        Credential::None,
        DecodeMode::Complete,
    );
    req.retain_raw_body = true;

    let out = client.complete(req, &cancel)?;
    match out.decoded {
        DecodedCompletion::Normalized(res) => assert_eq!(res.text, "hello"),
        other @ DecodedCompletion::Unrecognized { .. } => {
            return Err(format!("expected Normalized, got {other:?}").into());
        }
    }
    assert_eq!(out.raw_body, Some(body));
    assert!(rt.shutdown(Duration::from_secs(5)));
    Ok(())
}

#[test]
fn complete_normalizes_message_with_empty_or_null_delta() -> Result<(), Box<dyn std::error::Error>>
{
    let null_delta = json!({
        "id": "chatcmpl-null-delta",
        "choices": [{
            "index": 0,
            "message": { "role": "assistant", "content": "hello" },
            "delta": null,
            "finish_reason": "stop",
        }],
    })
    .to_string()
    .into_bytes();
    let empty_delta = json!({
        "id": "chatcmpl-empty-delta",
        "choices": [{
            "index": 0,
            "message": { "role": "assistant", "content": "hello" },
            "delta": {},
            "finish_reason": "stop",
        }],
    })
    .to_string()
    .into_bytes();

    let mock = MockServer::start(vec![
        MockBehavior::Response {
            status: 200,
            headers: vec![("content-type".to_owned(), "application/json".to_owned())],
            body: null_delta,
        },
        MockBehavior::Response {
            status: 200,
            headers: vec![("content-type".to_owned(), "application/json".to_owned())],
            body: empty_delta,
        },
    ])?;
    let (rt, client) = make_client(GatewayLimits::default())?;
    let cancel = CancelToken::new();

    for _ in 0..2 {
        let req = test_request(
            &mock.base_url(),
            ProviderSourceKind::SelfHostedGateway,
            AuthHeaderMode::None,
            Credential::None,
            DecodeMode::Complete,
        );
        let out = client.complete(req, &cancel)?;
        match out.decoded {
            DecodedCompletion::Normalized(res) => assert_eq!(res.text, "hello"),
            other @ DecodedCompletion::Unrecognized { .. } => {
                return Err(format!("expected Normalized, got {other:?}").into());
            }
        }
    }

    assert!(rt.shutdown(Duration::from_secs(5)));
    Ok(())
}

#[test]
fn complete_rejects_invalid_utf8_body() -> Result<(), Box<dyn std::error::Error>> {
    let mock = MockServer::start(vec![MockBehavior::Response {
        status: 200,
        headers: vec![("content-type".to_owned(), "application/json".to_owned())],
        body: vec![0xFF, 0xFE, 0xFD],
    }])?;
    let (rt, client) = make_client(GatewayLimits::default())?;
    let cancel = CancelToken::new();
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
        "expected Protocol error for invalid UTF-8 body, got {res:?}"
    );
    assert!(rt.shutdown(Duration::from_secs(5)));
    Ok(())
}

#[test]
fn complete_and_stream_agree_on_finish_usage_and_response_id()
-> Result<(), Box<dyn std::error::Error>> {
    let complete_chat_payload = json!({
        "id": "chatcmpl-parity",
        "choices": [{
            "index": 0,
            "message": { "role": "assistant", "content": "hello" },
            "finish_reason": "length",
        }],
        "usage": {
            "prompt_tokens": 21,
            "completion_tokens": 34,
        },
    })
    .to_string();
    let stream_chat_payload = json!({
        "id": "chatcmpl-parity",
        "choices": [{
            "index": 0,
            "delta": { "content": "hello" },
            "finish_reason": "length",
        }],
        "usage": {
            "prompt_tokens": 21,
            "completion_tokens": 34,
        },
    })
    .to_string();
    let complete_responses_payload = json!({
        "id": "resp-parity-42",
        "status": "completed",
        "output": [{
            "type": "message",
            "content": [{ "type": "output_text", "text": "hello" }]
        }],
        "usage": {
            "input_tokens": 9,
            "output_tokens": 7,
        },
    })
    .to_string();
    let stream_responses_payload = json!({
        "type": "response.completed",
        "response": {
            "id": "resp-parity-42",
            "usage": {
                "input_tokens": 9,
                "output_tokens": 7,
            },
        },
    })
    .to_string();

    let mock = MockServer::start(vec![
        MockBehavior::Response {
            status: 200,
            headers: vec![("content-type".to_owned(), "application/json".to_owned())],
            body: complete_chat_payload.as_bytes().to_vec(),
        },
        MockBehavior::SseFrames {
            frames: vec![format!("data: {stream_chat_payload}\n\n").into_bytes()],
            frame_delay: Duration::ZERO,
            close_after: true,
        },
        MockBehavior::Response {
            status: 200,
            headers: vec![("content-type".to_owned(), "application/json".to_owned())],
            body: complete_responses_payload.as_bytes().to_vec(),
        },
        MockBehavior::SseFrames {
            frames: vec![format!("data: {stream_responses_payload}\n\n").into_bytes()],
            frame_delay: Duration::ZERO,
            close_after: true,
        },
    ])?;
    let (rt, client) = make_client(GatewayLimits::default())?;
    let cancel = CancelToken::new();

    let complete_req = test_request(
        &mock.base_url(),
        ProviderSourceKind::SelfHostedGateway,
        AuthHeaderMode::None,
        Credential::None,
        DecodeMode::Complete,
    );
    let complete_out = client.complete(complete_req, &cancel)?;
    assert!(complete_out.raw_body.is_none());
    let complete_gw = match complete_out.decoded {
        DecodedCompletion::Normalized(gw) => gw,
        other @ DecodedCompletion::Unrecognized { .. } => {
            return Err(format!("expected Normalized, got {other:?}").into());
        }
    };

    let stream_req = test_request(
        &mock.base_url(),
        ProviderSourceKind::SelfHostedGateway,
        AuthHeaderMode::None,
        Credential::None,
        DecodeMode::Stream,
    );
    let stream_gw = client.stream(stream_req, &cancel, |_| {})?;

    assert_eq!(complete_gw.text, "hello");
    assert_eq!(complete_gw.outcome.finish_reason, stream_gw.finish_reason);
    assert_eq!(complete_gw.outcome.usage, stream_gw.usage);
    assert_eq!(complete_gw.outcome.response_id, stream_gw.response_id);

    let mut resp_complete_req = test_request(
        &mock.base_url(),
        ProviderSourceKind::SelfHostedGateway,
        AuthHeaderMode::None,
        Credential::None,
        DecodeMode::Complete,
    );
    resp_complete_req.target.api_kind = ApiKind::OpenAiResponses;
    let resp_complete_gw = match client.complete(resp_complete_req, &cancel)?.decoded {
        DecodedCompletion::Normalized(gw) => gw,
        other @ DecodedCompletion::Unrecognized { .. } => {
            return Err(format!("expected Normalized, got {other:?}").into());
        }
    };
    let mut resp_stream_req = test_request(
        &mock.base_url(),
        ProviderSourceKind::SelfHostedGateway,
        AuthHeaderMode::None,
        Credential::None,
        DecodeMode::Stream,
    );
    resp_stream_req.target.api_kind = ApiKind::OpenAiResponses;
    let resp_stream_gw = client.stream(resp_stream_req, &cancel, |_| {})?;
    assert_eq!(resp_complete_gw.text, "hello");
    assert_eq!(
        resp_complete_gw.outcome.finish_reason,
        resp_stream_gw.finish_reason
    );
    assert_eq!(resp_complete_gw.outcome.usage, resp_stream_gw.usage);
    assert_eq!(
        resp_complete_gw.outcome.response_id.as_deref(),
        Some("resp-parity-42")
    );
    assert_eq!(
        resp_complete_gw.outcome.response_id,
        resp_stream_gw.response_id
    );
    assert!(rt.shutdown(Duration::from_secs(5)));
    Ok(())
}

#[test]
fn complete_exceeding_max_body_bytes_returns_protocol_error()
-> Result<(), Box<dyn std::error::Error>> {
    let body = vec![b'x'; 256];
    let mock = MockServer::start(vec![MockBehavior::Response {
        status: 200,
        headers: vec![("content-type".to_owned(), "application/json".to_owned())],
        body,
    }])?;
    let limits = GatewayLimits {
        max_complete_body_bytes: 64,
        ..GatewayLimits::default()
    };
    let (rt, client) = make_client(limits)?;
    let cancel = CancelToken::new();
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
        "expected Protocol error for oversized body, got {res:?}"
    );
    assert!(rt.shutdown(Duration::from_secs(5)));
    Ok(())
}

#[test]
fn probe_never_sends_credentials_and_handles_404_405() -> Result<(), Box<dyn std::error::Error>> {
    let mock = MockServer::start(vec![
        MockBehavior::Response {
            status: 200,
            headers: vec![("content-type".to_owned(), "application/json".to_owned())],
            body: br#"{"status":"ok"}"#.to_vec(),
        },
        MockBehavior::Response {
            status: 404,
            headers: Vec::new(),
            body: Vec::new(),
        },
        MockBehavior::Response {
            status: 405,
            headers: Vec::new(),
            body: Vec::new(),
        },
        MockBehavior::Redirect {
            status: 302,
            location: "http://127.0.0.1:1/trap".to_owned(),
        },
    ])?;
    let (rt, client) = make_client(GatewayLimits::default())?;
    let cancel = CancelToken::new();
    let secret = "bf-probe-secret-never-sent";
    let make_req = || DiscoveryRequest {
        provider_id: ProviderId::new("prov-probe"),
        provider_name: "Probe".to_owned(),
        source_kind: ProviderSourceKind::SelfHostedGateway,
        api_kind: ApiKind::OpenAiChatCompletions,
        base_url: mock.base_url(),
        auth_mode: AuthHeaderMode::BifrostVirtualKey,
        credential: Credential::Key(BearerToken::new(secret)),
        max_body_bytes: None,
    };

    assert_eq!(
        client.probe(make_req(), &cancel)?,
        ProbeOutcome::Healthy { status: 200 }
    );
    let first_req = mock.wait_for(Duration::from_secs(2), |m| {
        matches!(m, MockMilestone::RequestReceived(_))
    });
    if let Some(MockMilestone::RequestReceived(raw)) = first_req {
        let lower = raw.to_ascii_lowercase();
        assert!(!lower.contains("x-bf-vk"), "probe leaked x-bf-vk: {raw}");
        assert!(!lower.contains(secret), "probe leaked secret: {raw}");
    } else {
        return Err("missing RequestReceived milestone for probe".into());
    }

    assert_eq!(
        client.probe(make_req(), &cancel)?,
        ProbeOutcome::Unsupported { status: 404 }
    );
    assert_eq!(
        client.probe(make_req(), &cancel)?,
        ProbeOutcome::Unsupported { status: 405 }
    );
    assert_eq!(
        client.probe(make_req(), &cancel),
        Err(GatewayError::Redirect(reqwest::StatusCode::FOUND))
    );
    assert!(rt.shutdown(Duration::from_secs(5)));
    Ok(())
}

#[test]
fn probe_byok_returns_unsupported_status_zero() -> Result<(), Box<dyn std::error::Error>> {
    let (rt, client) = make_client(GatewayLimits::default())?;
    let cancel = CancelToken::new();
    let out = client.probe(
        DiscoveryRequest {
            provider_id: ProviderId::new("prov-byok"),
            provider_name: "BYOK".to_owned(),
            source_kind: ProviderSourceKind::Byok,
            api_kind: ApiKind::OpenAiChatCompletions,
            base_url: "https://api.openai.com/v1".to_owned(),
            auth_mode: AuthHeaderMode::Bearer,
            credential: Credential::None,
            max_body_bytes: None,
        },
        &cancel,
    )?;
    assert_eq!(out, ProbeOutcome::Unsupported { status: 0 });
    assert!(rt.shutdown(Duration::from_secs(5)));
    Ok(())
}

#[test]
fn discover_validates_endpoint_and_parses_models() -> Result<(), Box<dyn std::error::Error>> {
    let models_body = json!({
        "data": [{ "id": "alpha-model", "name": "Alpha" }]
    })
    .to_string()
    .into_bytes();

    let mock = MockServer::start(vec![
        MockBehavior::Response {
            status: 200,
            headers: vec![("content-type".to_owned(), "application/json".to_owned())],
            body: models_body,
        },
        MockBehavior::Redirect {
            status: 302,
            location: "http://127.0.0.1:1/trap".to_owned(),
        },
    ])?;
    let (rt, client) = make_client(GatewayLimits::default())?;
    let cancel = CancelToken::new();

    let models = client.discover(
        DiscoveryRequest {
            provider_id: ProviderId::new("prov-disc"),
            provider_name: "Disc".to_owned(),
            source_kind: ProviderSourceKind::SelfHostedGateway,
            api_kind: ApiKind::OpenAiChatCompletions,
            base_url: mock.base_url(),
            auth_mode: AuthHeaderMode::BifrostVirtualKey,
            credential: Credential::Key(BearerToken::new("bf-discover-key")),
            max_body_bytes: None,
        },
        &cancel,
    )?;
    assert_eq!(models.len(), 1);
    assert_eq!(models[0].id, "alpha-model");

    let bad_endpoint = client.discover(
        DiscoveryRequest {
            provider_id: ProviderId::new("prov-bad"),
            provider_name: "Bad".to_owned(),
            source_kind: ProviderSourceKind::SelfHostedGateway,
            api_kind: ApiKind::OpenAiChatCompletions,
            base_url: "http://bifrost.internal.example/v1".to_owned(),
            auth_mode: AuthHeaderMode::BifrostVirtualKey,
            credential: Credential::Key(BearerToken::new("bf-discover-key")),
            max_body_bytes: None,
        },
        &cancel,
    );
    assert!(matches!(bad_endpoint, Err(GatewayError::Endpoint(_))));

    let redir = client.discover(
        DiscoveryRequest {
            provider_id: ProviderId::new("prov-redir"),
            provider_name: "Redir".to_owned(),
            source_kind: ProviderSourceKind::SelfHostedGateway,
            api_kind: ApiKind::OpenAiChatCompletions,
            base_url: mock.base_url(),
            auth_mode: AuthHeaderMode::BifrostVirtualKey,
            credential: Credential::Key(BearerToken::new("bf-discover-key")),
            max_body_bytes: None,
        },
        &cancel,
    );
    assert_eq!(
        redir,
        Err(GatewayError::Redirect(reqwest::StatusCode::FOUND))
    );
    assert!(rt.shutdown(Duration::from_secs(5)));
    Ok(())
}
