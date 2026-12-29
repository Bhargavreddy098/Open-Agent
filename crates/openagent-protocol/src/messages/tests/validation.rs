use crate::messages::*;
use std::collections::BTreeMap;

#[test]
fn replay_validation_refuses_missing_provider_required_fields() {
    let missing_signature = OpaqueBlock::new(
        "anthropic-primary",
        ApiKind::AnthropicMessages,
        "thinking",
        serde_json::json!({ "type": "thinking", "thinking": "unsigned thought" }),
    );
    assert_eq!(
        missing_signature.validate(),
        Err(OpaqueBlockError::MissingThinkingSignature)
    );
    let message = CanonicalMessage::new(
        "msg_bad_thinking",
        CanonicalRole::Assistant,
        vec![ContentBlock::Opaque(missing_signature)],
    );
    let message_error = MessageValidationError::Block {
        block_index: 0,
        error: BlockValidationError::Opaque(OpaqueBlockError::MissingThinkingSignature),
    };
    assert_eq!(message.validate(), Err(message_error.clone()));
    let replay_error = validate_replay(std::slice::from_ref(&message));
    assert_eq!(
        replay_error,
        Err(ReplayValidationError::Message {
            message_index: 0,
            error: message_error,
        })
    );

    let empty_signature = OpaqueBlock::new(
        "anthropic-primary",
        ApiKind::AnthropicMessages,
        "thinking",
        serde_json::json!({
            "type": "thinking",
            "thinking": "empty signature",
            "signature": "   "
        }),
    );
    assert_eq!(
        empty_signature.validate(),
        Err(OpaqueBlockError::MissingThinkingSignature)
    );

    let wrong_signature_type = OpaqueBlock::new(
        "anthropic-primary",
        ApiKind::AnthropicMessages,
        "thinking",
        serde_json::json!({
            "type": "thinking",
            "thinking": "non-string signature",
            "signature": 42
        }),
    );
    assert_eq!(
        wrong_signature_type.validate(),
        Err(OpaqueBlockError::InvalidFieldType("signature"))
    );

    let missing_thinking = OpaqueBlock::new(
        "anthropic-primary",
        ApiKind::AnthropicMessages,
        "thinking",
        serde_json::json!({ "type": "thinking", "signature": "sig" }),
    );
    assert_eq!(
        missing_thinking.validate(),
        Err(OpaqueBlockError::MissingField("thinking"))
    );

    let missing_redacted_data = OpaqueBlock::new(
        "anthropic-primary",
        ApiKind::AnthropicMessages,
        "redacted_thinking",
        serde_json::json!({ "type": "redacted_thinking" }),
    );
    assert_eq!(
        missing_redacted_data.validate(),
        Err(OpaqueBlockError::MissingField("data"))
    );

    let empty_redacted_data = OpaqueBlock::new(
        "anthropic-primary",
        ApiKind::AnthropicMessages,
        "redacted_thinking",
        serde_json::json!({ "type": "redacted_thinking", "data": "" }),
    );
    assert_eq!(
        empty_redacted_data.validate(),
        Err(OpaqueBlockError::EmptyField("data"))
    );

    let missing_reasoning_id = OpaqueBlock::new(
        "openai-primary",
        ApiKind::OpenAiResponses,
        "reasoning",
        serde_json::json!({ "type": "reasoning", "encrypted_content": "abc" }),
    );
    assert_eq!(
        missing_reasoning_id.validate(),
        Err(OpaqueBlockError::MissingField("id"))
    );

    let non_object_payload = OpaqueBlock::new(
        "anthropic-primary",
        ApiKind::AnthropicMessages,
        "thinking",
        serde_json::json!("not-an-object"),
    );
    assert_eq!(
        non_object_payload.validate(),
        Err(OpaqueBlockError::PayloadNotObject)
    );
}

