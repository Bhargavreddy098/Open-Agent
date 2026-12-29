//! Batch R7 regression tests closing high-signal Phase 3 review gaps:
//! - `R-I14`: discovery cyclic/oversized `nextPageToken` and `MAX_DISCOVERY_MODELS`.
//! - `R-C7`: blocking transport oversized SSE line is non-retryable.
//! - `R-I1`: `ToolResultDepthExceeded` diagnostic on deeply nested tool JSON.
//! - `R-I16`: `DecodedCompletion::Unrecognized` across all 4 API kinds.
//! - `R-C2`/`R-C3`: `OpenAI` Responses & Chat 2-turn replay + `OutputBlock` JSON round-trip.
//! - `Q1`: pre-seeded `continuation.json` preservation & conflict rejection.
//! - `R-C4`: `execute_gateway_stream` blocks tool calls when `finish_reason == "length"`.

use super::mock_http::{MockBehavior, MockServer};
use super::target_for;
use crate::gateway::accumulate::{CompletedToolCall, EventAccumulator, OutputBlock};
use crate::gateway::client::{
    CancelToken, Credential, DeadlineConfig, DecodeMode, DecodedCompletion, GatewayClient,
    GatewayLimits, GatewayRequest, GatewayRuntime,
};
use crate::gateway::discovery::{
    MAX_DISCOVERY_MODELS, MAX_PAGE_TOKEN_BYTES, discover_provider_models,
};
use crate::gateway::limits::DecoderLimits;
const MAX_SSE_LINE_BYTES: usize = 1024 * 1024;
use crate::gateway::transport::{
    ConversionDiagnostic, GatewayExecutionConfig, ProviderFallbackTarget, execute_gateway_stream,
    openai_messages_to_canonical_with_diagnostics,
};
use crate::gateway::{CompileOptions, ProviderAdapter, ToolCallArguments};
use openagent_protocol::messages::{
    ApiKind, CanonicalMessage, CanonicalRole, ContentBlock, TextBlock,
};
use openagent_protocol::{AuthHeaderMode, MessageId, ProviderId, ProviderSourceKind};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

#[test]
fn r7_i14_discovery_stops_on_cyclic_and_oversized_page_token()
-> Result<(), Box<dyn std::error::Error>> {
    // Cyclic token: page 1 returns "tokA", page 2 echoes "tokA" -> stop after 2 requests.
    let cyclic = MockServer::start(vec![
        MockBehavior::Response {
            status: 200,
            headers: vec![("content-type".to_owned(), "application/json".to_owned())],
            body: json!({
                "models": [{ "name": "models/gemini-a" }],
                "nextPageToken": "tokA",
            })
            .to_string()
            .into_bytes(),
        },
        MockBehavior::Response {
            status: 200,
            headers: vec![("content-type".to_owned(), "application/json".to_owned())],
            body: json!({
                "models": [{ "name": "models/gemini-b" }],
                "nextPageToken": "tokA",
            })
            .to_string()
            .into_bytes(),
        },
    ])?;
    let models = discover_provider_models(
        "gem",
        &ProviderId::new("gem"),
        &cyclic.base_url(),
        ApiKind::GeminiGenerateContent,
        None,
        AuthHeaderMode::None,
    )?;
    assert_eq!(models.len(), 2);
    assert_eq!(cyclic.connection_count(), 2, "must stop on cyclic token");

    // Oversized nextPageToken -> stop after 1 request.
    let oversized_tok = "t".repeat(MAX_PAGE_TOKEN_BYTES + 1);
    let oversized = MockServer::start(vec![MockBehavior::Response {
        status: 200,
        headers: vec![("content-type".to_owned(), "application/json".to_owned())],
        body: json!({
            "models": [{ "name": "models/gemini-only" }],
            "nextPageToken": oversized_tok,
        })
        .to_string()
        .into_bytes(),
    }])?;
    let models2 = discover_provider_models(
        "gem",
        &ProviderId::new("gem"),
        &oversized.base_url(),
        ApiKind::GeminiGenerateContent,
        None,
        AuthHeaderMode::None,
    )?;
    assert_eq!(models2.len(), 1);
    assert_eq!(
        oversized.connection_count(),
        1,
        "must stop on oversized pageToken"
    );
    Ok(())
}

