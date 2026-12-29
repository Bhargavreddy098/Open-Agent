//! Unit tests for `gateway::discovery`.

use super::*;
use serde_json::json;

#[test]
fn parses_openrouter_pricing_and_capabilities() {
    let payload = json!({
        "data": [{
            "id": "anthropic/claude-sonnet-4",
            "name": "Claude Sonnet 4",
            "context_length": 200_000,
            "top_provider": { "max_completion_tokens": 16384 },
            "architecture": { "input_modalities": ["text", "image"] },
            "supported_parameters": ["tools", "reasoning", "temperature"],
            "pricing": { "prompt": "0.000003", "completion": "0.000015" }
        }]
    });
    let models = parse_models_payload(
        "OpenRouter",
        &ProviderId::new("prov-or"),
        ApiKind::OpenAiChatCompletions,
        "https://openrouter.ai/api/v1",
        &payload,
    );
    assert_eq!(models.len(), 1);
    let m = &models[0];
    assert_eq!(m.context_length, Some(200_000));
    assert_eq!(m.max_output_tokens, Some(16_384));
    assert!(m.capabilities.vision_input);
    assert!(m.capabilities.reasoning);
    assert!(!m.capabilities.supports_top_p);
    assert_eq!(
        m.pricing.map(|p| p.input_usd_micros_per_million),
        Some(3_000_000)
    );
}

#[test]
fn parses_gemini_and_filters_non_generate_content_models() {
    let payload = json!({
        "models": [
            {
                "name": "models/gemini-2.5-flash",
                "displayName": "Gemini 2.5 Flash",
                "inputTokenLimit": 1_048_576,
                "outputTokenLimit": 65536,
                "supportedGenerationMethods": ["generateContent", "countTokens"]
            },
            {
                "name": "models/text-embedding-004",
                "supportedGenerationMethods": ["embedContent"]
            }
        ]
    });
    let models = parse_models_payload(
        "Gemini",
        &ProviderId::new("prov-gm"),
        ApiKind::GeminiGenerateContent,
        "https://generativelanguage.googleapis.com",
        &payload,
    );
    assert_eq!(models.len(), 1);
    assert_eq!(models[0].id, "gemini-2.5-flash");
    assert_eq!(models[0].context_length, Some(1_048_576));
    assert_eq!(models[0].max_output_tokens, Some(65_536));
}

#[test]
fn discovery_endpoint_matches_native_paths() {
    let (u, h) = discovery_endpoint("https://api.anthropic.com", ApiKind::AnthropicMessages);
    assert_eq!(u, "https://api.anthropic.com/v1/models");
    assert_eq!(h[0].0, "anthropic-version");

    let (g, _) = discovery_endpoint(
        "https://generativelanguage.googleapis.com",
        ApiKind::GeminiGenerateContent,
    );
    assert_eq!(g, "https://generativelanguage.googleapis.com/v1beta/models");
}

#[test]
fn url_normalize_strips_query_fragment_and_handles_v1beta_case_insensitive() {
    let normalized = crate::agent::normalize_api_base("https://api.openai.com/v1?key=leaked#frag");
    assert!(
        !normalized.contains('?') && !normalized.contains('#'),
        "expected query/fragment stripped, got {normalized}"
    );
    let (g, _) = discovery_endpoint(
        "https://generativelanguage.googleapis.com/V1BETA",
        ApiKind::GeminiGenerateContent,
    );
    assert_eq!(g, "https://generativelanguage.googleapis.com/v1beta/models");
    let (a, _) = discovery_endpoint(
        "https://api.anthropic.com/anthropic",
        ApiKind::AnthropicMessages,
    );
    assert_eq!(a, "https://api.anthropic.com/v1/models");
}

#[test]
fn discovery_supported_parameters_derives_parallel_tool_calls_and_stream_usage() {
    let payload = json!({
        "data": [{
            "id": "openai/gpt-4o",
            "name": "GPT-4o",
            "supported_parameters": ["tools", "temperature"]
        }]
    });
    let models = parse_models_payload(
        "OpenRouter",
        &ProviderId::new("prov-or"),
        ApiKind::OpenAiChatCompletions,
        "https://openrouter.ai/api/v1",
        &payload,
    );
    assert_eq!(models.len(), 1);
    assert!(
        !models[0].capabilities.parallel_tool_calls,
        "expected parallel_tool_calls=false when absent from supported_parameters"
    );
    assert!(
        !models[0].capabilities.stream_usage,
        "expected stream_usage=false when stream_options absent from supported_parameters"
    );
}

#[test]
fn localhost_bifrost_models_keep_stream_usage_enabled() {
    let payload = json!({
        "data": [
            { "id": "freepi/deepseek-v4.1-flash", "owned_by": "freepi" }
        ]
    });
    let models = parse_models_payload(
        "Bifrost (Local)",
        &ProviderId::new("prov-bf"),
        ApiKind::OpenAiChatCompletions,
        "http://127.0.0.1:8080/v1",
        &payload,
    );
    assert_eq!(models.len(), 1);
    assert!(models[0].capabilities.stream_usage);
    assert!(crate::agent::is_stream_options_error(
        400,
        "unknown field: stream_options"
    ));
}

