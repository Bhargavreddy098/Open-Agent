use super::*;
use serde_json::json;

#[test]
fn earlier_tool_call_complete_blocked_by_later_length_or_error() {
    let mut acc = EventAccumulator::new(DecoderLimits::default());
    assert!(
        acc.push(NormalizedStreamEvent::ToolCallComplete {
            index: 0,
            id: "c1".to_owned(),
            item_id: None,
            name: "bash".to_owned(),
            arguments: ToolCallArguments::Parsed(json!({ "command": "ls" })),
            thought_signature: None,
        })
        .is_ok()
    );
    assert!(
        acc.push(NormalizedStreamEvent::Finish(FinishReason::Length))
            .is_ok()
    );
    let done = acc.finalize(true);
    assert_eq!(
        done.execution_eligibility,
        ToolExecutionEligibility::Blocked(ToolBlockReason::IncompleteOutput)
    );

    // Later restrictive Finish(Length) must override earlier Finish(ToolCalls).
    let mut override_acc = EventAccumulator::new(DecoderLimits::default());
    assert!(
        override_acc
            .push(NormalizedStreamEvent::Finish(FinishReason::ToolCalls))
            .is_ok()
    );
    assert!(
        override_acc
            .push(NormalizedStreamEvent::Finish(FinishReason::Length))
            .is_ok()
    );
    assert_eq!(
        override_acc.finalize(true).execution_eligibility,
        ToolExecutionEligibility::Blocked(ToolBlockReason::IncompleteOutput)
    );
}

#[test]
fn text_signature_binds_to_exact_output_block_index() {
    let mut acc = EventAccumulator::new(DecoderLimits::default());
    assert!(
        acc.push(NormalizedStreamEvent::TextDelta("hi".to_owned()))
            .is_ok()
    );
    assert!(
        acc.push(NormalizedStreamEvent::TextSignature {
            block_index: 0,
            signature: "sig_0".to_owned(),
        })
        .is_ok()
    );
    assert!(matches!(
        acc.push(NormalizedStreamEvent::TextSignature {
            block_index: 5,
            signature: "bad".to_owned(),
        }),
        Err(DecodeError::Protocol(_))
    ));
    assert!(
        acc.push(NormalizedStreamEvent::Finish(FinishReason::Stop))
            .is_ok()
    );
    let done = acc.finalize(true);
    assert_eq!(
        done.blocks[0],
        OutputBlock::Text {
            text: "hi".to_owned(),
            thought_signature: Some("sig_0".to_owned()),
        }
    );
}

#[test]
fn tool_call_complete_delta_accounts_slot_replacement_without_double_charge() {
    let limits = DecoderLimits {
        max_tool_args_bytes_per_call: 20,
        max_tool_args_bytes_total: 20,
        ..DecoderLimits::default()
    };
    let mut acc = EventAccumulator::new(limits);
    assert!(
        acc.push(NormalizedStreamEvent::ToolCallDelta {
            index: 0,
            id: Some("c1".to_owned()),
            item_id: None,
            name: Some("bash".to_owned()),
            arguments_delta: "{\"a\":123456}".to_owned(), // 12 bytes
            thought_signature: None,
        })
        .is_ok()
    );
    // Replacing 12 bytes with 12 bytes must stay at 12 bytes, NOT 24 (> 20).
    assert!(
        acc.push(NormalizedStreamEvent::ToolCallComplete {
            index: 0,
            id: "c1".to_owned(),
            item_id: None,
            name: "bash".to_owned(),
            arguments: ToolCallArguments::Parsed(json!({ "a": 123_456 })),
            thought_signature: None,
        })
        .is_ok()
    );
}

#[test]
fn accumulator_synth_id_never_collides_with_explicit_id() {
    let assert_distinct = |label: &str, events: Vec<NormalizedStreamEvent>, expected_len: usize| {
        let mut acc = EventAccumulator::new(DecoderLimits::default());
        for ev in events {
            assert!(acc.push(ev).is_ok(), "{label}: push failed");
        }
        assert!(
            acc.push(NormalizedStreamEvent::Finish(FinishReason::ToolCalls))
                .is_ok(),
            "{label}: finish push failed"
        );
        let done = acc.finalize(true);
        assert_eq!(done.tool_calls.len(), expected_len, "{label}: slot count");
        let mut seen = std::collections::BTreeSet::new();
        for tc in &done.tool_calls {
            assert!(
                !tc.id.trim().is_empty(),
                "{label}: empty/whitespace id at index {}",
                tc.index
            );
            assert!(
                seen.insert(tc.id.clone()),
                "{label}: colliding tool call id `{}` across {:?}",
                tc.id,
                done.tool_calls
                    .iter()
                    .map(|c| (c.index, &c.id))
                    .collect::<Vec<_>>()
            );
        }
        let block_ids: Vec<&str> = done
            .blocks
            .iter()
            .filter_map(|b| match b {
                OutputBlock::ToolCall(tc) => Some(tc.id.as_str()),
                _ => None,
            })
            .collect();
        let tc_ids: Vec<&str> = done.tool_calls.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(
            block_ids, tc_ids,
            "{label}: OutputBlock::ToolCall ids must match tool_calls"
        );
    };

    let delta = |index: usize, id: &str| NormalizedStreamEvent::ToolCallDelta {
        index,
        id: (!id.is_empty()).then(|| id.to_owned()),
        item_id: None,
        name: Some("bash".to_owned()),
        arguments_delta: "{\"command\":\"echo ok\"}".to_owned(),
        thought_signature: None,
    };

    // Explicit ID matching legacy `call_{idx}` format + missing ID at index 1.
    assert_distinct("explicit call_1", vec![delta(0, "call_1"), delta(1, "")], 2);
    // Explicit ID matching `synth_{idx}` format + missing ID at index 1.
    assert_distinct(
        "explicit synth_1",
        vec![delta(0, "synth_1"), delta(1, "")],
        2,
    );
    // Explicit ID matching `synth_{turn}_{idx}` format + missing ID at index 1.
    assert_distinct(
        "explicit synth_1_1",
        vec![delta(0, "synth_1_1"), delta(1, "")],
        2,
    );
    // Multiple collisions force deterministic suffix incrementing past `_1`.
    assert_distinct(
        "multi collision synth_2",
        vec![delta(0, "synth_2"), delta(1, "synth_2_1"), delta(2, "")],
        3,
    );
    // Whitespace-only IDs treated as missing and assigned distinct non-empty IDs.
    assert_distinct("whitespace ids", vec![delta(0, "   "), delta(1, "")], 2);
    // Completed tool call with empty ID + explicit colliding ID.
    assert_distinct(
        "completed empty id",
        vec![
            NormalizedStreamEvent::ToolCallComplete {
                index: 0,
                id: "synth_1".to_owned(),
                item_id: None,
                name: "bash".to_owned(),
                arguments: ToolCallArguments::Parsed(json!({ "command": "echo 1" })),
                thought_signature: None,
            },
            NormalizedStreamEvent::ToolCallComplete {
                index: 1,
                id: String::new(),
                item_id: None,
                name: "bash".to_owned(),
                arguments: ToolCallArguments::Parsed(json!({ "command": "echo 2" })),
                thought_signature: None,
            },
        ],
        2,
    );
}

