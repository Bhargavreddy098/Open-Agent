use super::{
    GOLDEN_CONVERSATION, find_opaque, find_tool_call_id, find_tool_result_id, from_json,
    golden_conversation, to_json,
};
use crate::ids::ProviderId;
use crate::messages::*;
use serde_json::Value;

#[test]
fn golden_conversation_round_trips_losslessly() -> Result<(), String> {
    let parsed = golden_conversation()?;
    assert_eq!(parsed.len(), 3);
    validate_replay(&parsed).map_err(|error| error.to_string())?;

    let original_value: Value = from_json(GOLDEN_CONVERSATION)?;
    let serialized = to_json(&parsed)?;
    let serialized_value: Value = from_json(&serialized)?;
    assert_eq!(original_value, serialized_value);

    let reparsed: Vec<CanonicalMessage> = from_json(&serialized)?;
    assert_eq!(to_json(&reparsed)?, serialized);
    assert_eq!(reparsed, parsed);

    let Some(user) = parsed.first() else {
        return Err("missing user message".to_owned());
    };
    assert_eq!(
        user.extra
            .get("metadata")
            .and_then(|value| value.get("traceId"))
            .and_then(Value::as_str),
        Some("trace-golden-001")
    );
    let Some(ContentBlock::Text(text)) = user.blocks.first() else {
        return Err("missing text block".to_owned());
    };
    assert_eq!(
        text.cache_control
            .as_ref()
            .map(|marker| marker.cache_type.as_str()),
        Some("ephemeral")
    );
    assert_eq!(
        text.cache_control
            .as_ref()
            .and_then(|marker| marker.extra.get("ttl"))
            .and_then(Value::as_str),
        Some("1h")
    );
    assert_eq!(
        text.extra
            .get("annotations")
            .and_then(Value::as_array)
            .map(Vec::len),
        Some(1)
    );

    let Some(ContentBlock::Image(image)) = user.blocks.get(1) else {
        return Err("missing base64 image block".to_owned());
    };
    let ImageSource::Base64(base64) = &image.source else {
        return Err("expected base64 image source".to_owned());
    };
    assert_eq!(base64.media_type, "image/png");
    assert_eq!(
        base64.extra.get("vendorSourceTag").and_then(Value::as_str),
        Some("vision-v2")
    );

    let Some(assistant) = parsed.get(1) else {
        return Err("missing assistant message".to_owned());
    };
    let Some(thinking) = find_opaque(assistant, "thinking") else {
        return Err("missing thinking block".to_owned());
    };
    assert_eq!(thinking.provider_id, ProviderId::from("anthropic-primary"));
    assert_eq!(thinking.api_kind, ApiKind::AnthropicMessages);
    assert_eq!(
        thinking.raw_json.get("signature").and_then(Value::as_str),
        Some("EqQBCgIYAhIM1gbcDa9GJwZA2b3hGgxBdjrkzLoky3dl1pkiOpaqueSignature==")
    );
    assert_eq!(
        thinking
            .raw_json
            .get("vendorMeta")
            .and_then(|value| value.get("signatureVersion"))
            .and_then(Value::as_u64),
        Some(4)
    );

    let Some(redacted) = find_opaque(assistant, "redacted_thinking") else {
        return Err("missing redacted_thinking block".to_owned());
    };
    assert_eq!(
        redacted.raw_json.get("data").and_then(Value::as_str),
        Some("EmwKAhgBEgy3vaRedactedCiphertextPayload")
    );

    let Some(reasoning_item) = find_opaque(assistant, "reasoning") else {
        return Err("missing OpenAI reasoning item".to_owned());
    };
    assert_eq!(
        reasoning_item.provider_id,
        ProviderId::from("openai-primary")
    );
    assert_eq!(reasoning_item.api_kind, ApiKind::OpenAiResponses);
    assert_eq!(
        reasoning_item
            .raw_json
            .get("encrypted_content")
            .and_then(Value::as_str),
        Some("gAAAAABnOpenAiReasoningCiphertext")
    );

    let Some(reparsed_assistant) = reparsed.get(1) else {
        return Err("missing reparsed assistant message".to_owned());
    };
    let Some(reparsed_thinking) = find_opaque(reparsed_assistant, "thinking") else {
        return Err("missing reparsed thinking block".to_owned());
    };
    assert_eq!(
        to_json(&reparsed_thinking.raw_json)?,
        to_json(&thinking.raw_json)?
    );

    let Some(call_id) = find_tool_call_id(assistant) else {
        return Err("missing tool call".to_owned());
    };
    let Some(tool) = parsed.get(2) else {
        return Err("missing tool message".to_owned());
    };
    let Some(result_id) = find_tool_result_id(tool) else {
        return Err("missing tool result".to_owned());
    };
    assert_eq!(call_id, result_id);
    assert_eq!(call_id.as_str(), "toolu_01AbCdEf123456");
    assert!(find_opaque(tool, "server_tool_use").is_some());
    Ok(())
}

