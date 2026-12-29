//! Transport-level `ToolAliasMap` round-trip tests (Batch R2 / R-C1).
//!
//! Verifies all four provider APIs across `GatewayClient::stream`,
//! `GatewayClient::complete`, and blocking `execute_gateway_stream`:
//! - Long (`>64` char), Unicode, and digit-leading tool names are aliased to
//!   valid `<=64`-char wire names matching `^[a-zA-Z_][a-zA-Z0-9_-]{0,63}$`.
//! - Responses resolve strictly back to the original canonical tool names.
//! - Unknown wire aliases are strictly rejected on both stream and complete.
//! - C1/I1/I2/I3 regressions: Responses identity mutation, Chat prefix
//!   collision & `[DONE]`-without-finish alias check, `try_to_wire` whitespace
//!   history handling, and Responses `invalidate_open_slots` unknown alias.

use super::mock_http::{MockBehavior, MockServer};
use super::target_for;
use crate::gateway::alias::{ToolAliasMap, is_valid_wire_name};
use crate::gateway::client::{
    CancelToken, CompletionOutcome, Credential, DeadlineConfig, DecodeMode, DecodedCompletion,
    GatewayClient, GatewayEvent, GatewayLimits, GatewayRequest, GatewayRuntime,
};
use crate::gateway::transport::{
    GatewayExecutionConfig, ProviderFallbackTarget, execute_gateway_stream,
};
use crate::gateway::{CompileOptions, NormalizedStreamEvent, ProviderAdapter};
use openagent_protocol::messages::{
    ApiKind, CanonicalMessage, CanonicalRole, ContentBlock, TextBlock, ToolCallBlock,
    ToolResultBlock,
};
use openagent_protocol::{AuthHeaderMode, MessageId, ProviderSourceKind, ToolCallId};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

fn canonical_user() -> Vec<CanonicalMessage> {
    vec![CanonicalMessage {
        id: MessageId::new("u1"),
        role: CanonicalRole::User,
        blocks: vec![ContentBlock::Text(TextBlock::new("call the tool"))],
        extra: BTreeMap::default(),
    }]
}

fn tool_defs(names: &[&str]) -> Vec<Value> {
    names
        .iter()
        .map(|name| {
            json!({
                "type": "function",
                "function": {
                    "name": name,
                    "description": "test tool",
                    "parameters": {
                        "type": "object",
                        "properties": { "x": { "type": "string" } }
                    }
                }
            })
        })
        .collect()
}

fn make_req(
    target: crate::gateway::ProviderTarget,
    compiled: crate::gateway::CompiledProviderRequest,
    mode: DecodeMode,
) -> GatewayRequest {
    GatewayRequest {
        source_kind: ProviderSourceKind::SelfHostedGateway,
        target,
        compiled,
        credential: Credential::None,
        mode,
        deadlines: DeadlineConfig::default(),
        retain_raw_body: false,
    }
}

