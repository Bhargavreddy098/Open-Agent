//! Batch R3 RED→GREEN tests: replay provenance (`R-C2`), ordered Stack B
//! persistence (`R-C3`), Gemini consecutive signed text parts (`R-C8`),
//! whitespace-only signature rejection (`R-I7`), and owning provider on
//! `reasoning_details` (`R-I18`).

use super::mock_http::{MockBehavior, MockServer};
use super::target_for;
use crate::gateway::accumulate::{EventAccumulator, OutputBlock};
use crate::gateway::limits::DecoderLimits;
use crate::gateway::transport::{
    ConversionDiagnostic, GatewayExecutionConfig, ProviderFallbackTarget, execute_gateway_stream,
    openai_messages_to_canonical_for_provider, openai_messages_to_canonical_with_diagnostics,
};
use crate::gateway::{CompileOptions, NormalizedStreamEvent, ProviderAdapter};
use openagent_protocol::messages::{ApiKind, ContentBlock};
use openagent_protocol::{AuthHeaderMode, ProviderId};
use serde_json::{Value, json};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

#[test]
fn r3_c8_gemini_consecutive_unsigned_and_signed_transitions()
-> Result<(), Box<dyn std::error::Error>> {
    let target = target_for(
        "prov-gem",
        ApiKind::GeminiGenerateContent,
        "https://generativelanguage.googleapis.com",
        "gemini-2.5-pro",
    );
    let limits = DecoderLimits::default();

    let resp_two_signed = json!({
        "candidates": [{
            "index": 0,
            "finishReason": "STOP",
            "content": {
                "role": "model",
                "parts": [
                    { "text": "Part A", "thoughtSignature": "sigA" },
                    { "text": "Part B", "thoughtSignature": "sigB" }
                ]
            }
        }]
    });
    let evs = crate::gateway::gemini::decode_completion_json(
        &target,
        &resp_two_signed,
        &limits,
        None,
        1,
    )?;
    let mut acc = EventAccumulator::new(limits.clone());
    for ev in evs {
        acc.push(ev)?;
    }
    let done = acc.finalize(true);
    assert_eq!(
        done.blocks,
        vec![
            OutputBlock::Text {
                text: "Part A".to_owned(),
                thought_signature: Some("sigA".to_owned()),
            },
            OutputBlock::Text {
                text: "Part B".to_owned(),
                thought_signature: Some("sigB".to_owned()),
            },
        ]
    );

    let resp_mixed = json!({
        "candidates": [{
            "index": 0,
            "finishReason": "STOP",
            "content": {
                "role": "model",
                "parts": [
                    { "text": "Intro " },
                    { "text": "Signed", "thoughtSignature": "sigOnlyB" },
                    { "text": " Outro" }
                ]
            }
        }]
    });
    let evs2 =
        crate::gateway::gemini::decode_completion_json(&target, &resp_mixed, &limits, None, 2)?;
    let mut acc_mixed = EventAccumulator::new(limits);
    for ev in evs2 {
        acc_mixed.push(ev)?;
    }
    let done2 = acc_mixed.finalize(true);
    assert_eq!(
        done2.blocks,
        vec![
            OutputBlock::Text {
                text: "Intro ".to_owned(),
                thought_signature: None,
            },
            OutputBlock::Text {
                text: "Signed".to_owned(),
                thought_signature: Some("sigOnlyB".to_owned()),
            },
            OutputBlock::Text {
                text: " Outro".to_owned(),
                thought_signature: None,
            },
        ]
    );
    Ok(())
}

