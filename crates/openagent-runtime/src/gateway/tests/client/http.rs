//! Tests for Phase 2 Task 7 shared async HTTP transport, auth helpers,
//! redirect rejection, endpoint validation, error body bounds, and deadlines.

use crate::agent::{auth_header, openrouter_extra_headers, try_apply_auth};
use crate::gateway::client::http::{
    ResponseStatusClass, build_async_client, classify_response_status, read_truncated_error_body,
    require_credential, send_with_deadlines, try_apply_auth_async, validate_request_endpoint,
};
use crate::gateway::client::{
    CancelToken, Credential, GatewayError, GatewayLimits, MAX_ERROR_EXCERPT_CHARS,
};
use crate::gateway::tests::mock_http::{MockBehavior, MockServer};
use openagent_protocol::{AuthHeaderMode, BearerToken, ProviderSourceKind};
use reqwest::StatusCode;
use std::time::Duration;

fn build_rt() -> Result<tokio::runtime::Runtime, std::io::Error> {
    tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .enable_time()
        .build()
}

fn header_map_for_blocking(
    mode: AuthHeaderMode,
    key: Option<&str>,
    base_url: &str,
) -> Result<reqwest::header::HeaderMap, Box<dyn std::error::Error>> {
    let client = reqwest::blocking::Client::new();
    let req = try_apply_auth(
        client.get(format!("{base_url}/models")),
        key,
        mode,
        base_url,
    )?;
    Ok(req.build()?.headers().clone())
}

fn header_map_for_async(
    mode: AuthHeaderMode,
    credential: &Credential,
    base_url: &str,
) -> Result<reqwest::header::HeaderMap, Box<dyn std::error::Error>> {
    let client = reqwest::Client::new();
    let req = try_apply_auth_async(
        client.get(format!("{base_url}/models")),
        credential,
        mode,
        base_url,
    )?;
    Ok(req.build()?.headers().clone())
}

#[test]
fn auth_header_table_matches_all_modes() -> Result<(), Box<dyn std::error::Error>> {
    let key = "test-secret-token";
    let expected = [
        (
            AuthHeaderMode::BifrostVirtualKey,
            Some(("x-bf-vk", key.to_owned())),
        ),
        (
            AuthHeaderMode::ApiKeyHeader,
            Some(("x-api-key", key.to_owned())),
        ),
        (
            AuthHeaderMode::GoogleApiKeyHeader,
            Some(("x-goog-api-key", key.to_owned())),
        ),
        (AuthHeaderMode::None, None),
        (
            AuthHeaderMode::Bearer,
            Some(("authorization", format!("Bearer {key}"))),
        ),
    ];

    for (mode, want) in expected {
        assert_eq!(
            auth_header(mode, key),
            Ok(want.clone()),
            "auth_header mismatch for {mode:?}"
        );

        let blocking_headers =
            header_map_for_blocking(mode, Some(key), "https://api.example.com/v1")?;
        let cred = Credential::Key(BearerToken::new(key));
        let async_headers = header_map_for_async(mode, &cred, "https://api.example.com/v1")?;
        assert_eq!(
            blocking_headers, async_headers,
            "blocking vs async header parity mismatch for {mode:?}"
        );
        if let Some((name, val)) = want {
            let hv = async_headers
                .get(name)
                .ok_or_else(|| format!("missing header {name} for {mode:?}"))?;
            assert_eq!(hv.to_str()?, val);
            assert!(
                hv.is_sensitive(),
                "auth header {name} must be marked sensitive"
            );
        } else {
            assert!(async_headers.get("authorization").is_none());
            assert!(async_headers.get("x-api-key").is_none());
            assert!(async_headers.get("x-bf-vk").is_none());
            assert!(async_headers.get("x-goog-api-key").is_none());
        }
    }

    // OpenRouter extra headers: only on https:// openrouter.ai (exact or subdomain).
    let expected_or = vec![
        ("HTTP-Referer", "https://github.com/openagent/desktop"),
        ("X-Title", "openagent"),
    ];
    assert_eq!(
        openrouter_extra_headers("https://openrouter.ai/api/v1"),
        expected_or
    );
    assert_eq!(
        openrouter_extra_headers("https://api.openrouter.ai/api/v1"),
        expected_or
    );
    assert_eq!(
        openrouter_extra_headers("http://openrouter.ai/api/v1"),
        Vec::<(&str, &str)>::new()
    );
    assert_eq!(
        openrouter_extra_headers("https://openrouter.ai.evil.com/api/v1"),
        Vec::<(&str, &str)>::new()
    );
    assert_eq!(
        openrouter_extra_headers("https://evil-openrouter.ai/api/v1"),
        Vec::<(&str, &str)>::new()
    );

    let or_blocking = header_map_for_blocking(
        AuthHeaderMode::Bearer,
        Some("  padded-key  "),
        "https://openrouter.ai/api/v1",
    )?;
    let or_async = header_map_for_async(
        AuthHeaderMode::Bearer,
        &Credential::Key(BearerToken::new("  padded-key  ")),
        "https://openrouter.ai/api/v1",
    )?;
    assert_eq!(or_blocking, or_async);
    assert_eq!(
        or_async.get("http-referer").and_then(|v| v.to_str().ok()),
        Some("https://github.com/openagent/desktop")
    );
    assert_eq!(
        or_async.get("x-title").and_then(|v| v.to_str().ok()),
        Some("openagent")
    );
    assert_eq!(
        or_async.get("authorization").and_then(|v| v.to_str().ok()),
        Some("Bearer padded-key")
    );

    // require_credential rejects missing credentials for authenticated modes.
    assert!(require_credential(&Credential::None, AuthHeaderMode::None).is_ok());
    assert!(matches!(
        require_credential(&Credential::None, AuthHeaderMode::Bearer),
        Err(GatewayError::Credential(_))
    ));
    assert!(
        require_credential(
            &Credential::Key(BearerToken::new(key)),
            AuthHeaderMode::Bearer
        )
        .is_ok()
    );

    Ok(())
}

