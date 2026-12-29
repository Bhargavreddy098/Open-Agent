//! Unified 4-ApiKind multi-turn tool loop and approval / P5 linearization tests.

use super::support::{
    MockBashExecutor, MockHttpServer, MockResponse, TempDirGuard, finished_outcome,
    load_transcript_messages, ok_executor, run_events, run_with_hooks, unified_config,
    unified_handle,
};
use openagent_protocol::messages::ApiKind;
use openagent_protocol::policy::PolicyGeneration;
use openagent_protocol::{PermissionDecision, PermissionMode, PermissionResponse, ToolStatus};
use openagent_runtime::gateway::handle::{ExecutionMode, PolicyEpochHandle};
use openagent_runtime::{AgentEvent, BashExecResult};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

fn apikind_turn_pair(api_kind: ApiKind) -> (MockResponse, MockResponse) {
    match api_kind {
        ApiKind::OpenAiChatCompletions => (
            MockResponse::ok_sse(format!(
                "data: {}\n\ndata: [DONE]\n\n",
                json!({
                    "choices": [{
                        "index": 0,
                        "delta": {
                            "tool_calls": [{
                                "index": 0,
                                "id": "tc_chat_1",
                                "function": { "name": "bash", "arguments": "{\"command\":\"echo chat_ok\"}" }
                            }]
                        },
                        "finish_reason": "tool_calls"
                    }]
                })
            )),
            MockResponse::ok_sse(format!(
                "data: {}\n\ndata: [DONE]\n\n",
                json!({
                    "choices": [{
                        "index": 0,
                        "delta": { "content": "chat done" },
                        "finish_reason": "stop"
                    }],
                    "usage": { "prompt_tokens": 12, "completion_tokens": 4 }
                })
            )),
        ),
        ApiKind::OpenAiResponses => (
            MockResponse::ok_sse(format!(
                "event: response.created\ndata: {}\n\n\
                 event: response.output_item.added\ndata: {}\n\n\
                 event: response.function_call_arguments.delta\ndata: {}\n\n\
                 event: response.function_call_arguments.done\ndata: {}\n\n\
                 event: response.completed\ndata: {}\n\n",
                json!({ "type": "response.created", "response": { "id": "resp_1" } }),
                json!({
                    "type": "response.output_item.added",
                    "output_index": 0,
                    "item": { "type": "function_call", "id": "fc_1", "call_id": "tc_resp_1", "name": "bash" }
                }),
                json!({ "type": "response.function_call_arguments.delta", "output_index": 0, "delta": "{\"command\":\"echo resp_ok\"}" }),
                json!({ "type": "response.function_call_arguments.done", "output_index": 0, "arguments": "{\"command\":\"echo resp_ok\"}" }),
                json!({ "type": "response.completed", "response": { "id": "resp_1", "usage": { "input_tokens": 14, "output_tokens": 5 } } })
            )),
            MockResponse::ok_sse(format!(
                "event: response.created\ndata: {}\n\n\
                 event: response.output_text.delta\ndata: {}\n\n\
                 event: response.completed\ndata: {}\n\n",
                json!({ "type": "response.created", "response": { "id": "resp_2" } }),
                json!({ "type": "response.output_text.delta", "output_index": 0, "content_index": 0, "delta": "responses done" }),
                json!({ "type": "response.completed", "response": { "id": "resp_2", "usage": { "input_tokens": 16, "output_tokens": 4 } } })
            )),
        ),
        ApiKind::AnthropicMessages => (
            MockResponse::ok_sse(concat!(
                "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_a1\",\"usage\":{\"input_tokens\":10,\"output_tokens\":0}}}\n\n",
                "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"tool_use\",\"id\":\"tc_anth_1\",\"name\":\"bash\",\"input\":{}}}\n\n",
                "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"command\\\":\\\"echo anth_ok\\\"}\"}}\n\n",
                "event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
                "event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"tool_use\"},\"usage\":{\"output_tokens\":6}}\n\n",
                "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n"
            )),
            MockResponse::ok_sse(concat!(
                "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_a2\",\"usage\":{\"input_tokens\":15,\"output_tokens\":0}}}\n\n",
                "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
                "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"anthropic done\"}}\n\n",
                "event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
                "event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":3}}\n\n",
                "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n"
            )),
        ),
        ApiKind::GeminiGenerateContent => (
            MockResponse::ok_sse(
                "data: {\"candidates\":[{\"index\":0,\"content\":{\"parts\":[{\"functionCall\":{\"id\":\"tc_gem_1\",\"name\":\"bash\",\"args\":{\"command\":\"echo gem_ok\"}},\"thoughtSignature\":\"sig_gem_1\"}]},\"finishReason\":\"STOP\"}]}\n\n",
            ),
            MockResponse::ok_sse(
                "data: {\"candidates\":[{\"index\":0,\"content\":{\"parts\":[{\"text\":\"gemini done\"}]},\"finishReason\":\"STOP\"}],\"usageMetadata\":{\"promptTokenCount\":18,\"candidatesTokenCount\":5}}\n\n",
            ),
        ),
    }
}

