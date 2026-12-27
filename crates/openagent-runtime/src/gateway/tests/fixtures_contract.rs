//! Deterministic wire-fixture contract tests across all four supported APIs,
//! historical pre-Phase-3 Serde compatibility, and `DecoderLimits` exhaustion.

use super::super::*;
use super::target_for;
use crate::gateway::accumulate::{EventAccumulator, OutputBlock};
use crate::gateway::decoder::{StreamDecoder, ToolExecutionEligibility};
use crate::gateway::limits::{DecodeError, DecoderLimits};
use crate::gateway::sse::SseDecoder;
use openagent_protocol::messages::{ApiKind, CanonicalMessage, ContentBlock};

fn run_sse_fixture(
    target: &ProviderTarget,
    raw: &str,
    limits: DecoderLimits,
) -> Result<crate::gateway::accumulate::AccumulatedCompletion, DecodeError> {
    let mut sse = SseDecoder::new();
    let mut dec = StreamDecoder::new(target, limits.clone(), 1);
    let mut acc = EventAccumulator::new(limits);
    for frame in sse.push_chunk(raw) {
        for ev in dec.push_frame(frame.event.as_deref(), &frame.data)? {
            acc.push(ev)?;
        }
    }
    for frame in sse.finish() {
        for ev in dec.push_frame(frame.event.as_deref(), &frame.data)? {
            acc.push(ev)?;
        }
    }
    for ev in dec.finish_stream()? {
        acc.push(ev)?;
    }
    Ok(acc.finalize(true))
}

#[test]
fn fixture_openai_chat_text_usage_and_parallel_tools() -> Result<(), DecodeError> {
    let target = target_for(
        "prov-oa",
        ApiKind::OpenAiChatCompletions,
        "https://api.openai.com/v1",
        "gpt-4o",
    );
    let text_raw = include_str!("fixtures/openai_chat/text_and_usage.sse");
    let text_out = run_sse_fixture(&target, text_raw, DecoderLimits::default())?;
    assert_eq!(text_out.text, "Hello world!");
    assert_eq!(text_out.finish_reason, FinishReason::Stop);
    assert_eq!(text_out.usage.input_tokens, Some(60));
    assert_eq!(text_out.usage.cached_read_tokens, Some(40));
    assert_eq!(text_out.usage.output_tokens, Some(20));
    assert_eq!(text_out.usage.reasoning_tokens, Some(5));
    assert_eq!(
        text_out.execution_eligibility,
        ToolExecutionEligibility::Eligible
    );

    let tools_raw = include_str!("fixtures/openai_chat/parallel_fragmented_tools.sse");
    let tools_out = run_sse_fixture(&target, tools_raw, DecoderLimits::default())?;
    assert_eq!(tools_out.tool_calls.len(), 2);
    assert_eq!(tools_out.tool_calls[0].name, "bash");
    assert_eq!(tools_out.tool_calls[1].name, "update_plan");
    assert_eq!(tools_out.finish_reason, FinishReason::ToolCalls);
    assert_eq!(
        tools_out.execution_eligibility,
        ToolExecutionEligibility::Eligible
    );

    let multi_raw = include_str!("fixtures/openai_chat/multi_choice_error_null.json");
    let multi_val: Value =
        serde_json::from_str(multi_raw).map_err(|e| DecodeError::Protocol(e.to_string()))?;
    let events = ProviderAdapter::OpenAiChatCompletions.decode_completion_json(
        &target,
        &multi_val,
        &DecoderLimits::default(),
        None,
        1,
    )?;
    let mut acc = EventAccumulator::new(DecoderLimits::default());
    for ev in events {
        acc.push(ev)?;
    }
    let multi_out = acc.finalize(true);
    assert_eq!(multi_out.text, "primary choice");
    assert!(!multi_out.text.contains("secondary"));
    assert_eq!(multi_out.usage.input_tokens, Some(40));
    assert_eq!(multi_out.usage.cached_read_tokens, Some(10));
    Ok(())
}

