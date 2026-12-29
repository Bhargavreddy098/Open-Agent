//! Behavioral RED / contract tests for `OpenAI` Responses (Slice 5).

use super::target_for;
use crate::gateway::{
    CompileOptions, FinishReason, NormalizedStreamEvent, ProviderAdapter, openai_responses,
};
use openagent_protocol::MessageId;
use openagent_protocol::messages::{
    ApiKind, CanonicalMessage, CanonicalRole, ContentBlock, TextBlock,
};
use serde_json::json;
use std::collections::BTreeMap;

#[test]
fn responses_incomplete_emits_length_or_incomplete_finish() {
    let target = target_for(
        "prov-oa",
        ApiKind::OpenAiResponses,
        "https://api.openai.com/v1",
        "gpt-4o",
    );
    let payload = json!({
        "type": "response.incomplete",
        "response": {
            "id": "resp_inc",
            "status": "incomplete",
            "incomplete_details": { "reason": "max_output_tokens" }
        }
    });
    let events = openai_responses::decode_sse_json(&target, Some("message"), &payload);
    assert!(
        events
            .iter()
            .any(|e| matches!(e, NormalizedStreamEvent::Finish(FinishReason::Length))),
        "expected Finish(Length) for response.incomplete with max_output_tokens, got {events:?}"
    );
}

#[test]
fn responses_event_message_does_not_shadow_payload_type() {
    let target = target_for(
        "prov-oa",
        ApiKind::OpenAiResponses,
        "https://api.openai.com/v1",
        "gpt-4o",
    );
    let payload = json!({
        "type": "response.output_text.delta",
        "delta": "hello from proxy"
    });
    let events = openai_responses::decode_sse_json(&target, Some("message"), &payload);
    assert!(
        events
            .iter()
            .any(|e| matches!(e, NormalizedStreamEvent::TextDelta(t) if t == "hello from proxy")),
        "generic event: message must not shadow payload.type, got {events:?}"
    );
}

#[test]
fn responses_stateless_compile_sets_store_false_and_encrypted_include() {
    let target = target_for(
        "prov-oa",
        ApiKind::OpenAiResponses,
        "https://api.openai.com/v1",
        "o3-mini",
    );
    let msgs = vec![CanonicalMessage {
        id: MessageId::new("m1"),
        role: CanonicalRole::User,
        blocks: vec![ContentBlock::Text(TextBlock::new("hi"))],
        extra: BTreeMap::default(),
    }];
    let opts = CompileOptions {
        stateless_responses: true,
        stream_reasoning: false,
        ..Default::default()
    };
    let compiled = ProviderAdapter::OpenAiResponses
        .compile(&target, &msgs, &opts)
        .ok();
    assert!(compiled.is_some());
    if let Some(req) = compiled {
        assert_eq!(req.body.get("store"), Some(&json!(false)));
        assert_eq!(
            req.body.get("include"),
            Some(&json!(["reasoning.encrypted_content"]))
        );
    }
}

#[test]
fn responses_compile_sets_stateless_store_false() -> Result<(), Box<dyn std::error::Error>> {
    let target = target_for(
        "prov-oa",
        ApiKind::OpenAiResponses,
        "https://api.openai.com/v1",
        "gpt-4o",
    );
    let msgs = vec![CanonicalMessage {
        id: MessageId::new("m1"),
        role: CanonicalRole::User,
        blocks: vec![ContentBlock::Text(TextBlock::new("hello"))],
        extra: BTreeMap::default(),
    }];
    let compiled = ProviderAdapter::OpenAiResponses.compile_checked(
        &target,
        &msgs,
        &CompileOptions::default(),
        None,
    )?;
    assert_eq!(compiled.body.get("store"), Some(&json!(false)));
    Ok(())
}

#[test]
fn responses_decoder_handles_h4_lazy_delta_defer_and_missing_reasoning_id() {
    let target = target_for(
        "prov-oa",
        ApiKind::OpenAiResponses,
        "https://api.openai.com/v1",
        "o3-mini",
    );
    let mut dec = openai_responses::ResponsesStreamDecoder::new(
        target.clone(),
        crate::gateway::limits::DecoderLimits::default(),
    );
    // Proxy omitted output_item.added before arguments.delta / .done.
    assert!(
        dec.push_frame(
            Some("message"),
            &json!({
                "type": "response.function_call_arguments.delta",
                "output_index": 0,
                "delta": "{\"cmd\":\"ls\"}"
            })
            .to_string(),
        )
        .is_ok()
    );
    // arguments.done defers emitting ToolCallComplete until call_id & name are known.
    let done_args = dec.push_frame(
        None,
        &json!({
            "type": "response.function_call_arguments.done",
            "output_index": 0,
            "arguments": "{\"cmd\":\"ls\"}"
        })
        .to_string(),
    );
    assert!(done_args.is_ok_and(|evs| {
        !evs.iter()
            .any(|e| matches!(e, NormalizedStreamEvent::ToolCallComplete { .. }))
    }));
    let done_item = dec.push_frame(
        None,
        &json!({
            "type": "response.output_item.done",
            "output_index": 0,
            "item": { "type": "function_call", "id": "fc_1", "call_id": "call_1", "name": "bash" }
        })
        .to_string(),
    );
    assert!(done_item.is_ok_and(|evs| evs.iter().any(|e| matches!(
        e,
        NormalizedStreamEvent::ToolCallComplete { id, item_id, name, .. }
            if id == "call_1" && item_id.as_deref() == Some("fc_1") && name == "bash"
    ))));

    // Reasoning item missing `id` is rejected as Protocol error (Q5).
    let bad_reasoning = dec.push_frame(
        None,
        &json!({
            "type": "response.output_item.done",
            "output_index": 1,
            "item": { "type": "reasoning", "encrypted_content": "abc" }
        })
        .to_string(),
    );
    assert!(bad_reasoning.is_err());

    // Non-streaming status: "failed" without type emits InlineError (I-02).
    let failed = openai_responses::decode_completion_json(
        &target,
        &json!({ "id": "resp_f", "status": "failed", "error": { "message": "boom" } }),
        &crate::gateway::limits::DecoderLimits::default(),
        None,
        None,
    );
    assert!(failed.is_ok_and(|evs| {
        evs.iter()
            .any(|e| matches!(e, NormalizedStreamEvent::InlineError { .. }))
    }));
}