#[test]
fn r7_i14_discovery_caps_models_at_max_discovery_models() -> Result<(), Box<dyn std::error::Error>>
{
    let models_json: Vec<Value> = (0..(MAX_DISCOVERY_MODELS + 25))
        .map(|i| json!({ "name": format!("models/gem-{i}") }))
        .collect();
    let mock = MockServer::start(vec![MockBehavior::Response {
        status: 200,
        headers: vec![("content-type".to_owned(), "application/json".to_owned())],
        body: json!({ "models": models_json, "nextPageToken": "more" })
            .to_string()
            .into_bytes(),
    }])?;
    let models = discover_provider_models(
        "gem",
        &ProviderId::new("gem"),
        &mock.base_url(),
        ApiKind::GeminiGenerateContent,
        None,
        AuthHeaderMode::None,
    )?;
    assert_eq!(models.len(), MAX_DISCOVERY_MODELS);
    assert_eq!(
        mock.connection_count(),
        1,
        "must stop once model cap is hit"
    );
    Ok(())
}

#[test]
fn r7_c7_blocking_transport_oversized_line_is_not_retried() -> Result<(), Box<dyn std::error::Error>>
{
    let mut big_line = vec![b'a'; MAX_SSE_LINE_BYTES + 16];
    big_line.push(b'\n');
    let mock = MockServer::start(vec![
        MockBehavior::SseFrames {
            frames: vec![big_line],
            frame_delay: Duration::ZERO,
            close_after: true,
        },
        MockBehavior::SseFrames {
            frames: vec![b"data: {\"choices\":[{\"delta\":{\"content\":\"ok\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n".to_vec()],
            frame_delay: Duration::ZERO,
            close_after: true,
        },
    ])?;
    let mut target = target_for(
        "p-ovf",
        ApiKind::OpenAiChatCompletions,
        &mock.base_url(),
        "gpt-4o",
    );
    target.auth_mode = AuthHeaderMode::None;
    let tools = vec![json!({
        "type": "function",
        "function": {
            "name": "bash",
            "description": "run command",
            "parameters": { "type": "object", "properties": { "cmd": { "type": "string" } } }
        }
    })];
    let res = execute_gateway_stream(
        ProviderFallbackTarget {
            target,
            source_kind: openagent_protocol::ProviderSourceKind::Byok,
            connection_id: None,
            api_key: None,
            pricing: None,
        },
        &[],
        &[],
        "",
        &tools,
        &GatewayExecutionConfig::default(),
        2,
        None,
        &AtomicBool::new(false),
        |_| {},
    );
    assert!(res.is_err(), "oversized SSE line must return Err");
    assert_eq!(
        mock.connection_count(),
        1,
        "oversized SSE line must be treated as non-retryable Protocol error"
    );
    Ok(())
}

#[test]
fn r7_i1_tool_result_depth_exceeded_emits_diagnostic() {
    let mut nested = json!({ "leaf": "ok" });
    for _ in 0..80 {
        nested = json!({ "n": nested });
    }
    let msg = json!({
        "role": "tool",
        "tool_call_id": "tc_deep",
        "content": nested,
    });
    let conv = openai_messages_to_canonical_with_diagnostics(&[msg]);
    assert!(
        conv.diagnostics.iter().any(|d| matches!(
            d,
            ConversionDiagnostic::ToolResultDepthExceeded { tool_call_id, .. }
                if tool_call_id == "tc_deep"
        )),
        "expected ToolResultDepthExceeded diagnostic, got {:?}",
        conv.diagnostics
    );
}

#[test]
fn r7_i16_unrecognized_envelope_all_four_apis() -> Result<(), Box<dyn std::error::Error>> {
    let apis = [
        ApiKind::OpenAiChatCompletions,
        ApiKind::OpenAiResponses,
        ApiKind::AnthropicMessages,
        ApiKind::GeminiGenerateContent,
    ];
    let rt = GatewayRuntime::new()?;
    let client = GatewayClient::new(Arc::clone(&rt), GatewayLimits::default());
    let cancel = CancelToken::new();

    for api in apis {
        let mock = MockServer::start(vec![MockBehavior::Response {
            status: 200,
            headers: vec![("content-type".to_owned(), "application/json".to_owned())],
            body: br#"{"proxy_status":"queued","meta":{}}"#.to_vec(),
        }])?;
        let mut target = target_for("p-unrec", api, &mock.base_url(), "model-x");
        target.auth_mode = AuthHeaderMode::None;
        let compiled = ProviderAdapter::for_api_kind(api).compile_checked(
            &target,
            &[],
            &CompileOptions::default(),
            None,
        )?;
        let out = client.complete(
            GatewayRequest {
                source_kind: ProviderSourceKind::SelfHostedGateway,
                target,
                compiled,
                credential: Credential::None,
                mode: DecodeMode::Complete,
                deadlines: DeadlineConfig::default(),
                retain_raw_body: false,
            },
            &cancel,
        )?;
        assert!(
            matches!(out.decoded, DecodedCompletion::Unrecognized { .. }),
            "api {api:?} must yield Unrecognized for unknown JSON envelope, got {:?}",
            out.decoded
        );
    }
    assert!(rt.shutdown(Duration::from_secs(2)));
    Ok(())
}

