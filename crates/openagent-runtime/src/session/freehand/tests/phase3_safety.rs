//! Phase 3 Slice 11 behavioral regression tests for narrow legacy safety fixes
//! and Stack B metadata carry-through (Q1, Q4, Q5, R3).

use super::*;
use openagent_protocol::messages::ApiKind;
use openagent_protocol::{ModelCapabilities, ProviderId};

fn gateway_cfg(
    provider_id: &str,
    api_kind: ApiKind,
    capabilities: ModelCapabilities,
    stream_reasoning: bool,
) -> crate::gateway::transport::GatewayExecutionConfig {
    crate::gateway::transport::GatewayExecutionConfig {
        provider_id: ProviderId::new(provider_id),
        api_kind,
        capabilities,
        stream_reasoning,
        ..Default::default()
    }
}

#[test]
fn legacy_sse_inline_error_fails_turn_and_redacts_secret() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let secret = "sk-opaque-CANARYSECRET987654";
    let sse = format!(
        "data: {{\"error\":{{\"message\":\"boom {secret}\",\"type\":\"server_error\"}}}}\n\ndata: [DONE]\n\n"
    );
    let server = MockServer::start(vec![MockResponse::ok(sse)])?;
    let mut cfg = config(server.base_url.clone(), workspace, session);
    cfg.api_key = Some(secret.to_owned());
    let events = run_events(&cfg, &MockExecutor::successful());
    let _ = server.finish();
    let (ok, error, _) = finished_outcome(&events);
    assert!(!ok, "inline SSE error must fail turn, not succeed");
    let err = error.unwrap_or_default();
    assert!(
        err.contains("boom"),
        "expected inline error message surfaced, got: {err}"
    );
    assert!(
        !err.contains(secret),
        "inline error must scrub active api_key: {err}"
    );
    Ok(())
}

#[test]
fn legacy_http_reasoning_strip_preserves_transcript_on_disk() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let (transcript_path, _) = transcript_paths(&session);
    let initial = vec![
        json!({ "role": "user", "content": "hi" }),
        json!({ "role": "assistant", "content": "thinking", "reasoning_content": "secret thought" }),
        json!({ "role": "user", "content": "continue" }),
    ];
    let server = MockServer::start(vec![
        MockResponse::status(
            400,
            r#"{"error":{"message":"unknown parameter reasoning_content"}}"#,
        ),
        MockResponse::ok(json_final("ok", None)),
    ])?;
    let mut cfg = config(server.base_url.clone(), workspace, session);
    cfg.initial_transcript = Some(initial);
    let events = run_events(&cfg, &MockExecutor::successful());
    let requests = server.finish();
    let (ok, err, _) = finished_outcome(&events);
    assert!(ok, "expected retry to succeed: {err:?}");
    assert_eq!(requests.len(), 2);
    // Outbound retry request must omit reasoning_content.
    let retry_msgs = requests[1]["messages"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert!(
        !retry_msgs
            .iter()
            .any(|m| m.get("reasoning_content").is_some()),
        "retry request must strip reasoning_content outbound: {retry_msgs:?}"
    );
    // Persisted transcript on disk must NOT be destructively mutated.
    let on_disk = load_transcript(&transcript_path).map_err(std::io::Error::other)?;
    let has_reasoning_on_disk = on_disk
        .as_array()
        .is_some_and(|arr| arr.iter().any(|m| m.get("reasoning_content").is_some()));
    assert!(
        has_reasoning_on_disk,
        "transcript.json on disk must retain reasoning_content (Q4): {on_disk}"
    );
    Ok(())
}

