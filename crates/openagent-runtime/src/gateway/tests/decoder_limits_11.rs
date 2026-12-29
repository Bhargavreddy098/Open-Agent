//! Paired exact-at-cap (`Ok`) and cap-plus-one (`Err(LimitExceeded)`)
//! fixtures for all 11 fields of [`DecoderLimits`] (Task 4.12.1).

use super::target_for;
use crate::gateway::NormalizedStreamEvent;
use crate::gateway::accumulate::EventAccumulator;
use crate::gateway::anthropic::{self, AnthropicStreamDecoder};
use crate::gateway::limits::{DecodeError, DecoderLimits};
use crate::gateway::openai_chat::ChatStreamDecoder;
use crate::gateway::openai_responses::ResponsesStreamDecoder;
use openagent_protocol::messages::ApiKind;
use serde_json::json;

fn run_chat_frame(frame: &str, limits: DecoderLimits) -> Result<usize, DecodeError> {
    let target = target_for(
        "p-limits",
        ApiKind::OpenAiChatCompletions,
        "https://api.openai.com/v1",
        "gpt-4o",
    );
    let mut dec = ChatStreamDecoder::new(target, limits.clone());
    let mut acc = EventAccumulator::new(limits);
    let mut emitted = 0usize;
    for ev in dec.push_frame(frame)? {
        emitted += 1;
        acc.push(ev)?;
    }
    for ev in dec.push_frame("[DONE]")? {
        acc.push(ev)?;
    }
    for ev in dec.finish_stream()? {
        acc.push(ev)?;
    }
    let _ = acc.finalize(true);
    Ok(emitted)
}

#[test]
fn decoder_limit_01_max_total_decoded_bytes_exact_and_over() {
    let limits = DecoderLimits {
        max_total_decoded_bytes: 5,
        ..DecoderLimits::default()
    };
    let ok_frame = json!({
        "choices": [{ "index": 0, "delta": { "content": "abcde" }, "finish_reason": "stop" }]
    })
    .to_string();
    assert!(run_chat_frame(&ok_frame, limits.clone()).is_ok());

    let over_frame = json!({
        "choices": [{ "index": 0, "delta": { "content": "abcdef" }, "finish_reason": "stop" }]
    })
    .to_string();
    assert_eq!(
        run_chat_frame(&over_frame, limits),
        Err(DecodeError::LimitExceeded {
            limit: "max_total_decoded_bytes",
            max: 5,
        })
    );
}

#[test]
fn decoder_limit_02_max_tool_call_slots_exact_and_over() {
    let limits = DecoderLimits {
        max_tool_call_slots: 2,
        ..DecoderLimits::default()
    };
    let ok_frame = json!({
        "choices": [{
            "index": 0,
            "delta": {
                "tool_calls": [
                    { "index": 0, "id": "c0", "function": { "name": "bash", "arguments": "{}" } },
                    { "index": 1, "id": "c1", "function": { "name": "bash", "arguments": "{}" } }
                ]
            },
            "finish_reason": "tool_calls"
        }]
    })
    .to_string();
    assert!(run_chat_frame(&ok_frame, limits.clone()).is_ok());

    let over_frame = json!({
        "choices": [{
            "index": 0,
            "delta": {
                "tool_calls": [
                    { "index": 0, "id": "c0", "function": { "name": "bash", "arguments": "{}" } },
                    { "index": 1, "id": "c1", "function": { "name": "bash", "arguments": "{}" } },
                    { "index": 2, "id": "c2", "function": { "name": "bash", "arguments": "{}" } }
                ]
            },
            "finish_reason": "tool_calls"
        }]
    })
    .to_string();
    assert_eq!(
        run_chat_frame(&over_frame, limits),
        Err(DecodeError::LimitExceeded {
            limit: "max_tool_call_slots",
            max: 2,
        })
    );
}

