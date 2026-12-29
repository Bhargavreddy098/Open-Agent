//! Historical opaque block, real continuation JSON, v1->v2 backup, and D4/P8 tests.

use super::support::{
    MockHttpServer, MockResponse, TempDirGuard, finished_outcome, ok_executor, run_events,
    unified_config, unified_handle,
};
use openagent_protocol::messages::{
    ApiKind, CanonicalMessage, CanonicalRole, ContentBlock, ContinuationState,
    OMITTED_IMAGE_TOOL_RESULT_PLACEHOLDER, OpaqueBlock, TextBlock, ToolCallBlock, ToolResultBlock,
    ToolResultContent, ToolResultPart,
};
use openagent_protocol::{AuthHeaderMode, MessageId, ModelCapabilities, ProviderId, ToolCallId};
use openagent_runtime::gateway::transport::openai_messages_to_canonical_with_diagnostics;
use openagent_runtime::gateway::{
    CompileOptions, ProviderAdapter, ProviderTarget, ToolResultRepresentation,
};
use openagent_runtime::{FREEHAND_SYSTEM_PROMPT, instructions};
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[test]
fn b1_historical_opaque_block_real_continuation_json_and_v1_v2_backup() -> Result<(), String> {
    let hist_raw =
        include_str!("../../src/gateway/tests/fixtures/historical_pre_phase3_messages.json");
    let hist_msgs: Vec<CanonicalMessage> =
        serde_json::from_str(hist_raw).map_err(|e| format!("historical json: {e}"))?;
    let chat_target = ProviderTarget {
        provider_id: ProviderId::new("prov-oa"),
        api_kind: ApiKind::OpenAiChatCompletions,
        base_url: "https://api.openai.com/v1".to_owned(),
        auth_mode: AuthHeaderMode::Bearer,
        provider_preset: None,
        model_id: "gpt-4o".to_owned(),
        capabilities: ModelCapabilities::conservative_for(ApiKind::OpenAiChatCompletions, "gpt-4o"),
    };
    let compiled_hist = ProviderAdapter::OpenAiChatCompletions.compile(
        &chat_target,
        &hist_msgs,
        &CompileOptions::default(),
    )?;
    assert_eq!(
        compiled_hist.body["messages"][1]["tool_calls"][0]["id"],
        "call_hist_1"
    );

    let anth_opaque = OpaqueBlock::new(
        "prov-anth",
        ApiKind::AnthropicMessages,
        "thinking",
        json!({ "type": "thinking", "thinking": "deep thought", "signature": "sig_hist_1" }),
    )
    .with_provenance(
        Some("conn-anth-1".to_owned()),
        Some("claude-sonnet-4-5".to_owned()),
    );
    let conv_with_opaque = vec![
        CanonicalMessage::new(
            MessageId::new("u1"),
            CanonicalRole::User,
            vec![ContentBlock::Text(TextBlock::new("hello"))],
        ),
        CanonicalMessage::new(
            MessageId::new("a1"),
            CanonicalRole::Assistant,
            vec![
                ContentBlock::Opaque(anth_opaque),
                ContentBlock::Text(TextBlock::new("world")),
            ],
        ),
        CanonicalMessage::new(
            MessageId::new("u2"),
            CanonicalRole::User,
            vec![ContentBlock::Text(TextBlock::new("next"))],
        ),
    ];
    let anth_target = ProviderTarget {
        provider_id: ProviderId::new("prov-anth"),
        api_kind: ApiKind::AnthropicMessages,
        base_url: "https://api.anthropic.com".to_owned(),
        auth_mode: AuthHeaderMode::ApiKeyHeader,
        provider_preset: None,
        model_id: "claude-sonnet-4-5".to_owned(),
        capabilities: ModelCapabilities::conservative_for(
            ApiKind::AnthropicMessages,
            "claude-sonnet-4-5",
        ),
    };
    let same_compiled = ProviderAdapter::AnthropicMessages.compile(
        &anth_target,
        &conv_with_opaque,
        &CompileOptions {
            connection_id: Some("conn-anth-1".to_owned()),
            ..CompileOptions::default()
        },
    )?;
    assert_eq!(same_compiled.omitted_blocks, Vec::new());
    let cross_compiled = ProviderAdapter::OpenAiChatCompletions.compile(
        &chat_target,
        &conv_with_opaque,
        &CompileOptions::default(),
    )?;
    assert_eq!(cross_compiled.omitted_blocks.len(), 1);
    assert_eq!(
        openai_messages_to_canonical_with_diagnostics(&[]).diagnostics,
        Vec::new()
    );

    let dir = TempDirGuard::new("hist-v1-v2")?;
    let (ws, ses) = dir.workspace_and_session()?;
    let cont_path = ses.join("continuation.json");
    let sentinel = r#"{"previous_response_id":"resp_user_sentinel"}"#;
    std::fs::write(&cont_path, sentinel).map_err(|e| format!("write continuation: {e}"))?;

    let v1_transcript = json!([
        { "role": "system", "content": FREEHAND_SYSTEM_PROMPT },
        { "role": "system", "content": "TAMPERED_UNTRUSTED_SYSTEM_PROMPT" },
        { "role": "user", "content": "Legacy turn" },
        { "role": "assistant", "content": "Legacy reply" }
    ]);
    let v1_bytes = serde_json::to_vec_pretty(&v1_transcript).map_err(|e| e.to_string())?;
    let tx_path = ses.join("transcript.json");
    std::fs::write(&tx_path, &v1_bytes).map_err(|e| format!("write v1 transcript: {e}"))?;

    let handle = unified_handle()?;
    let srv_v1 = MockHttpServer::start(vec![MockResponse::ok_sse(format!(
        "event: response.created\ndata: {}\n\n\
         event: response.output_text.delta\ndata: {}\n\n\
         event: response.completed\ndata: {}\n\n",
        json!({ "type": "response.created", "response": { "id": "resp_v2_1" } }),
        json!({ "type": "response.output_text.delta", "output_index": 0, "content_index": 0, "delta": "migrated ok" }),
        json!({ "type": "response.completed", "response": { "id": "resp_v2_1", "usage": { "input_tokens": 8, "output_tokens": 3 } } })
    ))])?;
    let cfg_v1 = unified_config(
        srv_v1.base_url.clone(),
        ws,
        ses.clone(),
        Some(handle.clone()),
        ApiKind::OpenAiResponses,
        true,
    );
    let events_v1 = run_events(&cfg_v1, &ok_executor());
    let reqs_v1 = srv_v1.finish();
    let (ok_v1, err_v1, _) = finished_outcome(&events_v1)?;
    assert!(ok_v1, "v1->v2 migration failed: {err_v1:?}");
    assert_eq!(reqs_v1.len(), 1);
    assert_eq!(
        std::fs::read_to_string(&cont_path).map_err(|e| e.to_string())?,
        sentinel,
        "pre-seeded continuation.json must not be overwritten"
    );
    let v1_bak = std::fs::read(ses.join("transcript.json.v1.bak")).map_err(|e| e.to_string())?;
    assert_eq!(
        v1_bak, v1_bytes,
        "v1 backup must be byte-for-byte identical"
    );
    let raw_v2: Value =
        serde_json::from_slice(&std::fs::read(&tx_path).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    assert!(instructions::is_v2_transcript(&raw_v2));
    assert!(instructions::validate_v2_envelope(&raw_v2).is_ok());
    assert!(
        !raw_v2
            .to_string()
            .contains("TAMPERED_UNTRUSTED_SYSTEM_PROMPT")
    );

    let cont_json = json!({
        "runId": "run_cont_1",
        "providerId": "prov-b1",
        "apiKind": "openai_responses",
        "connectionId": "conn-b1",
        "responseIds": ["resp_prev_42"]
    });
    let cont: ContinuationState =
        serde_json::from_value(cont_json).map_err(|e| format!("parse ContinuationState: {e}"))?;
    let dir_cont = TempDirGuard::new("real-cont")?;
    let (ws_c, ses_c) = dir_cont.workspace_and_session()?;
    let srv_c = MockHttpServer::start(vec![MockResponse::ok_sse(format!(
        "event: response.created\ndata: {}\n\n\
         event: response.output_text.delta\ndata: {}\n\n\
         event: response.completed\ndata: {}\n\n",
        json!({ "type": "response.created", "response": { "id": "resp_next_43" } }),
        json!({ "type": "response.output_text.delta", "output_index": 0, "content_index": 0, "delta": "continued ok" }),
        json!({ "type": "response.completed", "response": { "id": "resp_next_43", "usage": { "input_tokens": 8, "output_tokens": 3 } } })
    ))])?;
    let mut cfg_c = unified_config(
        srv_c.base_url.clone(),
        ws_c,
        ses_c,
        Some(handle.clone()),
        ApiKind::OpenAiResponses,
        true,
    );
    if let Some(gw) = cfg_c.gateway.as_mut() {
        gw.continuation = Some(cont.clone());
    }
    let events_c = run_events(&cfg_c, &ok_executor());
    let reqs_c = srv_c.finish();
    let (ok_c, err_c, _) = finished_outcome(&events_c)?;
    assert!(ok_c, "continuation run failed: {err_c:?}");
    assert_eq!(reqs_c.len(), 1);
    assert_eq!(
        reqs_c[0]
            .get("previous_response_id")
            .and_then(Value::as_str),
        Some("resp_prev_42")
    );
    let resp_target = ProviderTarget {
        provider_id: ProviderId::new("prov-b1"),
        api_kind: ApiKind::OpenAiResponses,
        base_url: "https://api.openai.com/v1".to_owned(),
        auth_mode: AuthHeaderMode::Bearer,
        provider_preset: None,
        model_id: "gpt-5".to_owned(),
        capabilities: ModelCapabilities::conservative_for(ApiKind::OpenAiResponses, "gpt-5"),
    };
    let conflict = ProviderAdapter::OpenAiResponses.compile(
        &resp_target,
        &[CanonicalMessage::new(
            MessageId::new("a_conflict"),
            CanonicalRole::Assistant,
            vec![ContentBlock::Text(TextBlock::new("prior assistant"))],
        )],
        &CompileOptions {
            connection_id: Some("conn-b1".to_owned()),
            continuation: Some(cont),
            ..CompileOptions::default()
        },
    );
    assert!(
        conflict.is_err(),
        "Q1 must reject previous_response_id + assistant replay"
    );
    assert!(handle.shutdown(std::time::Duration::from_secs(5)));
    Ok(())
}

#[test]
fn b1_d4_multimodal_and_p8_chat_downgrade() -> Result<(), String> {
    let img_b64 = "aGVsbG8tcG5nLWJ5dGVz";
    let msgs = vec![
        CanonicalMessage::new(
            MessageId::new("u1"),
            CanonicalRole::User,
            vec![ContentBlock::Text(TextBlock::new("inspect image"))],
        ),
        CanonicalMessage::new(
            MessageId::new("a1"),
            CanonicalRole::Assistant,
            vec![ContentBlock::ToolCall(ToolCallBlock::new(
                ToolCallId::new("call_img"),
                "screenshot",
                json!({}),
            ))],
        ),
        CanonicalMessage {
            id: MessageId::new("t1"),
            role: CanonicalRole::Tool,
            blocks: vec![ContentBlock::ToolResult(ToolResultBlock {
                tool_call_id: ToolCallId::new("call_img"),
                tool_name: Some("screenshot".to_owned()),
                content: ToolResultContent::Blocks(vec![
                    ToolResultPart::Text {
                        text: "captured screen".to_owned(),
                    },
                    ToolResultPart::Image {
                        media_type: "image/png".to_owned(),
                        data: img_b64.to_owned(),
                    },
                ]),
                is_error: false,
                cache_control: None,
                extra: BTreeMap::default(),
            })],
            extra: BTreeMap::default(),
        },
    ];

    let mut gem3 = ProviderTarget {
        provider_id: ProviderId::new("prov-gm"),
        api_kind: ApiKind::GeminiGenerateContent,
        base_url: "https://generativelanguage.googleapis.com".to_owned(),
        auth_mode: AuthHeaderMode::GoogleApiKeyHeader,
        provider_preset: None,
        model_id: "gemini-3-flash-preview".to_owned(),
        capabilities: ModelCapabilities {
            vision_input: true,
            ..ModelCapabilities::conservative_for(
                ApiKind::GeminiGenerateContent,
                "gemini-3-flash-preview",
            )
        },
    };
    let c3 =
        ProviderAdapter::GeminiGenerateContent.compile(&gem3, &msgs, &CompileOptions::default())?;
    assert_eq!(
        c3.body["contents"][2]["parts"][0]["functionResponse"]["parts"][0]["inlineData"]["data"],
        img_b64
    );
    assert_eq!(c3.omitted_blocks, Vec::new());

    "gemini-2.5-pro".clone_into(&mut gem3.model_id);
    let c25 =
        ProviderAdapter::GeminiGenerateContent.compile(&gem3, &msgs, &CompileOptions::default())?;
    assert!(
        c25.body["contents"][2]["parts"][0]["functionResponse"]
            .get("parts")
            .is_none()
    );
    assert_ne!(c25.omitted_blocks, Vec::new());

    let chat = ProviderTarget {
        provider_id: ProviderId::new("prov-oa"),
        api_kind: ApiKind::OpenAiChatCompletions,
        base_url: "https://api.openai.com/v1".to_owned(),
        auth_mode: AuthHeaderMode::Bearer,
        provider_preset: None,
        model_id: "gpt-4o".to_owned(),
        capabilities: ModelCapabilities {
            vision_input: true,
            ..ModelCapabilities::conservative_for(ApiKind::OpenAiChatCompletions, "gpt-4o")
        },
    };
    let c_chat =
        ProviderAdapter::OpenAiChatCompletions.compile(&chat, &msgs, &CompileOptions::default())?;
    let content = c_chat.body["messages"][2]["content"].as_str().unwrap_or("");
    assert!(content.contains("captured screen"));
    assert!(content.contains(OMITTED_IMAGE_TOOL_RESULT_PLACEHOLDER));
    assert!(!content.contains(img_b64));
    assert!(c_chat.tool_result_representations.iter().any(|r| matches!(
        r,
        ToolResultRepresentation::PartialUnsupportedMedia {
            omitted_images: 1,
            ..
        }
    )));
    let strict_err = ProviderAdapter::OpenAiChatCompletions.compile(
        &chat,
        &msgs,
        &CompileOptions {
            require_lossless_tool_results: true,
            ..CompileOptions::default()
        },
    );
    assert!(strict_err.is_err());
    Ok(())
}