#[test]
fn block_validation_reports_typed_errors() {
    let empty_call_id = ContentBlock::ToolCall(ToolCallBlock::new(
        "",
        "bash",
        serde_json::json!({ "command": "pwd" }),
    ));
    assert_eq!(
        empty_call_id.validate(),
        Err(BlockValidationError::EmptyToolCallId)
    );
    let empty_call_name =
        ContentBlock::ToolCall(ToolCallBlock::new("call_1", "   ", serde_json::json!({})));
    assert_eq!(
        empty_call_name.validate(),
        Err(BlockValidationError::EmptyToolName)
    );
    let empty_result_id = ContentBlock::ToolResult(ToolResultBlock::new("", "ok"));
    assert_eq!(
        empty_result_id.validate(),
        Err(BlockValidationError::EmptyToolResultId)
    );

    let empty_url = ContentBlock::Image(ImageBlock::from_url("   "));
    assert_eq!(
        empty_url.validate(),
        Err(BlockValidationError::EmptyImageField("url"))
    );
    let empty_media_type = ContentBlock::Image(ImageBlock::from_base64("", "AAAA"));
    assert_eq!(
        empty_media_type.validate(),
        Err(BlockValidationError::EmptyImageField("media_type"))
    );
    let empty_data = ContentBlock::Image(ImageBlock::from_base64("image/png", ""));
    assert_eq!(
        empty_data.validate(),
        Err(BlockValidationError::EmptyImageField("data"))
    );

    let bad_cache_marker = ContentBlock::Text(TextBlock {
        text: "cached".to_owned(),
        thought_signature: None,
        connection_id: None,
        model_id: None,
        cache_control: Some(CacheControl::new("  ")),
        extra: BTreeMap::new(),
    });
    assert_eq!(
        bad_cache_marker.validate(),
        Err(BlockValidationError::EmptyCacheControlType)
    );

    let empty_message_id = CanonicalMessage::new("", CanonicalRole::User, Vec::new());
    assert_eq!(
        empty_message_id.validate(),
        Err(MessageValidationError::EmptyMessageId)
    );
}

#[test]
fn replay_validation_checks_tool_call_and_result_ids() -> Result<(), String> {
    let call = ContentBlock::ToolCall(ToolCallBlock::new(
        "call_1",
        "bash",
        serde_json::json!({ "command": "pwd" }),
    ));
    let result = ContentBlock::ToolResult(ToolResultBlock::new("call_1", "/workspace"));
    let messages = [
        CanonicalMessage::new("msg_1", CanonicalRole::Assistant, vec![call.clone()]),
        CanonicalMessage::new("msg_2", CanonicalRole::Tool, vec![result]),
    ];
    validate_replay(&messages).map_err(|error| error.to_string())?;

    let duplicate = [
        CanonicalMessage::new("msg_a", CanonicalRole::Assistant, vec![call.clone()]),
        CanonicalMessage::new("msg_b", CanonicalRole::Assistant, vec![call]),
    ];
    assert_eq!(
        validate_replay(&duplicate),
        Err(ReplayValidationError::DuplicateToolCallId {
            tool_call_id: "call_1".to_owned(),
        })
    );

    let missing_call = [CanonicalMessage::new(
        "msg_missing",
        CanonicalRole::Tool,
        vec![ContentBlock::ToolResult(ToolResultBlock::new(
            "call_missing",
            "ok",
        ))],
    )];
    assert_eq!(
        validate_replay(&missing_call),
        Err(ReplayValidationError::MissingToolCallForResult {
            tool_call_id: "call_missing".to_owned(),
        })
    );

    let duplicate_in_one_message = CanonicalMessage::new(
        "msg_dup",
        CanonicalRole::Assistant,
        vec![
            ContentBlock::ToolCall(ToolCallBlock::new("call_1", "bash", serde_json::json!({}))),
            ContentBlock::ToolCall(ToolCallBlock::new("call_1", "bash", serde_json::json!({}))),
        ],
    );
    assert_eq!(
        duplicate_in_one_message.validate(),
        Err(MessageValidationError::DuplicateToolCallId {
            tool_call_id: "call_1".to_owned(),
        })
    );
    Ok(())
}