#[test]
fn provider_switch_omits_incompatible_opaque_and_restores_on_switch_back() -> Result<(), String> {
    let mut stored = golden_conversation()?;
    for msg in &mut stored {
        for block in &mut msg.blocks {
            if let ContentBlock::Opaque(ob) = block {
                ob.connection_id = Some("test-conn".to_owned());
                ob.model_id = Some("test-model".to_owned());
            }
        }
    }
    let compatibility = ProviderCompatibility::none();
    let openai = ProviderId::from("openai-primary");
    let anthropic = ProviderId::from("anthropic-primary");

    let openai_prepared = prepare_conversation_for_provider_with_provenance(
        &stored,
        &TargetProvenance {
            provider_id: &openai,
            api_kind: ApiKind::OpenAiResponses,
            connection_id: Some("test-conn"),
            model_id: Some("test-model"),
        },
        &compatibility,
    );
    assert!(openai_prepared.has_omissions());
    assert_eq!(openai_prepared.omitted.len(), 3);
    let Some(first_omission) = openai_prepared.omitted.first() else {
        return Err("missing first omission notice".to_owned());
    };
    assert_eq!(first_omission.message_index, 1);
    assert_eq!(first_omission.block_index, 1);
    assert_eq!(first_omission.provider_id, anthropic);
    assert_eq!(first_omission.api_kind, ApiKind::AnthropicMessages);
    assert_eq!(first_omission.block_type, "thinking");
    assert!(first_omission.notice.contains("omitted"));
    let Some(prepared_assistant) = openai_prepared.messages.get(1) else {
        return Err("missing prepared assistant message".to_owned());
    };
    assert!(find_opaque(prepared_assistant, "thinking").is_none());
    assert!(find_opaque(prepared_assistant, "redacted_thinking").is_none());
    assert!(find_opaque(prepared_assistant, "reasoning").is_some());
    assert!(find_tool_call_id(prepared_assistant).is_some());
    let Some(prepared_tool) = openai_prepared.messages.get(2) else {
        return Err("missing prepared tool message".to_owned());
    };
    assert!(find_opaque(prepared_tool, "server_tool_use").is_none());

    let Some(stored_tool) = stored.get(2) else {
        return Err("missing stored tool message".to_owned());
    };
    assert!(find_opaque(stored_tool, "server_tool_use").is_some());

    let anthropic_prepared = prepare_conversation_for_provider_with_provenance(
        &stored,
        &TargetProvenance {
            provider_id: &anthropic,
            api_kind: ApiKind::AnthropicMessages,
            connection_id: Some("test-conn"),
            model_id: Some("test-model"),
        },
        &compatibility,
    );
    assert_eq!(anthropic_prepared.omitted.len(), 1);
    let Some(omitted_reasoning) = anthropic_prepared.omitted.first() else {
        return Err("missing reasoning omission notice".to_owned());
    };
    assert_eq!(omitted_reasoning.block_type, "reasoning");
    assert_eq!(
        omitted_reasoning.provider_id,
        ProviderId::from("openai-primary")
    );
    let Some(restored_assistant) = anthropic_prepared.messages.get(1) else {
        return Err("missing restored assistant message".to_owned());
    };
    assert!(find_opaque(restored_assistant, "thinking").is_some());
    assert!(find_opaque(restored_assistant, "redacted_thinking").is_some());
    assert!(find_opaque(restored_assistant, "reasoning").is_none());
    let Some(stored_assistant) = stored.get(1) else {
        return Err("missing stored assistant message".to_owned());
    };
    let Some(stored_thinking) = find_opaque(stored_assistant, "thinking") else {
        return Err("missing stored thinking block".to_owned());
    };
    let Some(restored_thinking) = find_opaque(restored_assistant, "thinking") else {
        return Err("missing restored thinking block".to_owned());
    };
    assert_eq!(
        to_json(&restored_thinking.raw_json)?,
        to_json(&stored_thinking.raw_json)?
    );

    let chat_prepared = prepare_conversation_for_provider_with_provenance(
        &stored,
        &TargetProvenance {
            provider_id: &openai,
            api_kind: ApiKind::OpenAiChatCompletions,
            connection_id: Some("test-conn"),
            model_id: Some("test-model"),
        },
        &compatibility,
    );
    assert_eq!(chat_prepared.omitted.len(), 4);
    assert!(chat_prepared.messages.iter().all(|message| {
        message
            .blocks
            .iter()
            .all(|block| !matches!(block, ContentBlock::Opaque(_)))
    }));

    let proxy = ProviderId::from("proxy-provider");
    let mut declared = ProviderCompatibility::none();
    declared.declare(CompatibilityRule::new(
        "anthropic-primary",
        ApiKind::AnthropicMessages,
        proxy.clone(),
        ApiKind::OpenAiResponses,
    ));
    let encoded_rules = to_json(&declared)?;
    let decoded_rules: ProviderCompatibility = from_json(&encoded_rules)?;
    assert_eq!(decoded_rules, declared);
    assert!(decoded_rules.is_compatible(
        &anthropic,
        ApiKind::AnthropicMessages,
        &proxy,
        ApiKind::OpenAiResponses
    ));
    let proxy_prepared = prepare_conversation_for_provider_with_provenance(
        &stored,
        &TargetProvenance {
            provider_id: &proxy,
            api_kind: ApiKind::OpenAiResponses,
            connection_id: Some("test-conn"),
            model_id: Some("test-model"),
        },
        &declared,
    );
    assert_eq!(proxy_prepared.omitted.len(), 1);
    let Some(proxy_assistant) = proxy_prepared.messages.get(1) else {
        return Err("missing proxy assistant message".to_owned());
    };
    assert!(find_opaque(proxy_assistant, "thinking").is_some());
    assert!(find_opaque(proxy_assistant, "reasoning").is_none());
    let Some(proxy_tool) = proxy_prepared.messages.get(2) else {
        return Err("missing proxy tool message".to_owned());
    };
    assert!(find_opaque(proxy_tool, "server_tool_use").is_some());
    Ok(())
}

