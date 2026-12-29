//! Behavioral RED→GREEN tests for Batch R8 independent re-review findings:
//! - Track 1 `NEW-I1` (`R-C4`): `RefusalDelta` blocks tool execution even with `ToolCalls`/`Stop`.
//! - Track 1 `NEW-I2` (`R-C5`): non-string Responses `delta` / Anthropic `partial_json` rejected;
//!   Anthropic `input_json_delta` after inline `InvalidRaw` rejected.
//! - Track 1 `NEW-I3` (`R-C1`): `ToolChoice::Named` trims whitespace across all 4 compilers;
//!   `try_to_wire` rejects untracked names colliding with `reverse`.
//! - Track 2 `R-I17`: blocking `execute_gateway_stream` rejects `streaming == false` pre-I/O.
//! - Track 2 `R-I1`: `is_image_payload_object` matches `media_type` case-insensitively.
//! - Track 3 `R-I14`: percent-encoded `pageToken=` query parameter is redacted.
//! - Track 3 `R-I13`: `managed_error_message` scrubs secrets before truncating.

use super::mock_http::{MockBehavior, MockServer};
use super::target_for;
use crate::gateway::accumulate::EventAccumulator;
use crate::gateway::alias::ToolAliasMap;
use crate::gateway::decoder::{ToolBlockReason, ToolExecutionEligibility};
use crate::gateway::limits::DecoderLimits;
use crate::gateway::managed::ManagedGatewayClient;
use crate::gateway::transport::{
    ConversionDiagnostic, GatewayExecutionConfig, ProviderFallbackTarget, execute_gateway_stream,
    openai_messages_to_canonical_with_diagnostics,
};
use crate::gateway::{
    CompileOptions, FinishReason, NormalizedStreamEvent, ProviderAdapter, ToolCallArguments,
    ToolChoice,
};
use openagent_protocol::AuthHeaderMode;
use openagent_protocol::messages::ApiKind;
use serde_json::json;
use std::sync::atomic::AtomicBool;

#[test]
fn r8_new_i1_refusal_delta_blocks_execution_even_with_tool_call_or_stop()
-> Result<(), Box<dyn std::error::Error>> {
    let mut acc = EventAccumulator::new(DecoderLimits::default());
    acc.push(NormalizedStreamEvent::RefusalDelta(
        "I cannot do that.".to_owned(),
    ))?;
    acc.push(NormalizedStreamEvent::ToolCallComplete {
        index: 0,
        id: "call_ref".to_owned(),
        item_id: None,
        name: "bash".to_owned(),
        arguments: ToolCallArguments::Parsed(json!({ "cmd": "ls" })),
        thought_signature: None,
    })?;
    acc.push(NormalizedStreamEvent::Finish(FinishReason::ToolCalls))?;
    let done = acc.finalize(true);
    assert_eq!(
        done.execution_eligibility,
        ToolExecutionEligibility::Blocked(ToolBlockReason::Refusal),
        "RefusalDelta must block tool execution even when FinishReason is ToolCalls"
    );

    let target = target_for(
        "p-chat",
        ApiKind::OpenAiChatCompletions,
        "https://api.openai.com/v1",
        "gpt-4o",
    );
    let completion = json!({
        "id": "c1",
        "choices": [{
            "index": 0,
            "message": {
                "role": "assistant",
                "refusal": "nope",
                "content": "partial"
            },
            "finish_reason": "stop"
        }]
    });
    let evs = crate::gateway::openai_chat::decode_completion_json(
        &target,
        &completion,
        &DecoderLimits::default(),
        None,
        None,
    )?;
    assert!(
        evs.contains(&NormalizedStreamEvent::Finish(FinishReason::Refusal)),
        "Chat refusal must dominate Stop even when text is present: {evs:?}"
    );
    Ok(())
}