#[test]
fn decoder_limit_03_max_tool_args_bytes_per_call_exact_and_over() {
    let limits = DecoderLimits {
        max_tool_args_bytes_per_call: 10,
        max_tool_args_bytes_total: 100,
        ..DecoderLimits::default()
    };
    let exact_args = r#"{"a":1234}"#;
    assert_eq!(exact_args.len(), 10);
    let ok_frame = json!({
        "choices": [{
            "index": 0,
            "delta": {
                "tool_calls": [
                    { "index": 0, "id": "c0", "function": { "name": "bash", "arguments": exact_args } }
                ]
            },
            "finish_reason": "tool_calls"
        }]
    })
    .to_string();
    assert!(run_chat_frame(&ok_frame, limits.clone()).is_ok());

    let over_args = r#"{"a":12345}"#;
    assert_eq!(over_args.len(), 11);
    let over_frame = json!({
        "choices": [{
            "index": 0,
            "delta": {
                "tool_calls": [
                    { "index": 0, "id": "c0", "function": { "name": "bash", "arguments": over_args } }
                ]
            },
            "finish_reason": "tool_calls"
        }]
    })
    .to_string();
    assert_eq!(
        run_chat_frame(&over_frame, limits),
        Err(DecodeError::LimitExceeded {
            limit: "max_tool_args_bytes_per_call",
            max: 10,
        })
    );
}

#[test]
fn decoder_limit_04_max_tool_args_bytes_total_exact_and_over() {
    let limits = DecoderLimits {
        max_tool_args_bytes_per_call: 10,
        max_tool_args_bytes_total: 14,
        ..DecoderLimits::default()
    };
    let seven = r#"{"a":1}"#;
    let eight = r#"{"a":12}"#;
    assert_eq!(seven.len(), 7);
    assert_eq!(eight.len(), 8);

    let ok_frame = json!({
        "choices": [{
            "index": 0,
            "delta": {
                "tool_calls": [
                    { "index": 0, "id": "c0", "function": { "name": "bash", "arguments": seven } },
                    { "index": 1, "id": "c1", "function": { "name": "bash", "arguments": seven } }
                ]
            },
            "finish_reason": "tool_calls"
        }]
    })
    .to_string();
    assert!(run_chat_frame(&ok_frame, limits.clone()).is_ok());

    let over_frame = json!({
        "choices": [{
            "index": 0,
            "delta": {
                "tool_calls": [
                    { "index": 0, "id": "c0", "function": { "name": "bash", "arguments": seven } },
                    { "index": 1, "id": "c1", "function": { "name": "bash", "arguments": eight } }
                ]
            },
            "finish_reason": "tool_calls"
        }]
    })
    .to_string();
    assert_eq!(
        run_chat_frame(&over_frame, limits),
        Err(DecodeError::LimitExceeded {
            limit: "max_tool_args_bytes_total",
            max: 14,
        })
    );
}

#[test]
fn decoder_limit_05_max_reasoning_buffer_bytes_exact_and_over() {
    let limits = DecoderLimits {
        max_reasoning_buffer_bytes: 8,
        ..DecoderLimits::default()
    };
    let ok_frame = json!({
        "choices": [{
            "index": 0,
            "delta": { "reasoning_content": "12345678", "content": "ok" },
            "finish_reason": "stop"
        }]
    })
    .to_string();
    assert!(run_chat_frame(&ok_frame, limits.clone()).is_ok());

    let over_frame = json!({
        "choices": [{
            "index": 0,
            "delta": { "reasoning_content": "123456789", "content": "ok" },
            "finish_reason": "stop"
        }]
    })
    .to_string();
    assert_eq!(
        run_chat_frame(&over_frame, limits),
        Err(DecodeError::LimitExceeded {
            limit: "max_reasoning_buffer_bytes",
            max: 8,
        })
    );
}

