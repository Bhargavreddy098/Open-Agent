use super::{from_json, to_json};
use crate::ids::ProviderId;
use crate::messages::*;
use serde_json::Value;

#[test]
fn unknown_block_type_and_fields_survive_verbatim() -> Result<(), String> {
    let fixture = r#"{
        "type": "opaque",
        "providerId": "custom-provider",
        "apiKind": "anthropic_messages",
        "blockType": "future_block_v9",
        "rawJson": {
            "type": "future_block_v9",
            "payload": [1, 2, 3],
            "nested": { "keep": "verbatim" },
            "signature": "opaque-signature-not-inspected"
        }
    }"#;
    let block: ContentBlock = from_json(fixture)?;
    let ContentBlock::Opaque(opaque) = &block else {
        return Err("expected opaque block".to_owned());
    };
    assert_eq!(opaque.validate(), Ok(()));
    assert_eq!(
        opaque.raw_json.get("signature").and_then(Value::as_str),
        Some("opaque-signature-not-inspected")
    );
    assert_eq!(
        opaque
            .raw_json
            .get("nested")
            .and_then(|value| value.get("keep"))
            .and_then(Value::as_str),
        Some("verbatim")
    );

    let serialized = to_json(&block)?;
    let original_value: Value = from_json(fixture)?;
    let serialized_value: Value = from_json(&serialized)?;
    assert_eq!(original_value, serialized_value);
    let reparsed: ContentBlock = from_json(&serialized)?;
    assert_eq!(to_json(&reparsed)?, serialized);
    assert_eq!(reparsed, block);
    Ok(())
}

#[test]
fn continuation_state_round_trips_provider_state_losslessly() -> Result<(), String> {
    let fixture = r#"{
        "runId": "run_golden_01",
        "providerId": "anthropic-primary",
        "apiKind": "anthropic_messages",
        "responseIds": ["msg_01ABC", "msg_01DEF"],
        "continuationToken": "cont_tok_golden_abc123",
        "encryptedReasoning": [
            { "provider": "anthropic", "ciphertext": "EqQBCgIYAh...", "version": 1 }
        ],
        "providerState": {
            "cacheControl": { "type": "ephemeral", "ttl": "1h" },
            "previousResponseId": "resp_prev_42",
            "arbitraryNested": [1, 2, { "keep": true, "label": "verbatim" }]
        },
        "unknownTopLevel": { "mustSurvive": true }
    }"#;
    let state: ContinuationState = from_json(fixture)?;
    assert_eq!(state.run_id, "run_golden_01");
    assert_eq!(state.provider_id, ProviderId::from("anthropic-primary"));
    assert_eq!(state.api_kind, ApiKind::AnthropicMessages);
    assert_eq!(state.response_ids.len(), 2);
    assert_eq!(
        state.response_ids.first().map(String::as_str),
        Some("msg_01ABC")
    );
    assert_eq!(
        state.response_ids.get(1).map(String::as_str),
        Some("msg_01DEF")
    );
    assert_eq!(
        state.continuation_token.as_deref(),
        Some("cont_tok_golden_abc123")
    );
    assert_eq!(
        state
            .extra
            .get("unknownTopLevel")
            .and_then(|value| value.get("mustSurvive"))
            .and_then(Value::as_bool),
        Some(true)
    );
    assert_eq!(
        state
            .provider_state
            .get("cacheControl")
            .and_then(|value| value.get("ttl"))
            .and_then(Value::as_str),
        Some("1h")
    );
    assert_eq!(
        state
            .provider_state
            .get("arbitraryNested")
            .and_then(Value::as_array)
            .map(Vec::len),
        Some(3)
    );
    assert_eq!(state.encrypted_reasoning.len(), 1);
    state.validate().map_err(|error| error.to_string())?;

    let original_value: Value = from_json(fixture)?;
    let serialized = to_json(&state)?;
    let serialized_value: Value = from_json(&serialized)?;
    assert_eq!(original_value, serialized_value);
    let reparsed: ContinuationState = from_json(&serialized)?;
    assert_eq!(to_json(&reparsed)?, serialized);
    assert_eq!(reparsed, state);

    let anthropic = ProviderId::from("anthropic-primary");
    assert_eq!(
        state.ensure_compatible(&anthropic, ApiKind::AnthropicMessages, None),
        Err(ContinuationStateError::ConnectionMismatch {
            stored_connection_id: None,
            target_connection_id: None,
        })
    );
    let mut with_conn = state.clone();
    with_conn.connection_id = Some("test-conn".to_owned());
    with_conn
        .ensure_compatible(&anthropic, ApiKind::AnthropicMessages, Some("test-conn"))
        .map_err(|error| error.to_string())?;
    assert!(with_conn.is_for(&anthropic, ApiKind::AnthropicMessages));
    assert!(!with_conn.is_for(&anthropic, ApiKind::OpenAiResponses));
    Ok(())
}

#[test]
fn continuation_state_reports_mismatch_and_invalid_fields() -> Result<(), String> {
    let mut state =
        ContinuationState::new("run_1", "anthropic-primary", ApiKind::AnthropicMessages);
    state.connection_id = Some("test-conn".to_owned());
    state.response_ids.push("msg_1".to_owned());
    state.validate().map_err(|error| error.to_string())?;

    let openai = ProviderId::from("openai-primary");
    assert_eq!(
        state.ensure_compatible(&openai, ApiKind::OpenAiResponses, Some("test-conn")),
        Err(ContinuationStateError::ProviderMismatch {
            stored_provider_id: ProviderId::from("anthropic-primary"),
            stored_api_kind: ApiKind::AnthropicMessages,
            target_provider_id: openai.clone(),
            target_api_kind: ApiKind::OpenAiResponses,
        })
    );

    assert_eq!(
        state.ensure_compatible(
            &ProviderId::from("anthropic-primary"),
            ApiKind::AnthropicMessages,
            Some("other-conn")
        ),
        Err(ContinuationStateError::ConnectionMismatch {
            stored_connection_id: Some("test-conn".to_owned()),
            target_connection_id: Some("other-conn".to_owned()),
        })
    );

    let mut empty_run = state.clone();
    empty_run.run_id = "   ".to_owned();
    assert_eq!(
        empty_run.validate(),
        Err(ContinuationStateError::EmptyRunId)
    );

    let mut empty_response = state.clone();
    empty_response.response_ids = vec!["msg_1".to_owned(), String::new()];
    assert_eq!(
        empty_response.validate(),
        Err(ContinuationStateError::EmptyResponseId { index: 1 })
    );

    let mut empty_token = state;
    empty_token.continuation_token = Some("  ".to_owned());
    assert_eq!(
        empty_token.validate(),
        Err(ContinuationStateError::EmptyContinuationToken)
    );
    Ok(())
}
