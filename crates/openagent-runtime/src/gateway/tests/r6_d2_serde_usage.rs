//! Batch R6 tests: D2 oversized structured JSON error & multimodal/depth
//! diagnostics (`R-I1`), strict Serde exclusivity & aliases (`R-I2`, `R-I3`),
//! recursive bounded `NormalizedUsage::merge_from_bounded` (`R-I4`), genuine
//! `DecodedCompletion::Unrecognized` (`R-I16`), and streaming-disabled pre-I/O
//! rejection (`R-I17`).

use super::mock_http::{MockBehavior, MockServer};
use super::target_for;
use crate::gateway::NormalizedUsage;
use crate::gateway::client::{
    CancelToken, Credential, DeadlineConfig, DecodeMode, DecodedCompletion, GatewayClient,
    GatewayLimits, GatewayRequest, GatewayRuntime,
};
use crate::gateway::transport::{
    ConversionDiagnostic, compute_cost_micros, openai_messages_to_canonical_with_diagnostics,
    try_openai_messages_to_canonical_for_provider,
};
use crate::gateway::{CompileOptions, ProviderAdapter};
use openagent_protocol::messages::{ApiKind, ToolCallBlock, ToolResultBlock};
use openagent_protocol::{AuthHeaderMode, FreehandConfig, ProviderSourceKind};
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;

#[test]
fn r6_i1_oversized_structured_json_errors_instead_of_truncating() {
    let big_obj = json!({
        "role": "tool",
        "tool_call_id": "tc_big",
        "content": { "blob": "A".repeat(270 * 1024) }
    });
    let res = try_openai_messages_to_canonical_for_provider(std::slice::from_ref(&big_obj), None);
    assert!(
        res.is_err(),
        "R-I1 (D2): oversized structured JSON tool result must return Err, not truncate"
    );
    let non_fallible = openai_messages_to_canonical_with_diagnostics(&[big_obj]);
    assert!(non_fallible.diagnostics.iter().any(|d| matches!(
        d,
        ConversionDiagnostic::StructuredToolResultLimitExceeded { tool_call_id, .. }
            if tool_call_id == "tc_big"
    )));

    // Data-URI image inside structured JSON triggers UnsupportedMultimodalToolResult.
    let img_obj = json!({
        "role": "tool",
        "tool_call_id": "tc_img",
        "content": { "preview": "data:image/png;base64,iVBORw0KGgo=" }
    });
    let conv = openai_messages_to_canonical_with_diagnostics(&[img_obj]);
    assert!(conv.diagnostics.iter().any(|d| matches!(
        d,
        ConversionDiagnostic::UnsupportedMultimodalToolResult { tool_call_id }
            if tool_call_id == "tc_img"
    )));
    assert!(
        !serde_json::to_string(&conv.messages)
            .unwrap_or_default()
            .contains("iVBORw0KGgo="),
        "raw base64 image must be redacted"
    );

    // Benign metadata prefix `"data:image/"` without payload must NOT trigger redaction.
    let benign = json!({
        "role": "tool",
        "tool_call_id": "tc_meta",
        "content": { "mimePrefix": "data:image/" }
    });
    let benign_conv = openai_messages_to_canonical_with_diagnostics(&[benign]);
    assert_eq!(benign_conv.diagnostics, Vec::new());

    // Case-insensitive plain-string image URI must be redacted.
    let upper_str = json!({
        "role": "tool",
        "tool_call_id": "tc_upper",
        "content": "DATA:IMAGE/PNG;base64,ABCDEF"
    });
    let upper_conv = openai_messages_to_canonical_with_diagnostics(&[upper_str]);
    assert!(upper_conv.diagnostics.iter().any(|d| matches!(
        d,
        ConversionDiagnostic::UnsupportedMultimodalToolResult { tool_call_id }
            if tool_call_id == "tc_upper"
    )));
}

#[test]
fn r6_i2_i3_strict_serde_exclusivity_and_alias_rejection() {
    let both = json!({
        "id": "c1",
        "name": "bash",
        "arguments": { "command": "ls" },
        "rawArguments": "{broken"
    });
    assert!(
        serde_json::from_value::<ToolCallBlock>(both).is_err(),
        "ToolCallBlock must reject simultaneous rawArguments and non-null arguments"
    );

    let snake_tr = json!({
        "tool_call_id": "c1",
        "content": "ok"
    });
    assert!(
        serde_json::from_value::<ToolResultBlock>(snake_tr).is_err(),
        "ToolResultBlock must reject snake_case tool_call_id alias"
    );
    let snake_err = json!({
        "toolCallId": "c1",
        "content": "ok",
        "is_error": true
    });
    assert!(
        serde_json::from_value::<ToolResultBlock>(snake_err).is_err(),
        "ToolResultBlock must reject snake_case is_error alias"
    );
}

