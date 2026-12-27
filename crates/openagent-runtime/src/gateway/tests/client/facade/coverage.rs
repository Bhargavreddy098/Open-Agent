//! Additional facade, security, discovery, redirect, and shutdown regression
//! tests added in Phase 2 remediation Batch R5.

use super::{make_client, test_request};
use crate::gateway::client::http::validate_request_endpoint;
use crate::gateway::client::{
    CancelToken, Credential, DecodeMode, DiscoveryRequest, GatewayError, GatewayLimits,
    ProbeOutcome,
};
use crate::gateway::tests::mock_http::{MockBehavior, MockMilestone, MockServer};
use openagent_protocol::messages::ApiKind;
use openagent_protocol::{AuthHeaderMode, BearerToken, ProviderSourceKind};
use reqwest::StatusCode;
use serde_json::json;
use std::time::Duration;

fn next_request_header(mock: &MockServer) -> Result<String, Box<dyn std::error::Error>> {
    match mock.wait_for(Duration::from_secs(2), |m| {
        matches!(m, MockMilestone::RequestReceived(_))
    }) {
        Some(MockMilestone::RequestReceived(raw)) => Ok(raw),
        other => Err(format!("expected RequestReceived milestone, got {other:?}").into()),
    }
}

#[test]
fn discover_sends_bifrost_key_and_handles_anthropic_and_gemini()
-> Result<(), Box<dyn std::error::Error>> {
    let openai_models = json!({
        "data": [{ "id": "bf-model-1", "name": "Bifrost 1" }]
    })
    .to_string()
    .into_bytes();
    let anthropic_models = json!({
        "data": [{ "id": "claude-sonnet-4", "display_name": "Claude Sonnet 4" }]
    })
    .to_string()
    .into_bytes();
    let gemini_models = json!({
        "models": [{ "name": "models/gemini-2.5-flash", "displayName": "Gemini 2.5 Flash" }]
    })
    .to_string()
    .into_bytes();

    let mock = MockServer::start(vec![
        MockBehavior::Response {
            status: 200,
            headers: vec![("content-type".to_owned(), "application/json".to_owned())],
            body: openai_models,
        },
        MockBehavior::Response {
            status: 200,
            headers: vec![("content-type".to_owned(), "application/json".to_owned())],
            body: anthropic_models,
        },
        MockBehavior::Response {
            status: 200,
            headers: vec![("content-type".to_owned(), "application/json".to_owned())],
            body: gemini_models,
        },
    ])?;
    let (rt, client) = make_client(GatewayLimits::default())?;
    let cancel = CancelToken::new();

    // Bifrost / OpenAI discovery sends `x-bf-vk: bf-discover-key`.
    let bf_models = client.discover(
        DiscoveryRequest {
            source_kind: ProviderSourceKind::SelfHostedGateway,
            api_kind: ApiKind::OpenAiChatCompletions,
            base_url: mock.base_url(),
            auth_mode: AuthHeaderMode::BifrostVirtualKey,
            credential: Credential::Key(BearerToken::new("bf-discover-key")),
            max_body_bytes: None,
        },
        &cancel,
    )?;
    assert_eq!(bf_models.len(), 1);
    assert_eq!(bf_models[0].id, "bf-model-1");
    let bf_raw = next_request_header(&mock)?;
    assert!(
        bf_raw
            .to_ascii_lowercase()
            .contains("x-bf-vk: bf-discover-key"),
        "expected x-bf-vk: bf-discover-key in discovery request: {bf_raw}"
    );

    // Anthropic discovery sends `anthropic-version: 2023-06-01` and `x-api-key`.
    let ant_models = client.discover(
        DiscoveryRequest {
            source_kind: ProviderSourceKind::SelfHostedGateway,
            api_kind: ApiKind::AnthropicMessages,
            base_url: mock.base_url(),
            auth_mode: AuthHeaderMode::ApiKeyHeader,
            credential: Credential::Key(BearerToken::new("ant-discover-key")),
            max_body_bytes: None,
        },
        &cancel,
    )?;
    assert_eq!(ant_models.len(), 1);
    assert_eq!(ant_models[0].id, "claude-sonnet-4");
    let ant_raw = next_request_header(&mock)?;
    let ant_lower = ant_raw.to_ascii_lowercase();
    assert!(
        ant_lower.starts_with("get /v1/models "),
        "expected GET /v1/models for Anthropic: {ant_raw}"
    );
    assert!(
        ant_lower.contains("anthropic-version: 2023-06-01"),
        "expected anthropic-version header: {ant_raw}"
    );
    assert!(
        ant_lower.contains("x-api-key: ant-discover-key"),
        "expected x-api-key header: {ant_raw}"
    );

    // Gemini discovery sends `x-goog-api-key` to `/v1beta/models`.
    let gem_models = client.discover(
        DiscoveryRequest {
            source_kind: ProviderSourceKind::SelfHostedGateway,
            api_kind: ApiKind::GeminiGenerateContent,
            base_url: mock.base_url(),
            auth_mode: AuthHeaderMode::GoogleApiKeyHeader,
            credential: Credential::Key(BearerToken::new("gem-discover-key")),
            max_body_bytes: None,
        },
        &cancel,
    )?;
    assert_eq!(gem_models.len(), 1);
    assert_eq!(gem_models[0].id, "gemini-2.5-flash");
    let gem_raw = next_request_header(&mock)?;
    let gem_lower = gem_raw.to_ascii_lowercase();
    assert!(
        gem_lower.starts_with("get /v1beta/models "),
        "expected GET /v1beta/models for Gemini: {gem_raw}"
    );
    assert!(
        gem_lower.contains("x-goog-api-key: gem-discover-key"),
        "expected x-goog-api-key header: {gem_raw}"
    );

    assert!(rt.shutdown(Duration::from_secs(5)));
    Ok(())
}