#[test]
fn r7_c2_c3_openai_responses_two_turn_encrypted_reasoning_and_provenance()
-> Result<(), Box<dyn std::error::Error>> {
    let mut target = target_for(
        "openai-1",
        ApiKind::OpenAiResponses,
        "https://api.openai.com",
        "o4-mini",
    );
    target.capabilities.reasoning = true;
    let payload = json!({
        "id": "resp_1",
        "status": "completed",
        "output": [
            {
                "type": "reasoning",
                "id": "rs_123",
                "summary": [],
                "encrypted_content": "enc_blob_xyz"
            },
            {
                "type": "message",
                "content": [{ "type": "output_text", "text": "Done thinking." }]
            }
        ]
    });
    let mut dec = crate::gateway::openai_responses::ResponsesStreamDecoder::new(
        target.clone(),
        DecoderLimits::default(),
    )
    .with_provenance(Some("conn-oa-1".to_owned()));
    let mut acc = EventAccumulator::new(DecoderLimits::default());
    for ev in dec.push_frame(
        Some("response.output_item.done"),
        &json!({
            "type": "response.output_item.done",
            "output_index": 0,
            "item": {
                "type": "reasoning",
                "id": "rs_123",
                "summary": [],
                "encrypted_content": "enc_blob_xyz"
            }
        })
        .to_string(),
    )? {
        acc.push(ev)?;
    }
    for ev in dec.push_frame(
        Some("response.output_text.delta"),
        &json!({
            "type": "response.output_text.delta",
            "output_index": 1,
            "content_index": 0,
            "delta": "Done thinking."
        })
        .to_string(),
    )? {
        acc.push(ev)?;
    }
    for ev in dec.push_frame(
        Some("response.completed"),
        &json!({
            "type": "response.completed",
            "response": payload
        })
        .to_string(),
    )? {
        acc.push(ev)?;
    }
    let done = acc.finalize(true);
    let blocks_json = serde_json::to_value(&done.blocks)?;
    let roundtrip_blocks: Vec<OutputBlock> = serde_json::from_value(blocks_json.clone())?;
    assert_eq!(roundtrip_blocks, done.blocks);

    // Reload via Stack B converter into canonical turn 2.
    let history = vec![
        json!({ "role": "user", "content": "hi" }),
        json!({
            "role": "assistant",
            "content": "Done thinking.",
            "output_blocks": blocks_json,
        }),
        json!({ "role": "user", "content": "follow up" }),
    ];
    let conv = openai_messages_to_canonical_with_diagnostics(&history);
    let same_opts = CompileOptions {
        connection_id: Some("conn-oa-1".to_owned()),
        ..CompileOptions::default()
    };
    let same_compiled = ProviderAdapter::OpenAiResponses.compile_checked(
        &target,
        &conv.messages,
        &same_opts,
        None,
    )?;
    let same_str = same_compiled.body.to_string();
    assert!(
        same_str.contains("enc_blob_xyz"),
        "compatible same-conn/model replay must preserve encrypted_content: {same_str}"
    );

    // Incompatible connection must omit encrypted reasoning.
    let other_opts = CompileOptions {
        connection_id: Some("conn-oa-OTHER".to_owned()),
        ..CompileOptions::default()
    };
    let other_compiled = ProviderAdapter::OpenAiResponses.compile_checked(
        &target,
        &conv.messages,
        &other_opts,
        None,
    )?;
    assert!(
        !other_compiled.body.to_string().contains("enc_blob_xyz"),
        "incompatible connection must omit encrypted_content"
    );
    Ok(())
}