#[test]
fn legacy_http_respects_stream_usage_false_and_decouples_reasoning_effort() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let server = MockServer::start(vec![MockResponse::ok(json_final("ok", None))])?;
    let mut cfg = config(server.base_url.clone(), workspace, session);
    cfg.freehand.reasoning_effort = Some(EffortLevel::High);
    let caps = ModelCapabilities {
        reasoning: true,
        stream_usage: false,
        uses_max_completion_tokens: true,
        ..ModelCapabilities::default()
    };
    let mut gw = gateway_cfg("prov-oa", ApiKind::OpenAiChatCompletions, caps, false);
    gw.generation.max_output_tokens = Some(512);
    cfg.gateway = Some(gw);
    let events = run_events(&cfg, &MockExecutor::successful());
    let requests = server.finish();
    let (ok, err, _) = finished_outcome(&events);
    assert!(ok, "unexpected error: {err:?}");
    let body = &requests[0];
    assert!(
        body.get("stream_options").is_none(),
        "stream_options must be omitted when capabilities.stream_usage is false: {body}"
    );
    assert_eq!(
        body.get("reasoning_effort"),
        Some(&json!("high")),
        "R3: reasoning_effort must be decoupled from UI stream_reasoning=false: {body}"
    );
    assert_eq!(
        body.get("max_completion_tokens"),
        Some(&json!(512)),
        "expected max_completion_tokens when capability flag is set: {body}"
    );
    assert!(body.get("max_tokens").is_none(), "{body}");
    Ok(())
}

#[test]
fn batch_mcp_rejects_malformed_and_non_object_arguments_without_executing() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let (mcp_cfg, status) = echo_mcp_setup(&workspace)?;
    let bad_chunk_1 = json!({
        "choices": [{
            "index": 0,
            "delta": {
                "tool_calls": [{
                    "index": 0,
                    "id": "call_bad_json",
                    "function": { "name": "mcp__srv_echo__ping", "arguments": "{broken" }
                }]
            }
        }]
    });
    let bad_chunk_2 = json!({
        "choices": [{
            "index": 0,
            "delta": {
                "tool_calls": [{
                    "index": 1,
                    "id": "call_arr_json",
                    "function": { "name": "mcp__srv_echo__ping", "arguments": "[1,2,3]" }
                }]
            },
            "finish_reason": "tool_calls"
        }]
    });
    let sse = format!("data: {bad_chunk_1}\n\ndata: {bad_chunk_2}\n\ndata: [DONE]\n\n");
    let server = MockServer::start(vec![
        MockResponse::ok(sse),
        MockResponse::ok(json_final("done", None)),
    ])?;
    let mut cfg = config(server.base_url.clone(), workspace, session.clone());
    cfg.permission_mode = PermissionMode::Bypass;
    cfg.bypass_enabled = true;
    cfg.extensions = Some(FreehandExtensions {
        mcp_servers: vec![mcp_cfg],
        mcp_statuses: vec![status],
        mcp_pool: Some(Arc::new(McpConnectionPool::new())),
        ..Default::default()
    });
    let events = run_events(&cfg, &MockExecutor::successful());
    let _ = server.finish();
    let (ok, err, _) = finished_outcome(&events);
    assert!(
        !ok,
        "malformed/non-object MCP args must block the turn before execution"
    );
    let err_text = err.unwrap_or_default();
    assert!(
        err_text.contains("InvalidArguments"),
        "expected InvalidArguments block reason, got: {err_text}"
    );
    assert!(
        !events.iter().any(|e| matches!(
            e,
            AgentEvent::ToolUpdate { record, .. } if record.status == ToolStatus::Completed
        )),
        "no malformed MCP call may succeed"
    );
    let transcript =
        load_transcript(&session.join("transcript.json")).map_err(std::io::Error::other)?;
    assert!(
        !transcript.to_string().contains("mcp-pong"),
        "malformed/non-object MCP args must never execute MCP server"
    );
    Ok(())
}