#[test]
fn fixture_openai_responses_encrypted_reasoning_and_incomplete_tool() -> Result<(), DecodeError> {
    let target = target_for(
        "prov-oa",
        ApiKind::OpenAiResponses,
        "https://api.openai.com/v1",
        "gpt-5",
    );
    let ok_raw = include_str!("fixtures/openai_responses/encrypted_reasoning_and_tool.sse");
    let ok_out = run_sse_fixture(&target, ok_raw, DecoderLimits::default())?;
    assert_eq!(ok_out.response_id.as_deref(), Some("resp_enc_1"));
    assert_eq!(ok_out.opaque_blocks.len(), 1);
    assert_eq!(ok_out.tool_calls.len(), 1);
    assert_eq!(ok_out.tool_calls[0].name, "bash");
    assert_eq!(ok_out.tool_calls[0].item_id.as_deref(), Some("fc_1"));
    assert_eq!(ok_out.usage.input_tokens, Some(60));
    assert_eq!(ok_out.usage.cached_read_tokens, Some(20));
    assert_eq!(ok_out.usage.reasoning_tokens, Some(10));
    assert_eq!(
        ok_out.execution_eligibility,
        ToolExecutionEligibility::Eligible
    );

    let inc_raw = include_str!("fixtures/openai_responses/incomplete_tool.sse");
    let inc_out = run_sse_fixture(&target, inc_raw, DecoderLimits::default())?;
    assert!(matches!(
        inc_out.finish_reason,
        FinishReason::Length | FinishReason::Incomplete
    ));
    assert!(matches!(
        inc_out.execution_eligibility,
        ToolExecutionEligibility::Blocked(_)
    ));
    Ok(())
}

#[test]
fn fixture_anthropic_thinking_text_tool_and_redacted_completion() -> Result<(), DecodeError> {
    let target = target_for(
        "prov-anth",
        ApiKind::AnthropicMessages,
        "https://api.anthropic.com",
        "claude-sonnet-4-5",
    );
    let sse_raw = include_str!("fixtures/anthropic/thinking_text_tool.sse");
    let out = run_sse_fixture(&target, sse_raw, DecoderLimits::default())?;
    assert_eq!(out.text, "Running ls.");
    assert_eq!(out.opaque_blocks.len(), 1);
    assert_eq!(out.opaque_blocks[0].block_type, "thinking");
    assert_eq!(
        out.opaque_blocks[0]
            .raw_json
            .get("signature")
            .and_then(Value::as_str),
        Some("sig_anth_001")
    );
    assert_eq!(out.tool_calls.len(), 1);
    assert_eq!(out.tool_calls[0].name, "bash");
    assert_eq!(out.usage.input_tokens, Some(40));
    assert_eq!(out.usage.cached_read_tokens, Some(100));
    assert_eq!(out.usage.cache_write_tokens, Some(20));
    assert_eq!(out.usage.output_tokens, Some(25));
    assert_eq!(
        out.execution_eligibility,
        ToolExecutionEligibility::Eligible
    );

    let red_raw = include_str!("fixtures/anthropic/redacted_thinking.json");
    let red_val: Value =
        serde_json::from_str(red_raw).map_err(|e| DecodeError::Protocol(e.to_string()))?;
    let events = ProviderAdapter::AnthropicMessages.decode_completion_json(
        &target,
        &red_val,
        &DecoderLimits::default(),
        None,
        1,
    )?;
    let mut acc = EventAccumulator::new(DecoderLimits::default());
    for ev in events {
        acc.push(ev)?;
    }
    let red_out = acc.finalize(true);
    assert_eq!(red_out.text, "Safe summary.");
    assert_eq!(red_out.opaque_blocks.len(), 1);
    assert_eq!(red_out.opaque_blocks[0].block_type, "redacted_thinking");
    assert_eq!(red_out.usage.context_input_tokens(), 90);
    Ok(())
}