#[test]
fn refusal_block_roundtrips_and_validates() -> Result<(), String> {
    let mut block = RefusalBlock::new("I cannot comply with that request.");
    block
        .extra
        .insert("reasonCode".to_owned(), serde_json::json!("safety"));
    block.validate().map_err(|error| error.to_string())?;

    let wrapped = ContentBlock::Refusal(block.clone());
    let encoded = to_json(&wrapped)?;
    let encoded_value: Value = from_json(&encoded)?;
    assert_eq!(
        encoded_value.get("type").and_then(Value::as_str),
        Some("refusal")
    );
    assert_eq!(
        encoded_value.get("refusal").and_then(Value::as_str),
        Some("I cannot comply with that request.")
    );
    assert_eq!(
        encoded_value.get("reasonCode").and_then(Value::as_str),
        Some("safety")
    );

    let reparsed: ContentBlock = from_json(&encoded)?;
    assert_eq!(reparsed, wrapped);

    assert_eq!(
        ContentBlock::Refusal(RefusalBlock::new("")).validate(),
        Err(BlockValidationError::EmptyRefusal)
    );
    assert_eq!(
        ContentBlock::Refusal(RefusalBlock::new("   \t\n")).validate(),
        Err(BlockValidationError::EmptyRefusal)
    );

    let mut bad_extra = std::collections::BTreeMap::new();
    bad_extra.insert("refusal".to_owned(), serde_json::json!("conflict"));
    let conflict = RefusalBlock {
        refusal: "primary".to_owned(),
        extra: bad_extra,
    };
    assert!(matches!(
        conflict.validate(),
        Err(BlockValidationError::MetadataConflict {
            field: "refusal",
            ..
        })
    ));

    let dup_key = r#"{"refusal":"first","refusal":"second"}"#;
    assert!(serde_json::from_str::<RefusalBlock>(dup_key).is_err());

    let dup_extra = r#"{"refusal":"ok","meta":1,"meta":2}"#;
    assert!(serde_json::from_str::<RefusalBlock>(dup_extra).is_err());
    Ok(())
}