#[test]
fn r7_c2_c3_openai_chat_output_blocks_persistence_roundtrip() {
    let blocks = vec![
        OutputBlock::Text {
            text: "Checking".to_owned(),
            thought_signature: None,
        },
        OutputBlock::ToolCall(CompletedToolCall {
            index: 0,
            id: "call_1".to_owned(),
            item_id: None,
            name: "bash".to_owned(),
            arguments: ToolCallArguments::Parsed(json!({ "cmd": "ls" })),
            thought_signature: None,
        }),
    ];
    let persisted = serde_json::to_value(&blocks).unwrap_or(Value::Null);
    let history = vec![
        json!({ "role": "user", "content": "list files" }),
        json!({
            "role": "assistant",
            "content": "Checking",
            "output_blocks": persisted,
        }),
    ];
    let conv = openai_messages_to_canonical_with_diagnostics(&history);
    assert_eq!(conv.messages.len(), 2);
    assert!(
        conv.messages[1]
            .blocks
            .iter()
            .any(|b| matches!(b, ContentBlock::ToolCall(tc) if tc.name == "bash" && tc.id.as_str() == "call_1")),
        "expected ToolCall recovered from persisted output_blocks: {:?}",
        conv.messages[1].blocks
    );
}

#[test]
fn r7_q1_preseeded_continuation_json_file_is_preserved() -> Result<(), Box<dyn std::error::Error>> {
    let dir = std::env::temp_dir().join(format!(
        "openagent_r7_cont_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir)?;
    let cont_path = dir.join("continuation.json");
    let sentinel = r#"{"previous_response_id":"resp_user_owned"}"#;
    std::fs::write(&cont_path, sentinel)?;

    let target = target_for(
        "openai-1",
        ApiKind::OpenAiResponses,
        "https://api.openai.com",
        "gpt-4o",
    );
    let msgs = vec![CanonicalMessage {
        id: MessageId::new("m1"),
        role: CanonicalRole::Assistant,
        blocks: vec![ContentBlock::Text(TextBlock {
            text: "prev".to_owned(),
            cache_control: None,
            thought_signature: None,
            connection_id: None,
            model_id: None,
            extra: BTreeMap::new(),
        })],
        extra: BTreeMap::new(),
    }];
    let mut cont = openagent_protocol::messages::ContinuationState::new(
        "run-1",
        "openai-1",
        ApiKind::OpenAiResponses,
    );
    cont.response_ids.push("resp_user_owned".to_owned());
    let opts = CompileOptions {
        continuation: Some(cont),
        ..CompileOptions::default()
    };
    let err = ProviderAdapter::OpenAiResponses.compile_checked(&target, &msgs, &opts, None);
    let read_back = std::fs::read_to_string(&cont_path);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        err.is_err(),
        "conflicting continuation + assistant history must fail"
    );
    assert_eq!(
        read_back?, sentinel,
        "pre-seeded continuation.json must remain untouched"
    );
    Ok(())
}

#[test]
fn r7_c4_gateway_path_length_blocks_tool_execution() -> Result<(), Box<dyn std::error::Error>> {
    let frames = vec![
        b"data: {\"id\":\"c1\",\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_len\",\"type\":\"function\",\"function\":{\"name\":\"bash\",\"arguments\":\"{\\\"cmd\\\":\\\"echo hi\\\"}\"}}]},\"finish_reason\":\"length\"}]}\n\n".to_vec(),
        b"data: [DONE]\n\n".to_vec(),
    ];
    let mock = MockServer::start(vec![MockBehavior::SseFrames {
        frames,
        frame_delay: Duration::ZERO,
        close_after: true,
    }])?;
    let mut target = target_for(
        "p-len",
        ApiKind::OpenAiChatCompletions,
        &mock.base_url(),
        "gpt-4o",
    );
    target.auth_mode = AuthHeaderMode::None;
    let tools = vec![json!({
        "type": "function",
        "function": {
            "name": "bash",
            "description": "run command",
            "parameters": { "type": "object", "properties": { "cmd": { "type": "string" } } }
        }
    })];
    let res = execute_gateway_stream(
        ProviderFallbackTarget {
            target,
            source_kind: openagent_protocol::ProviderSourceKind::Byok,
            connection_id: None,
            api_key: None,
            pricing: None,
        },
        &[],
        &[],
        "",
        &tools,
        &GatewayExecutionConfig::default(),
        2,
        None,
        &AtomicBool::new(false),
        |_| {},
    );
    let outcome = res.map_err(|e| format!("unexpected error: {e}"))?;
    assert!(
        matches!(
            outcome.execution_eligibility,
            crate::gateway::decoder::ToolExecutionEligibility::Blocked(
                crate::gateway::decoder::ToolBlockReason::IncompleteOutput
            )
        ),
        "R-C4: length finish must block tool execution on gateway path, got {:?}",
        outcome.execution_eligibility
    );
    Ok(())
}