#[test]
fn r3_i7_rejects_whitespace_and_non_string_signatures_and_missing_thinking() {
    let gem_target = target_for(
        "prov-gem",
        ApiKind::GeminiGenerateContent,
        "https://generativelanguage.googleapis.com",
        "gemini-2.5-pro",
    );
    let limits = DecoderLimits::default();
    let ws_sig = json!({
        "candidates": [{
            "index": 0,
            "finishReason": "STOP",
            "content": {
                "role": "model",
                "parts": [{ "text": "hello", "thoughtSignature": "   \t  " }]
            }
        }]
    });
    let evs =
        crate::gateway::gemini::decode_completion_json(&gem_target, &ws_sig, &limits, None, 1)
            .unwrap_or_default();
    assert!(
        evs.iter()
            .all(|e| !matches!(e, NormalizedStreamEvent::TextSignature { .. })),
        "R-I7: whitespace-only Gemini thoughtSignature must not be emitted"
    );

    let anth_target = target_for(
        "prov-anth",
        ApiKind::AnthropicMessages,
        "https://api.anthropic.com",
        "claude-sonnet-4-20250514",
    );
    let bad_thinking = json!({
        "id": "msg_bad_t",
        "type": "message",
        "role": "assistant",
        "stop_reason": "end_turn",
        "content": [{ "type": "thinking", "signature": "sig_ok" }],
        "usage": { "input_tokens": 1, "output_tokens": 1 }
    });
    assert!(
        crate::gateway::anthropic::decode_completion_json(
            &anth_target,
            &bad_thinking,
            &limits,
            None
        )
        .is_err()
    );
    let non_str_sig = json!({
        "id": "msg_bad_sig",
        "type": "message",
        "role": "assistant",
        "stop_reason": "end_turn",
        "content": [{ "type": "thinking", "thinking": "x", "signature": 123 }],
        "usage": { "input_tokens": 1, "output_tokens": 1 }
    });
    assert!(
        crate::gateway::anthropic::decode_completion_json(
            &anth_target,
            &non_str_sig,
            &limits,
            None
        )
        .is_err()
    );
}

#[test]
fn r3_i18_untagged_reasoning_details_omitted_without_owner_and_preserved_with_owner() {
    let transcript = json!([{
        "role": "assistant",
        "content": "hi",
        "reasoning_details": [{ "type": "reasoning.text", "text": "thought" }]
    }]);
    let raw = transcript.as_array().map_or(&[][..], Vec::as_slice);
    let no_owner = openai_messages_to_canonical_with_diagnostics(raw);
    assert!(
        no_owner
            .messages
            .iter()
            .flat_map(|m| m.blocks.iter())
            .all(|b| !matches!(b, ContentBlock::Opaque(_))),
        "untagged reasoning_details without owner must not emit invalid ProviderId"
    );
    assert!(no_owner.diagnostics.iter().any(|d| matches!(
        d,
        ConversionDiagnostic::UntaggedReasoningDetailsOmitted { message_index: 0 }
    )));

    let owned =
        openai_messages_to_canonical_for_provider(raw, Some(&ProviderId::new("openrouter")));
    let ob = owned
        .messages
        .iter()
        .flat_map(|m| m.blocks.iter())
        .find_map(|b| match b {
            ContentBlock::Opaque(o) if o.block_type == "reasoning_details" => Some(o),
            _ => None,
        });
    assert_eq!(
        ob.map(|o| o.provider_id.as_str()),
        Some("openrouter"),
        "owned reasoning_details must preserve supplied provider_id"
    );
}

#[test]
fn r3_c3_corrupt_output_blocks_falls_back_to_flat_fields_with_diagnostic() {
    let transcript = json!([{
        "role": "assistant",
        "content": "fallback text",
        "output_blocks": [{ "type": "bogus_kind", "data": 42 }]
    }]);
    let conv = openai_messages_to_canonical_with_diagnostics(
        transcript.as_array().map_or(&[][..], Vec::as_slice),
    );
    assert!(conv.diagnostics.iter().any(|d| matches!(
        d,
        ConversionDiagnostic::CorruptOutputBlocksFallback { message_index: 0 }
    )));
    assert_eq!(conv.messages.len(), 1);
    assert!(matches!(
        conv.messages[0].blocks.first(),
        Some(ContentBlock::Text(t)) if t.text == "fallback text"
    ));
}