#[test]
fn gemini_thought_signature_camelcase_and_thought_bool_validate() {
    let camel_sig = OpaqueBlock::new(
        "gemini-primary",
        ApiKind::GeminiGenerateContent,
        "thought_signature",
        serde_json::json!({ "thoughtSignature": "sig_camel_abc" }),
    );
    assert_eq!(camel_sig.validate(), Ok(()));

    let snake_sig = OpaqueBlock::new(
        "gemini-primary",
        ApiKind::GeminiGenerateContent,
        "thought_signature",
        serde_json::json!({ "thought_signature": "sig_snake_old" }),
    );
    assert_eq!(
        snake_sig.validate(),
        Err(OpaqueBlockError::MissingField("thoughtSignature"))
    );

    let thought_bool_with_sig = OpaqueBlock::new(
        "gemini-primary",
        ApiKind::GeminiGenerateContent,
        "thought",
        serde_json::json!({ "thought": true, "thoughtSignature": "sig_thought" }),
    );
    assert_eq!(thought_bool_with_sig.validate(), Ok(()));

    let thought_bool_with_text = OpaqueBlock::new(
        "gemini-primary",
        ApiKind::GeminiGenerateContent,
        "thought",
        serde_json::json!({ "thought": true, "text": "reasoning step" }),
    );
    assert_eq!(thought_bool_with_text.validate(), Ok(()));

    let thought_string_rejected = OpaqueBlock::new(
        "gemini-primary",
        ApiKind::GeminiGenerateContent,
        "thought",
        serde_json::json!({ "thought": "wrong_type" }),
    );
    assert_eq!(
        thought_string_rejected.validate(),
        Err(OpaqueBlockError::InvalidFieldType("thought"))
    );
}

#[test]
fn compatibility_prunes_empty_message_after_omission() {
    let only_opaque = vec![CanonicalMessage::new(
        "msg_opaque_only",
        CanonicalRole::Assistant,
        vec![ContentBlock::Opaque(OpaqueBlock::new(
            "anthropic-primary",
            ApiKind::AnthropicMessages,
            "thinking",
            serde_json::json!({
                "type": "thinking",
                "thinking": "secret",
                "signature": "sig_1"
            }),
        ))],
    )];
    let prepared = prepare_conversation_for_provider(
        &only_opaque,
        &crate::ids::ProviderId::from("openai-primary"),
        ApiKind::OpenAiChatCompletions,
        &ProviderCompatibility::none(),
    );
    assert_eq!(prepared.omitted.len(), 1);
    assert!(
        prepared.messages.is_empty(),
        "empty opaque-only message must be pruned, got {:?}",
        prepared.messages
    );
}

#[test]
fn replay_validation_rejects_duplicate_tool_result() {
    let call = ContentBlock::ToolCall(ToolCallBlock::new(
        "call_1",
        "bash",
        serde_json::json!({ "command": "pwd" }),
    ));
    let res1 = ContentBlock::ToolResult(ToolResultBlock::new("call_1", "/a"));
    let res2 = ContentBlock::ToolResult(ToolResultBlock::new("call_1", "/b"));
    let messages = [
        CanonicalMessage::new("m1", CanonicalRole::Assistant, vec![call]),
        CanonicalMessage::new("m2", CanonicalRole::Tool, vec![res1]),
        CanonicalMessage::new("m3", CanonicalRole::Tool, vec![res2]),
    ];
    assert_eq!(
        validate_replay(&messages),
        Err(ReplayValidationError::DuplicateToolResult {
            tool_call_id: "call_1".to_owned(),
        })
    );
}

#[test]
fn duplicate_promoted_json_keys_and_alias_conflicts_rejected() {
    let dup_key = r#"{"text":"hi","thoughtSignature":"A","thoughtSignature":"B"}"#;
    assert!(serde_json::from_str::<TextBlock>(dup_key).is_err());

    let alias_key = r#"{"text":"hi","thoughtSignature":"A","thought_signature":"B"}"#;
    assert!(serde_json::from_str::<TextBlock>(alias_key).is_err());

    let mut bad_extra = BTreeMap::new();
    bad_extra.insert("thought_signature".to_owned(), serde_json::json!("B"));
    let block = TextBlock {
        text: "hi".to_owned(),
        thought_signature: Some("A".to_owned()),
        connection_id: None,
        model_id: None,
        cache_control: None,
        extra: bad_extra,
    };
    assert!(matches!(
        block.validate(),
        Err(BlockValidationError::MetadataConflict {
            field: "thoughtSignature",
            ..
        })
    ));

    let dup_tool_name = r#"{"toolCallId":"c1","toolName":"bash","tool_name":"ls","content":"ok"}"#;
    assert!(serde_json::from_str::<ToolResultBlock>(dup_tool_name).is_err());
}