#[test]
fn fixture_gemini_thought_signature_usage_and_error_null() -> Result<(), DecodeError> {
    let target = target_for(
        "prov-gm",
        ApiKind::GeminiGenerateContent,
        "https://generativelanguage.googleapis.com",
        "gemini-2.5-pro",
    );
    let sse_raw = include_str!("fixtures/gemini/thought_signature_and_usage.sse");
    let out = run_sse_fixture(&target, sse_raw, DecoderLimits::default())?;
    assert_eq!(out.text, "Done.");
    assert_eq!(out.reasoning, "Thinking step");
    assert_eq!(out.usage.input_tokens, Some(150));
    assert_eq!(out.usage.cached_read_tokens, Some(50));
    assert_eq!(out.usage.output_tokens, Some(70));
    assert_eq!(out.usage.reasoning_tokens, Some(30));
    assert!(out.blocks.iter().any(|b| matches!(
        b,
        OutputBlock::Text {
            text,
            thought_signature: Some(sig),
        } if text == "Done." && sig == "gem_sig_1"
    )));

    let fc_raw = include_str!("fixtures/gemini/function_call_error_null.json");
    let fc_val: Value =
        serde_json::from_str(fc_raw).map_err(|e| DecodeError::Protocol(e.to_string()))?;
    let events = ProviderAdapter::GeminiGenerateContent.decode_completion_json(
        &target,
        &fc_val,
        &DecoderLimits::default(),
        None,
        7,
    )?;
    let mut acc = EventAccumulator::new(DecoderLimits::default());
    for ev in events {
        acc.push(ev)?;
    }
    let fc_out = acc.finalize(true);
    assert_eq!(fc_out.tool_calls.len(), 1);
    assert_eq!(fc_out.tool_calls[0].name, "bash");
    assert_eq!(
        fc_out.tool_calls[0].thought_signature.as_deref(),
        Some("gem_fc_sig")
    );
    assert_eq!(fc_out.usage.output_tokens, Some(40));
    assert_eq!(fc_out.usage.reasoning_tokens, Some(22));
    Ok(())
}

#[test]
fn fixture_historical_pre_phase3_messages_deserialize_cleanly() -> Result<(), String> {
    let raw = include_str!("fixtures/historical_pre_phase3_messages.json");
    let msgs: Vec<CanonicalMessage> =
        serde_json::from_str(raw).map_err(|e| format!("deserialize failed: {e}"))?;
    assert_eq!(msgs.len(), 3);
    let tr = msgs[2]
        .blocks
        .iter()
        .find_map(|b| match b {
            ContentBlock::ToolResult(t) => Some(t),
            _ => None,
        })
        .ok_or_else(|| "missing tool result".to_owned())?;
    assert!(tr.tool_name.is_none());
    let tc = msgs[1]
        .blocks
        .iter()
        .find_map(|b| match b {
            ContentBlock::ToolCall(t) => Some(t),
            _ => None,
        })
        .ok_or_else(|| "missing tool call".to_owned())?;
    assert!(tc.thought_signature.is_none());
    assert!(tc.raw_arguments.is_none());
    Ok(())
}

#[test]
fn fixture_decoder_limits_reject_oversized_content_cleanly() {
    let target = target_for(
        "prov-oa",
        ApiKind::OpenAiChatCompletions,
        "https://api.openai.com/v1",
        "gpt-4o",
    );
    let raw = include_str!("fixtures/openai_chat/text_and_usage.sse");
    let limits = DecoderLimits {
        max_total_decoded_bytes: 4,
        ..DecoderLimits::default()
    };
    let err = run_sse_fixture(&target, raw, limits);
    assert!(
        matches!(err, Err(DecodeError::LimitExceeded { .. })),
        "expected LimitExceeded on tiny max_total_decoded_bytes, got {err:?}"
    );
}