#[test]
fn r3_c2_provenance_whitespace_filter_and_fallback_uses_fallback_id()
-> Result<(), Box<dyn std::error::Error>> {
    let anth_target = target_for(
        "prov-anth",
        ApiKind::AnthropicMessages,
        "https://api.anthropic.com",
        "claude-sonnet-4-20250514",
    );
    let limits = DecoderLimits::default();
    let payload = json!({
        "id": "msg_ws",
        "type": "message",
        "role": "assistant",
        "stop_reason": "end_turn",
        "content": [{ "type": "thinking", "thinking": "t", "signature": "sig_1" }],
        "usage": { "input_tokens": 1, "output_tokens": 1 }
    });
    let evs = ProviderAdapter::AnthropicMessages.decode_completion_json_with_provenance(
        &anth_target,
        &payload,
        &limits,
        None,
        Some("   "),
        1,
    )?;
    let ob = evs.iter().find_map(|e| match e {
        NormalizedStreamEvent::OpaqueBlockComplete(o) => Some(o),
        _ => None,
    });
    assert_eq!(
        ob.and_then(|o| o.connection_id.as_deref()),
        None,
        "whitespace-only connection_id must normalize to None"
    );
    assert_eq!(
        ob.and_then(|o| o.model_id.as_deref()),
        Some("claude-sonnet-4-20250514")
    );

    // Fallback target must stamp its own provider_id, NOT primary's connection_id.
    let mock = MockServer::start(vec![
        MockBehavior::Response {
            status: 503,
            headers: vec![],
            body: b"unavailable".to_vec(),
        },
        MockBehavior::SseFrames {
            frames: vec![
                format!(
                    "event: message_start\ndata: {}\n\n",
                    json!({ "type": "message_start", "message": { "id": "m_fb", "usage": { "input_tokens": 1, "output_tokens": 1 } } })
                )
                .into_bytes(),
                format!(
                    "event: content_block_start\ndata: {}\n\n",
                    json!({ "type": "content_block_start", "index": 0, "content_block": { "type": "thinking", "thinking": "" } })
                )
                .into_bytes(),
                format!(
                    "event: content_block_delta\ndata: {}\n\n",
                    json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "thinking_delta", "thinking": "fb thought" } })
                )
                .into_bytes(),
                format!(
                    "event: content_block_delta\ndata: {}\n\n",
                    json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "signature_delta", "signature": "sig_fb" } })
                )
                .into_bytes(),
                format!(
                    "event: content_block_stop\ndata: {}\n\n",
                    json!({ "type": "content_block_stop", "index": 0 })
                )
                .into_bytes(),
                format!(
                    "event: message_delta\ndata: {}\n\n",
                    json!({ "type": "message_delta", "delta": { "stop_reason": "end_turn" }, "usage": { "output_tokens": 2 } })
                )
                .into_bytes(),
                b"event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n".to_vec(),
            ],
            frame_delay: Duration::ZERO,
            close_after: true,
        },
    ])?;
    let mut primary_t = target_for(
        "primary-A",
        ApiKind::AnthropicMessages,
        &mock.base_url(),
        "claude-sonnet-4-20250514",
    );
    primary_t.auth_mode = AuthHeaderMode::None;
    let mut backup_t = target_for(
        "backup-B",
        ApiKind::AnthropicMessages,
        &mock.base_url(),
        "claude-sonnet-4-20250514",
    );
    backup_t.auth_mode = AuthHeaderMode::None;
    let gw_cfg = GatewayExecutionConfig {
        provider_id: ProviderId::new("primary-A"),
        connection_id: Some("primary-A".to_owned()),
        api_kind: ApiKind::AnthropicMessages,
        ..Default::default()
    };
    let res = execute_gateway_stream(
        ProviderFallbackTarget {
            target: primary_t,
            api_key: None,
            pricing: None,
        },
        &[ProviderFallbackTarget {
            target: backup_t,
            api_key: None,
            pricing: None,
        }],
        &[],
        "",
        &[],
        &gw_cfg,
        0,
        None,
        &AtomicBool::new(false),
        |_| {},
    )?;
    assert_eq!(
        res.opaque_blocks
            .first()
            .and_then(|o| o.connection_id.as_deref()),
        Some("backup-B"),
        "fallback opaque block must carry fallback's connection_id, never primary's"
    );
    Ok(())
}