#[test]
fn responses_compile_rejects_continuation_with_full_replay() {
    let target = target_for(
        "prov-oa",
        ApiKind::OpenAiResponses,
        "https://api.openai.com/v1",
        "gpt-4o",
    );
    let mut cont = openagent_protocol::messages::ContinuationState::new(
        "run-1",
        target.provider_id.clone(),
        ApiKind::OpenAiResponses,
    );
    cont.response_ids.push("resp_prev".to_owned());
    let msgs = vec![
        CanonicalMessage {
            id: MessageId::new("m1"),
            role: CanonicalRole::User,
            blocks: vec![ContentBlock::Text(TextBlock::new("hi"))],
            extra: BTreeMap::default(),
        },
        CanonicalMessage {
            id: MessageId::new("m2"),
            role: CanonicalRole::Assistant,
            blocks: vec![ContentBlock::Text(TextBlock::new("hello"))],
            extra: BTreeMap::default(),
        },
    ];
    let opts = CompileOptions {
        continuation: Some(cont),
        ..Default::default()
    };
    assert!(matches!(
        openai_responses::compile_request_checked(&target, &msgs, &opts, None),
        Err(crate::gateway::CompileError::ConflictingOptions(_))
    ));
}

#[test]
fn responses_non_streaming_rejects_missing_reasoning_id_and_enforces_slot_cap() {
    let target = target_for(
        "prov-oa",
        ApiKind::OpenAiResponses,
        "https://api.openai.com/v1",
        "o3-mini",
    );
    let limits = crate::gateway::limits::DecoderLimits {
        max_tool_call_slots: 1,
        ..Default::default()
    };
    assert!(
        openai_responses::decode_completion_json(
            &target,
            &json!({ "output": [{ "type": "reasoning", "encrypted_content": "abc" }] }),
            &limits,
            None,
            None,
        )
        .is_err()
    );
    assert!(
        openai_responses::decode_completion_json(
            &target,
            &json!({
                "output": [
                    { "type": "function_call", "call_id": "c1", "name": "bash", "arguments": "{}" },
                    { "type": "function_call", "call_id": "c2", "name": "bash", "arguments": "{}" }
                ]
            }),
            &limits,
            None,
            None,
        )
        .is_err()
    );
}

#[test]
fn min18_responses_seen_reasoning_ids_bounded_without_output_index() {
    let target = target_for(
        "prov-oa",
        ApiKind::OpenAiResponses,
        "https://api.openai.com/v1",
        "o3-mini",
    );
    let limits = crate::gateway::limits::DecoderLimits {
        max_opaque_blocks: 2,
        ..Default::default()
    };
    let mut dec = openai_responses::ResponsesStreamDecoder::new(target, limits);

    for idx in 0..2 {
        let frame = json!({
            "type": "response.output_item.done",
            "item": { "type": "reasoning", "id": format!("rs_{idx}"), "encrypted_content": "abc" }
        })
        .to_string();
        assert!(dec.push_frame(None, &frame).is_ok());
    }

    // Duplicate of an already-accepted reasoning ID remains an idempotent no-op at cap.
    let dup_frame = json!({
        "type": "response.output_item.done",
        "item": { "type": "reasoning", "id": "rs_0", "encrypted_content": "abc" }
    })
    .to_string();
    assert_eq!(dec.push_frame(None, &dup_frame), Ok(vec![]));

    // A distinct reasoning ID beyond max_opaque_blocks must fail BEFORE inserting into seen_reasoning_ids.
    let over_frame = json!({
        "type": "response.output_item.done",
        "item": { "type": "reasoning", "id": "rs_overflow", "encrypted_content": "abc" }
    })
    .to_string();
    let expected = Err(crate::gateway::limits::DecodeError::LimitExceeded {
        limit: "max_opaque_blocks",
        max: 2,
    });
    assert_eq!(dec.push_frame(None, &over_frame), expected);
    // Replaying the rejected ID must STILL return LimitExceeded (proving it was not inserted).
    assert_eq!(dec.push_frame(None, &over_frame), expected);
}