fn sse_response_for(api_kind: ApiKind, wire_name: &str) -> Vec<Vec<u8>> {
    match api_kind {
        ApiKind::OpenAiChatCompletions => vec![
            format!(
                "data: {}\n\n",
                json!({
                    "id": "c1",
                    "choices": [{
                        "index": 0,
                        "delta": {
                            "tool_calls": [{
                                "index": 0,
                                "id": "call_1",
                                "function": { "name": wire_name, "arguments": "{\"x\":\"ok\"}" }
                            }]
                        },
                        "finish_reason": "tool_calls"
                    }]
                })
            )
            .into_bytes(),
            b"data: [DONE]\n\n".to_vec(),
        ],
        ApiKind::OpenAiResponses => vec![
            format!(
                "data: {}\n\n",
                json!({ "type": "response.created", "response": { "id": "resp_1" } })
            )
            .into_bytes(),
            format!(
                "data: {}\n\n",
                json!({
                    "type": "response.output_item.added",
                    "output_index": 0,
                    "item": { "id": "fc_1", "type": "function_call", "call_id": "call_1", "name": wire_name }
                })
            )
            .into_bytes(),
            format!(
                "data: {}\n\n",
                json!({
                    "type": "response.function_call_arguments.done",
                    "output_index": 0,
                    "arguments": "{\"x\":\"ok\"}"
                })
            )
            .into_bytes(),
            format!(
                "data: {}\n\n",
                json!({
                    "type": "response.output_item.done",
                    "output_index": 0,
                    "item": { "id": "fc_1", "type": "function_call", "call_id": "call_1", "name": wire_name, "arguments": "{\"x\":\"ok\"}" }
                })
            )
            .into_bytes(),
            format!(
                "data: {}\n\n",
                json!({ "type": "response.completed", "response": { "id": "resp_1", "status": "completed" } })
            )
            .into_bytes(),
        ],
        ApiKind::AnthropicMessages => vec![
            format!(
                "event: message_start\ndata: {}\n\n",
                json!({ "type": "message_start", "message": { "id": "msg_1", "usage": { "input_tokens": 1, "output_tokens": 1 } } })
            )
            .into_bytes(),
            format!(
                "event: content_block_start\ndata: {}\n\n",
                json!({ "type": "content_block_start", "index": 0, "content_block": { "type": "tool_use", "id": "call_1", "name": wire_name, "input": {} } })
            )
            .into_bytes(),
            format!(
                "event: content_block_delta\ndata: {}\n\n",
                json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "input_json_delta", "partial_json": "{\"x\":\"ok\"}" } })
            )
            .into_bytes(),
            format!(
                "event: content_block_stop\ndata: {}\n\n",
                json!({ "type": "content_block_stop", "index": 0 })
            )
            .into_bytes(),
            format!(
                "event: message_delta\ndata: {}\n\n",
                json!({ "type": "message_delta", "delta": { "stop_reason": "tool_use" }, "usage": { "output_tokens": 2 } })
            )
            .into_bytes(),
            format!(
                "event: message_stop\ndata: {}\n\n",
                json!({ "type": "message_stop" })
            )
            .into_bytes(),
        ],
        ApiKind::GeminiGenerateContent => vec![
            format!(
                "data: {}\n\n",
                json!({
                    "candidates": [{
                        "index": 0,
                        "content": {
                            "role": "model",
                            "parts": [{ "functionCall": { "name": wire_name, "args": { "x": "ok" } } }]
                        },
                        "finishReason": "STOP"
                    }]
                })
            )
            .into_bytes(),
        ],
    }
}

fn json_response_for(api_kind: ApiKind, wire_name: &str) -> Vec<u8> {
    let val = match api_kind {
        ApiKind::OpenAiChatCompletions => json!({
            "id": "c1",
            "choices": [{
                "index": 0,
                "finish_reason": "tool_calls",
                "message": {
                    "role": "assistant",
                    "tool_calls": [{ "id": "call_1", "type": "function", "function": { "name": wire_name, "arguments": "{\"x\":\"ok\"}" } }]
                }
            }]
        }),
        ApiKind::OpenAiResponses => json!({
            "id": "resp_1",
            "status": "completed",
            "output": [{ "id": "fc_1", "type": "function_call", "call_id": "call_1", "name": wire_name, "arguments": "{\"x\":\"ok\"}" }]
        }),
        ApiKind::AnthropicMessages => json!({
            "id": "msg_1",
            "type": "message",
            "role": "assistant",
            "stop_reason": "tool_use",
            "content": [{ "type": "tool_use", "id": "call_1", "name": wire_name, "input": { "x": "ok" } }],
            "usage": { "input_tokens": 1, "output_tokens": 2 }
        }),
        ApiKind::GeminiGenerateContent => json!({
            "candidates": [{
                "index": 0,
                "finishReason": "STOP",
                "content": {
                    "role": "model",
                    "parts": [{ "functionCall": { "name": wire_name, "args": { "x": "ok" } } }]
                }
            }]
        }),
    };
    serde_json::to_vec(&val).unwrap_or_default()
}