#[test]
fn b1_all_four_apikinds_unified_multi_turn_tool_loop() -> Result<(), String> {
    assert_eq!(ExecutionMode::default(), ExecutionMode::Unified);
    let handle = unified_handle()?;

    for api_kind in [
        ApiKind::OpenAiChatCompletions,
        ApiKind::OpenAiResponses,
        ApiKind::AnthropicMessages,
        ApiKind::GeminiGenerateContent,
    ] {
        let dir = TempDirGuard::new("four-apikinds")?;
        let (ws, ses) = dir.workspace_and_session()?;
        let (turn1, turn2) = apikind_turn_pair(api_kind);
        let srv = MockHttpServer::start(vec![turn1, turn2])?;
        let cfg = unified_config(
            srv.base_url.clone(),
            ws,
            ses.clone(),
            Some(handle.clone()),
            api_kind,
            true,
        );
        let ran = Arc::new(Mutex::new(Vec::new()));
        let ran_bg = Arc::clone(&ran);
        let exec = MockBashExecutor(move |cmd: &str, _cancel: &std::sync::atomic::AtomicBool| {
            if let Ok(mut list) = ran_bg.lock() {
                list.push(cmd.to_owned());
            }
            Ok(BashExecResult {
                output: format!("executed:{cmd}"),
                exit_code: Some(0),
                ..BashExecResult::default()
            })
        });
        let events = run_events(&cfg, &exec);
        let reqs = srv.finish();
        let (ok, err, _) = finished_outcome(&events)?;
        assert!(ok, "{api_kind:?} failed: {err:?}");
        assert_eq!(reqs.len(), 2, "{api_kind:?} must complete 2 turns");
        let cmds = ran.lock().map_err(|_| "poisoned ran".to_owned())?;
        assert_eq!(cmds.len(), 1, "{api_kind:?} must run bash once");
        assert!(
            reqs[1].to_string().contains("executed:"),
            "{api_kind:?} turn 2 must replay tool output"
        );
        let tx = load_transcript_messages(&ses.join("transcript.json"))?;
        let dumped = Value::Array(tx).to_string();
        assert!(dumped.contains("\"outcome\":\"confirmed\""));
        assert!(dumped.contains("\"canonical_blocks\""));
    }

    assert!(handle.shutdown(std::time::Duration::from_secs(5)));
    Ok(())
}