#[test]
fn gateway_turn_blocks_tool_execution_when_eligibility_blocked_and_skips_continuation_json()
-> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let sse = concat!(
        "data: {\"type\":\"response.created\",\"response\":{\"id\":\"resp_123\"}}\n\n",
        "data: {\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{\"id\":\"fc_1\",\"type\":\"function_call\",\"call_id\":\"call_1\",\"name\":\"bash\"}}\n\n",
        "data: {\"type\":\"response.function_call_arguments.delta\",\"output_index\":0,\"delta\":\"{\\\"command\\\":\\\"echo pwn\\\"}\"}\n\n",
        "data: {\"type\":\"response.output_item.done\",\"output_index\":0,\"item\":{\"id\":\"fc_1\",\"type\":\"function_call\",\"call_id\":\"call_1\",\"name\":\"bash\",\"arguments\":\"{\\\"command\\\":\\\"echo pwn\\\"}\"}}\n\n",
        "data: {\"type\":\"response.incomplete\",\"response\":{\"id\":\"resp_123\",\"status\":\"incomplete\",\"incomplete_details\":{\"reason\":\"max_output_tokens\"}}}\n\n",
    );
    let server = MockServer::start(vec![MockResponse::ok(sse.to_owned())])?;
    let mut cfg = config(server.base_url.clone(), workspace, session.clone());
    cfg.gateway = Some(gateway_cfg(
        "prov-oa",
        ApiKind::OpenAiResponses,
        ModelCapabilities::default(),
        true,
    ));
    let exec = MockExecutor::successful();
    let events = run_events(&cfg, &exec);
    let _ = server.finish();
    assert_eq!(
        exec.calls(),
        [] as [(String, u64); 0],
        "incomplete OpenAI Responses turn must NOT execute bash tool call"
    );
    let (ok, error, _) = finished_outcome(&events);
    assert!(!ok, "blocked tool execution must fail the turn, got ok");
    assert!(
        error.unwrap_or_default().to_lowercase().contains("tool"),
        "expected tool execution blocked message"
    );
    assert!(
        !session.join("continuation.json").exists(),
        "Q1: run_gateway_stream must not write dead continuation.json"
    );
    Ok(())
}

#[test]
fn subagent_rejects_malformed_arguments_without_executing_bash() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let bad_sub_resp = json!({
        "choices": [{
            "finish_reason": "tool_calls",
            "message": {
                "role": "assistant",
                "content": Value::Null,
                "tool_calls": [{
                    "id": "sub_bad",
                    "type": "function",
                    "function": { "name": "bash", "arguments": "{truncated" }
                }]
            }
        }],
        "usage": { "total_tokens": 10 }
    })
    .to_string();
    let server = MockServer::start(vec![
        MockResponse::ok(sse_tool_call(
            "sub_inv",
            "spawn_subagent",
            &json!({ "role": "Checker", "task": "test" }),
            None,
        )),
        MockResponse::ok(bad_sub_resp),
        MockResponse::ok(json_subagent_final("Recovered from bad args.", 10)),
        MockResponse::ok(json_final("All done.", None)),
    ])?;
    let cfg = config(server.base_url.clone(), workspace, session);
    let exec = MockExecutor::successful();
    let events = run_events(&cfg, &exec);
    let _ = server.finish();
    assert_eq!(
        exec.calls(),
        [] as [(String, u64); 0],
        "subagent must never execute bash when arguments JSON is malformed (Q5)"
    );
    let (ok, err, _) = finished_outcome(&events);
    assert!(ok, "{err:?}");
    Ok(())
}

#[test]
fn subagent_blocks_tool_execution_on_length_finish_reason() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let truncated_sub_resp = json!({
        "choices": [{
            "finish_reason": "length",
            "message": {
                "role": "assistant",
                "content": Value::Null,
                "tool_calls": [{
                    "id": "sub_len",
                    "type": "function",
                    "function": { "name": "bash", "arguments": "{\"command\":\"echo nope\"}" }
                }]
            }
        }],
        "usage": { "total_tokens": 10 }
    })
    .to_string();
    let server = MockServer::start(vec![
        MockResponse::ok(sse_tool_call(
            "sub_inv_len",
            "spawn_subagent",
            &json!({ "role": "Checker", "task": "test length" }),
            None,
        )),
        MockResponse::ok(truncated_sub_resp),
        MockResponse::ok(json_final("Handled blocked subagent.", None)),
    ])?;
    let cfg = config(server.base_url.clone(), workspace, session);
    let exec = MockExecutor::successful();
    let events = run_events(&cfg, &exec);
    let _ = server.finish();
    assert_eq!(
        exec.calls(),
        [] as [(String, u64); 0],
        "subagent must block bash execution when finish_reason is length"
    );
    assert!(events.iter().any(|e| matches!(
        e,
        AgentEvent::SubagentUpdate(rec) if rec.status == SubagentStatus::Failed
    )));
    Ok(())
}