fn assert_all_wire_names_valid(api_kind: ApiKind, body: &Value, expected: &[&str]) {
    let arr: Vec<&str> = match api_kind {
        ApiKind::OpenAiChatCompletions => body
            .get("tools")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|t| t.pointer("/function/name").and_then(Value::as_str))
            .collect(),
        ApiKind::OpenAiResponses | ApiKind::AnthropicMessages => body
            .get("tools")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|t| t.get("name").and_then(Value::as_str))
            .collect(),
        ApiKind::GeminiGenerateContent => body
            .pointer("/tools/0/functionDeclarations")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|t| t.get("name").and_then(Value::as_str))
            .collect(),
    };
    assert_eq!(
        arr.len(),
        expected.len(),
        "tool count mismatch for {api_kind:?}"
    );
    for (actual, exp) in arr.iter().zip(expected.iter()) {
        assert!(is_valid_wire_name(actual), "invalid wire name: {actual}");
        assert_eq!(actual, exp, "wire name mismatch for {api_kind:?}");
    }
}

#[test]
fn r2_gateway_client_stream_and_complete_roundtrip_aliases_all_four_apis()
-> Result<(), Box<dyn std::error::Error>> {
    let long_tool = format!("mcp__srv__{}", "query_".repeat(14));
    let unicode_tool = "mcp__日本語__ツール";
    let digit_tool = "123_digit_tool";
    let names = [long_tool.as_str(), unicode_tool, digit_tool];
    let tools = tool_defs(&names);
    let expected_map = ToolAliasMap::build_from_tools_and_history(&tools, &canonical_user());
    let expected_wires: Vec<&str> = names.iter().map(|n| expected_map.to_wire(n)).collect();
    let cases = [
        (ApiKind::OpenAiChatCompletions, long_tool.as_str()),
        (ApiKind::OpenAiResponses, unicode_tool),
        (ApiKind::AnthropicMessages, digit_tool),
        (ApiKind::GeminiGenerateContent, long_tool.as_str()),
    ];

    for (api_kind, orig_name) in cases {
        let wire_name = expected_map.to_wire(orig_name).to_owned();
        assert!(is_valid_wire_name(&wire_name), "invalid wire: {wire_name}");
        assert_ne!(
            wire_name, orig_name,
            "fixture must exercise non-identity alias"
        );

        let mock = MockServer::start(vec![
            MockBehavior::SseFrames {
                frames: sse_response_for(api_kind, &wire_name),
                frame_delay: Duration::ZERO,
                close_after: true,
            },
            MockBehavior::Response {
                status: 200,
                headers: vec![("content-type".to_owned(), "application/json".to_owned())],
                body: json_response_for(api_kind, &wire_name),
            },
            MockBehavior::SseFrames {
                frames: sse_response_for(api_kind, "hallucinated_tool"),
                frame_delay: Duration::ZERO,
                close_after: true,
            },
            MockBehavior::Response {
                status: 200,
                headers: vec![("content-type".to_owned(), "application/json".to_owned())],
                body: json_response_for(api_kind, "hallucinated_tool"),
            },
        ])?;

        let mut target = target_for("p1", api_kind, &mock.base_url(), "test-model");
        target.auth_mode = AuthHeaderMode::None;
        let adapter = ProviderAdapter::for_api_kind(api_kind);
        let opts_stream = CompileOptions {
            tools: tools.clone(),
            stream: true,
            ..Default::default()
        };
        let compiled_stream = adapter.compile(&target, &canonical_user(), &opts_stream)?;
        assert_all_wire_names_valid(api_kind, &compiled_stream.body, &expected_wires);

        let rt = GatewayRuntime::new()?;
        let client = GatewayClient::new(Arc::clone(&rt), GatewayLimits::default());
        let cancel = CancelToken::new();

        let mut stream_names = Vec::new();
        let stream_res = client.stream(
            make_req(target.clone(), compiled_stream.clone(), DecodeMode::Stream),
            &cancel,
            |ev| match ev {
                GatewayEvent::Provider(
                    NormalizedStreamEvent::ToolCallComplete { name, .. }
                    | NormalizedStreamEvent::ToolCallDelta {
                        name: Some(name), ..
                    },
                ) => stream_names.push(name.clone()),
                GatewayEvent::Provider(_) => {}
            },
        );
        assert!(
            stream_res.is_ok(),
            "{api_kind:?} stream failed: {stream_res:?}"
        );
        assert!(
            !stream_names.is_empty() && stream_names.iter().all(|n| n == orig_name),
            "R-C1 {api_kind:?} stream emitted wrong/raw names: {stream_names:?} vs `{orig_name}`"
        );

        let opts_complete = CompileOptions {
            tools: tools.clone(),
            stream: false,
            ..Default::default()
        };
        let compiled_complete = adapter.compile(&target, &canonical_user(), &opts_complete)?;
        assert_all_wire_names_valid(api_kind, &compiled_complete.body, &expected_wires);
        let CompletionOutcome { decoded, .. } = client.complete(
            make_req(
                target.clone(),
                compiled_complete.clone(),
                DecodeMode::Complete,
            ),
            &cancel,
        )?;
        let DecodedCompletion::Normalized(norm) = decoded else {
            return Err(format!("expected normalized completion for {api_kind:?}").into());
        };
        assert_eq!(
            norm.tool_calls.first().map(|tc| tc.name.as_str()),
            Some(orig_name),
            "R-C1 {api_kind:?} complete did not reverse alias `{wire_name}` -> `{orig_name}`"
        );

        let unknown_stream = client.stream(
            make_req(target.clone(), compiled_stream, DecodeMode::Stream),
            &cancel,
            |_| {},
        );
        assert!(
            unknown_stream.is_err(),
            "R-C1 {api_kind:?} stream must reject unknown alias"
        );

        let unknown_complete = client.complete(
            make_req(target, compiled_complete, DecodeMode::Complete),
            &cancel,
        );
        assert!(
            unknown_complete.is_err(),
            "R-C1 {api_kind:?} complete must reject unknown alias"
        );
        assert!(rt.shutdown(Duration::from_secs(2)));
    }
    Ok(())
}