#[test]
fn tool_call_raw_arguments_exclusivity_and_tool_name_mismatch_enforced() {
    let bad_raw_with_obj = ToolCallBlock {
        id: crate::ids::ToolCallId::new("c1"),
        name: "bash".to_owned(),
        arguments: serde_json::json!({}),
        raw_arguments: Some("{bad".to_owned()),
        thought_signature: None,
        connection_id: None,
        model_id: None,
        item_id: None,
        cache_control: None,
        extra: BTreeMap::new(),
    };
    assert_eq!(
        bad_raw_with_obj.validate(),
        Err(BlockValidationError::InvalidToolCallArgumentsState)
    );

    let good_raw = ToolCallBlock::invalid_raw("c2", "bash", "{bad");
    assert_eq!(good_raw.validate(), Ok(()));

    let call = ContentBlock::ToolCall(ToolCallBlock::new(
        "c3",
        "bash",
        serde_json::json!({ "command": "pwd" }),
    ));
    let mut wrong_name = ToolResultBlock::new("c3", "/tmp");
    wrong_name.tool_name = Some("other_tool".to_owned());
    let messages = [
        CanonicalMessage::new("m1", CanonicalRole::Assistant, vec![call]),
        CanonicalMessage::new(
            "m2",
            CanonicalRole::Tool,
            vec![ContentBlock::ToolResult(wrong_name)],
        ),
    ];
    assert_eq!(
        validate_replay(&messages),
        Err(ReplayValidationError::ToolNameMismatch {
            tool_call_id: "c3".to_owned(),
            expected: "bash".to_owned(),
            actual: "other_tool".to_owned(),
        })
    );
}

#[test]
fn opaque_provenance_omits_different_model_or_connection() {
    let provider = crate::ids::ProviderId::from("gemini-primary");
    let block = OpaqueBlock::new(
        provider.clone(),
        ApiKind::GeminiGenerateContent,
        "thought_signature",
        serde_json::json!({ "thoughtSignature": "sig_123" }),
    )
    .with_provenance(Some("conn_a".to_owned()), Some("gemini-2.5-pro".to_owned()));
    let messages = [CanonicalMessage::new(
        "m1",
        CanonicalRole::Assistant,
        vec![ContentBlock::Opaque(block)],
    )];
    let compat = ProviderCompatibility::none();

    let same = prepare_conversation_for_provider_with_provenance(
        &messages,
        &TargetProvenance {
            provider_id: &provider,
            api_kind: ApiKind::GeminiGenerateContent,
            connection_id: Some("conn_a"),
            model_id: Some("gemini-2.5-pro"),
        },
        &compat,
    );
    assert_eq!(same.omitted.len(), 0);
    assert_eq!(same.messages.len(), 1);

    let diff_model = prepare_conversation_for_provider_with_provenance(
        &messages,
        &TargetProvenance {
            provider_id: &provider,
            api_kind: ApiKind::GeminiGenerateContent,
            connection_id: Some("conn_a"),
            model_id: Some("gemini-2.5-flash"),
        },
        &compat,
    );
    assert_eq!(diff_model.omitted.len(), 1);
    assert_eq!(diff_model.messages.len(), 0);

    let diff_conn = prepare_conversation_for_provider_with_provenance(
        &messages,
        &TargetProvenance {
            provider_id: &provider,
            api_kind: ApiKind::GeminiGenerateContent,
            connection_id: Some("conn_b"),
            model_id: Some("gemini-2.5-pro"),
        },
        &compat,
    );
    assert_eq!(diff_conn.omitted.len(), 1);
    assert_eq!(diff_conn.messages.len(), 0);
    assert!(diff_model.omitted[0].notice.contains("model"));
    assert!(diff_conn.omitted[0].notice.contains("connection"));

    // Tagged provenance block fails closed when target omits provenance.
    let untagged_target = prepare_conversation_for_provider_with_provenance(
        &messages,
        &TargetProvenance {
            provider_id: &provider,
            api_kind: ApiKind::GeminiGenerateContent,
            connection_id: None,
            model_id: None,
        },
        &compat,
    );
    assert_eq!(untagged_target.omitted.len(), 1);

    // Originally-empty message is preserved verbatim (only omitted-only messages are pruned).
    let orig_empty = [CanonicalMessage::new(
        "m_empty",
        CanonicalRole::User,
        Vec::new(),
    )];
    let kept = prepare_conversation_for_provider_with_provenance(
        &orig_empty,
        &TargetProvenance {
            provider_id: &provider,
            api_kind: ApiKind::GeminiGenerateContent,
            connection_id: None,
            model_id: None,
        },
        &compat,
    );
    assert_eq!(kept.messages.len(), 1);
    assert_eq!(kept.omitted.len(), 0);
}