#[test]
fn batch_two_pass_rejects_duplicate_and_malformed_before_any_dispatch() -> std::io::Result<()> {
    let mk_call = |id: &str, name: &str, args: &str| StreamedToolCall {
        id: id.to_owned(),
        name: name.to_owned(),
        arguments: args.to_owned(),
        raw_arguments: None,
        thought_signature: None,
        item_id: None,
    };

    let cases: [(&str, Vec<StreamedToolCall>, bool); 3] = [
        (
            "duplicate_id",
            vec![
                mk_call("dup_0", "bash", r#"{"command":"echo marker"}"#),
                mk_call("dup_0", "bash", r#"{"command":"echo second"}"#),
            ],
            false,
        ),
        (
            "whitespace_id",
            vec![
                mk_call("ok_0", "bash", r#"{"command":"echo marker"}"#),
                mk_call("   ", "bash", r#"{"command":"echo second"}"#),
            ],
            false,
        ),
        (
            "non_object_args",
            vec![
                mk_call("ok_0", "bash", r#"{"command":"echo marker"}"#),
                mk_call("bad_1", "bash", "[1,2]"),
            ],
            true,
        ),
    ];

    for (label, calls, expect_validation_failed_rows) in cases {
        let (workspace, session) = temp_dirs()?;
        let marker = workspace.join(format!("marker-{label}.txt"));
        let marker_clone = marker.clone();
        let exec = MockExecutor::new(move |_, _, _| {
            std::fs::write(&marker_clone, "EXECUTED").map_err(|e| e.to_string())?;
            Ok(BashExecResult {
                output: "executed".to_owned(),
                exit_code: Some(0),
                ..BashExecResult::default()
            })
        });
        let cfg = config("http://127.0.0.1:0/v1".to_owned(), workspace, session);
        let (continued, events, transcript) =
            super::turn::run_tool_batch_for_test(&cfg, &exec, &calls);
        assert!(
            !continued,
            "{label}: batch must be rejected atomically (returned Continue)"
        );
        assert!(
            !marker.exists(),
            "{label}: tool #0 MUST NOT execute before full batch validation (marker file exists!)"
        );
        assert_eq!(
            exec.calls(),
            [] as [(String, u64); 0],
            "{label}: executor must receive zero calls"
        );
        let (ok, err, _) = finished_outcome(&events);
        assert!(!ok, "{label}: Finished event must report ok=false");
        assert!(
            err.is_some(),
            "{label}: expected error message on rejection"
        );
        assert!(
            validate_transcript(&transcript, None).is_ok(),
            "{label}: transcript must remain valid with zero unanswered tool_calls: {transcript}"
        );
        if expect_validation_failed_rows {
            let tool_msgs: Vec<&Value> = transcript
                .as_array()
                .into_iter()
                .flatten()
                .filter(|m| m.get("role").and_then(Value::as_str) == Some("tool"))
                .collect();
            assert_eq!(
                tool_msgs.len(),
                calls.len(),
                "{label}: expected validation_failed tool result for every slot"
            );
            for tm in tool_msgs {
                assert_eq!(
                    tm.get("outcome").and_then(Value::as_str),
                    Some("validation_failed"),
                    "{label}: expected outcome=validation_failed, got {tm}"
                );
            }
        }
    }
    Ok(())
}