#[test]
fn bifrost_virtual_key_rejected_over_remote_http() -> Result<(), Box<dyn std::error::Error>> {
    let mock = MockServer::start(vec![MockBehavior::Response {
        status: 200,
        headers: Vec::new(),
        body: b"{}".to_vec(),
    }])?;

    // Remote plaintext http:// with SelfHostedGateway + BifrostVirtualKey -> Endpoint.
    let remote_http = validate_request_endpoint(
        "http://bifrost.internal.example/v1/chat/completions",
        ProviderSourceKind::SelfHostedGateway,
        AuthHeaderMode::BifrostVirtualKey,
    );
    assert!(
        matches!(remote_http, Err(GatewayError::Endpoint(_))),
        "expected Endpoint error, got {remote_http:?}"
    );

    // Byok with BifrostVirtualKey even on loopback/https -> Endpoint.
    let byok_loopback = validate_request_endpoint(
        &format!("{}/chat/completions", mock.base_url()),
        ProviderSourceKind::Byok,
        AuthHeaderMode::BifrostVirtualKey,
    );
    assert!(
        matches!(byok_loopback, Err(GatewayError::Endpoint(_))),
        "expected Endpoint error for Byok + BifrostVirtualKey, got {byok_loopback:?}"
    );

    let byok_https = validate_request_endpoint(
        "https://bifrost.company.com/v1/chat/completions",
        ProviderSourceKind::Byok,
        AuthHeaderMode::BifrostVirtualKey,
    );
    assert!(
        matches!(byok_https, Err(GatewayError::Endpoint(_))),
        "expected Endpoint error for Byok https + BifrostVirtualKey, got {byok_https:?}"
    );

    // Valid SelfHostedGateway + BifrostVirtualKey on loopback http:// and remote https://.
    assert!(
        validate_request_endpoint(
            &format!("{}/chat/completions", mock.base_url()),
            ProviderSourceKind::SelfHostedGateway,
            AuthHeaderMode::BifrostVirtualKey,
        )
        .is_ok()
    );
    assert!(
        validate_request_endpoint(
            "https://bifrost.company.com/v1/chat/completions",
            ProviderSourceKind::SelfHostedGateway,
            AuthHeaderMode::BifrostVirtualKey,
        )
        .is_ok()
    );

    assert_eq!(mock.connection_count(), 0);
    Ok(())
}

#[test]
fn redirect_response_is_rejected_without_following() -> Result<(), Box<dyn std::error::Error>> {
    let trap = MockServer::start(vec![MockBehavior::Response {
        status: 200,
        headers: Vec::new(),
        body: b"stolen".to_vec(),
    }])?;
    let redirector = MockServer::start(vec![MockBehavior::Redirect {
        status: 302,
        location: format!("{}/steal", trap.base_url()),
    }])?;

    let rt = build_rt()?;
    let limits = GatewayLimits::default();
    let client = build_async_client(&limits)?;
    let cancel = CancelToken::new();
    let rt_cancel = CancelToken::new();
    let cred = Credential::Key(BearerToken::new("bf-secret-redirect-canary"));

    let resp = rt.block_on(send_with_deadlines(
        try_apply_auth_async(
            client.get(format!("{}/models", redirector.base_url())),
            &cred,
            AuthHeaderMode::BifrostVirtualKey,
            &redirector.base_url(),
        )?,
        Duration::from_secs(5),
        None,
        &cancel,
        &rt_cancel,
        &cred,
    ))?;

    assert_eq!(
        classify_response_status(resp.status()),
        ResponseStatusClass::Redirect(StatusCode::FOUND)
    );
    let err = GatewayError::Redirect(resp.status());
    assert_eq!(err, GatewayError::Redirect(StatusCode::FOUND));
    assert_eq!(trap.connection_count(), 0);
    Ok(())
}

