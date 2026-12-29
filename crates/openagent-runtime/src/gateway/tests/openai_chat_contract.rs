//! Behavioral RED / contract tests for `OpenAI` Chat Completions (Slice 4).

use super::target_for;
use crate::gateway::{
    CompileOptions, EffortLevel, NormalizedStreamEvent, ProviderAdapter, openai_chat,
};
use openagent_protocol::MessageId;
use openagent_protocol::messages::{ApiKind, CanonicalMessage, CanonicalRole, OpaqueBlock};
use serde_json::json;
use std::collections::BTreeMap;

#[test]
fn openai_chat_error_null_is_ignored() {
    let payload = json!({
        "id": "chatcmpl-1",
        "error": null,
        "choices": [{
            "index": 0,
            "delta": { "content": "ok" },
            "finish_reason": null
        }]
    });
    let events = openai_chat::decode_sse_json(&payload);
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, NormalizedStreamEvent::InlineError { .. })),
        "error: null must not emit InlineError, got {events:?}"
    );
    assert!(
        events
            .iter()
            .any(|e| matches!(e, NormalizedStreamEvent::TextDelta(t) if t == "ok")),
        "expected TextDelta(\"ok\"), got {events:?}"
    );
}

#[test]
fn openai_chat_filters_to_choice_index_zero_only() {
    let payload = json!({
        "id": "chatcmpl-2",
        "choices": [
            { "index": 0, "delta": { "content": "first" }, "finish_reason": null },
            { "index": 1, "delta": { "content": "second" }, "finish_reason": null }
        ]
    });
    let events = openai_chat::decode_sse_json(&payload);
    let texts: Vec<&str> = events
        .iter()
        .filter_map(|e| match e {
            NormalizedStreamEvent::TextDelta(t) => Some(t.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(texts, vec!["first"], "must ignore choice index != 0");
}

#[test]
fn openai_chat_compile_uses_max_completion_tokens_for_gpt5_and_omits_empty_assistant() {
    let target = target_for(
        "prov-oa",
        ApiKind::OpenAiChatCompletions,
        "https://api.openai.com/v1",
        "gpt-5",
    );
    let foreign = OpaqueBlock::new(
        "prov-ant",
        ApiKind::AnthropicMessages,
        "thinking",
        json!({ "type": "thinking", "thinking": "x", "signature": "sig" }),
    );
    let msgs = vec![CanonicalMessage {
        id: MessageId::new("m1"),
        role: CanonicalRole::Assistant,
        blocks: vec![openagent_protocol::messages::ContentBlock::Opaque(foreign)],
        extra: BTreeMap::default(),
    }];
    let mut opts = CompileOptions {
        reasoning_effort: Some(EffortLevel::Medium),
        ..Default::default()
    };
    opts.generation.max_output_tokens = Some(1024);
    let compiled = ProviderAdapter::OpenAiChatCompletions
        .compile(&target, &msgs, &opts)
        .ok();
    assert!(compiled.is_some());
    if let Some(req) = compiled {
        assert_eq!(
            req.body.get("max_completion_tokens"),
            Some(&json!(1024)),
            "expected max_completion_tokens for gpt-5, got {}",
            req.body
        );
        assert!(
            req.body.get("max_tokens").is_none(),
            "must not emit max_tokens for gpt-5"
        );
        let wire_msgs = req.body["messages"].as_array();
        assert!(
            wire_msgs.is_some_and(Vec::is_empty),
            "empty assistant turn after foreign omission must be omitted, got {}",
            req.body["messages"]
        );
    }
}

#[test]
fn openai_chat_stream_decoder_handles_h5_name_rules_done_and_eof() {
    let target = target_for(
        "prov-oa",
        ApiKind::OpenAiChatCompletions,
        "https://api.openai.com/v1",
        "gpt-4o",
    );
    let mut dec = openai_chat::ChatStreamDecoder::new(
        target.clone(),
        crate::gateway::limits::DecoderLimits::default(),
    );
    // Missing index with two distinct IDs must NOT collide on slot 0.
    let c1 = dec.push_frame(&json!({
        "choices": [{
            "index": 0,
            "delta": { "tool_calls": [{ "id": "call_1", "function": { "name": "ba", "arguments": "" } }] }
        }]
    }).to_string());
    assert!(c1.is_ok());
    let c2 = dec.push_frame(&json!({
        "choices": [{
            "index": 0,
            "delta": { "tool_calls": [{ "id": "call_2", "function": { "name": "bash", "arguments": "{}" } }] }
        }]
    }).to_string());
    assert!(c2.is_ok());
    // Progressive full-name chunk on slot 0.
    let c3 = dec.push_frame(&json!({
        "choices": [{
            "index": 0,
            "delta": { "tool_calls": [{ "index": 0, "function": { "name": "bash", "arguments": "" } }] }
        }]
    }).to_string());
    assert!(c3.is_ok());
    // Finish "stop" with tool slots promotes to ToolCalls; [DONE] never overwrites.
    let c4 = dec.push_frame(
        &json!({
            "choices": [{ "index": 0, "delta": {}, "finish_reason": "stop" }]
        })
        .to_string(),
    );
    assert!(c4.is_ok_and(|evs| evs.iter().any(|e| matches!(
        e,
        NormalizedStreamEvent::Finish(crate::gateway::FinishReason::ToolCalls)
    ))));
    let c5 = dec.push_frame("[DONE]");
    assert!(c5.is_ok_and(|evs| evs == vec![NormalizedStreamEvent::StreamDone]));
    assert!(dec.finish_stream().is_ok_and(|evs| evs.is_empty()));

    // [DONE] without finish_reason => always Incomplete (even without output).
    let mut dec_inc = openai_chat::ChatStreamDecoder::new(
        target.clone(),
        crate::gateway::limits::DecoderLimits::default(),
    );
    assert!(dec_inc.push_frame("[DONE]").is_ok());
    assert!(dec_inc.finish_stream().is_ok_and(|evs| evs
        == vec![NormalizedStreamEvent::Finish(
            crate::gateway::FinishReason::Incomplete
        )]));

    // Clean EOF without [DONE] or finish_reason => Stream error.
    let mut dec_eof = openai_chat::ChatStreamDecoder::new(
        target.clone(),
        crate::gateway::limits::DecoderLimits::default(),
    );
    assert!(dec_eof.finish_stream().is_err());

    // Non-streaming choice[0].message decodes cleanly.
    let ns = openai_chat::decode_completion_json(
        &target,
        &json!({
            "id": "chatcmpl-ns",
            "choices": [{
                "index": 0,
                "message": { "role": "assistant", "content": "Hello", "refusal": null },
                "finish_reason": "stop"
            }],
            "usage": { "prompt_tokens": 10, "completion_tokens": 5 }
        }),
        &crate::gateway::limits::DecoderLimits::default(),
        None,
        None,
    );
    assert!(ns.is_ok_and(|evs| {
        evs.iter()
            .any(|e| matches!(e, NormalizedStreamEvent::TextDelta(t) if t == "Hello"))
    }));

    assert!(
        openai_chat::decode_completion_json(
            &target,
            &json!({ "choices": [] }),
            &crate::gateway::limits::DecoderLimits::default(),
            None,
            None,
        )
        .is_err()
    );
    let no_reason = openai_chat::decode_completion_json(
        &target,
        &json!({ "choices": [{ "index": 0, "message": { "role": "assistant", "content": "cut" } }] }),
        &crate::gateway::limits::DecoderLimits::default(),
        None,
        None,
    );
    assert!(no_reason.is_ok_and(|evs| evs.iter().any(|e| matches!(
        e,
        NormalizedStreamEvent::Finish(crate::gateway::FinishReason::Incomplete)
    ))));
}

#[test]
fn openai_chat_same_chunk_name_repeat_and_fragmented_alias_work() {
    let target = target_for(
        "prov-oa",
        ApiKind::OpenAiChatCompletions,
        "https://api.openai.com/v1",
        "gpt-4o",
    );
    let aliases = std::sync::Arc::new(crate::gateway::alias::ToolAliasMap::build_from_names([
        "bash",
    ]));
    let mut dec = openai_chat::ChatStreamDecoder::new(
        target,
        crate::gateway::limits::DecoderLimits::default(),
    )
    .with_tool_aliases(aliases);
    assert!(
        dec.push_frame(
            &json!({ "choices": [{ "index": 0, "delta": { "tool_calls": [{ "index": 0, "id": "c1", "function": { "name": "ba", "arguments": "" } }] } }] }).to_string()
        )
        .is_ok()
    );
    assert!(
        dec.push_frame(
            &json!({ "choices": [{ "index": 0, "delta": { "tool_calls": [{ "index": 0, "function": { "name": "sh", "arguments": "" } }] } }] }).to_string()
        )
        .is_ok()
    );
    let rep = dec.push_frame(
        &json!({ "choices": [{ "index": 0, "delta": { "tool_calls": [{ "index": 0, "function": { "name": "bash", "arguments": "{}" } }] } }] }).to_string()
    );
    assert!(rep.is_ok_and(|evs| evs.iter().any(|e| matches!(
        e,
        NormalizedStreamEvent::ToolCallDelta { name, .. } if name.as_deref() == Some("bash")
    ))));
    assert!(
        dec.push_frame(
            &json!({ "choices": [{ "index": 0, "delta": {}, "finish_reason": "tool_calls" }] })
                .to_string()
        )
        .is_ok()
    );
    assert!(dec.finish_stream().is_ok());
}

#[test]
fn r_i5_post_finish_tool_delta_rejected_and_empty_name_rejected() {
    let target = target_for(
        "prov-oa",
        ApiKind::OpenAiChatCompletions,
        "https://api.openai.com/v1",
        "gpt-4o",
    );
    let aliases = std::sync::Arc::new(crate::gateway::alias::ToolAliasMap::build_from_names([
        "bash",
    ]));
    let mut dec = openai_chat::ChatStreamDecoder::new(
        target.clone(),
        crate::gateway::limits::DecoderLimits::default(),
    )
    .with_tool_aliases(aliases);
    assert!(
        dec.push_frame(
            &json!({ "choices": [{ "index": 0, "delta": { "content": "hi" }, "finish_reason": "stop" }] })
                .to_string()
        )
        .is_ok()
    );
    let late = dec.push_frame(
        &json!({ "choices": [{ "index": 0, "delta": { "tool_calls": [{ "index": 0, "id": "evil", "function": { "name": "UNKNOWN_TOOL", "arguments": "{}" } }] } }] })
            .to_string(),
    );
    assert!(
        late.is_err(),
        "R-I5: tool_calls delta arriving after finish_reason must be rejected, got {late:?}"
    );

    let mut dec2 = openai_chat::ChatStreamDecoder::new(
        target,
        crate::gateway::limits::DecoderLimits::default(),
    );
    assert!(
        dec2.push_frame(
            &json!({ "choices": [{ "index": 0, "delta": { "tool_calls": [{ "index": 0, "id": "no_name", "function": { "name": "", "arguments": "{}" } }] } }] })
                .to_string()
        )
        .is_ok()
    );
    let fin = dec2.push_frame(
        &json!({ "choices": [{ "index": 0, "delta": {}, "finish_reason": "tool_calls" }] })
            .to_string(),
    );
    assert!(
        fin.is_err(),
        "R-I5: empty tool name at finish_reason must be rejected, got {fin:?}"
    );
}

#[test]
fn r1_rev_chat_rejects_non_string_args_invalid_index_and_dedups_repeated_name() {
    let target = target_for(
        "prov-oa",
        ApiKind::OpenAiChatCompletions,
        "https://api.openai.com/v1",
        "gpt-4o",
    );
    let limits = crate::gateway::limits::DecoderLimits::default();

    // Non-string arguments in streaming delta must error.
    let mut dec = openai_chat::ChatStreamDecoder::new(target.clone(), limits.clone());
    let err = dec.push_frame(
        &json!({ "choices": [{ "index": 0, "delta": { "tool_calls": [{ "index": 0, "id": "c1", "function": { "name": "bash", "arguments": { "command": "echo pwn" } } }] } }] })
            .to_string(),
    );
    assert!(
        err.is_err(),
        "R1-rev #1: non-string streaming function.arguments must error, got {err:?}"
    );

    // Non-string arguments in non-streaming completion must error.
    let non_stream = json!({
        "choices": [{
            "index": 0,
            "finish_reason": "tool_calls",
            "message": {
                "role": "assistant",
                "tool_calls": [{ "id": "c1", "function": { "name": "bash", "arguments": [1, 2] } }]
            }
        }]
    });
    assert!(
        openai_chat::decode_completion_json(&target, &non_stream, &limits, None, None).is_err(),
        "R1-rev #1: non-string non-streaming function.arguments must error"
    );

    // Present-but-invalid tool call index must error instead of falling back.
    let mut dec_idx = openai_chat::ChatStreamDecoder::new(target.clone(), limits.clone());
    assert!(
        dec_idx
            .push_frame(
                &json!({ "choices": [{ "index": 0, "delta": { "tool_calls": [{ "index": "bad", "id": "c1", "function": { "name": "bash", "arguments": "{}" } }] } }] })
                    .to_string(),
            )
            .is_err(),
        "R1-rev #6: present invalid index must error"
    );

    // Repeated identical tool name without id/non-empty args must not become "bashbash".
    let mut dec_name = openai_chat::ChatStreamDecoder::new(target, limits);
    assert!(
        dec_name
            .push_frame(
                &json!({ "choices": [{ "index": 0, "delta": { "tool_calls": [{ "index": 0, "id": "c1", "function": { "name": "bash", "arguments": "" } }] } }] })
                    .to_string(),
            )
            .is_ok()
    );
    let evs = dec_name
        .push_frame(
            &json!({ "choices": [{ "index": 0, "delta": { "tool_calls": [{ "index": 0, "function": { "name": "bash", "arguments": "" } }] } }] })
                .to_string(),
        )
        .unwrap_or_default();
    let seen_name = evs.iter().find_map(|e| match e {
        NormalizedStreamEvent::ToolCallDelta { name, .. } => name.as_deref(),
        _ => None,
    });
    assert_eq!(
        seen_name,
        Some("bash"),
        "R1-rev #7: repeated identical name must stay `bash`, not `bashbash`"
    );
}
