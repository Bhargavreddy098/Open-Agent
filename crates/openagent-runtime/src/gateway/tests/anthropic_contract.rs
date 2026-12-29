//! Behavioral RED / contract tests for Anthropic Messages (Slice 6).

use super::target_for;
use crate::gateway::{
    CompileOptions, EffortLevel, FinishReason, NormalizedStreamEvent, ProviderAdapter, anthropic,
};
use openagent_protocol::messages::{
    ApiKind, CanonicalMessage, CanonicalRole, ContentBlock, TextBlock, ToolResultBlock,
};
use openagent_protocol::{MessageId, ToolCallId};
use serde_json::json;
use std::collections::BTreeMap;

#[test]
fn anthropic_default_medium_thinking_leaves_output_headroom() {
    let target = target_for(
        "prov-ant",
        ApiKind::AnthropicMessages,
        "https://api.anthropic.com",
        "claude-sonnet-4-20250514",
    );
    let msgs = vec![CanonicalMessage {
        id: MessageId::new("m1"),
        role: CanonicalRole::User,
        blocks: vec![ContentBlock::Text(TextBlock::new("Think carefully"))],
        extra: BTreeMap::default(),
    }];
    let opts = CompileOptions {
        stream: true,
        stream_reasoning: true,
        reasoning_effort: Some(EffortLevel::Medium),
        ..Default::default()
    };
    let compiled = ProviderAdapter::AnthropicMessages
        .compile(&target, &msgs, &opts)
        .ok();
    assert!(compiled.is_some());
    if let Some(req) = compiled {
        let max_tokens = req.body["max_tokens"].as_u64().unwrap_or(0);
        let budget = req.body["thinking"]["budget_tokens"].as_u64().unwrap_or(0);
        assert!(
            max_tokens.saturating_sub(budget) >= 4_096,
            "expected >= 4096 output headroom, got max_tokens={max_tokens}, budget={budget}"
        );
    }
}

#[test]
fn anthropic_coalesces_parallel_tool_results_and_puts_tool_results_first() {
    let target = target_for(
        "prov-ant",
        ApiKind::AnthropicMessages,
        "https://api.anthropic.com",
        "claude-sonnet-4-20250514",
    );
    let msgs = vec![
        CanonicalMessage {
            id: MessageId::new("m1"),
            role: CanonicalRole::User,
            blocks: vec![
                ContentBlock::Text(TextBlock::new("after tool")),
                ContentBlock::ToolResult(ToolResultBlock {
                    tool_call_id: ToolCallId::new("c1"),
                    tool_name: Some("bash".to_owned()),
                    content: "ok1".into(),
                    is_error: false,
                    cache_control: None,
                    extra: BTreeMap::default(),
                }),
            ],
            extra: BTreeMap::default(),
        },
        CanonicalMessage {
            id: MessageId::new("m2"),
            role: CanonicalRole::Tool,
            blocks: vec![ContentBlock::ToolResult(ToolResultBlock {
                tool_call_id: ToolCallId::new("c2"),
                tool_name: Some("bash".to_owned()),
                content: "ok2".into(),
                is_error: false,
                cache_control: None,
                extra: BTreeMap::default(),
            })],
            extra: BTreeMap::default(),
        },
    ];
    let req = anthropic::compile_request(&target, &msgs, &CompileOptions::default());
    let wire = req.body["messages"].as_array();
    assert_eq!(
        wire.map(Vec::len),
        Some(1),
        "consecutive user/tool messages must coalesce into 1 turn: {}",
        req.body["messages"]
    );
    if let Some(arr) = wire {
        assert_eq!(
            arr[0]["content"][0]["type"], "tool_result",
            "tool_result must precede text blocks: {}",
            arr[0]["content"]
        );
    }
}

#[test]
fn anthropic_maps_refusal_stop_reason_and_clamps_temperature() {
    let target = target_for(
        "prov-ant",
        ApiKind::AnthropicMessages,
        "https://api.anthropic.com",
        "claude-3-5-sonnet-latest",
    );
    let events = anthropic::decode_sse_json(
        &target,
        Some("message_delta"),
        &json!({
            "type": "message_delta",
            "delta": { "stop_reason": "refusal" }
        }),
    );
    assert!(
        events
            .iter()
            .any(|e| matches!(e, NormalizedStreamEvent::Finish(FinishReason::Refusal))),
        "expected Finish(Refusal), got {events:?}"
    );

    let mut opts = CompileOptions::default();
    opts.generation.temperature = Some(1.8);
    let req = anthropic::compile_request(&target, &[], &opts);
    let temp = req.body["temperature"].as_f64().unwrap_or(9.0);
    assert!(
        temp <= 1.0,
        "expected temperature clamped <= 1.0, got {temp}"
    );
}