#[test]
fn endpoint_validation_matches_blocking_path() {
    let cases = [
        (
            "http://127.0.0.1:8080/v1",
            ProviderSourceKind::SelfHostedGateway,
            true,
        ),
        (
            "http://localhost:8080/v1",
            ProviderSourceKind::SelfHostedGateway,
            true,
        ),
        (
            "http://[::1]:8080/v1",
            ProviderSourceKind::SelfHostedGateway,
            true,
        ),
        ("https://api.openai.com/v1", ProviderSourceKind::Byok, true),
        (
            "https://gw.company.com/v1",
            ProviderSourceKind::SelfHostedGateway,
            true,
        ),
        (
            "http://gw.company.com/v1",
            ProviderSourceKind::SelfHostedGateway,
            false,
        ),
        (
            "http://user:pass@127.0.0.1:8080/v1",
            ProviderSourceKind::SelfHostedGateway,
            false,
        ),
        (
            "http://user:pass@api.openai.com/v1",
            ProviderSourceKind::Byok,
            false,
        ),
        ("file:///etc/passwd", ProviderSourceKind::Byok, false),
        ("ftp://example.com/v1", ProviderSourceKind::Byok, false),
        ("", ProviderSourceKind::Byok, false),
    ];

    for (url, source_kind, should_succeed) in cases {
        let blocking = crate::agent::validate_gateway_endpoint(url, source_kind);
        let async_res = validate_request_endpoint(url, source_kind, AuthHeaderMode::Bearer);
        assert_eq!(
            blocking.is_ok(),
            should_succeed,
            "blocking mismatch for {url} ({source_kind:?}): {blocking:?}"
        );
        assert_eq!(
            async_res.is_ok(),
            should_succeed,
            "async mismatch for {url} ({source_kind:?}): {async_res:?}"
        );
        if !should_succeed {
            assert!(matches!(async_res, Err(GatewayError::Endpoint(_))));
        }
    }
}

#[test]
fn error_body_is_capped_and_redacted() -> Result<(), Box<dyn std::error::Error>> {
    let pattern_canary = "sk-bf-CANARYPATTERN999888";
    let custom_secret = "opaque-custom-active-credential-XYZ777";
    let mut body = format!("upstream rejected {pattern_canary} and active={custom_secret} pad=");
    let cap = 2048_usize;
    body.push_str(&"x".repeat(cap + 1024));

    let mock = MockServer::start(vec![MockBehavior::Response {
        status: 500,
        headers: vec![("content-type".to_owned(), "text/plain".to_owned())],
        body: body.into_bytes(),
    }])?;

    let rt = build_rt()?;
    let limits = GatewayLimits::default();
    let client = build_async_client(&limits)?;
    let cancel = CancelToken::new();
    let rt_cancel = CancelToken::new();
    let cred = Credential::Key(BearerToken::new(custom_secret));

    let mut resp = rt.block_on(send_with_deadlines(
        client.get(format!("{}/chat/completions", mock.base_url())),
        Duration::from_secs(5),
        None,
        &cancel,
        &rt_cancel,
        &cred,
    ))?;
    assert_eq!(
        classify_response_status(resp.status()),
        ResponseStatusClass::Error(StatusCode::INTERNAL_SERVER_ERROR)
    );

    let scrubbed = rt.block_on(read_truncated_error_body(
        &mut resp,
        cap,
        Duration::from_secs(5),
        None,
        &cancel,
        &rt_cancel,
        &cred,
    ))?;
    assert!(
        scrubbed.len() <= cap,
        "scrubbed body len {} exceeded cap {cap}",
        scrubbed.len()
    );
    assert!(!scrubbed.contains(pattern_canary));
    assert!(!scrubbed.contains(custom_secret));

    let err = GatewayError::status(StatusCode::INTERNAL_SERVER_ERROR, &scrubbed);
    match &err {
        GatewayError::Status { code, excerpt, .. } => {
            assert_eq!(*code, StatusCode::INTERNAL_SERVER_ERROR);
            assert!(excerpt.chars().count() <= MAX_ERROR_EXCERPT_CHARS);
            assert!(!excerpt.contains(pattern_canary));
            assert!(!excerpt.contains(custom_secret));
        }
        other => return Err(format!("expected Status error, got {other:?}").into()),
    }

    Ok(())
}

#[test]
fn auth_header_rejects_unknown_mode_instead_of_sending_bearer() {
    let err = crate::agent::auth_header_for_mode_str("future_unknown_mtls", "sk-secret");
    assert!(
        err.is_err(),
        "unknown auth mode must return Err(UnsupportedAuthMode), got {err:?}"
    );
    assert!(serde_json::from_str::<AuthHeaderMode>("\"future_unknown_mtls\"").is_err());
}

#[test]
fn f_new_2_scrub_with_credential_uses_global_registry() {
    let registered = "reg_fnew2_canary_value_987654";
    crate::telemetry::register_redaction_value(registered);
    let cred = Credential::Key(BearerToken::new("active_fnew2_cred_123456"));
    let scrubbed = crate::gateway::client::http::scrub_with_credential(
        &format!("err active_fnew2_cred_123456 and {registered}"),
        &cred,
    );
    assert!(
        !scrubbed.contains("active_fnew2_cred_123456"),
        "active credential leaked: {scrubbed}"
    );
    assert!(
        !scrubbed.contains(registered),
        "global registry secret leaked via scrub_with_credential: {scrubbed}"
    );
}
