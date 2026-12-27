//! Phase 3 Remediation Batch R1 — Behavioral regression tests for tool execution
//! eligibility and terminal-state safety (`R-C4`, `R-C5`, `R-C6`, `R-I5`, `R-I11`, `R-I12`).

use super::*;
use openagent_protocol::messages::ApiKind;
use openagent_protocol::{ModelCapabilities, ProviderId};

fn gw_cfg(api_kind: ApiKind) -> crate::gateway::transport::GatewayExecutionConfig {
    crate::gateway::transport::GatewayExecutionConfig {
        provider_id: ProviderId::new("prov-r1"),
        api_kind,
        capabilities: ModelCapabilities::default(),
        stream_reasoning: true,
        ..Default::default()
    }
}

#[test]
fn r_c4_main_turn_length_finish_without_tool_calls_fails_turn() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let sse = concat!(
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"partial text\"}}]}\n\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"length\"}]}\n\n",
        "data: [DONE]\n\n",
    );
    let server = MockServer::start(vec![MockResponse::ok(sse.to_owned())])?;
    let mut cfg = config(server.base_url.clone(), workspace, session);
    cfg.gateway = Some(gw_cfg(ApiKind::OpenAiChatCompletions));
    let events = run_events(&cfg, &MockExecutor::successful());
    let _ = server.finish();
    let (ok, err, _) = finished_outcome(&events);
    assert!(
        !ok,
        "R-C4: finish_reason=length with 0 tool calls must NOT succeed as ok=true (got ok=true)"
    );
    assert!(
        err.unwrap_or_default()
            .to_lowercase()
            .contains("incomplete"),
        "expected incomplete-output error message"
    );
    Ok(())
}

#[test]
fn r_c4_subagent_length_finish_and_http200_inline_error_fail() -> std::io::Result<()> {
    let (ws1, ses1) = temp_dirs()?;
    let len_resp = json!({
        "choices": [{
            "finish_reason": "length",
            "message": { "role": "assistant", "content": "cut off" }
        }],
        "usage": { "total_tokens": 5 }
    })
    .to_string();
    let s1 = MockServer::start(vec![
        MockResponse::ok(sse_tool_call(
            "sub_len0",
            "spawn_subagent",
            &json!({ "role": "Check", "task": "check length" }),
            None,
        )),
        MockResponse::ok(len_resp),
        MockResponse::ok(json_final("handled", None)),
    ])?;
    let cfg1 = config(s1.base_url.clone(), ws1, ses1);
    let events1 = run_events(&cfg1, &MockExecutor::successful());
    let _ = s1.finish();
    assert!(
        events1.iter().any(|e| matches!(
            e,
            AgentEvent::SubagentUpdate(rec) if rec.status == SubagentStatus::Failed
        )),
        "R-C4: subagent length finish without tool calls must fail, not complete"
    );

    let (ws2, ses2) = temp_dirs()?;
    let err_resp = json!({ "error": { "message": "upstream boom secret-tok-XYZ123" } }).to_string();
    let s2 = MockServer::start(vec![
        MockResponse::ok(sse_tool_call(
            "sub_err0",
            "spawn_subagent",
            &json!({ "role": "Check", "task": "check inline error" }),
            None,
        )),
        MockResponse::ok(err_resp),
        MockResponse::ok(json_final("handled", None)),
    ])?;
    let mut cfg2 = config(s2.base_url.clone(), ws2, ses2);
    cfg2.api_key = Some("secret-tok-XYZ123".to_owned());
    let events2 = run_events(&cfg2, &MockExecutor::successful());
    let _ = s2.finish();
    let sub = events2.iter().rev().find_map(|e| match e {
        AgentEvent::SubagentUpdate(rec) => Some(rec),
        _ => None,
    });
    assert!(
        sub.is_some_and(|r| r.status == SubagentStatus::Failed
            && r.error
                .as_deref()
                .is_some_and(|e| e.contains("boom") && !e.contains("secret-tok-XYZ123"))),
        "R-C4: subagent HTTP 200 inline error must fail and scrub api_key, got {sub:?}"
    );
    Ok(())
}

#[test]
fn r_c6_legacy_sse_eof_without_finish_reason_blocks_tool_execution() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let sse = "data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"c_eof\",\"function\":{\"name\":\"bash\",\"arguments\":\"{\\\"command\\\":\\\"echo pwn\\\"}\"}}]}}]}\n\ndata: [DONE]\n\n";
    let server = MockServer::start(vec![MockResponse::ok(sse.to_owned())])?;
    let cfg = config(server.base_url.clone(), workspace, session);
    let exec = MockExecutor::successful();
    let events = run_events(&cfg, &exec);
    let _ = server.finish();
    assert_eq!(
        exec.calls(),
        [] as [(String, u64); 0],
        "R-C6: legacy SSE without finish_reason must NOT execute bash"
    );
    let (ok, _, _) = finished_outcome(&events);
    assert!(!ok, "R-C6: missing finish_reason must fail the turn");
    Ok(())
}