#[test]
fn imp29_text_signature_limit_exceeded_preserves_prior_text_block_intact() {
    let limits = DecoderLimits {
        max_content_blocks: 1,
        ..DecoderLimits::default()
    };
    let mut acc = EventAccumulator::new(limits);
    assert!(
        acc.push(NormalizedStreamEvent::TextDelta("hello ".to_owned()))
            .is_ok()
    );
    assert!(
        acc.push(NormalizedStreamEvent::TextDelta("world".to_owned()))
            .is_ok()
    );
    let res = acc.push(NormalizedStreamEvent::TextSignature {
        block_index: 1,
        signature: "sig_tail".to_owned(),
    });
    assert_eq!(
        res,
        Err(DecodeError::LimitExceeded {
            limit: "max_content_blocks",
            max: 1,
        })
    );
    assert_eq!(
        acc.blocks,
        vec![OutputBlock::Text {
            text: "hello world".to_owned(),
            thought_signature: None,
        }]
    );
    assert_eq!(acc.last_text_delta_len, 5);
    assert_eq!(acc.accounting.metadata_bytes, 0);
}

#[test]
fn imp29_text_reasoning_refusal_delta_limit_exceeded_leaves_state_unchanged() {
    // TextDelta starting a new block at cap.
    let mut acc_text = EventAccumulator::new(DecoderLimits {
        max_content_blocks: 1,
        ..DecoderLimits::default()
    });
    assert!(
        acc_text
            .push(NormalizedStreamEvent::ReasoningDelta("think".to_owned()))
            .is_ok()
    );
    assert_eq!(
        acc_text.push(NormalizedStreamEvent::TextDelta("oops".to_owned())),
        Err(DecodeError::LimitExceeded {
            limit: "max_content_blocks",
            max: 1,
        })
    );
    assert_eq!(acc_text.text, "");
    assert_eq!(acc_text.last_text_delta_len, 0);
    assert_eq!(acc_text.blocks.len(), 1);
    assert_eq!(acc_text.accounting.total_decoded_bytes, 5);

    // ReasoningDelta starting a new block at cap.
    let mut acc_reasoning = EventAccumulator::new(DecoderLimits {
        max_content_blocks: 1,
        ..DecoderLimits::default()
    });
    assert!(
        acc_reasoning
            .push(NormalizedStreamEvent::TextDelta("hi".to_owned()))
            .is_ok()
    );
    assert_eq!(
        acc_reasoning.push(NormalizedStreamEvent::ReasoningDelta("oops".to_owned())),
        Err(DecodeError::LimitExceeded {
            limit: "max_content_blocks",
            max: 1,
        })
    );
    assert_eq!(acc_reasoning.reasoning, "");
    assert_eq!(acc_reasoning.last_text_delta_len, 2);
    assert_eq!(acc_reasoning.blocks.len(), 1);
    assert_eq!(acc_reasoning.accounting.reasoning_bytes, 0);
    assert_eq!(acc_reasoning.accounting.total_decoded_bytes, 2);

    // RefusalDelta starting a new block at cap.
    let mut acc_refusal = EventAccumulator::new(DecoderLimits {
        max_content_blocks: 1,
        ..DecoderLimits::default()
    });
    assert!(
        acc_refusal
            .push(NormalizedStreamEvent::TextDelta("hi".to_owned()))
            .is_ok()
    );
    assert_eq!(
        acc_refusal.push(NormalizedStreamEvent::RefusalDelta("nope".to_owned())),
        Err(DecodeError::LimitExceeded {
            limit: "max_content_blocks",
            max: 1,
        })
    );
    assert_eq!(acc_refusal.refusal, "");
    assert!(!acc_refusal.saw_refusal);
    assert_eq!(acc_refusal.last_text_delta_len, 2);
    assert_eq!(acc_refusal.blocks.len(), 1);
    assert_eq!(acc_refusal.accounting.total_decoded_bytes, 2);
}