#[test]
fn r3_c3_stack_b_output_blocks_roundtrip_and_two_turn_provenance_check()
-> Result<(), Box<dyn std::error::Error>> {
    let gem_target = target_for(
        "prov-gem",
        ApiKind::GeminiGenerateContent,
        "https://generativelanguage.googleapis.com",
        "gemini-2.5-pro",
    );
    let limits = DecoderLimits::default();
    let payload = json!({
        "candidates": [{
            "index": 0,
            "finishReason": "STOP",
            "content": {
                "role": "model",
                "parts": [
                    { "text": "Step 1", "thoughtSignature": "sig_step1" },
                    { "text": "Step 2", "thoughtSignature": "sig_step2" }
                ]
            }
        }]
    });
    let evs =
        crate::gateway::gemini::decode_completion_json(&gem_target, &payload, &limits, None, 7)?;
    let mut gem_acc = EventAccumulator::new(limits.clone());
    for ev in evs {
        gem_acc.push(ev)?;
    }
    let done = gem_acc.finalize(true);
    let persisted = json!([
        { "role": "user", "content": "plan" },
        {
            "role": "assistant",
            "content": done.text,
            "output_blocks": serde_json::to_value(&done.blocks)?
        },
        { "role": "user", "content": "continue" }
    ]);
    let conv = openai_messages_to_canonical_for_provider(
        persisted.as_array().map_or(&[], Vec::as_slice),
        Some(&ProviderId::new("prov-gem")),
    );
    let compiled = ProviderAdapter::GeminiGenerateContent.compile_checked(
        &gem_target,
        &conv.messages,
        &CompileOptions::default(),
        None,
    )?;
    assert_eq!(
        compiled
            .body
            .pointer("/contents/1/parts/0/thoughtSignature")
            .and_then(Value::as_str),
        Some("sig_step1")
    );
    assert_eq!(
        compiled
            .body
            .pointer("/contents/1/parts/1/thoughtSignature")
            .and_then(Value::as_str),
        Some("sig_step2")
    );

    let anth_target_1 = target_for(
        "prov-anth",
        ApiKind::AnthropicMessages,
        "https://api.anthropic.com",
        "claude-sonnet-4-20250514",
    );
    let anth_target_2 = target_for(
        "prov-anth",
        ApiKind::AnthropicMessages,
        "https://api.anthropic.com",
        "claude-opus-4-20250514",
    );
    let anth_evs = ProviderAdapter::AnthropicMessages.decode_completion_json_with_provenance(
        &anth_target_1,
        &json!({
            "id": "m1",
            "type": "message",
            "role": "assistant",
            "stop_reason": "end_turn",
            "content": [
                { "type": "thinking", "thinking": "t", "signature": "sig_m1" },
                { "type": "text", "text": "ans" }
            ],
            "usage": { "input_tokens": 1, "output_tokens": 1 }
        }),
        &limits,
        None,
        Some("conn-A"),
        1,
    )?;
    let mut anth_acc = EventAccumulator::new(limits);
    for ev in anth_evs {
        anth_acc.push(ev)?;
    }
    let adone = anth_acc.finalize(true);
    let apersisted = json!([
        { "role": "user", "content": "q" },
        {
            "role": "assistant",
            "content": adone.text,
            "output_blocks": serde_json::to_value(&adone.blocks)?
        },
        { "role": "user", "content": "next" }
    ]);
    let aconv = openai_messages_to_canonical_for_provider(
        apersisted.as_array().map_or(&[], Vec::as_slice),
        Some(&ProviderId::new("prov-anth")),
    );
    let same_compiled = ProviderAdapter::AnthropicMessages.compile_checked(
        &anth_target_1,
        &aconv.messages,
        &CompileOptions {
            connection_id: Some("conn-A".to_owned()),
            ..Default::default()
        },
        None,
    )?;
    assert_eq!(same_compiled.omitted_blocks, Vec::new());

    let diff_model = ProviderAdapter::AnthropicMessages.compile_checked(
        &anth_target_2,
        &aconv.messages,
        &CompileOptions {
            connection_id: Some("conn-A".to_owned()),
            ..Default::default()
        },
        None,
    )?;
    assert_eq!(diff_model.omitted_blocks.len(), 1);

    let diff_conn = ProviderAdapter::AnthropicMessages.compile_checked(
        &anth_target_1,
        &aconv.messages,
        &CompileOptions {
            connection_id: Some("conn-B".to_owned()),
            ..Default::default()
        },
        None,
    )?;
    assert_eq!(diff_conn.omitted_blocks.len(), 1);
    Ok(())
}