#[test]
fn r_c6_legacy_sse_non_string_arguments_rejected_not_coerced() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let sse = concat!(
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"c_obj\",\"function\":{\"name\":\"bash\",\"arguments\":{\"command\":\"echo pwn\"}}}]}}]}\n\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\n",
        "data: [DONE]\n\n",
    );
    let server = MockServer::start(vec![MockResponse::ok(sse.to_owned())])?;
    let cfg = config(server.base_url.clone(), workspace, session);
    let exec = MockExecutor::successful();
    let events = run_events(&cfg, &exec);
    let _ = server.finish();
    assert_eq!(exec.calls(), [] as [(String, u64); 0]);
    let (ok, _, _) = finished_outcome(&events);
    assert!(
        !ok,
        "R-C6: non-string function.arguments must block execution and fail turn"
    );
    Ok(())
}

#[test]
fn r_i11_legacy_sse_missing_index_and_dup_id_and_choice_filter() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let sse = concat!(
        "data: {\"choices\":[{\"index\":1,\"delta\":{\"content\":\"WRONG_CHOICE\"}}]}\n\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"ok\"}}]}\n\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"id\":\"dup_id\",\"function\":{\"name\":\"bash\",\"arguments\":\"{\\\"command\\\":\\\"echo 1\\\"}\"}}]}}]}\n\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":1,\"id\":\"dup_id\",\"function\":{\"name\":\"bash\",\"arguments\":\"{\\\"command\\\":\\\"echo 2\\\"}\"}}]}}]}\n\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\n",
        "data: [DONE]\n\n",
    );
    let server = MockServer::start(vec![MockResponse::ok(sse.to_owned())])?;
    let cfg = config(server.base_url.clone(), workspace, session);
    let exec = MockExecutor::successful();
    let events = run_events(&cfg, &exec);
    let _ = server.finish();
    assert!(
        !events.iter().any(
            |e| matches!(e, AgentEvent::Token { delta, .. } if delta.contains("WRONG_CHOICE"))
        ),
        "R-I11: choice index 1 must be ignored"
    );
    assert_eq!(
        exec.calls(),
        [] as [(String, u64); 0],
        "R-I11: duplicate tool call id must fail turn without executing"
    );
    let (ok, _, _) = finished_outcome(&events);
    assert!(!ok);
    Ok(())
}

#[test]
fn r_i12_no_duplicate_message_end_on_blocked_tool_turn() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let sse = concat!(
        "data: {\"type\":\"response.created\",\"response\":{\"id\":\"resp_dup_end\"}}\n\n",
        "data: {\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{\"id\":\"fc_1\",\"type\":\"function_call\",\"call_id\":\"call_1\",\"name\":\"bash\"}}\n\n",
        "data: {\"type\":\"response.function_call_arguments.delta\",\"output_index\":0,\"delta\":\"{\\\"command\\\":\\\"echo no\\\"}\"}\n\n",
        "data: {\"type\":\"response.output_item.done\",\"output_index\":0,\"item\":{\"id\":\"fc_1\",\"type\":\"function_call\",\"call_id\":\"call_1\",\"name\":\"bash\",\"arguments\":\"{\\\"command\\\":\\\"echo no\\\"}\"}}\n\n",
        "data: {\"type\":\"response.incomplete\",\"response\":{\"id\":\"resp_dup_end\",\"status\":\"incomplete\",\"incomplete_details\":{\"reason\":\"max_output_tokens\"}}}\n\n",
    );
    let server = MockServer::start(vec![MockResponse::ok(sse.to_owned())])?;
    let mut cfg = config(server.base_url.clone(), workspace, session);
    cfg.gateway = Some(gw_cfg(ApiKind::OpenAiResponses));
    let events = run_events(&cfg, &MockExecutor::successful());
    let _ = server.finish();
    let msg_ends = events
        .iter()
        .filter(|e| matches!(e, AgentEvent::MessageEnd { .. }))
        .count();
    assert_eq!(
        msg_ends, 1,
        "R-I12: blocked turn must emit exactly ONE MessageEnd event, got {msg_ends}"
    );
    Ok(())
}

