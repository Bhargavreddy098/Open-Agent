//! Batch R5 provider-specific protocol regression tests (`R-I6`, `R-I8`, `R-I9`).

use super::target_for;
use crate::gateway::limits::DecoderLimits;
use crate::gateway::{
    CompileOptions, FinishReason, NormalizedStreamEvent, ProviderAdapter, ReasoningMode,
    ResponseFormat,
};
use openagent_protocol::messages::ApiKind;
use serde_json::json;

#[test]
fn r5_i6_responses_dedups_done_rejects_non_string_args_and_gates_summary()
-> Result<(), Box<dyn std::error::Error>> {
    let target = target_for(
        "p-oa",
        ApiKind::OpenAiResponses,
        "https://api.openai.com/v1",
        "o3-mini",
    );
    let limits = DecoderLimits::default();
    let mut dec =
        crate::gateway::openai_responses::ResponsesStreamDecoder::new(target.clone(), limits);
    let mut count = 0usize;
    for _ in 0..2 {
        let evs = dec.push_frame(
            None,
            &json!({
                "type": "response.output_text.done",
                "output_index": 0,
                "content_index": 0,
                "text": "hello once"
            })
            .to_string(),
        )?;
        count += evs
            .iter()
            .filter(|e| matches!(e, NormalizedStreamEvent::TextDelta(_)))
            .count();
    }
    assert_eq!(
        count, 1,
        "repeated output_text.done must not duplicate text"
    );

    assert!(
        dec.push_frame(
            None,
            &json!({
                "type": "response.function_call_arguments.done",
                "output_index": 1,
                "arguments": 42
            })
            .to_string(),
        )
        .is_err(),
        "non-string function_call_arguments.done arguments must error"
    );

    let mut reasoning_dedup = 0usize;
    for _ in 0..2 {
        let evs = dec.push_frame(
            None,
            &json!({
                "type": "response.output_item.done",
                "output_index": 2,
                "item": { "id": "rs_1", "type": "reasoning", "encrypted_content": "enc" }
            })
            .to_string(),
        )?;
        reasoning_dedup += evs
            .iter()
            .filter(|e| matches!(e, NormalizedStreamEvent::OpaqueBlockComplete(_)))
            .count();
    }
    assert_eq!(
        reasoning_dedup, 1,
        "duplicate reasoning output_item.done must deduplicate"
    );

    let fin = dec.push_frame(
        None,
        &json!({ "type": "response.cancelled", "response": { "id": "r1" } }).to_string(),
    )?;
    assert!(fin.contains(&NormalizedStreamEvent::Finish(FinishReason::Incomplete)));
    let late = dec.push_frame(
        None,
        &json!({
            "type": "response.output_text.delta",
            "output_index": 0,
            "content_index": 0,
            "delta": "late"
        })
        .to_string(),
    )?;
    assert!(late.is_empty(), "late delta after terminal must be ignored");

    let disabled = ProviderAdapter::OpenAiResponses.compile_checked(
        &target,
        &[],
        &CompileOptions {
            reasoning_mode: Some(ReasoningMode::Disabled),
            stream_reasoning: true,
            ..Default::default()
        },
        None,
    )?;
    assert!(
        disabled.body.get("reasoning").is_none(),
        "disabled reasoning must not emit summary: auto"
    );
    Ok(())
}

#[test]
fn r5_i8_anthropic_block_guards_content_limit_and_compile_conflicts()
-> Result<(), Box<dyn std::error::Error>> {
    let mut target = target_for(
        "p-anth",
        ApiKind::AnthropicMessages,
        "https://api.anthropic.com",
        "claude-sonnet-4-20250514",
    );
    let tight = DecoderLimits {
        max_content_blocks: 1,
        ..DecoderLimits::default()
    };
    let two_blocks = json!({
        "id": "m1",
        "type": "message",
        "role": "assistant",
        "stop_reason": "end_turn",
        "content": [
            { "type": "text", "text": "one" },
            { "type": "text", "text": "two" }
        ],
        "usage": { "input_tokens": 1, "output_tokens": 1 }
    });
    assert!(
        crate::gateway::anthropic::decode_completion_json(&target, &two_blocks, &tight, None, None)
            .is_err(),
        "non-streaming Anthropic decoder must enforce max_content_blocks"
    );

    let mut dec = crate::gateway::anthropic::AnthropicStreamDecoder::new(
        target.clone(),
        DecoderLimits::default(),
    );
    dec.push_frame(
        Some("content_block_start"),
        &json!({ "type": "content_block_start", "index": 0, "content_block": { "type": "text", "text": "" } })
            .to_string(),
    )?;
    assert!(
        dec.push_frame(
            Some("content_block_delta"),
            &json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "thinking_delta", "thinking": "wrong" } })
                .to_string(),
        )
        .is_err(),
        "thinking_delta on text block must error"
    );
    dec.push_frame(
        Some("content_block_stop"),
        &json!({ "type": "content_block_stop", "index": 0 }).to_string(),
    )?;
    assert!(
        dec.push_frame(
            Some("content_block_start"),
            &json!({ "type": "content_block_start", "index": 0, "content_block": { "type": "text", "text": "" } })
                .to_string(),
        )
        .is_err(),
        "reopening closed block index must error"
    );

    assert!(
        ProviderAdapter::AnthropicMessages
            .compile_checked(
                &target,
                &[],
                &CompileOptions {
                    response_format: Some(ResponseFormat::JsonObject),
                    ..Default::default()
                },
                None,
            )
            .is_err(),
        "unsupported response_format on Anthropic must return CompileError"
    );

    target.capabilities.adaptive_thinking = true;
    assert!(
        ProviderAdapter::AnthropicMessages
            .compile_checked(
                &target,
                &[],
                &CompileOptions {
                    reasoning_mode: Some(ReasoningMode::Enabled {
                        effort: None,
                        budget_tokens: Some(2_048),
                    }),
                    ..Default::default()
                },
                None,
            )
            .is_err(),
        "adaptive_thinking with explicit budget_tokens must conflict"
    );
    Ok(())
}

#[test]
fn r5_i9_gemini_blocked_usage_and_empty_block_reason() -> Result<(), Box<dyn std::error::Error>> {
    let target = target_for(
        "p-gem",
        ApiKind::GeminiGenerateContent,
        "https://generativelanguage.googleapis.com",
        "gemini-2.5-pro",
    );
    let limits = DecoderLimits::default();
    let blocked = json!({
        "promptFeedback": { "blockReason": "SAFETY" },
        "usageMetadata": { "promptTokenCount": 12, "candidatesTokenCount": 0, "totalTokenCount": 12 }
    });
    let evs =
        crate::gateway::gemini::decode_completion_json(&target, &blocked, &limits, None, None, 1)?;
    assert!(
        evs.iter()
            .any(|e| matches!(e, NormalizedStreamEvent::Usage(u) if u.input_tokens == Some(12))),
        "Gemini promptFeedback block must preserve usageMetadata"
    );

    let empty_block = json!({
        "promptFeedback": { "blockReason": "" },
        "candidates": [{
            "index": 0,
            "finishReason": "STOP",
            "content": { "role": "model", "parts": [{ "text": "ok" }] }
        }]
    });
    let evs2 = crate::gateway::gemini::decode_completion_json(
        &target,
        &empty_block,
        &limits,
        None,
        None,
        2,
    )?;
    assert!(
        evs2.iter()
            .any(|e| matches!(e, NormalizedStreamEvent::Finish(FinishReason::Stop))),
        "empty blockReason must not falsely trigger ContentFilter"
    );
    Ok(())
}