#[test]
fn health_endpoint_and_probe_respect_source_kind_and_no_redirects() -> Result<(), String> {
    use openagent_protocol::ProviderSourceKind;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    assert_eq!(
        liveness_endpoint(
            ProviderSourceKind::SelfHostedGateway,
            "http://127.0.0.1:8080/v1"
        )
        .as_deref(),
        Some("http://127.0.0.1:8080/health")
    );
    assert_eq!(
        liveness_endpoint(
            ProviderSourceKind::ManagedBackend,
            "http://127.0.0.1:8787/v1"
        )
        .as_deref(),
        Some("http://127.0.0.1:8787/healthz")
    );
    assert_eq!(
        liveness_endpoint(ProviderSourceKind::Byok, "https://api.openai.com/v1"),
        None
    );
    assert_eq!(
        readiness_endpoint(
            ProviderSourceKind::ManagedBackend,
            "http://127.0.0.1:8787/v1"
        ),
        Ok("http://127.0.0.1:8787/v1/health".to_owned())
    );
    assert_eq!(
        readiness_endpoint(
            ProviderSourceKind::SelfHostedGateway,
            "http://127.0.0.1:8080/v1"
        ),
        Err(ReadinessEndpointError::UnsupportedForSelfHostedGateway)
    );

    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    let addr = listener.local_addr().map_err(|e| e.to_string())?;
    let handle = std::thread::spawn(move || {
        let responses = [
            (200, r#"{"components":{"db_pings":"ok"},"status":"ok"}"#),
            (404, r#"{"error":"not found"}"#),
            (405, r#"{"error":"method not allowed"}"#),
            (503, r#"{"error":"down"}"#),
            (302, ""),
        ];
        for (idx, (code, body)) in responses.into_iter().enumerate() {
            let Ok((mut s, _)) = listener.accept() else {
                break;
            };
            let mut buf = [0u8; 1024];
            let n = s.read(&mut buf).unwrap_or(0);
            if idx == 0 {
                let req = String::from_utf8_lossy(&buf[..n]).to_lowercase();
                assert!(
                    !req.contains("x-bf-vk") && !req.contains("bf-test-secret"),
                    "SelfHostedGateway /health probe must not send credentials: {req}"
                );
            }
            let extra = if code == 302 {
                "Location: http://127.0.0.1:1/steal\r\n"
            } else {
                ""
            };
            let resp = format!(
                "HTTP/1.1 {code} TEST\r\ncontent-type: application/json\r\n{extra}content-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = s.write_all(resp.as_bytes());
        }
    });

    let base = format!("http://{addr}/v1");
    assert!(
        probe_gateway_health(
            &base,
            ProviderSourceKind::SelfHostedGateway,
            Some("bf-test-secret"),
            AuthHeaderMode::BifrostVirtualKey
        )
        .is_ok()
    );
    // 404 and 405 on /health are non-fatal so discovery proceeds to /v1/models.
    for _ in 0..2 {
        assert!(
            probe_gateway_health(
                &base,
                ProviderSourceKind::SelfHostedGateway,
                Some("bf-test-secret"),
                AuthHeaderMode::BifrostVirtualKey
            )
            .is_ok()
        );
    }
    assert!(
        probe_gateway_health(
            &base,
            ProviderSourceKind::SelfHostedGateway,
            Some("bf-test-secret"),
            AuthHeaderMode::BifrostVirtualKey
        )
        .is_err()
    );
    let redir_err = probe_gateway_health(
        &base,
        ProviderSourceKind::SelfHostedGateway,
        Some("bf-test-secret"),
        AuthHeaderMode::BifrostVirtualKey,
    )
    .err()
    .unwrap_or_default();
    assert!(redir_err.contains("302"));
    assert!(!redir_err.contains("bf-test-secret"));
    let _ = handle.join();
    Ok(())
}

#[test]
fn discovery_preserves_existing_caps_when_supported_parameters_omits_openrouter_keys() {
    let payload = json!({
        "data": [{
            "id": "deepseek/deepseek-r1",
            "name": "DeepSeek R1",
            "supported_parameters": ["max_tokens"]
        }]
    });
    let models = parse_models_payload(
        "Custom Proxy",
        &ProviderId::new("prov-custom"),
        ApiKind::OpenAiChatCompletions,
        "http://127.0.0.1:8080/v1",
        &payload,
    );
    assert_eq!(models.len(), 1);
    let caps = models[0].capabilities;
    let baseline =
        ModelCapabilities::conservative_for(ApiKind::OpenAiChatCompletions, "deepseek/deepseek-r1");
    assert_eq!(caps.tools, baseline.tools);
    assert_eq!(caps.parallel_tool_calls, baseline.parallel_tool_calls);
    assert_eq!(caps.stream_usage, baseline.stream_usage);
    assert_eq!(caps.reasoning, baseline.reasoning);
    assert_eq!(caps.supports_temperature, baseline.supports_temperature);
    assert_eq!(caps.supports_top_p, baseline.supports_top_p);
    assert_eq!(caps.supports_stop, baseline.supports_stop);
    assert!(caps.reasoning);
}