#[test]
fn r6_i4_recursive_usage_merge_and_non_finite_cost_guard() -> Result<(), Box<dyn std::error::Error>>
{
    let mut base = NormalizedUsage {
        input_tokens: Some(10),
        raw_json: json!({
            "prompt_tokens_details": { "cached_tokens": 4, "audio_tokens": 1 }
        }),
        ..Default::default()
    };
    let delta = NormalizedUsage {
        output_tokens: Some(5),
        raw_json: json!({
            "prompt_tokens_details": { "cached_tokens": 6 }
        }),
        ..Default::default()
    };
    base.merge_from_bounded(&delta, 4_096)?;
    assert_eq!(
        base.raw_json
            .pointer("/prompt_tokens_details/audio_tokens")
            .and_then(serde_json::Value::as_u64),
        Some(1),
        "recursive merge must preserve sibling nested keys"
    );
    assert_eq!(
        base.raw_json
            .pointer("/prompt_tokens_details/cached_tokens")
            .and_then(serde_json::Value::as_u64),
        Some(6)
    );

    let bad = NormalizedUsage {
        raw_json: json!({ "prompt_tokens_details": 123 }),
        ..Default::default()
    };
    assert!(
        base.merge_from_bounded(&bad, 4_096).is_err(),
        "non-object replacing nested object in raw_json must error"
    );
    let bad_root = NormalizedUsage {
        raw_json: json!(["not", "an", "object"]),
        ..Default::default()
    };
    assert!(
        base.merge_from_bounded(&bad_root, 4_096).is_err(),
        "non-object replacing root raw_json object must error"
    );

    let nan_cfg = FreehandConfig {
        input_usd_per_mtok: f64::NAN,
        output_usd_per_mtok: f64::INFINITY,
        ..FreehandConfig::default()
    };
    let (micros, _) = compute_cost_micros(&base, None, &nan_cfg);
    assert_eq!(micros, 0);
    Ok(())
}

#[test]
fn r6_i16_unrecognized_envelope_and_i17_streaming_disabled_pre_io()
-> Result<(), Box<dyn std::error::Error>> {
    let mock = MockServer::start(vec![MockBehavior::Response {
        status: 200,
        headers: vec![("content-type".to_owned(), "application/json".to_owned())],
        body: br#"{"proxy_status":"queued","meta":{}}"#.to_vec(),
    }])?;
    let mut target = target_for(
        "p-unrec",
        ApiKind::OpenAiChatCompletions,
        &mock.base_url(),
        "gpt-4o",
    );
    target.auth_mode = AuthHeaderMode::None;
    let compiled = ProviderAdapter::OpenAiChatCompletions.compile_checked(
        &target,
        &[],
        &CompileOptions::default(),
        None,
    )?;
    let rt = GatewayRuntime::new()?;
    let client = GatewayClient::new(Arc::clone(&rt), GatewayLimits::default());
    let cancel = CancelToken::new();
    let out = client.complete(
        GatewayRequest {
            source_kind: ProviderSourceKind::SelfHostedGateway,
            target: target.clone(),
            compiled: compiled.clone(),
            credential: Credential::None,
            mode: DecodeMode::Complete,
            deadlines: DeadlineConfig::default(),
            retain_raw_body: false,
        },
        &cancel,
    )?;
    assert!(
        matches!(out.decoded, DecodedCompletion::Unrecognized { .. }),
        "unrecognized non-error JSON envelope must return DecodedCompletion::Unrecognized, got {:?}",
        out.decoded
    );

    // R-I17: capabilities.streaming == false must reject BEFORE connecting.
    let no_stream_mock = MockServer::start(vec![])?;
    let mut ns_target = target_for(
        "p-ns",
        ApiKind::OpenAiChatCompletions,
        &no_stream_mock.base_url(),
        "gpt-4o",
    );
    ns_target.auth_mode = AuthHeaderMode::None;
    ns_target.capabilities.streaming = false;
    let ns_res = client.stream(
        GatewayRequest {
            source_kind: ProviderSourceKind::SelfHostedGateway,
            target: ns_target,
            compiled,
            credential: Credential::None,
            mode: DecodeMode::Stream,
            deadlines: DeadlineConfig::default(),
            retain_raw_body: false,
        },
        &cancel,
        |_| {},
    );
    assert!(ns_res.is_err(), "streaming=false must fail before I/O");
    assert_eq!(
        no_stream_mock.connection_count(),
        0,
        "streaming=false must make zero network connections"
    );
    assert!(rt.shutdown(Duration::from_secs(2)));
    Ok(())
}