#[test]
fn anthropic_d1_overflow_unsatisfiable_and_adaptive_thinking() {
    let mut target = target_for(
        "prov-ant",
        ApiKind::AnthropicMessages,
        "https://api.anthropic.com",
        "claude-sonnet-4-20250514",
    );
    let msgs = vec![CanonicalMessage {
        id: MessageId::new("m1"),
        role: CanonicalRole::User,
        blocks: vec![ContentBlock::Text(TextBlock::new("hi"))],
        extra: BTreeMap::default(),
    }];

    // Unsatisfiable explicit ReasoningMode::Enabled with max_output_tokens=512.
    let mut tight = CompileOptions {
        reasoning_mode: Some(crate::gateway::ReasoningMode::Enabled {
            effort: Some(EffortLevel::High),
            budget_tokens: Some(4_096),
        }),
        ..Default::default()
    };
    tight.generation.max_output_tokens = Some(512);
    assert!(matches!(
        anthropic::compile_request_checked(&target, &msgs, &tight, None),
        Err(crate::gateway::CompileError::ConflictingOptions(_))
    ));

    // Checked overflow on budget_tokens = u64::MAX.
    let overflow = CompileOptions {
        reasoning_mode: Some(crate::gateway::ReasoningMode::Enabled {
            effort: None,
            budget_tokens: Some(u64::MAX),
        }),
        ..Default::default()
    };
    assert!(matches!(
        anthropic::compile_request_checked(&target, &msgs, &overflow, None),
        Err(crate::gateway::CompileError::ConflictingOptions(_))
    ));

    // Adaptive thinking wire JSON emits {"type":"adaptive"} + output_config.effort and suppresses temperature.
    target.capabilities.adaptive_thinking = true;
    target.capabilities.supports_temperature = true;
    let mut adaptive_opts = CompileOptions {
        reasoning_mode: Some(crate::gateway::ReasoningMode::Enabled {
            effort: Some(EffortLevel::High),
            budget_tokens: None,
        }),
        ..Default::default()
    };
    adaptive_opts.generation.temperature = Some(0.5);
    let adaptive = anthropic::compile_request_checked(&target, &msgs, &adaptive_opts, None);
    assert!(adaptive.is_ok());
    if let Ok(req) = adaptive {
        assert_eq!(req.body["thinking"], json!({ "type": "adaptive" }));
        assert_eq!(req.body["output_config"], json!({ "effort": "high" }));
        assert!(req.body.get("temperature").is_none());
    }
}

#[test]
fn anthropic_stream_decoder_h6_thinking_sig_and_truncated_thinking() {
    let target = target_for(
        "prov-ant",
        ApiKind::AnthropicMessages,
        "https://api.anthropic.com",
        "claude-sonnet-4-20250514",
    );
    let mut dec = anthropic::AnthropicStreamDecoder::new(
        target,
        crate::gateway::limits::DecoderLimits::default(),
    );
    assert!(
        dec.push_frame(
            Some("content_block_start"),
            &json!({ "type": "content_block_start", "index": 0, "content_block": { "type": "thinking", "thinking": "" } }).to_string(),
        )
        .is_ok()
    );
    assert!(
        dec.push_frame(
            Some("content_block_delta"),
            &json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "thinking_delta", "thinking": "hmm" } }).to_string(),
        )
        .is_ok()
    );
    assert!(
        dec.push_frame(
            Some("content_block_delta"),
            &json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "signature_delta", "signature": "sig_1" } }).to_string(),
        )
        .is_ok()
    );
    let stopped = dec.push_frame(
        Some("content_block_stop"),
        &json!({ "type": "content_block_stop", "index": 0 }).to_string(),
    );
    assert!(stopped.is_ok_and(|evs| evs.iter().any(|e| matches!(
        e,
        NormalizedStreamEvent::OpaqueBlockComplete(ob)
            if ob.block_type == "thinking" && ob.raw_json["signature"] == "sig_1"
    ))));

    // Truncated thinking without signature omits unsigned OpaqueBlock without error.
    assert!(
        dec.push_frame(
            Some("content_block_start"),
            &json!({ "type": "content_block_start", "index": 1, "content_block": { "type": "thinking", "thinking": "cut" } }).to_string(),
        )
        .is_ok()
    );
    let stopped_unsigned = dec.push_frame(
        Some("content_block_stop"),
        &json!({ "type": "content_block_stop", "index": 1 }).to_string(),
    );
    assert!(stopped_unsigned.is_ok_and(|evs| {
        !evs.iter()
            .any(|e| matches!(e, NormalizedStreamEvent::OpaqueBlockComplete(_)))
    }));
    assert!(
        dec.push_frame(
            Some("message_delta"),
            &json!({ "type": "message_delta", "delta": { "stop_reason": "max_tokens" } })
                .to_string(),
        )
        .is_ok()
    );
    assert!(dec.finish_stream().is_ok());
}

#[test]
fn anthropic_missing_stop_reason_is_incomplete_and_dup_start_rejected() {
    let target = target_for(
        "prov-ant",
        ApiKind::AnthropicMessages,
        "https://api.anthropic.com",
        "claude-sonnet-4-20250514",
    );
    let limits = crate::gateway::limits::DecoderLimits::default();
    let ns = anthropic::decode_completion_json(
        &target,
        &json!({ "type": "message", "id": "msg_1", "content": [{ "type": "text", "text": "partial" }] }),
        &limits,
        None,
        None,
    );
    assert!(ns.is_ok_and(|evs| {
        evs.iter()
            .any(|e| matches!(e, NormalizedStreamEvent::Finish(FinishReason::Incomplete)))
    }));

    let mut dec = anthropic::AnthropicStreamDecoder::new(target, limits);
    assert!(
        dec.push_frame(
            Some("content_block_start"),
            &json!({ "type": "content_block_start", "index": 0, "content_block": { "type": "text", "text": "a" } }).to_string(),
        )
        .is_ok()
    );
    assert!(
        dec.push_frame(
            Some("content_block_start"),
            &json!({ "type": "content_block_start", "index": 0, "content_block": { "type": "text", "text": "b" } }).to_string(),
        )
        .is_err()
    );
    assert!(
        dec.push_frame(
            Some("content_block_delta"),
            &json!({ "type": "content_block_delta", "index": 9, "delta": { "type": "signature_delta", "signature": "sig" } }).to_string(),
        )
        .is_err()
    );
}
