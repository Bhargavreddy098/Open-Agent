//! Behavioral RED / contract tests for Gemini Native (Slice 7).

use super::target_for;
use crate::gateway::{CompileOptions, FinishReason, NormalizedStreamEvent, gemini};
use openagent_protocol::messages::{
    ApiKind, CanonicalMessage, CanonicalRole, ContentBlock, TextBlock, ToolCallBlock,
    ToolResultBlock,
};
use openagent_protocol::{MessageId, ToolCallId};
use serde_json::json;
use std::collections::BTreeMap;

#[test]
fn gemini_function_response_uses_tool_name_not_tool_call_id() {
    let target = target_for(
        "prov-gm",
        ApiKind::GeminiGenerateContent,
        "https://generativelanguage.googleapis.com",
        "gemini-2.5-flash",
    );
    let msgs = vec![
        CanonicalMessage {
            id: MessageId::new("m1"),
            role: CanonicalRole::User,
            blocks: vec![ContentBlock::Text(TextBlock::new("Run ls"))],
            extra: BTreeMap::default(),
        },
        CanonicalMessage {
            id: MessageId::new("m2"),
            role: CanonicalRole::Assistant,
            blocks: vec![ContentBlock::ToolCall(ToolCallBlock {
                id: ToolCallId::new("call_abc"),
                name: "bash".to_owned(),
                arguments: json!({ "command": "ls" }),
                raw_arguments: None,
                thought_signature: None,
                connection_id: None,
                model_id: None,
                item_id: None,
                cache_control: None,
                extra: BTreeMap::default(),
            })],
            extra: BTreeMap::default(),
        },
        CanonicalMessage {
            id: MessageId::new("m3"),
            role: CanonicalRole::Tool,
            blocks: vec![ContentBlock::ToolResult(ToolResultBlock {
                tool_call_id: ToolCallId::new("call_abc"),
                tool_name: None,
                content: "Cargo.toml".into(),
                is_error: false,
                cache_control: None,
                extra: BTreeMap::default(),
            })],
            extra: BTreeMap::default(),
        },
    ];
    let req = gemini::compile_request(&target, &msgs, &CompileOptions::default());
    assert_eq!(
        req.body["contents"][2]["parts"][0]["functionResponse"]["name"], "bash",
        "functionResponse.name must use declared tool name, never tool_call_id: {}",
        req.body["contents"][2]
    );
}

#[test]
fn gemini_error_null_is_ignored_and_prompt_feedback_block_reports_content_filter() {
    let target = target_for(
        "prov-gm",
        ApiKind::GeminiGenerateContent,
        "https://generativelanguage.googleapis.com",
        "gemini-2.5-flash",
    );
    let ok_null = gemini::decode_sse_json(
        &target,
        &json!({
            "error": null,
            "candidates": [{ "content": { "parts": [{ "text": "hello" }] } }]
        }),
    );
    assert!(
        !ok_null
            .iter()
            .any(|e| matches!(e, NormalizedStreamEvent::InlineError { .. })),
        "error: null must not emit InlineError: {ok_null:?}"
    );

    let blocked = gemini::decode_sse_json(
        &target,
        &json!({ "promptFeedback": { "blockReason": "SAFETY" } }),
    );
    assert!(
        blocked.iter().any(|e| matches!(
            e,
            NormalizedStreamEvent::Finish(FinishReason::ContentFilter)
        )),
        "expected ContentFilter for promptFeedback.blockReason=SAFETY, got {blocked:?}"
    );
}