#[test]
fn decoder_limit_06_max_metadata_bytes_exact_and_over() -> Result<(), DecodeError> {
    let exact_usage = json!({ "prompt_tokens": 1, "completion_tokens": 2 });
    let exact_len = serde_json::to_string(&exact_usage)
        .map_err(|e| DecodeError::Protocol(e.to_string()))?
        .len();
    let over_usage = json!({ "prompt_tokens": 10, "completion_tokens": 2 });
    let over_len = serde_json::to_string(&over_usage)
        .map_err(|e| DecodeError::Protocol(e.to_string()))?
        .len();
    assert_eq!(over_len, exact_len + 1);

    let limits = DecoderLimits {
        max_metadata_bytes: exact_len,
        ..DecoderLimits::default()
    };
    let ok_frame = json!({
        "choices": [{ "index": 0, "delta": { "content": "ok" }, "finish_reason": "stop" }],
        "usage": exact_usage
    })
    .to_string();
    assert!(run_chat_frame(&ok_frame, limits.clone()).is_ok());

    let over_frame = json!({
        "choices": [{ "index": 0, "delta": { "content": "ok" }, "finish_reason": "stop" }],
        "usage": over_usage
    })
    .to_string();
    assert_eq!(
        run_chat_frame(&over_frame, limits),
        Err(DecodeError::LimitExceeded {
            limit: "max_metadata_bytes",
            max: exact_len,
        })
    );
    Ok(())
}

#[test]
fn decoder_limit_07_max_opaque_blocks_exact_and_over() -> Result<(), DecodeError> {
    let target = target_for(
        "p-anth",
        ApiKind::AnthropicMessages,
        "https://api.anthropic.com",
        "claude-sonnet-4-5",
    );
    let limits = DecoderLimits {
        max_opaque_blocks: 2,
        ..DecoderLimits::default()
    };
    let ok_body = json!({
        "id": "m_opaque_ok",
        "type": "message",
        "role": "assistant",
        "stop_reason": "end_turn",
        "content": [
            { "type": "redacted_thinking", "data": "enc_1" },
            { "type": "redacted_thinking", "data": "enc_2" }
        ],
        "usage": { "input_tokens": 1, "output_tokens": 1 }
    });
    let evs = anthropic::decode_completion_json(&target, &ok_body, &limits, None, None)?;
    let mut acc = EventAccumulator::new(limits.clone());
    for ev in evs {
        acc.push(ev)?;
    }
    let done = acc.finalize(true);
    assert_eq!(done.opaque_blocks.len(), 2);

    let over_body = json!({
        "id": "m_opaque_over",
        "type": "message",
        "role": "assistant",
        "stop_reason": "end_turn",
        "content": [
            { "type": "redacted_thinking", "data": "enc_1" },
            { "type": "redacted_thinking", "data": "enc_2" },
            { "type": "redacted_thinking", "data": "enc_3" }
        ],
        "usage": { "input_tokens": 1, "output_tokens": 1 }
    });
    assert_eq!(
        anthropic::decode_completion_json(&target, &over_body, &limits, None, None),
        Err(DecodeError::LimitExceeded {
            limit: "max_opaque_blocks",
            max: 2,
        })
    );
    Ok(())
}

#[test]
fn decoder_limit_08_max_content_blocks_exact_and_over() -> Result<(), DecodeError> {
    let target = target_for(
        "p-anth",
        ApiKind::AnthropicMessages,
        "https://api.anthropic.com",
        "claude-sonnet-4-5",
    );
    let limits = DecoderLimits {
        max_content_blocks: 2,
        ..DecoderLimits::default()
    };
    let ok_body = json!({
        "id": "m_blk_ok",
        "type": "message",
        "role": "assistant",
        "stop_reason": "end_turn",
        "content": [
            { "type": "text", "text": "one" },
            { "type": "text", "text": "two" }
        ],
        "usage": { "input_tokens": 1, "output_tokens": 1 }
    });
    let evs = anthropic::decode_completion_json(&target, &ok_body, &limits, None, None)?;
    assert_ne!(evs, Vec::new());

    let over_body = json!({
        "id": "m_blk_over",
        "type": "message",
        "role": "assistant",
        "stop_reason": "end_turn",
        "content": [
            { "type": "text", "text": "one" },
            { "type": "text", "text": "two" },
            { "type": "text", "text": "three" }
        ],
        "usage": { "input_tokens": 1, "output_tokens": 1 }
    });
    assert_eq!(
        anthropic::decode_completion_json(&target, &over_body, &limits, None, None),
        Err(DecodeError::LimitExceeded {
            limit: "max_content_blocks",
            max: 2,
        })
    );
    Ok(())
}

