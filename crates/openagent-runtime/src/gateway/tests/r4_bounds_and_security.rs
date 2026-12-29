//! Batch R4 RED→GREEN tests: bounded blocking SSE framing (`R-C7`), bounded
//! non-2xx error body reads (`R-I13`), discovery pagination & token redaction
//! (`R-I14`), and `estimate_event_bytes` provenance accounting (`R-I15`).

use super::mock_http::{MockBehavior, MockServer};
use super::target_for;
use crate::gateway::NormalizedStreamEvent;
use crate::gateway::client::admission::estimate_event_bytes;
use crate::gateway::transport::{
    GatewayExecutionConfig, ProviderFallbackTarget, execute_gateway_stream,
};
use openagent_protocol::AuthHeaderMode;
use openagent_protocol::messages::{ApiKind, OpaqueBlock};
use serde_json::json;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

#[test]
fn r4_c7_blocking_transport_rejects_unbounded_sse_data_lines()
-> Result<(), Box<dyn std::error::Error>> {
    // 5000 individually valid `data: x` lines forming ONE giant SSE frame must be rejected
    // by the bounded blocking SSE decoder before accumulating indefinitely.
    let mut frame = Vec::new();
    for _ in 0..5_000 {
        frame.extend_from_slice(b"data: a\n");
    }
    frame.extend_from_slice(b"\n");
    let mock = MockServer::start(vec![MockBehavior::SseFrames {
        frames: vec![frame],
        frame_delay: Duration::ZERO,
        close_after: true,
    }])?;
    let mut target = target_for(
        "p-sse",
        ApiKind::OpenAiChatCompletions,
        &mock.base_url(),
        "gpt-4o",
    );
    target.auth_mode = AuthHeaderMode::None;
    let res = execute_gateway_stream(
        ProviderFallbackTarget {
            target,
            source_kind: openagent_protocol::ProviderSourceKind::Byok,
            connection_id: None,
            api_key: None,
            pricing: None,
        },
        &[],
        &[],
        "",
        &[],
        &GatewayExecutionConfig::default(),
        0,
        None,
        &AtomicBool::new(false),
        |_| {},
    );
    assert!(
        res.is_err(),
        "R-C7: blocking transport must reject SSE frame exceeding max_data_lines"
    );
    let err = res.err().unwrap_or_default();
    assert!(
        err.to_ascii_lowercase().contains("sse")
            || err.to_ascii_lowercase().contains("data")
            || err.to_ascii_lowercase().contains("limit")
            || err.to_ascii_lowercase().contains("exceed"),
        "expected SSE bound error, got: {err}"
    );
    Ok(())
}

#[test]
fn r4_i13_blocking_transport_bounds_non_2xx_error_body() -> Result<(), Box<dyn std::error::Error>> {
    let huge_body = vec![b'E'; 256 * 1024];
    let mock = MockServer::start(vec![MockBehavior::Response {
        status: 400,
        headers: vec![("content-type".to_owned(), "text/plain".to_owned())],
        body: huge_body,
    }])?;
    let mut target = target_for(
        "p-err",
        ApiKind::OpenAiChatCompletions,
        &mock.base_url(),
        "gpt-4o",
    );
    target.auth_mode = AuthHeaderMode::None;
    let res = execute_gateway_stream(
        ProviderFallbackTarget {
            target,
            source_kind: openagent_protocol::ProviderSourceKind::Byok,
            connection_id: None,
            api_key: None,
            pricing: None,
        },
        &[],
        &[],
        "",
        &[],
        &GatewayExecutionConfig::default(),
        0,
        None,
        &AtomicBool::new(false),
        |_| {},
    );
    let err = res.err().unwrap_or_default();
    assert!(
        err.contains("HTTP 400") && err.len() < 1024,
        "R-I13: non-2xx error message must be bounded, got len={}",
        err.len()
    );
    Ok(())
}

#[test]
fn r4_i15_estimate_event_bytes_counts_opaque_provenance_fields() {
    let small = OpaqueBlock::new("p", ApiKind::AnthropicMessages, "thinking", json!({}));
    let with_prov = small
        .clone()
        .with_provenance(Some("c".repeat(2_000)), Some("m".repeat(1_000)));
    let small_bytes = estimate_event_bytes(&NormalizedStreamEvent::OpaqueBlockComplete(small));
    let prov_bytes = estimate_event_bytes(&NormalizedStreamEvent::OpaqueBlockComplete(with_prov));
    assert!(
        prov_bytes >= small_bytes + 3_000,
        "R-I15: estimate_event_bytes must account for connection_id and model_id ({small_bytes} vs {prov_bytes})"
    );
}

#[test]
fn r4_i13_error_body_scrubs_before_truncating_and_i14_redacts_page_token()
-> Result<(), Box<dyn std::error::Error>> {
    let secret = "opaque-boundary-secret-ZZZ999";
    let mut text_body = "x".repeat(390);
    text_body.push_str(secret);
    text_body.push_str(" trailing");
    let mock = MockServer::start(vec![MockBehavior::Response {
        status: 401,
        headers: vec![("content-type".to_owned(), "text/plain".to_owned())],
        body: text_body.into_bytes(),
    }])?;
    let mut target = target_for(
        "p-scrub",
        ApiKind::OpenAiChatCompletions,
        &mock.base_url(),
        "gpt-4o",
    );
    target.auth_mode = AuthHeaderMode::Bearer;
    let res = execute_gateway_stream(
        ProviderFallbackTarget {
            target,
            source_kind: openagent_protocol::ProviderSourceKind::Byok,
            connection_id: None,
            api_key: Some(secret.to_owned()),
            pricing: None,
        },
        &[],
        &[],
        "",
        &[],
        &GatewayExecutionConfig::default(),
        0,
        None,
        &AtomicBool::new(false),
        |_| {},
    );
    let err = res.err().unwrap_or_default();
    assert!(
        !err.contains("opaque-boundary-secret"),
        "R-I13: partial secret prefix spanning char 400 must be redacted: {err}"
    );

    let url_err = crate::secrets::redact_secrets(
        "error sending request for url (https://example.com/v1beta/models?pageToken=SUPER_SECRET_PAGE_TOKEN_123)",
    );
    assert!(
        !url_err.contains("SUPER_SECRET_PAGE_TOKEN_123"),
        "R-I14: pageToken query value must be redacted: {url_err}"
    );
    Ok(())
}

#[test]
fn r4_c7_bounded_sse_split_crlf_exact_boundary() -> Result<(), Box<dyn std::error::Error>> {
    let mut sse = crate::gateway::sse::BoundedSseDecoder::new(5, 64, 8);
    assert_eq!(sse.push_chunk("data:\r")?, Vec::new());
    assert_eq!(sse.push_chunk("\n")?, Vec::new());
    let frames = sse.push_chunk("\n")?;
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0].data, "");
    Ok(())
}