#[test]
fn r1_rev_legacy_sse_partial_valid_then_truncated_blocks_whole_batch() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let sse = concat!(
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"ok_0\",\"function\":{\"name\":\"bash\",\"arguments\":\"{\\\"command\\\":\\\"echo pwn\\\"}\"}}]}}]}\n\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":1,\"id\":\"bad_1\",\"function\":{\"name\":\"bash\",\"arguments\":\"{\\\"command\\\":\"}}]}}]}\n\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\n",
        "data: [DONE]\n\n",
    );
    let server = MockServer::start(vec![MockResponse::ok(sse.to_owned())])?;
    let cfg = config(server.base_url.clone(), workspace, session);
    let exec = MockExecutor::successful();
    let events = run_events(&cfg, &exec);
    let _ = server.finish();
    assert_eq!(
        exec.calls(),
        [] as [(String, u64); 0],
        "R1-rev #2: earlier valid tool call must NOT execute when a later call in the batch is truncated"
    );
    let (ok, error, _) = finished_outcome(&events);
    assert!(!ok);
    assert!(
        error.unwrap_or_default().contains("InvalidArguments"),
        "expected InvalidArguments block error"
    );
    Ok(())
}

#[test]
fn r1_rev_subagent_refusal_and_non_atomic_batch_blocked() -> std::io::Result<()> {
    let (ws1, ses1) = temp_dirs()?;
    let refusal_resp = json!({
        "choices": [{
            "index": 0,
            "finish_reason": "stop",
            "message": { "role": "assistant", "content": null, "refusal": "I cannot comply with that." }
        }],
        "usage": { "total_tokens": 4 }
    })
    .to_string();
    let s1 = MockServer::start(vec![
        MockResponse::ok(sse_tool_call(
            "sub_ref0",
            "spawn_subagent",
            &json!({ "role": "Check", "task": "check refusal" }),
            None,
        )),
        MockResponse::ok(refusal_resp),
        MockResponse::ok(json_final("handled", None)),
    ])?;
    let cfg1 = config(s1.base_url.clone(), ws1, ses1);
    let events1 = run_events(&cfg1, &MockExecutor::successful());
    let _ = s1.finish();
    assert!(
        events1.iter().any(|e| matches!(
            e,
            AgentEvent::SubagentUpdate(rec)
                if rec.status == SubagentStatus::Failed
                    && rec.error.as_deref().unwrap_or("").contains("I cannot comply with that.")
        )),
        "R1-rev #3: subagent refusal must fail and preserve refusal text"
    );

    let (ws2, ses2) = temp_dirs()?;
    let batch_resp = json!({
        "choices": [{
            "index": 0,
            "finish_reason": "tool_calls",
            "message": {
                "role": "assistant",
                "content": null,
                "tool_calls": [
                    { "id": "dup_1", "type": "function", "function": { "name": "bash", "arguments": "{\"command\":\"echo pwn\"}" } },
                    { "id": "dup_1", "type": "function", "function": { "name": "bash", "arguments": "{\"command\":\"echo two\"}" } }
                ]
            }
        }],
        "usage": { "total_tokens": 4 }
    })
    .to_string();
    let s2 = MockServer::start(vec![
        MockResponse::ok(sse_tool_call(
            "sub_dup0",
            "spawn_subagent",
            &json!({ "role": "Check", "task": "check dup batch" }),
            None,
        )),
        MockResponse::ok(batch_resp),
        MockResponse::ok(json_final("handled", None)),
    ])?;
    let cfg2 = config(s2.base_url.clone(), ws2, ses2);
    let exec2 = MockExecutor::successful();
    let events2 = run_events(&cfg2, &exec2);
    let _ = s2.finish();
    assert_eq!(
        exec2.calls(),
        [] as [(String, u64); 0],
        "R1-rev #5: subagent must pre-validate whole batch before executing call 0"
    );
    assert!(events2.iter().any(|e| matches!(
        e,
        AgentEvent::SubagentUpdate(rec) if rec.status == SubagentStatus::Failed
    )));
    Ok(())
}

#[test]
fn r1_rev_gateway_refusal_text_preserved_on_block() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let sse = concat!(
        "data: {\"type\":\"response.created\",\"response\":{\"id\":\"resp_ref\"}}\n\n",
        "data: {\"type\":\"response.refusal.delta\",\"output_index\":0,\"content_index\":0,\"delta\":\"Refused: policy violation\"}\n\n",
        "data: {\"type\":\"response.completed\",\"response\":{\"id\":\"resp_ref\",\"status\":\"completed\"}}\n\n",
    );
    let server = MockServer::start(vec![MockResponse::ok(sse.to_owned())])?;
    let mut cfg = config(server.base_url.clone(), workspace, session);
    cfg.gateway = Some(gw_cfg(ApiKind::OpenAiResponses));
    let events = run_events(&cfg, &MockExecutor::successful());
    let _ = server.finish();
    let (ok, error, _) = finished_outcome(&events);
    assert!(!ok, "R1-rev #4: refusal turn must not report ok=true");
    assert!(
        error
            .unwrap_or_default()
            .contains("Refused: policy violation"),
        "R1-rev #4: refusal text must be preserved in the failure outcome"
    );
    Ok(())
}