#[test]
fn slice1_review_edge_cases_validated() {
    // 1. Whitespace-only IDs rejected.
    assert_eq!(
        ContentBlock::ToolCall(ToolCallBlock::new("   ", "bash", serde_json::json!({}))).validate(),
        Err(BlockValidationError::EmptyToolCallId)
    );
    assert_eq!(
        ContentBlock::ToolResult(ToolResultBlock::new("   ", "ok")).validate(),
        Err(BlockValidationError::EmptyToolResultId)
    );
    assert_eq!(
        CanonicalMessage::new("   ", CanonicalRole::User, Vec::new()).validate(),
        Err(MessageValidationError::EmptyMessageId)
    );

    // 2. Empty provenance IDs on OpaqueBlock rejected.
    let bad_conn = OpaqueBlock::new(
        "gemini-primary",
        ApiKind::GeminiGenerateContent,
        "thought_signature",
        serde_json::json!({ "thoughtSignature": "sig" }),
    )
    .with_provenance(Some("   ".to_owned()), None);
    assert_eq!(
        bad_conn.validate(),
        Err(OpaqueBlockError::EmptyField("connection_id"))
    );

    // 3. Gemini thought validates optional thoughtSignature even when text is non-empty.
    let bad_opt_sig = OpaqueBlock::new(
        "gemini-primary",
        ApiKind::GeminiGenerateContent,
        "thought",
        serde_json::json!({ "thought": true, "text": "valid", "thoughtSignature": 123 }),
    );
    assert_eq!(
        bad_opt_sig.validate(),
        Err(OpaqueBlockError::InvalidFieldType("thoughtSignature"))
    );

    // 4. Core keys in `extra` rejected by validate().
    let mut bad_extra = BTreeMap::new();
    bad_extra.insert("cache_control".to_owned(), serde_json::json!({}));
    let text_dup_cc = TextBlock {
        text: "hi".to_owned(),
        thought_signature: None,
        connection_id: None,
        model_id: None,
        cache_control: None,
        extra: bad_extra,
    };
    assert!(matches!(
        text_dup_cc.validate(),
        Err(BlockValidationError::MetadataConflict {
            field: "cache_control",
            ..
        })
    ));

    // 5. Duplicate promoted key rejected through tagged ContentBlock deserialization.
    let dup_tagged = r#"{"type":"tool_call","id":"c1","name":"bash","arguments":{},"rawArguments":null,"rawArguments":"x"}"#;
    assert!(serde_json::from_str::<ContentBlock>(dup_tagged).is_err());

    // 6. Strict orphan tool-call validation (F-03).
    let orphan = [CanonicalMessage::new(
        "m1",
        CanonicalRole::Assistant,
        vec![ContentBlock::ToolCall(ToolCallBlock::new(
            "call_orphan",
            "bash",
            serde_json::json!({}),
        ))],
    )];
    assert_eq!(validate_replay(&orphan), Ok(()));
    assert_eq!(
        validate_replay_strict(&orphan),
        Err(ReplayValidationError::OrphanedToolCall {
            tool_call_id: "call_orphan".to_owned(),
        })
    );

    // 7. Duplicate extra key rejected on ToolCallBlock and ToolResultBlock.
    let dup_extra = r#"{"id":"c1","name":"bash","arguments":{},"foo":1,"foo":2}"#;
    assert!(serde_json::from_str::<ToolCallBlock>(dup_extra).is_err());
    let dup_res_extra = r#"{"toolCallId":"c1","content":"ok","foo":1,"foo":2}"#;
    assert!(serde_json::from_str::<ToolResultBlock>(dup_res_extra).is_err());

    // 8. ToolCallBlock raw_arguments Some("") valid; (None, Null) rejected.
    assert_eq!(
        ToolCallBlock::invalid_raw("c1", "bash", "").validate(),
        Ok(())
    );
    assert_eq!(
        ToolCallBlock::new("c1", "bash", serde_json::Value::Null).validate(),
        Err(BlockValidationError::InvalidToolCallArgumentsState)
    );
}