#[test]
fn decoder_limit_09_max_extension_events_exact_and_over_r6() -> Result<(), DecodeError> {
    let limits = DecoderLimits {
        max_extension_events: 2,
        ..DecoderLimits::default()
    };
    let mut anth = AnthropicStreamDecoder::new(
        target_for(
            "p-anth",
            ApiKind::AnthropicMessages,
            "https://api.anthropic.com",
            "claude-sonnet-4-5",
        ),
        limits.clone(),
    );
    for idx in 0..2 {
        let name = format!("vendor.ext_{idx}");
        let body = format!(r#"{{"type":"{name}"}}"#);
        assert_eq!(
            anth.push_frame(Some(&name), &body)?,
            vec![NormalizedStreamEvent::ExtensionEvent { name }]
        );
    }
    assert_eq!(
        anth.push_frame(Some("vendor.ext_2"), r#"{"type":"vendor.ext_2"}"#),
        Err(DecodeError::LimitExceeded {
            limit: "max_extension_events",
            max: 2,
        })
    );

    let mut resp = ResponsesStreamDecoder::new(
        target_for(
            "p-oa",
            ApiKind::OpenAiResponses,
            "https://api.openai.com/v1",
            "gpt-5",
        ),
        limits,
    );
    for idx in 0..2 {
        let name = format!("response.vendor_{idx}");
        let body = format!(r#"{{"type":"{name}"}}"#);
        assert_eq!(
            resp.push_frame(Some(&name), &body)?,
            vec![NormalizedStreamEvent::ExtensionEvent { name }]
        );
    }
    assert_eq!(
        resp.push_frame(Some("response.vendor_2"), r#"{"type":"response.vendor_2"}"#,),
        Err(DecodeError::LimitExceeded {
            limit: "max_extension_events",
            max: 2,
        })
    );
    Ok(())
}

#[test]
fn decoder_limit_10_max_temp_json_bytes_exact_and_over() {
    let ok_frame = json!({
        "choices": [{ "index": 0, "delta": { "content": "a" }, "finish_reason": "stop" }]
    })
    .to_string();
    let cap = ok_frame.len();
    let over_frame = json!({
        "choices": [{ "index": 0, "delta": { "content": "ab" }, "finish_reason": "stop" }]
    })
    .to_string();
    assert_eq!(over_frame.len(), cap + 1);

    let limits = DecoderLimits {
        max_temp_json_bytes: cap,
        ..DecoderLimits::default()
    };
    assert!(run_chat_frame(&ok_frame, limits.clone()).is_ok());
    assert_eq!(
        run_chat_frame(&over_frame, limits),
        Err(DecodeError::LimitExceeded {
            limit: "max_temp_json_bytes",
            max: cap,
        })
    );
}

#[test]
fn decoder_limit_11_max_event_vec_len_exact_and_over() -> Result<(), DecodeError> {
    let limits = DecoderLimits {
        max_event_vec_len: 3,
        ..DecoderLimits::default()
    };
    // Single frame producing 3 events: TextDelta + Finish + Usage.
    let ok_frame = json!({
        "choices": [{ "index": 0, "delta": { "content": "hi" }, "finish_reason": "stop" }],
        "usage": { "prompt_tokens": 1, "completion_tokens": 1 }
    })
    .to_string();
    assert_eq!(run_chat_frame(&ok_frame, limits.clone())?, 3);

    // Single frame producing 4 events: ReasoningDelta + TextDelta + Finish + Usage.
    let over_frame = json!({
        "choices": [{
            "index": 0,
            "delta": { "reasoning_content": "r", "content": "hi" },
            "finish_reason": "stop"
        }],
        "usage": { "prompt_tokens": 1, "completion_tokens": 1 }
    })
    .to_string();
    assert_eq!(
        run_chat_frame(&over_frame, limits),
        Err(DecodeError::LimitExceeded {
            limit: "max_event_vec_len",
            max: 3,
        })
    );
    Ok(())
}