#[test]
fn gemini_stream_decoder_m2_m5_malformed_fc_and_empty_thought_sig() {
    let target = target_for(
        "prov-gm",
        ApiKind::GeminiGenerateContent,
        "https://generativelanguage.googleapis.com",
        "gemini-2.5-flash",
    );
    let mut dec = gemini::GeminiStreamDecoder::new(
        target.clone(),
        crate::gateway::limits::DecoderLimits::default(),
        42,
    );
    // Two separate chunks with functionCall receive distinct monotonic indices & seed-scoped IDs.
    let e1 = dec.push_frame(
        &json!({
            "candidates": [{
                "index": 0,
                "content": { "parts": [{ "functionCall": { "name": "bash", "args": {} }, "thoughtSignature": "s1" }] }
            }]
        })
        .to_string(),
    );
    assert!(e1.is_ok_and(|evs| {
        !evs.iter()
            .any(|e| matches!(e, NormalizedStreamEvent::OpaqueBlockComplete(_)))
            && evs.iter().any(|e| {
                matches!(
                    e,
                    NormalizedStreamEvent::ToolCallComplete { index: 0, id, thought_signature, .. }
                        if id == "gemini-fc-42-0-bash" && thought_signature.as_deref() == Some("s1")
                )
            })
    }));
    let e2 = dec.push_frame(
        &json!({
            "candidates": [{
                "index": 0,
                "content": { "parts": [{ "functionCall": { "name": "bash", "args": {} } }] }
            }]
        })
        .to_string(),
    );
    assert!(e2.is_ok_and(|evs| evs.iter().any(|e| matches!(
        e,
        NormalizedStreamEvent::ToolCallComplete { index: 1, id, .. }
            if id == "gemini-fc-42-1-bash"
    ))));

    // M5: MALFORMED_FUNCTION_CALL suppresses ToolCallComplete in the same chunk.
    let bad = dec.push_frame(
        &json!({
            "candidates": [{
                "index": 0,
                "finishReason": "MALFORMED_FUNCTION_CALL",
                "content": { "parts": [{ "functionCall": { "name": "bash", "args": {} } }] }
            }]
        })
        .to_string(),
    );
    assert!(bad.is_ok_and(|evs| {
        !evs.iter()
            .any(|e| matches!(e, NormalizedStreamEvent::ToolCallComplete { .. }))
            && evs.iter().any(|e| {
                matches!(
                    e,
                    NormalizedStreamEvent::InlineError {
                        retryable_hint: false,
                        ..
                    }
                )
            })
    }));

    // M5: thought: true with empty text + thoughtSignature emits OpaqueBlock("thought") only.
    let thought_empty = dec.push_frame(
        &json!({
            "candidates": [{
                "index": 0,
                "content": { "parts": [{ "thought": true, "text": "", "thoughtSignature": "tsig" }] }
            }]
        })
        .to_string(),
    );
    assert!(thought_empty.is_ok_and(|evs| {
        !evs.iter().any(|e| matches!(e, NormalizedStreamEvent::ReasoningDelta(_)))
            && evs.iter().any(|e| matches!(e, NormalizedStreamEvent::OpaqueBlockComplete(ob) if ob.block_type == "thought"))
    }));

    // Q6: unsupported schema keyword rejected without weakening.
    let bad_schema_opts = CompileOptions {
        tools: vec![json!({
            "type": "function",
            "function": {
                "name": "bad_tool",
                "parameters": { "type": "object", "oneOf": [{ "type": "string" }] }
            }
        })],
        ..Default::default()
    };
    assert!(matches!(
        gemini::compile_request_checked(&target, &[], &bad_schema_opts, None),
        Err(crate::gateway::CompileError::UnsupportedSchema { .. })
    ));

    // MALFORMED_FUNCTION_CALL sets terminal state so finish_stream() does not report unexpected EOF.
    assert!(dec.finish_stream().is_ok());

    // Empty non-streaming {} payload is rejected as Protocol error.
    assert!(
        gemini::decode_completion_json(
            &target,
            &json!({}),
            &crate::gateway::limits::DecoderLimits::default(),
            None,
            None,
            1,
        )
        .is_err()
    );

    // UI stream_reasoning=true alone must NOT mutate wire thinkingConfig when reasoning_mode is None.
    let ui_only = CompileOptions {
        stream_reasoning: true,
        reasoning_mode: None,
        ..Default::default()
    };
    let compiled_ui = gemini::compile_request_checked(&target, &[], &ui_only, None);
    assert!(compiled_ui.is_ok_and(|req| {
        req.body
            .pointer("/generationConfig/thinkingConfig")
            .is_none()
    }));
}