#[test]
fn p1_none_connection_id_fails_closed_for_sensitive_metadata() {
    let provider = crate::ids::ProviderId::from("anthropic-primary");
    let compat = ProviderCompatibility::none();
    let model = "claude-sonnet-4-20250514";

    let thinking_none = OpaqueBlock::new(
        provider.clone(),
        ApiKind::AnthropicMessages,
        "thinking",
        serde_json::json!({
            "type": "thinking",
            "thinking": "secret",
            "signature": "sig_1"
        }),
    );
    let thinking_a = thinking_none
        .clone()
        .with_provenance(Some("a".to_owned()), Some(model.to_owned()));

    let cases: [(&OpaqueBlock, Option<&str>, bool, &str); 5] = [
        (&thinking_none, None, false, "(None, None)"),
        (&thinking_a, None, false, "(Some(a), None)"),
        (&thinking_none, Some("a"), false, "(None, Some(a))"),
        (&thinking_a, Some("b"), false, "(Some(a), Some(b))"),
        (&thinking_a, Some("a"), true, "(Some(a), Some(a))"),
    ];

    for (block, target_conn, expected_compat, label) in cases {
        let target = TargetProvenance {
            provider_id: &provider,
            api_kind: ApiKind::AnthropicMessages,
            connection_id: target_conn,
            model_id: Some(model),
        };
        assert_eq!(
            compat.is_block_compatible_with_provenance(block, &target),
            expected_compat,
            "P1 mismatch for {label}"
        );

        let messages = [CanonicalMessage::new(
            "m1",
            CanonicalRole::Assistant,
            vec![
                ContentBlock::Opaque(block.clone()),
                ContentBlock::Text(TextBlock::new("keep text")),
                ContentBlock::ToolCall(ToolCallBlock::new(
                    "call_1",
                    "bash",
                    serde_json::json!({ "command": "ls" }),
                )),
            ],
        )];
        let prepared =
            prepare_conversation_for_provider_with_provenance(&messages, &target, &compat);
        if expected_compat {
            assert_eq!(prepared.omitted.len(), 0, "{label} should replay cleanly");
            assert_eq!(prepared.messages[0].blocks.len(), 3);
        } else {
            assert_eq!(
                prepared.omitted.len(),
                1,
                "{label} must omit sensitive opaque block with diagnostic"
            );
            assert_eq!(
                prepared.messages[0].blocks.len(),
                2,
                "{label} must keep plain text and tool call intact"
            );
        }
    }

    // Verify thoughtSignature provenance on TextBlock and ToolCallBlock as well.
    let mut signed_text = TextBlock::new("signed answer");
    signed_text.thought_signature = Some("sig_txt".to_owned());
    let mut signed_tc = ToolCallBlock::new("c_sig", "bash", serde_json::json!({}));
    signed_tc.thought_signature = Some("sig_tc".to_owned());

    let untagged_msgs = [CanonicalMessage::new(
        "m_sig",
        CanonicalRole::Assistant,
        vec![
            ContentBlock::Text(signed_text.clone()),
            ContentBlock::ToolCall(signed_tc.clone()),
        ],
    )];
    let target_none = TargetProvenance {
        provider_id: &provider,
        api_kind: ApiKind::GeminiGenerateContent,
        connection_id: None,
        model_id: Some(model),
    };
    let res_none =
        prepare_conversation_for_provider_with_provenance(&untagged_msgs, &target_none, &compat);
    assert_eq!(res_none.omitted.len(), 2);
    assert!(matches!(
        &res_none.messages[0].blocks[0],
        ContentBlock::Text(t) if t.text == "signed answer" && t.thought_signature.is_none()
    ));
    assert!(matches!(
        &res_none.messages[0].blocks[1],
        ContentBlock::ToolCall(tc) if tc.name == "bash" && tc.thought_signature.is_none()
    ));

    let tagged_msgs = [CanonicalMessage::new(
        "m_sig_ok",
        CanonicalRole::Assistant,
        vec![
            ContentBlock::Text(
                signed_text.with_signature_provenance(Some("a".to_owned()), Some(model.to_owned())),
            ),
            ContentBlock::ToolCall(
                signed_tc.with_signature_provenance(Some("a".to_owned()), Some(model.to_owned())),
            ),
        ],
    )];
    let target_a = TargetProvenance {
        provider_id: &provider,
        api_kind: ApiKind::GeminiGenerateContent,
        connection_id: Some("a"),
        model_id: Some(model),
    };
    let res_a = prepare_conversation_for_provider_with_provenance(&tagged_msgs, &target_a, &compat);
    assert_eq!(res_a.omitted.len(), 0);
    assert!(matches!(
        &res_a.messages[0].blocks[0],
        ContentBlock::Text(t) if t.thought_signature.as_deref() == Some("sig_txt")
    ));
    assert!(matches!(
        &res_a.messages[0].blocks[1],
        ContentBlock::ToolCall(tc) if tc.thought_signature.as_deref() == Some("sig_tc")
    ));
}