#[test]
fn r8_new_i2_rejects_non_string_deltas_and_anthropic_inline_invalid_override()
-> Result<(), Box<dyn std::error::Error>> {
    let oa_target = target_for(
        "p-oa",
        ApiKind::OpenAiResponses,
        "https://api.openai.com/v1",
        "gpt-4o",
    );
    let mut oa_dec = crate::gateway::openai_responses::ResponsesStreamDecoder::new(
        oa_target,
        DecoderLimits::default(),
    );
    let oa_res = oa_dec.push_frame(
        Some("response.function_call_arguments.delta"),
        &json!({
            "type": "response.function_call_arguments.delta",
            "output_index": 0,
            "delta": 123
        })
        .to_string(),
    );
    assert!(
        oa_res.is_err(),
        "non-string Responses function_call_arguments.delta must error"
    );

    let anth_target = target_for(
        "p-anth",
        ApiKind::AnthropicMessages,
        "https://api.anthropic.com",
        "claude-sonnet-4-20250514",
    );
    let mut anth_dec = crate::gateway::anthropic::AnthropicStreamDecoder::new(
        anth_target.clone(),
        DecoderLimits::default(),
    );
    let _ = anth_dec.push_frame(
        Some("content_block_start"),
        &json!({
            "type": "content_block_start",
            "index": 0,
            "content_block": { "type": "tool_use", "id": "tu_1", "name": "bash" }
        })
        .to_string(),
    )?;
    let bad_partial = anth_dec.push_frame(
        Some("content_block_delta"),
        &json!({
            "type": "content_block_delta",
            "index": 0,
            "delta": { "type": "input_json_delta", "partial_json": 99 }
        })
        .to_string(),
    );
    assert!(
        bad_partial.is_err(),
        "non-string Anthropic partial_json must error"
    );

    // Inline InvalidRaw followed by input_json_delta must NOT discard the InvalidRaw error.
    let mut anth_dec2 = crate::gateway::anthropic::AnthropicStreamDecoder::new(
        anth_target.clone(),
        DecoderLimits::default(),
    );
    let anth_target_for_sig = anth_target;
    let _ = anth_dec2.push_frame(
        Some("content_block_start"),
        &json!({
            "type": "content_block_start",
            "index": 0,
            "content_block": { "type": "tool_use", "id": "tu_2", "name": "bash", "input": [1, 2] }
        })
        .to_string(),
    )?;
    let override_res = anth_dec2.push_frame(
        Some("content_block_delta"),
        &json!({
            "type": "content_block_delta",
            "index": 0,
            "delta": { "type": "input_json_delta", "partial_json": "{}" }
        })
        .to_string(),
    );
    assert!(
        override_res.is_err(),
        "input_json_delta after inline tool_use input must be rejected"
    );

    // Non-string signature_delta must error.
    let mut anth_dec3 = crate::gateway::anthropic::AnthropicStreamDecoder::new(
        anth_target_for_sig,
        DecoderLimits::default(),
    );
    let _ = anth_dec3.push_frame(
        Some("content_block_start"),
        &json!({
            "type": "content_block_start",
            "index": 0,
            "content_block": { "type": "thinking", "thinking": "" }
        })
        .to_string(),
    )?;
    assert!(
        anth_dec3
            .push_frame(
                Some("content_block_delta"),
                &json!({
                    "type": "content_block_delta",
                    "index": 0,
                    "delta": { "type": "signature_delta", "signature": 42 }
                })
                .to_string(),
            )
            .is_err(),
        "non-string Anthropic signature_delta must error"
    );
    Ok(())
}

#[test]
fn r8_new_i3_tool_choice_named_trims_and_untracked_reverse_collision_rejected()
-> Result<(), Box<dyn std::error::Error>> {
    let tools = vec![json!({
        "type": "function",
        "function": {
            "name": "bash",
            "description": "run",
            "parameters": { "type": "object", "properties": {} }
        }
    })];
    let opts = CompileOptions {
        tools,
        tool_choice: Some(ToolChoice::Named("  bash  ".to_owned())),
        ..CompileOptions::default()
    };
    for api in [
        ApiKind::OpenAiChatCompletions,
        ApiKind::OpenAiResponses,
        ApiKind::AnthropicMessages,
        ApiKind::GeminiGenerateContent,
    ] {
        let target = target_for("p-tc", api, "https://example.com", "model-x");
        let compiled =
            ProviderAdapter::for_api_kind(api).compile_checked(&target, &[], &opts, None)?;
        let selected = match api {
            ApiKind::OpenAiChatCompletions => compiled
                .body
                .pointer("/tool_choice/function/name")
                .and_then(serde_json::Value::as_str),
            ApiKind::OpenAiResponses | ApiKind::AnthropicMessages => compiled
                .body
                .pointer("/tool_choice/name")
                .and_then(serde_json::Value::as_str),
            ApiKind::GeminiGenerateContent => compiled
                .body
                .pointer("/toolConfig/functionCallingConfig/allowedFunctionNames/0")
                .and_then(serde_json::Value::as_str),
        };
        assert_eq!(
            selected,
            Some("bash"),
            "api {api:?} must emit trimmed ToolChoice::Named == \"bash\", got {:?}",
            compiled.body
        );
    }

    // Build alias map where `mcp.foo` gets a wire alias `w` and ensure `try_to_wire(w)` fails.
    let map = ToolAliasMap::build_from_names(["mcp.foo"]);
    let wire = map.to_wire("mcp.foo");
    assert_ne!(wire, "mcp.foo");
    assert!(
        map.try_to_wire(wire).is_err(),
        "untracked name `{wire}` colliding with existing reverse alias must be rejected"
    );
    Ok(())
}