#[test]
fn b1_approval_deny_revoke_none_args_digest_and_p5_linearization() -> Result<(), String> {
    let handle = unified_handle()?;

    let dir1 = TempDirGuard::new("approval-none-deny")?;
    let (ws1, ses1) = dir1.workspace_and_session()?;
    let sse_two_tools = format!(
        "data: {}\n\ndata: [DONE]\n\n",
        json!({
            "choices": [{
                "index": 0,
                "delta": {
                    "tool_calls": [
                        { "index": 0, "id": "tc_none_digest", "function": { "name": "bash", "arguments": "{\"command\":\"echo never_1\"}" } },
                        { "index": 1, "id": "tc_explicit_deny", "function": { "name": "bash", "arguments": "{\"command\":\"echo never_2\"}" } }
                    ]
                },
                "finish_reason": "tool_calls"
            }]
        })
    );
    let srv1 = MockHttpServer::start(vec![
        MockResponse::ok_sse(sse_two_tools),
        MockResponse::ok_sse(format!(
            "data: {}\n\ndata: [DONE]\n\n",
            json!({
                "choices": [{ "index": 0, "delta": { "content": "both blocked" }, "finish_reason": "stop" }]
            })
        )),
    ])?;
    let mut cfg1 = unified_config(
        srv1.base_url.clone(),
        ws1,
        ses1,
        Some(handle.clone()),
        ApiKind::OpenAiChatCompletions,
        true,
    );
    cfg1.permission_mode = PermissionMode::Ask;
    cfg1.bypass_enabled = false;
    let exec_count = Arc::new(AtomicUsize::new(0));
    let exec_count_bg = Arc::clone(&exec_count);
    let exec1 = MockBashExecutor(move |_cmd: &str, _cancel: &std::sync::atomic::AtomicBool| {
        exec_count_bg.fetch_add(1, Ordering::SeqCst);
        Ok(BashExecResult::default())
    });
    let idx = AtomicUsize::new(0);
    let events1 = run_with_hooks(
        &cfg1,
        &exec1,
        &handle.new_cancel_handle(),
        move |ev, perm_tx| {
            if let AgentEvent::PermissionNeeded { request } = ev {
                let n = idx.fetch_add(1, Ordering::SeqCst);
                let mut resp = PermissionResponse::user_confirmed(
                    if n == 0 {
                        PermissionDecision::AllowOnce
                    } else {
                        PermissionDecision::Deny
                    },
                    request.policy_generation,
                )
                .with_identity(request);
                if n == 0 {
                    resp.args_digest = None;
                }
                let _ = perm_tx.send(resp);
            }
        },
    );
    let _ = srv1.finish();
    assert_eq!(
        exec_count.load(Ordering::SeqCst),
        0,
        "neither None args_digest nor Deny may execute bash"
    );
    let denied_updates = events1
        .iter()
        .filter(|e| {
            matches!(
                e,
                AgentEvent::ToolUpdate { record, .. } if record.status == ToolStatus::Denied
            )
        })
        .count();
    assert!(denied_updates >= 2, "expected >= 2 Denied tool updates");

    let dir2 = TempDirGuard::new("approval-p5-revoke")?;
    let (ws2, ses2) = dir2.workspace_and_session()?;
    let srv2 = MockHttpServer::start(vec![MockResponse::ok_sse(format!(
        "data: {}\n\ndata: [DONE]\n\n",
        json!({
            "choices": [{
                "index": 0,
                "delta": {
                    "tool_calls": [{
                        "index": 0,
                        "id": "tc_p5",
                        "function": { "name": "bash", "arguments": "{\"command\":\"echo revoked\"}" }
                    }]
                },
                "finish_reason": "tool_calls"
            }]
        })
    ))])?;
    let epoch = PolicyEpochHandle::new(PolicyGeneration::INITIAL);
    let mut cfg2 = unified_config(
        srv2.base_url.clone(),
        ws2,
        ses2.clone(),
        Some(handle.clone()),
        ApiKind::OpenAiChatCompletions,
        true,
    );
    cfg2.permission_mode = PermissionMode::Ask;
    cfg2.bypass_enabled = false;
    cfg2.pinned_policy_generation = Some(PolicyGeneration::INITIAL);
    cfg2.policy_epoch = Some(epoch.clone());

    let cancel2 = handle.new_cancel_handle();
    let events2 = run_with_hooks(&cfg2, &ok_executor(), &cancel2, move |ev, perm_tx| {
        if let AgentEvent::PermissionNeeded { request } = ev {
            let next = epoch.bump_and_cancel_all();
            assert_eq!(next, PolicyGeneration::INITIAL.next());
            let _ = perm_tx.send(
                PermissionResponse::user_confirmed(
                    PermissionDecision::AllowOnce,
                    request.policy_generation,
                )
                .with_identity(request),
            );
        }
    });
    let _ = srv2.finish();
    let (ok2, err2, _) = finished_outcome(&events2)?;
    assert!(!ok2);
    assert!(
        err2.as_deref()
            .is_some_and(|m| m.contains("Policy changed")),
        "expected Policy changed error, got {err2:?}"
    );
    let tx2 = load_transcript_messages(&ses2.join("transcript.json"))?;
    assert!(
        Value::Array(tx2)
            .to_string()
            .contains("\"outcome\":\"revoked\"")
    );

    assert!(handle.shutdown(std::time::Duration::from_secs(5)));
    Ok(())
}