#[test]
fn imp2_model_id_provenance_fails_closed_for_all_combos() {
    let provider = crate::ProviderId::new("anthropic-main");
    let compat = ProviderCompatibility::none();
    let conn = "conn-1";

    let combos: [(Option<&str>, Option<&str>, bool, &str); 7] = [
        (None, None, false, "(None, None)"),
        (None, Some("m1"), false, "(None, Some(m1))"),
        (Some("m1"), None, false, "(Some(m1), None)"),
        (Some("m1"), Some("m2"), false, "(Some(m1), Some(m2))"),
        (Some("   "), Some("   "), false, "(Some(ws), Some(ws))"),
        (Some(""), Some(""), false, "(Some(empty), Some(empty))"),
        (Some("m1"), Some("m1"), true, "(Some(m1), Some(m1))"),
    ];

    for (src_model, dst_model, expected, label) in combos {
        let block = OpaqueBlock::new(
            provider.clone(),
            ApiKind::AnthropicMessages,
            "thinking",
            serde_json::json!({ "type": "thinking", "thinking": "t", "signature": "sig" }),
        )
        .with_provenance(Some(conn.to_owned()), src_model.map(str::to_owned));
        let target = TargetProvenance {
            provider_id: &provider,
            api_kind: ApiKind::AnthropicMessages,
            connection_id: Some(conn),
            model_id: dst_model,
        };
        assert_eq!(
            compat.is_block_compatible_with_provenance(&block, &target),
            expected,
            "IMP-2 opaque model_id mismatch for {label}"
        );

        let mut signed_text = TextBlock::new("answer");
        signed_text.thought_signature = Some("sig_txt".to_owned());
        let signed_text = signed_text
            .with_signature_provenance(Some(conn.to_owned()), src_model.map(str::to_owned));
        let mut signed_tc = ToolCallBlock::new("tc1", "bash", serde_json::json!({}));
        signed_tc.thought_signature = Some("sig_tc".to_owned());
        let signed_tc = signed_tc
            .with_signature_provenance(Some(conn.to_owned()), src_model.map(str::to_owned));
        let msgs = [CanonicalMessage::new(
            "m_sig",
            CanonicalRole::Assistant,
            vec![
                ContentBlock::Text(signed_text),
                ContentBlock::ToolCall(signed_tc),
            ],
        )];
        let prepared = prepare_conversation_for_provider_with_provenance(&msgs, &target, &compat);
        if expected {
            assert_eq!(
                prepared.omitted.len(),
                0,
                "IMP-2 signature should match for {label}"
            );
        } else {
            assert_eq!(
                prepared.omitted.len(),
                2,
                "IMP-2 signature must fail closed for {label}"
            );
        }
    }
}