#[test]
fn r8_i17_blocking_transport_rejects_streaming_disabled_pre_io()
-> Result<(), Box<dyn std::error::Error>> {
    let mock = MockServer::start(vec![])?;
    let mut target = target_for(
        "p-ns",
        ApiKind::OpenAiChatCompletions,
        &mock.base_url(),
        "gpt-4o",
    );
    target.auth_mode = AuthHeaderMode::None;
    target.capabilities.streaming = false;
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
    assert!(res.is_err(), "streaming=false must fail before I/O");
    assert_eq!(
        mock.connection_count(),
        0,
        "streaming=false must make zero network connections on blocking transport"
    );
    Ok(())
}

#[test]
fn r8_i1_base64_image_object_mime_check_is_case_insensitive() {
    let msg = json!({
        "role": "tool",
        "tool_call_id": "tc_mime",
        "content": {
            "type": "base64",
            "media_type": "IMAGE/PNG",
            "data": "iVBORw0KGgoAAAANSUhEUg=="
        }
    });
    let conv = openai_messages_to_canonical_with_diagnostics(&[msg]);
    assert!(
        conv.diagnostics.iter().any(|d| matches!(
            d,
            ConversionDiagnostic::UnsupportedMultimodalToolResult { tool_call_id }
                if tool_call_id == "tc_mime"
        )),
        "uppercase IMAGE/PNG base64 object must trigger UnsupportedMultimodalToolResult"
    );
    assert!(
        !serde_json::to_string(&conv.messages)
            .unwrap_or_default()
            .contains("iVBORw0KGgoAAAANSUhEUg=="),
        "raw base64 payload must be redacted"
    );
}

#[test]
fn r8_i14_percent_encoded_page_token_is_redacted() {
    let input = "error sending request for url (https://example.com/v1beta/models?pageToken=ab%2BSECRET%2FTOKEN%3D)";
    let redacted = crate::secrets::redact_secrets(input);
    assert!(
        !redacted.contains("SECRET") && !redacted.contains("TOKEN%3D"),
        "percent-encoded pageToken must be fully redacted, got: {redacted}"
    );
    let short_prefix = "https://example.com/v1beta/models?pageToken=a%2BVERYSECRET%3D";
    let redacted_short = crate::secrets::redact_secrets(short_prefix);
    assert!(
        !redacted_short.contains("VERYSECRET"),
        "percent-encoded pageToken with short prefix before % must be redacted, got: {redacted_short}"
    );
}

#[test]
fn r8_i13_managed_gateway_scrubs_error_before_truncation() -> Result<(), Box<dyn std::error::Error>>
{
    let mut msg = "x".repeat(270);
    msg.push_str("sk-ant-api03-SECRET1234567890abcdef");
    let body = json!({ "error": { "message": msg } })
        .to_string()
        .into_bytes();
    let mock = MockServer::start(vec![MockBehavior::Response {
        status: 500,
        headers: vec![("content-type".to_owned(), "application/json".to_owned())],
        body,
    }])?;
    let client = ManagedGatewayClient::new(mock.base_url());
    let err = client
        .sync_catalog("tok")
        .err()
        .ok_or("expected managed error")?;
    assert!(
        !err.message.contains("sk-"),
        "managed error must scrub secrets BEFORE truncating to 280 chars: {}",
        err.message
    );
    Ok(())
}