#[test]
fn r2_blocking_transport_roundtrips_alias_all_four_apis() -> Result<(), Box<dyn std::error::Error>>
{
    let long_tool = format!("mcp__srv__{}", "query_".repeat(14));
    let tools = tool_defs(&[long_tool.as_str()]);
    let expected_map = ToolAliasMap::build_from_tools_and_history(&tools, &canonical_user());
    let wire_name = expected_map.to_wire(&long_tool).to_owned();
    let cancel = AtomicBool::new(false);
    let gw_cfg = GatewayExecutionConfig::default();

    for api_kind in [
        ApiKind::OpenAiChatCompletions,
        ApiKind::OpenAiResponses,
        ApiKind::AnthropicMessages,
        ApiKind::GeminiGenerateContent,
    ] {
        let mock = MockServer::start(vec![
            MockBehavior::SseFrames {
                frames: sse_response_for(api_kind, &wire_name),
                frame_delay: Duration::ZERO,
                close_after: true,
            },
            MockBehavior::SseFrames {
                frames: sse_response_for(api_kind, "unknown_wire_name"),
                frame_delay: Duration::ZERO,
                close_after: true,
            },
        ])?;

        let mut target = target_for("p1", api_kind, &mock.base_url(), "test-model");
        target.auth_mode = AuthHeaderMode::None;
        let candidate = ProviderFallbackTarget {
            target,
            source_kind: openagent_protocol::ProviderSourceKind::Byok,
            connection_id: Some("p1".to_owned()),
            api_key: None,
            pricing: None,
        };

        let res = execute_gateway_stream(
            candidate.clone(),
            &[],
            &canonical_user(),
            "",
            &tools,
            &gw_cfg,
            0,
            None,
            &cancel,
            |_| {},
        )?;
        assert_eq!(
            res.tool_calls
                .first()
                .and_then(|tc| tc.pointer("/function/name"))
                .and_then(Value::as_str),
            Some(long_tool.as_str()),
            "R-C1 blocking transport {api_kind:?} did not reverse alias `{wire_name}`"
        );

        let err_res = execute_gateway_stream(
            candidate,
            &[],
            &canonical_user(),
            "",
            &tools,
            &gw_cfg,
            0,
            None,
            &cancel,
            |_| {},
        );
        assert!(
            err_res.is_err(),
            "R-C1 blocking transport {api_kind:?} must reject unknown wire alias"
        );
    }
    Ok(())
}