#[test]
fn discover_enforces_max_body_bytes_and_redacts_errors() -> Result<(), Box<dyn std::error::Error>> {
    let opaque = "opaque-discover-secret-4242";
    let pattern_json = "sk-bf-CANARYJSON9988";
    let pattern_http = "sk-bf-CANARYHTTP5001";

    let mock = MockServer::start(vec![
        MockBehavior::Response {
            status: 200,
            headers: vec![("content-type".to_owned(), "application/json".to_owned())],
            body: vec![b'a'; 64],
        },
        MockBehavior::Response {
            status: 200,
            headers: vec![("content-type".to_owned(), "application/json".to_owned())],
            body: format!("not-json {opaque} {pattern_json}").into_bytes(),
        },
        MockBehavior::Response {
            status: 500,
            headers: vec![("content-type".to_owned(), "text/plain".to_owned())],
            body: format!("upstream failure {opaque} {pattern_http}").into_bytes(),
        },
    ])?;
    let (rt, client) = make_client(GatewayLimits::default())?;
    let cancel = CancelToken::new();

    // Over max_body_bytes -> Protocol.
    let over = client.discover(
        DiscoveryRequest {
            source_kind: ProviderSourceKind::SelfHostedGateway,
            api_kind: ApiKind::OpenAiChatCompletions,
            base_url: mock.base_url(),
            auth_mode: AuthHeaderMode::BifrostVirtualKey,
            credential: Credential::Key(BearerToken::new(opaque)),
            max_body_bytes: Some(32),
        },
        &cancel,
    );
    assert!(
        matches!(over, Err(GatewayError::Protocol(_))),
        "expected Protocol error for oversized discovery body, got {over:?}"
    );

    // Caller override exceeding client limit is clamped to max_complete_body_bytes.
    let big_valid_json = format!(r#"{{"data":[{{"id":"{}"}}]}}"#, "a".repeat(128)).into_bytes();
    let mock_clamped = MockServer::start(vec![MockBehavior::Response {
        status: 200,
        headers: vec![("content-type".to_owned(), "application/json".to_owned())],
        body: big_valid_json,
    }])?;
    let clamped_limits = GatewayLimits {
        max_complete_body_bytes: 64,
        ..GatewayLimits::default()
    };
    let (clamped_rt, clamped_client) = make_client(clamped_limits)?;
    let clamped = clamped_client.discover(
        DiscoveryRequest {
            source_kind: ProviderSourceKind::SelfHostedGateway,
            api_kind: ApiKind::OpenAiChatCompletions,
            base_url: mock_clamped.base_url(),
            auth_mode: AuthHeaderMode::None,
            credential: Credential::None,
            max_body_bytes: Some(1024 * 1024),
        },
        &cancel,
    );
    assert!(
        matches!(clamped, Err(GatewayError::Protocol(_))),
        "expected Protocol error when max_body_bytes exceeds client cap, got {clamped:?}"
    );
    assert!(clamped_rt.shutdown(Duration::from_secs(5)));

    // Invalid JSON error is redacted.
    let bad_json = client.discover(
        DiscoveryRequest {
            source_kind: ProviderSourceKind::SelfHostedGateway,
            api_kind: ApiKind::OpenAiChatCompletions,
            base_url: mock.base_url(),
            auth_mode: AuthHeaderMode::BifrostVirtualKey,
            credential: Credential::Key(BearerToken::new(opaque)),
            max_body_bytes: None,
        },
        &cancel,
    );
    match bad_json {
        Err(err @ GatewayError::Protocol(_)) => {
            assert!(!format!("{err}").contains(opaque));
            assert!(!format!("{err:?}").contains(opaque));
            assert!(!format!("{err}").contains(pattern_json));
            assert!(!format!("{err:?}").contains(pattern_json));
        }
        other => {
            return Err(format!("expected Protocol error for invalid JSON, got {other:?}").into());
        }
    }

    // Non-2xx error is redacted.
    let http_err = client.discover(
        DiscoveryRequest {
            source_kind: ProviderSourceKind::SelfHostedGateway,
            api_kind: ApiKind::OpenAiChatCompletions,
            base_url: mock.base_url(),
            auth_mode: AuthHeaderMode::BifrostVirtualKey,
            credential: Credential::Key(BearerToken::new(opaque)),
            max_body_bytes: None,
        },
        &cancel,
    );
    match http_err {
        Err(ref err @ GatewayError::Status { code, ref excerpt }) => {
            assert_eq!(code, StatusCode::INTERNAL_SERVER_ERROR);
            assert!(!excerpt.contains(opaque));
            assert!(!excerpt.contains(pattern_http));
            assert!(!format!("{err}").contains(opaque));
            assert!(!format!("{err:?}").contains(opaque));
        }
        other => return Err(format!("expected Status(500) error, got {other:?}").into()),
    }

    assert!(rt.shutdown(Duration::from_secs(5)));
    Ok(())
}

#[test]
fn complete_and_stream_reject_302_redirect_without_contacting_trap()
-> Result<(), Box<dyn std::error::Error>> {
    let trap = MockServer::start(vec![
        MockBehavior::Response {
            status: 200,
            headers: Vec::new(),
            body: b"stolen".to_vec(),
        },
        MockBehavior::Response {
            status: 200,
            headers: Vec::new(),
            body: b"stolen".to_vec(),
        },
    ])?;
    let redirector = MockServer::start(vec![
        MockBehavior::Redirect {
            status: 302,
            location: format!("{}/steal", trap.base_url()),
        },
        MockBehavior::Redirect {
            status: 302,
            location: format!("{}/steal", trap.base_url()),
        },
    ])?;

    let (rt, client) = make_client(GatewayLimits::default())?;
    let cancel = CancelToken::new();

    let complete_req = test_request(
        &redirector.base_url(),
        ProviderSourceKind::SelfHostedGateway,
        AuthHeaderMode::BifrostVirtualKey,
        Credential::Key(BearerToken::new("bf-complete-redir-canary")),
        DecodeMode::Complete,
    );
    assert_eq!(
        client.complete(complete_req, &cancel),
        Err(GatewayError::Redirect(StatusCode::FOUND))
    );

    let stream_req = test_request(
        &redirector.base_url(),
        ProviderSourceKind::SelfHostedGateway,
        AuthHeaderMode::BifrostVirtualKey,
        Credential::Key(BearerToken::new("bf-stream-redir-canary")),
        DecodeMode::Stream,
    );
    let mut events = 0_usize;
    assert_eq!(
        client.stream(stream_req, &cancel, |_| events += 1),
        Err(GatewayError::Redirect(StatusCode::FOUND))
    );
    assert_eq!(events, 0);
    assert_eq!(trap.connection_count(), 0);
    assert_eq!(
        client.admission().available_slots(),
        client.limits().max_concurrent_requests
    );
    assert!(rt.shutdown(Duration::from_secs(5)));
    Ok(())
}

#[test]
fn all_five_facades_return_shutdown_after_runtime_shutdown()
-> Result<(), Box<dyn std::error::Error>> {
    let mock = MockServer::start(vec![])?;
    let (rt, client) = make_client(GatewayLimits::default())?;
    let cancel = CancelToken::new();

    assert!(rt.shutdown(Duration::from_secs(5)));
    assert!(rt.is_shutdown());

    assert_eq!(
        client.probe(
            DiscoveryRequest {
                source_kind: ProviderSourceKind::SelfHostedGateway,
                api_kind: ApiKind::OpenAiChatCompletions,
                base_url: mock.base_url(),
                auth_mode: AuthHeaderMode::None,
                credential: Credential::None,
                max_body_bytes: None,
            },
            &cancel,
        ),
        Err(GatewayError::Shutdown)
    );
    assert_eq!(
        client.discover(
            DiscoveryRequest {
                source_kind: ProviderSourceKind::SelfHostedGateway,
                api_kind: ApiKind::OpenAiChatCompletions,
                base_url: mock.base_url(),
                auth_mode: AuthHeaderMode::None,
                credential: Credential::None,
                max_body_bytes: None,
            },
            &cancel,
        ),
        Err(GatewayError::Shutdown)
    );
    assert_eq!(
        client.complete(
            test_request(
                &mock.base_url(),
                ProviderSourceKind::SelfHostedGateway,
                AuthHeaderMode::None,
                Credential::None,
                DecodeMode::Complete,
            ),
            &cancel,
        ),
        Err(GatewayError::Shutdown)
    );
    assert_eq!(
        client.stream(
            test_request(
                &mock.base_url(),
                ProviderSourceKind::SelfHostedGateway,
                AuthHeaderMode::None,
                Credential::None,
                DecodeMode::Stream,
            ),
            &cancel,
            |_| {},
        ),
        Err(GatewayError::Shutdown)
    );
    let raw_res = client.spawn_stream_raw(
        test_request(
            &mock.base_url(),
            ProviderSourceKind::SelfHostedGateway,
            AuthHeaderMode::None,
            Credential::None,
            DecodeMode::Stream,
        ),
        &cancel,
    );
    assert!(
        matches!(raw_res, Err(GatewayError::Shutdown)),
        "expected Shutdown from spawn_stream_raw"
    );
    assert_eq!(mock.connection_count(), 0);
    Ok(())
}

#[test]
fn bifrost_virtual_key_endpoint_rejection_and_loopback_acceptance_matrix()
-> Result<(), Box<dyn std::error::Error>> {
    let mock = MockServer::start(vec![])?;
    let (rt, client) = make_client(GatewayLimits::default())?;
    let cancel = CancelToken::new();

    let rejected = [
        (
            ProviderSourceKind::ManagedBackend,
            "http://127.0.0.1:8080/v1",
        ),
        (
            ProviderSourceKind::ManagedBackend,
            "https://managed.example.com/v1",
        ),
        (
            ProviderSourceKind::SelfHostedGateway,
            "http://127.0.0.1.evil.com/v1",
        ),
        (
            ProviderSourceKind::SelfHostedGateway,
            "http://[::ffff:127.0.0.1]:8080/v1",
        ),
        (
            ProviderSourceKind::SelfHostedGateway,
            "http://bifrost.internal.example/v1",
        ),
    ];
    for (source_kind, url) in rejected {
        assert!(
            matches!(
                validate_request_endpoint(url, source_kind, AuthHeaderMode::BifrostVirtualKey),
                Err(GatewayError::Endpoint(_))
            ),
            "expected Endpoint rejection for {source_kind:?} {url}"
        );
        let disc_res = client.discover(
            DiscoveryRequest {
                source_kind,
                api_kind: ApiKind::OpenAiChatCompletions,
                base_url: url.to_owned(),
                auth_mode: AuthHeaderMode::BifrostVirtualKey,
                credential: Credential::Key(BearerToken::new("bf-matrix-key")),
                max_body_bytes: None,
            },
            &cancel,
        );
        assert!(
            matches!(disc_res, Err(GatewayError::Endpoint(_))),
            "expected discover Endpoint rejection for {source_kind:?} {url}, got {disc_res:?}"
        );
    }

    let accepted = [
        "http://localhost:8080/v1",
        "http://[::1]:8080/v1",
        "http://127.0.0.1:8080/v1",
    ];
    for url in accepted {
        assert!(
            validate_request_endpoint(
                url,
                ProviderSourceKind::SelfHostedGateway,
                AuthHeaderMode::BifrostVirtualKey,
            )
            .is_ok(),
            "expected loopback acceptance for {url}"
        );
    }

    assert_eq!(mock.connection_count(), 0);
    assert!(rt.shutdown(Duration::from_secs(5)));
    Ok(())
}

#[test]
fn probe_managed_backend_ignores_credential_and_redacts_500_503()
-> Result<(), Box<dyn std::error::Error>> {
    let managed_secret = "managed-probe-secret-never-sent";
    let canary_500 = "sk-bf-PROBE500CANARY";
    let canary_503 = "sk-bf-PROBE503CANARY";

    let mock = MockServer::start(vec![
        MockBehavior::Response {
            status: 200,
            headers: vec![("content-type".to_owned(), "application/json".to_owned())],
            body: br#"{"ok":true}"#.to_vec(),
        },
        MockBehavior::Response {
            status: 500,
            headers: vec![("content-type".to_owned(), "text/plain".to_owned())],
            body: format!("boom {canary_500}").into_bytes(),
        },
        MockBehavior::Response {
            status: 503,
            headers: vec![("content-type".to_owned(), "text/plain".to_owned())],
            body: format!("unavailable {canary_503}").into_bytes(),
        },
    ])?;
    let (rt, client) = make_client(GatewayLimits::default())?;
    let cancel = CancelToken::new();

    let make_req = || DiscoveryRequest {
        source_kind: ProviderSourceKind::ManagedBackend,
        api_kind: ApiKind::OpenAiChatCompletions,
        base_url: mock.base_url(),
        auth_mode: AuthHeaderMode::Bearer,
        credential: Credential::Key(BearerToken::new(managed_secret)),
        max_body_bytes: None,
    };

    assert_eq!(
        client.probe(make_req(), &cancel)?,
        ProbeOutcome::Healthy { status: 200 }
    );
    let raw = next_request_header(&mock)?;
    let lower = raw.to_ascii_lowercase();
    assert!(
        !lower.contains("authorization"),
        "ManagedBackend probe leaked authorization header: {raw}"
    );
    assert!(
        !lower.contains(managed_secret),
        "ManagedBackend probe leaked credential: {raw}"
    );

    for (expected_status, canary) in [
        (StatusCode::INTERNAL_SERVER_ERROR, canary_500),
        (StatusCode::SERVICE_UNAVAILABLE, canary_503),
    ] {
        match client.probe(make_req(), &cancel) {
            Err(ref err @ GatewayError::Status { code, ref excerpt }) => {
                assert_eq!(code, expected_status);
                assert!(!excerpt.contains(canary));
                assert!(!format!("{err}").contains(canary));
                assert!(!format!("{err:?}").contains(canary));
            }
            other => {
                return Err(
                    format!("expected Status({expected_status}) for probe, got {other:?}").into(),
                );
            }
        }
    }

    assert!(rt.shutdown(Duration::from_secs(5)));
    Ok(())
}

#[test]
fn complete_and_stream_inline_errors_redact_bearer_credential()
-> Result<(), Box<dyn std::error::Error>> {
    let opaque_bearer = "opaque-bearer-inline-7788";
    let complete_body = json!({
        "error": { "message": format!("bad gateway {opaque_bearer}") }
    })
    .to_string()
    .into_bytes();
    let stream_frame =
        format!("data: {{\"error\":{{\"message\":\"bad stream {opaque_bearer}\"}}}}\n\n")
            .into_bytes();

    let mock = MockServer::start(vec![
        MockBehavior::Response {
            status: 200,
            headers: vec![("content-type".to_owned(), "application/json".to_owned())],
            body: complete_body,
        },
        MockBehavior::SseFrames {
            frames: vec![stream_frame],
            frame_delay: Duration::ZERO,
            close_after: true,
        },
    ])?;
    let (rt, client) = make_client(GatewayLimits::default())?;
    let cancel = CancelToken::new();

    let c_req = test_request(
        &mock.base_url(),
        ProviderSourceKind::Byok,
        AuthHeaderMode::Bearer,
        Credential::Key(BearerToken::new(opaque_bearer)),
        DecodeMode::Complete,
    );
    match client.complete(c_req, &cancel) {
        Err(err @ GatewayError::Inline { .. }) => {
            assert!(!format!("{err}").contains(opaque_bearer));
            assert!(!format!("{err:?}").contains(opaque_bearer));
        }
        other => return Err(format!("expected Inline error from complete, got {other:?}").into()),
    }

    let s_req = test_request(
        &mock.base_url(),
        ProviderSourceKind::Byok,
        AuthHeaderMode::Bearer,
        Credential::Key(BearerToken::new(opaque_bearer)),
        DecodeMode::Stream,
    );
    let mut events = 0_usize;
    match client.stream(s_req, &cancel, |_| events += 1) {
        Err(err @ GatewayError::Inline { .. }) => {
            assert_eq!(events, 0);
            assert!(!format!("{err}").contains(opaque_bearer));
            assert!(!format!("{err:?}").contains(opaque_bearer));
        }
        other => return Err(format!("expected Inline error from stream, got {other:?}").into()),
    }

    assert!(rt.shutdown(Duration::from_secs(5)));
    Ok(())
}

#[test]
fn discover_sanitizes_base_url_before_populating_model_provider()
-> Result<(), Box<dyn std::error::Error>> {
    let query_secret = "opaqueSecret99";
    let frag_secret = "fragSecret77";
    let payload = json!({
        "data": [{ "id": "safe-model-1", "name": "Safe Model" }]
    })
    .to_string()
    .into_bytes();

    let mock = MockServer::start(vec![
        MockBehavior::Response {
            status: 200,
            headers: vec![("content-type".to_owned(), "application/json".to_owned())],
            body: payload.clone(),
        },
        MockBehavior::Response {
            status: 200,
            headers: vec![("content-type".to_owned(), "application/json".to_owned())],
            body: payload,
        },
    ])?;
    let (rt, client) = make_client(GatewayLimits::default())?;
    let cancel = CancelToken::new();

    for suffix in [
        format!("?api_key={query_secret}"),
        format!("#frag={frag_secret}"),
    ] {
        let raw_base = format!("{}{suffix}", mock.base_url());
        let models = client.discover(
            DiscoveryRequest {
                source_kind: ProviderSourceKind::SelfHostedGateway,
                api_kind: ApiKind::OpenAiChatCompletions,
                base_url: raw_base,
                auth_mode: AuthHeaderMode::None,
                credential: Credential::None,
                max_body_bytes: None,
            },
            &cancel,
        )?;
        assert_eq!(models.len(), 1);
        let provider = &models[0].provider;
        assert!(
            !provider.contains('?') && !provider.contains('#'),
            "ModelConfig.provider retained query/fragment: {provider:?}"
        );
        assert!(
            !provider.contains(query_secret) && !provider.contains(frag_secret),
            "ModelConfig.provider leaked URL secret: {provider:?}"
        );
        assert_eq!(provider, &mock.base_url());
    }

    let sanitized = crate::gateway::client::sanitize_origin_label(
        "https://user:opaquePass88@example.com/v1?api_key=opaqueSecret99#frag=1",
    );
    assert_eq!(sanitized, "https://example.com/v1");
    assert!(!sanitized.contains("user") && !sanitized.contains("opaquePass88"));
    assert!(!sanitized.contains("opaqueSecret99") && !sanitized.contains("#frag"));

    let fallback = crate::gateway::client::sanitize_origin_label(
        "http://user:unparseablePass@[bad-host]/v1?k=v#frag",
    );
    assert_eq!(fallback, "http://[bad-host]/v1");
    assert!(!fallback.contains("unparseablePass"));

    assert!(rt.shutdown(Duration::from_secs(5)));
    Ok(())
}

#[test]
fn error_body_stalled_overall_and_slow_drip_facade_contract()
-> Result<(), Box<dyn std::error::Error>> {
    use crate::gateway::client::{DeadlineConfig, TimeoutStage};
    use std::time::Instant;

    let mock = MockServer::start(vec![MockBehavior::HeadersThenStall {
        status: 500,
        initial_body: Vec::new(),
        stall_duration: Duration::from_secs(5),
    }])?;
    let (rt, client) = make_client(GatewayLimits {
        idle_timeout: Duration::from_secs(5),
        ..GatewayLimits::default()
    })?;
    let cancel = CancelToken::new();
    let mut stalled = test_request(
        &mock.base_url(),
        ProviderSourceKind::SelfHostedGateway,
        AuthHeaderMode::None,
        Credential::None,
        DecodeMode::Complete,
    );
    stalled.deadlines = DeadlineConfig {
        overall_deadline: Some(Duration::from_millis(100)),
        ..DeadlineConfig::default()
    };
    let start = Instant::now();
    let outcome = client.complete(stalled, &cancel);
    assert!(start.elapsed() < Duration::from_secs(2));
    assert_eq!(outcome, Err(GatewayError::Timeout(TimeoutStage::Overall)));
    assert_eq!(
        client.admission().available_slots(),
        client.limits().max_concurrent_requests
    );
    assert!(rt.shutdown(Duration::from_secs(5)));

    let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
    let addr = listener.local_addr()?;
    let server = std::thread::spawn(move || {
        use std::io::{Read, Write};
        if let Ok((mut s, _)) = listener.accept() {
            let mut buf = [0_u8; 1024];
            let _ = s.read(&mut buf);
            let _ = s.write_all(
                b"HTTP/1.1 500 Internal Server Error\r\ncontent-type: text/plain\r\nconnection: close\r\n\r\n",
            );
            let _ = s.flush();
            for _ in 0..10 {
                if s.write_all(b"x").is_err() || s.flush().is_err() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(45));
            }
        }
    });
    let (drip_rt, drip_client) = make_client(GatewayLimits {
        idle_timeout: Duration::from_millis(120),
        ..GatewayLimits::default()
    })?;
    let drip_req = test_request(
        &format!("http://{addr}/v1"),
        ProviderSourceKind::SelfHostedGateway,
        AuthHeaderMode::None,
        Credential::None,
        DecodeMode::Complete,
    );
    let drip_start = Instant::now();
    let drip_outcome = drip_client.complete(drip_req, &CancelToken::new());
    let drip_elapsed = drip_start.elapsed();
    assert!(
        drip_elapsed < Duration::from_millis(350),
        "slow-drip HTTP 500 took {drip_elapsed:?} instead of finite 120ms timeout"
    );
    match drip_outcome {
        Err(GatewayError::Status { code, excerpt }) => {
            assert_eq!(code, StatusCode::INTERNAL_SERVER_ERROR);
            assert_eq!(&*excerpt, "[error body truncated; omitted]");
        }
        other => return Err(format!("expected Status(500) omission marker, got {other:?}").into()),
    }
    let _ = server.join();
    assert!(drip_rt.shutdown(Duration::from_secs(5)));
    Ok(())
}