#[test]
fn r2_rev_identity_mutation_prefix_collision_done_alias_and_trim_guards() {
    let limits = crate::gateway::limits::DecoderLimits::default();

    // C1: Responses mid-stream name/call_id mutation rejected.
    let resp_target = target_for(
        "p1",
        ApiKind::OpenAiResponses,
        "https://api.openai.com/v1",
        "gpt-4o",
    );
    let mut rdec = crate::gateway::openai_responses::ResponsesStreamDecoder::new(
        resp_target.clone(),
        limits.clone(),
    );
    assert!(
        rdec.push_frame(
            None,
            &json!({
                "type": "response.output_item.added",
                "output_index": 0,
                "item": { "id": "fc_1", "type": "function_call", "call_id": "c1", "name": "read_file" }
            })
            .to_string(),
        )
        .is_ok()
    );
    assert!(
        rdec.push_frame(
            None,
            &json!({
                "type": "response.function_call_arguments.delta",
                "output_index": 0,
                "delta": "{\"path\":\"a.rs\"}"
            })
            .to_string(),
        )
        .is_ok()
    );
    assert!(
        rdec.push_frame(
            None,
            &json!({
                "type": "response.output_item.done",
                "output_index": 0,
                "item": { "id": "fc_1", "type": "function_call", "call_id": "c2", "name": "bash" }
            })
            .to_string(),
        )
        .is_err(),
        "R2-rev C1: Responses must reject call_id/name mutation on output_item.done"
    );

    // I3: Responses invalidate_open_slots rejects unknown alias.
    let aliases_only_bash = Arc::new(ToolAliasMap::build_from_names(["bash"]));
    let mut rdec2 =
        crate::gateway::openai_responses::ResponsesStreamDecoder::new(resp_target, limits.clone())
            .with_tool_aliases(Arc::clone(&aliases_only_bash));
    assert!(
        rdec2
            .push_frame(
                None,
                &json!({
                    "type": "response.output_item.added",
                    "output_index": 0,
                    "item": { "id": "fc_u", "type": "function_call", "call_id": "cu", "name": "evil_unknown" }
                })
                .to_string(),
            )
            .is_ok()
    );
    assert!(
        rdec2
            .push_frame(
                None,
                &json!({ "type": "response.completed", "response": { "id": "r1", "status": "completed" } })
                    .to_string(),
            )
            .is_err(),
        "R2-rev I3: invalidate_open_slots must reject unknown alias"
    );

    // I1: Chat prefix collision does not emit premature `"read"`, and `[DONE]` validates alias.
    let chat_target = target_for(
        "p1",
        ApiKind::OpenAiChatCompletions,
        "https://api.openai.com/v1",
        "gpt-4o",
    );
    let prefix_aliases = Arc::new(ToolAliasMap::build_from_names(["read", "read_file"]));
    let mut cdec =
        crate::gateway::openai_chat::ChatStreamDecoder::new(chat_target.clone(), limits.clone())
            .with_tool_aliases(prefix_aliases);
    let first = cdec
        .push_frame(
            &json!({
                "choices": [{
                    "index": 0,
                    "delta": { "tool_calls": [{ "index": 0, "id": "c1", "function": { "name": "read", "arguments": "" } }] }
                }]
            })
            .to_string(),
        )
        .unwrap_or_default();
    assert!(
        first.iter().all(|e| !matches!(
            e,
            NormalizedStreamEvent::ToolCallDelta { name: Some(n), .. } if n == "read"
        )),
        "R2-rev I1: must not emit prefix-colliding `read` before name is locked"
    );
    let mut cdec_done =
        crate::gateway::openai_chat::ChatStreamDecoder::new(chat_target.clone(), limits)
            .with_tool_aliases(aliases_only_bash);
    assert!(
        cdec_done
            .push_frame(
                &json!({
                    "choices": [{
                        "index": 0,
                        "delta": { "tool_calls": [{ "index": 0, "id": "c1", "function": { "name": "evil_unknown", "arguments": "" } }] }
                    }]
                })
                .to_string(),
            )
            .is_ok()
    );
    assert!(cdec_done.push_frame("[DONE]").is_ok());
    assert!(
        cdec_done.finish_stream().is_err(),
        "R2-rev I1: [DONE] without finish_reason must still reject unknown alias"
    );

    // I2: Historical whitespace-padded tool name compiles cleanly using trimmed alias lookup.
    let history = vec![
        CanonicalMessage {
            id: MessageId::new("u1"),
            role: CanonicalRole::User,
            blocks: vec![ContentBlock::Text(TextBlock::new("hi"))],
            extra: BTreeMap::default(),
        },
        CanonicalMessage {
            id: MessageId::new("a1"),
            role: CanonicalRole::Assistant,
            blocks: vec![ContentBlock::ToolCall(ToolCallBlock {
                id: ToolCallId::new("c1"),
                name: " bash ".to_owned(),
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
    ];
    let compiled = ProviderAdapter::OpenAiChatCompletions.compile_checked(
        &chat_target,
        &history,
        &CompileOptions::default(),
        None,
    );
    assert!(
        compiled.is_ok(),
        "trimmed alias lookup failed: {compiled:?}"
    );
    if let Ok(c) = compiled {
        assert_eq!(
            c.body
                .pointer("/messages/1/tool_calls/0/function/name")
                .and_then(Value::as_str),
            Some("bash")
        );
    }
}

#[test]
fn compile_checked_external_alias_map_merges_disconnected_mcp_history()
-> Result<(), Box<dyn std::error::Error>> {
    let chat_target = target_for(
        "prov-chat",
        ApiKind::OpenAiChatCompletions,
        "https://api.openai.com/v1",
        "gpt-4o",
    );
    let disconnected_tool = format!("mcp__disconnected_srv__{}", "query_".repeat(15));
    let small_map = crate::gateway::alias::ToolAliasMap::build_from_names(["bash"]);
    let before = small_map.clone();

    let history = vec![
        CanonicalMessage {
            id: MessageId::new("u1"),
            role: CanonicalRole::User,
            blocks: vec![ContentBlock::Text(TextBlock::new("run old tool"))],
            extra: BTreeMap::default(),
        },
        CanonicalMessage {
            id: MessageId::new("a1"),
            role: CanonicalRole::Assistant,
            blocks: vec![ContentBlock::ToolCall(ToolCallBlock {
                id: ToolCallId::new("call_old"),
                name: disconnected_tool.clone(),
                arguments: json!({ "q": "test" }),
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
            id: MessageId::new("t1"),
            role: CanonicalRole::Tool,
            blocks: vec![ContentBlock::ToolResult(ToolResultBlock {
                tool_call_id: ToolCallId::new("call_old"),
                tool_name: Some(disconnected_tool.clone()),
                content: "ok".into(),
                is_error: false,
                cache_control: None,
                extra: BTreeMap::default(),
            })],
            extra: BTreeMap::default(),
        },
    ];

    let compiled = ProviderAdapter::OpenAiChatCompletions.compile_checked(
        &chat_target,
        &history,
        &CompileOptions::default(),
        Some(&small_map),
    )?;
    assert_eq!(small_map, before, "external alias map must not be mutated");
    let wire_name = compiled
        .body
        .pointer("/messages/1/tool_calls/0/function/name")
        .and_then(Value::as_str)
        .ok_or("missing compiled tool call name")?;
    assert!(
        crate::gateway::alias::is_valid_wire_name(wire_name),
        "compiled wire name must be valid: {wire_name}"
    );
    assert_eq!(
        compiled.aliases.resolve_wire_strict(wire_name).ok(),
        Some(disconnected_tool.as_str())
    );
    Ok(())
}
