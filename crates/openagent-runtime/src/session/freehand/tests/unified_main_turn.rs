//! Behavioral tests for Task 4.8.1: Unified main-agent turn execution (`ExecutionMode::Unified`),
//! `AgentEvent::Refusal`, edge-triggered `StateChange`, and checkpoints V1-V5.

use super::super::artifacts::READ_ARTIFACT_LIVE_ENABLED;
use super::*;
use crate::gateway::handle::{
    ExecutionMode, GatewayRuntimeConfig, GatewayRuntimeHandle, GatewayRuntimeLimits,
    PolicyEpochHandle,
};
use crate::gateway::transport::GatewayExecutionConfig;
use openagent_protocol::messages::{ApiKind, ContentBlock};
use openagent_protocol::{ModelCapabilities, ProviderId};

fn unified_handle() -> Result<GatewayRuntimeHandle, String> {
    GatewayRuntimeHandle::start(GatewayRuntimeConfig {
        limits: GatewayRuntimeLimits::default(),
        execution_mode: ExecutionMode::Unified,
    })
    .map_err(|e| format!("failed to start GatewayRuntimeHandle: {e}"))
}

fn unified_config(
    base_url: String,
    workspace: PathBuf,
    session: PathBuf,
    handle: GatewayRuntimeHandle,
    api_kind: ApiKind,
    streaming: bool,
) -> FreehandTurnConfig {
    let mut cfg = config(base_url, workspace, session);
    cfg.execution_mode = ExecutionMode::Unified;
    cfg.gateway_handle = Some(handle);
    cfg.api_key = Some("sk-unified-test".to_owned());
    cfg.auth_mode = match api_kind {
        ApiKind::AnthropicMessages => AuthHeaderMode::ApiKeyHeader,
        ApiKind::GeminiGenerateContent => AuthHeaderMode::GoogleApiKeyHeader,
        _ => AuthHeaderMode::Bearer,
    };
    cfg.gateway = Some(GatewayExecutionConfig {
        provider_id: ProviderId::new("prov-unified"),
        connection_id: Some("conn-unified-1".to_owned()),
        api_kind,
        capabilities: ModelCapabilities {
            streaming,
            stream_usage: true,
            ..ModelCapabilities::default()
        },
        stream_reasoning: true,
        ..Default::default()
    });
    cfg
}

fn assert_edge_triggered_states(events: &[AgentEvent]) {
    let states: Vec<AgentExecutionState> = events
        .iter()
        .filter_map(|e| match e {
            AgentEvent::StateChange(s) => Some(*s),
            _ => None,
        })
        .collect();
    assert!(!states.is_empty(), "expected at least one StateChange");
    for pair in states.windows(2) {
        assert_ne!(
            pair[0], pair[1],
            "StateChange must be edge-triggered; repeated {:?}",
            pair[0]
        );
    }
}

fn run_with_hooks(
    cfg: &FreehandTurnConfig,
    executor: &dyn BashExecutor,
    cancel: &CancelHandle,
    on_event: impl FnMut(&AgentEvent, &std::sync::mpsc::Sender<PermissionResponse>) + Send,
) -> Vec<AgentEvent> {
    let (tx, rx) = std::sync::mpsc::channel();
    let (perm_tx, perm_rx) = std::sync::mpsc::channel();
    let mut events = Vec::new();
    let mut on_event = on_event;
    std::thread::scope(|scope| {
        let h = scope.spawn(move || {
            run_freehand_turn(cfg, executor, &tx, &perm_rx, cancel);
        });
        while let Ok(event) = rx.recv_timeout(Duration::from_secs(15)) {
            on_event(&event, &perm_tx);
            let done = matches!(event, AgentEvent::Finished { .. });
            events.push(event);
            if done {
                break;
            }
        }
        drop(perm_tx);
        let _ = h.join();
    });
    events
}

fn setup_unified(
    handle: GatewayRuntimeHandle,
    api_kind: ApiKind,
    streaming: bool,
    responses: Vec<MockResponse>,
) -> Result<(MockServer, PathBuf, FreehandTurnConfig), String> {
    let (ws, ses) = temp_dirs().map_err(|e| e.to_string())?;
    let tx_path = ses.join("transcript.json");
    let srv = MockServer::start(responses).map_err(|e| e.to_string())?;
    let cfg = unified_config(srv.base_url.clone(), ws, ses, handle, api_kind, streaming);
    Ok((srv, tx_path, cfg))
}

fn anthropic_bash_sse(id: &str, cmd: &str) -> String {
    format!(
        "event: message_start\ndata: {{\"type\":\"message_start\",\"message\":{{\"usage\":{{\"input_tokens\":6,\"output_tokens\":0}}}}}}\n\n\
         event: content_block_start\ndata: {{\"type\":\"content_block_start\",\"index\":0,\"content_block\":{{\"type\":\"tool_use\",\"id\":\"{id}\",\"name\":\"bash\",\"input\":{{}}}}}}\n\n\
         event: content_block_delta\ndata: {{\"type\":\"content_block_delta\",\"index\":0,\"delta\":{{\"type\":\"input_json_delta\",\"partial_json\":\"{{\\\"command\\\":\\\"{cmd}\\\"}}\"}}}}\n\n\
         event: content_block_stop\ndata: {{\"type\":\"content_block_stop\",\"index\":0}}\n\n\
         event: message_delta\ndata: {{\"type\":\"message_delta\",\"delta\":{{\"stop_reason\":\"tool_use\"}},\"usage\":{{\"output_tokens\":4}}}}\n\n\
         event: message_stop\ndata: {{\"type\":\"message_stop\"}}\n\n"
    )
}

#[test]
fn unified_main_turn_v1_plain_streaming_and_non_streaming_without_tools() -> Result<(), String> {
    assert_eq!(ExecutionMode::default(), ExecutionMode::Unified);
    let handle = unified_handle()?;

    // 1. Streaming plain turn (multi-chunk delta verifies edge-triggered Streaming state).
    {
        let sse = concat!(
            "data: {\"choices\":[{\"index\":0,\"delta\":{\"reasoning_content\":\"think\"}}]}\n\n",
            "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Hello \"}}]}\n\n",
            "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"unified!\"}}]}\n\n",
            "data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
            "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":12,\"completion_tokens\":4}}\n\n",
            "data: [DONE]\n\n"
        );
        let (srv, tx_path, cfg) = setup_unified(
            handle.clone(),
            ApiKind::OpenAiChatCompletions,
            true,
            vec![MockResponse::ok(sse)],
        )?;
        let events = run_events(&cfg, &MockExecutor::successful());
        let reqs = srv.finish();
        assert_eq!(reqs.len(), 1);
        assert_eq!(reqs[0].get("stream").and_then(Value::as_bool), Some(true));
        assert_edge_triggered_states(&events);
        let (ok, err, tokens) = finished_outcome(&events);
        assert!(ok, "streaming V1 failed: {err:?}");
        assert_eq!(tokens, 16);
        let tr = load_transcript(&tx_path)?;
        assert!(tr.to_string().contains("Hello unified!"));
    }

    // 2. Non-streaming plain turn via `complete_with_partial`.
    {
        let body = json!({
            "choices": [{
                "index": 0,
                "finish_reason": "stop",
                "message": { "role": "assistant", "content": "Non-streaming reply." }
            }],
            "usage": { "prompt_tokens": 10, "completion_tokens": 5 }
        })
        .to_string();
        let (srv, tx_path, cfg) = setup_unified(
            handle,
            ApiKind::OpenAiChatCompletions,
            false,
            vec![MockResponse::ok(body)],
        )?;
        let events = run_events(&cfg, &MockExecutor::successful());
        let reqs = srv.finish();
        assert_eq!(reqs.len(), 1);
        assert_eq!(reqs[0].get("stream").and_then(Value::as_bool), Some(false));
        assert_edge_triggered_states(&events);
        let (ok, err, tokens) = finished_outcome(&events);
        assert!(ok, "non-streaming V1 failed: {err:?}");
        assert_eq!(tokens, 15);
        let tr = load_transcript(&tx_path)?;
        assert!(tr.to_string().contains("Non-streaming reply."));
    }
    Ok(())
}

#[test]
fn unified_main_turn_v2_single_harmless_tool_t0_through_t5() -> Result<(), String> {
    let handle = unified_handle()?;
    let db =
        SqliteWriterHandle::from_store(SqliteStore::open_in_memory().map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    let (srv, tx_path, mut cfg) = setup_unified(
        handle,
        ApiKind::OpenAiChatCompletions,
        true,
        vec![
            MockResponse::ok(sse_bash_call(
                "call_v2_1",
                "echo harmless",
                None,
                Some(json!({"prompt_tokens": 20, "completion_tokens": 5})),
            )),
            MockResponse::ok(json_final(
                "Done.",
                Some(json!({"prompt_tokens": 30, "completion_tokens": 4})),
            )),
        ],
    )?;
    cfg.run_id = Some("run_v2_t0_t5".to_owned());
    cfg.sqlite_store = Some(db.clone());
    let exec = MockExecutor::successful();
    let events = run_events(&cfg, &exec);
    let reqs = srv.finish();
    assert_eq!(reqs.len(), 2);
    assert_eq!(exec.calls().len(), 1);
    let (ok, err, _) = finished_outcome(&events);
    assert!(ok, "V2 failed: {err:?}");

    let tr = load_transcript(&tx_path)?;
    let tool_msg = tr
        .as_array()
        .and_then(|arr| {
            arr.iter()
                .find(|m| m.get("tool_call_id").and_then(Value::as_str) == Some("call_v2_1"))
        })
        .ok_or_else(|| "missing committed tool message".to_owned())?;
    assert_eq!(
        tool_msg.get("outcome").and_then(Value::as_str),
        Some("confirmed")
    );
    assert_eq!(
        tool_msg.get("run_id").and_then(Value::as_str),
        Some("run_v2_t0_t5")
    );
    assert_eq!(
        tool_msg.get("agent_scope").and_then(Value::as_str),
        Some("main")
    );
    let attempts = db
        .exec(|conn| conn.attempts_for_run("run_v2_t0_t5"))
        .map_err(|e| e.to_string())?;
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0].state, AttemptState::Confirmed);
    Ok(())
}

#[test]
fn unified_main_turn_v3_multi_tool_approval_deny_and_revoke() -> Result<(), String> {
    let handle = unified_handle()?;

    // 1. Multi-tool batch in Ask mode: allow #1, deny #2.
    let sse_multi = format!(
        "data: {}\n\ndata: [DONE]\n\n",
        json!({
            "choices": [{
                "index": 0,
                "delta": {
                    "tool_calls": [
                        { "index": 0, "id": "call_allow", "function": { "name": "bash", "arguments": "{\"command\":\"touch a.txt\"}" } },
                        { "index": 1, "id": "call_deny", "function": { "name": "bash", "arguments": "{\"command\":\"rm -rf tmp\"}" } }
                    ]
                },
                "finish_reason": "tool_calls"
            }]
        })
    );
    let (srv1, tx_path1, mut cfg1) = setup_unified(
        handle.clone(),
        ApiKind::OpenAiChatCompletions,
        true,
        vec![
            MockResponse::ok(sse_multi),
            MockResponse::ok(json_final("Batch handled.", None)),
        ],
    )?;
    cfg1.permission_mode = PermissionMode::Ask;
    cfg1.bypass_enabled = false;
    let exec1 = MockExecutor::successful();
    let events1 = run_events_with_decisions(
        &cfg1,
        &exec1,
        vec![
            (PermissionDecision::AllowOnce, true),
            (PermissionDecision::Deny, true),
        ],
    );
    let _ = srv1.finish();
    let (ok1, err1, _) = finished_outcome(&events1);
    assert!(ok1, "V3 multi-tool allow+deny failed: {err1:?}");
    assert_eq!(exec1.calls().len(), 1);
    assert_eq!(exec1.calls()[0].0, "touch a.txt");
    let tr1 = load_transcript(&tx_path1)?;
    let dumped1 = tr1.to_string();
    assert!(dumped1.contains("\"outcome\":\"confirmed\""));
    assert!(dumped1.contains("\"outcome\":\"denied\""));

    // 2. Policy revocation during pending approval.
    let (srv2, tx_path2, mut cfg2) = setup_unified(
        handle,
        ApiKind::OpenAiChatCompletions,
        true,
        vec![MockResponse::ok(sse_bash_call(
            "call_revoke",
            "rm -rf /tmp/never",
            None,
            None,
        ))],
    )?;
    let epoch = PolicyEpochHandle::new(PolicyGeneration::initial());
    cfg2.permission_mode = PermissionMode::Ask;
    cfg2.bypass_enabled = false;
    cfg2.pinned_policy_generation = Some(PolicyGeneration::initial());
    cfg2.policy_epoch = Some(epoch.clone());
    let exec2 = MockExecutor::successful();
    let cancel2 = CancelHandle::new();
    let events2 = run_with_hooks(&cfg2, &exec2, &cancel2, move |ev, perm_tx| {
        if let AgentEvent::PermissionNeeded { request } = ev {
            let _ = epoch.bump_and_cancel_all();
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
    assert!(exec2.calls().is_empty(), "revoked tool must not execute");
    let (ok2, err2, _) = finished_outcome(&events2);
    assert!(!ok2);
    assert!(
        err2.unwrap_or_default().contains("Policy changed"),
        "expected policy revocation error"
    );
    let tr2 = load_transcript(&tx_path2)?;
    assert!(tr2.to_string().contains("\"outcome\":\"revoked\""));
    Ok(())
}

#[test]
fn unified_main_turn_v4_cancel_pre_dispatch_mid_stream_and_mid_tool() -> Result<(), String> {
    let handle = unified_handle()?;

    // (a) Pre-dispatch cancel: zero HTTP calls.
    let (ws_a, ses_a) = temp_dirs().map_err(|e| e.to_string())?;
    let srv_a = MockServer::start(vec![MockResponse::ok(json_final("never", None))])
        .map_err(|e| e.to_string())?;
    let cfg_a = unified_config(
        srv_a.base_url.clone(),
        ws_a,
        ses_a,
        handle.clone(),
        ApiKind::OpenAiChatCompletions,
        true,
    );
    let cancel_a = CancelHandle::new();
    cancel_a.cancel();
    let events_a = run_with_hooks(&cfg_a, &MockExecutor::successful(), &cancel_a, |_, _| {});
    let reqs_a = srv_a.finish();
    assert_eq!(reqs_a.len(), 0, "pre-dispatch cancel must send 0 requests");
    let (ok_a, err_a, _) = finished_outcome(&events_a);
    assert!(!ok_a);
    assert_eq!(err_a.as_deref(), Some("Generation stopped by user."));

    // (b) Mid-stream cancel: cancel on first Token delta.
    let (ws_b, ses_b) = temp_dirs().map_err(|e| e.to_string())?;
    let chunk1 =
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"chunk-1 \"}}]}\n\n".to_owned();
    let chunk2 =
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"chunk-2\"}}]}\n\n".to_owned();
    let (url_b, srv_h_b) =
        paced_sse_server(vec![chunk1, chunk2], Duration::from_millis(80), None, None)
            .map_err(|e| e.to_string())?;
    let cfg_b = unified_config(
        url_b,
        ws_b,
        ses_b,
        handle.clone(),
        ApiKind::OpenAiChatCompletions,
        true,
    );
    let cancel_b = CancelHandle::new();
    let cancel_b_hook = cancel_b.clone();
    let events_b = run_with_hooks(
        &cfg_b,
        &MockExecutor::successful(),
        &cancel_b,
        move |ev, _| {
            if matches!(ev, AgentEvent::Token { .. }) {
                cancel_b_hook.cancel();
            }
        },
    );
    let _ = srv_h_b.join();
    let (ok_b, err_b, _) = finished_outcome(&events_b);
    assert!(!ok_b);
    assert_eq!(err_b.as_deref(), Some("Generation stopped by user."));

    // (c) Mid-tool cancel: T4 commits outcome_unknown and T5 records OutcomeUnknown.
    let (ws_c, ses_c) = temp_dirs().map_err(|e| e.to_string())?;
    let tx_path_c = ses_c.join("transcript.json");
    let db_c =
        SqliteWriterHandle::from_store(SqliteStore::open_in_memory().map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    let srv_c = MockServer::start(vec![MockResponse::ok(sse_bash_call(
        "call_mid_tool",
        "sleep 10",
        None,
        None,
    ))])
    .map_err(|e| e.to_string())?;
    let mut cfg_c = unified_config(
        srv_c.base_url.clone(),
        ws_c,
        ses_c,
        handle,
        ApiKind::OpenAiChatCompletions,
        true,
    );
    cfg_c.run_id = Some("run_v4_mid_tool".to_owned());
    cfg_c.sqlite_store = Some(db_c.clone());
    let cancel_c = CancelHandle::new();
    let cancel_c_exec = cancel_c.clone();
    let exec_c = MockExecutor::new(move |_, _, flag| {
        cancel_c_exec.cancel();
        while !flag.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(BashExecResult {
            output: "partial".to_owned(),
            cancelled: true,
            ..BashExecResult::default()
        })
    });
    let events_c = run_with_hooks(&cfg_c, &exec_c, &cancel_c, |_, _| {});
    let _ = srv_c.finish();
    let (ok_c, _, _) = finished_outcome(&events_c);
    assert!(!ok_c);
    let tr_c = load_transcript(&tx_path_c)?;
    assert!(tr_c.to_string().contains("\"outcome\":\"outcome_unknown\""));
    let attempts_c = db_c
        .exec(|conn| conn.attempts_for_run("run_v4_mid_tool"))
        .map_err(|e| e.to_string())?;
    assert_eq!(attempts_c.len(), 1);
    assert_eq!(attempts_c[0].state, AttemptState::OutcomeUnknown);
    Ok(())
}

#[test]
fn unified_main_turn_v5_multi_turn_canonical_replay_proactive_compaction_and_read_artifact()
-> Result<(), String> {
    const {
        assert!(READ_ARTIFACT_LIVE_ENABLED);
    }
    let handle = unified_handle()?;
    let (ws, ses) = temp_dirs().map_err(|e| e.to_string())?;
    let data_dir = ses.join("data");
    std::fs::create_dir_all(&data_dir).map_err(|e| e.to_string())?;
    let tx_path = ses.join("transcript.json");

    let mut cfg = unified_config(
        "http://127.0.0.1:1/v1".to_owned(),
        ws.clone(),
        ses.clone(),
        handle,
        ApiKind::OpenAiChatCompletions,
        true,
    );
    cfg.data_dir = Some(data_dir.clone());
    cfg.context_window_limit = 8_000;
    let session_secret = "unregistered-v5-session-key-88776655";
    cfg.api_key = Some(session_secret.to_owned());

    let mut big_output = String::from("HEAD_V5_MARKER\n");
    big_output.push_str(&"a".repeat(20 * 1024));
    big_output.push_str("\nMIDDLE_V5_MARKER_94127 ");
    big_output.push_str(session_secret);
    big_output.push('\n');
    big_output.push_str(&"b".repeat(20 * 1024));
    big_output.push_str("\nTAIL_V5_MARKER\n");
    assert!(big_output.len() > 40 * 1024);

    let big_output_clone = big_output.clone();
    let executor = MockExecutor::new(move |_, _, _| {
        Ok(BashExecResult {
            output: big_output_clone.clone(),
            exit_code: Some(0),
            ..BashExecResult::default()
        })
    });

    // Seed long prior multi-turn history so proactive compaction triggers on projection
    // without mutating durable transcript.json on disk.
    let padding = "history ".repeat(400);
    let mut initial = Vec::new();
    for i in 0..8 {
        initial.push(json!({ "role": "user", "content": format!("turn {i} {padding}") }));
        initial.push(json!({
            "role": "assistant",
            "content": format!("reply {i}"),
            "canonical_blocks": [{ "type": "text", "text": format!("reply {i}") }]
        }));
    }
    initial.push(json!({ "role": "user", "content": "Run bash and inspect middle marker." }));
    cfg.initial_transcript = Some(initial);

    let mid_offset = u64::try_from(
        big_output
            .find("MIDDLE_V5_MARKER_94127")
            .ok_or_else(|| "missing middle marker".to_owned())?,
    )
    .map_err(|e| e.to_string())?;

    // Dynamic local HTTP responder so Turn 2 extracts the LIVE artifact_id produced by bash.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    let addr = listener.local_addr().map_err(|e| e.to_string())?;
    let captured_reqs: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(Vec::new()));
    let captured_thread = Arc::clone(&captured_reqs);
    let srv_handle = std::thread::spawn(move || -> Result<(), String> {
        use std::io::{BufRead as _, BufReader, Read as _, Write as _};
        for turn in 0..3_usize {
            let (mut stream, _) = listener.accept().map_err(|e| e.to_string())?;
            let cloned = stream.try_clone().map_err(|e| e.to_string())?;
            let mut reader = BufReader::new(cloned);
            let mut content_length = 0_usize;
            let mut line = String::new();
            loop {
                line.clear();
                let n = reader.read_line(&mut line).map_err(|e| e.to_string())?;
                if n == 0 || line == "\r\n" || line == "\n" {
                    break;
                }
                if let Some(val) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    content_length = val.trim().parse().unwrap_or(0);
                }
            }
            let mut body_bytes = vec![0_u8; content_length];
            if content_length > 0 {
                reader
                    .read_exact(&mut body_bytes)
                    .map_err(|e| e.to_string())?;
            }
            let parsed: Value = serde_json::from_slice(&body_bytes).unwrap_or(Value::Null);
            let resp_body = match turn {
                0 => sse_bash_call("call_bash_v5", "echo big", None, None),
                1 => {
                    let dump = parsed.to_string();
                    let marker = "artifact_id=";
                    let start = dump
                        .find(marker)
                        .ok_or_else(|| "turn 2 missing artifact_id in tool output".to_owned())?
                        + marker.len();
                    let art_id: String = dump[start..].chars().take(64).collect();
                    let read_args = json!({
                        "artifact_id": art_id,
                        "offset": mid_offset.saturating_sub(32),
                        "max_bytes": 256
                    });
                    sse_tool_call("call_art_v5", "read_artifact", &read_args, None)
                }
                _ => json_final("Artifact summarized safely.", None),
            };
            if let Ok(mut guard) = captured_thread.lock() {
                guard.push(parsed);
            }
            let content_type = if resp_body.trim_start().starts_with('{') {
                "application/json"
            } else {
                "text/event-stream"
            };
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
                resp_body.len()
            )
            .map_err(|e| e.to_string())?;
            stream.flush().map_err(|e| e.to_string())?;
        }
        Ok(())
    });
    cfg.base_url = format!("http://{addr}/v1");

    let events = run_events(&cfg, &executor);
    srv_handle
        .join()
        .map_err(|_| "mock server panicked".to_owned())??;
    let reqs = captured_reqs
        .lock()
        .map_err(|_| "req lock poisoned".to_owned())?
        .clone();
    let (ok, err, _) = finished_outcome(&events);
    assert!(ok, "V5 failed: {err:?}");
    assert_eq!(reqs.len(), 3);

    // Outbound Turn 1 request must be proactively compacted (< original 17 messages),
    // while durable transcript.json preserves all 17 historical messages + new turn!
    let turn1_msgs = reqs[0]
        .get("messages")
        .and_then(Value::as_array)
        .ok_or_else(|| "missing outbound messages".to_owned())?;
    assert!(
        turn1_msgs.len() < 17,
        "expected proactive compaction on outbound projection, got {} msgs",
        turn1_msgs.len()
    );
    let disk_tr = load_transcript(&tx_path)?;
    let disk_msgs = disk_tr
        .as_array()
        .ok_or_else(|| "transcript must be array".to_owned())?;
    assert!(
        disk_msgs.len() >= 19,
        "durable transcript.json must NOT be mutated by proactive compaction (got {})",
        disk_msgs.len()
    );
    assert!(
        disk_tr.to_string().contains("turn 0"),
        "oldest turn must remain intact on disk"
    );

    // Verify Turn 2 HTTP request body advertises `read_artifact`.
    let turn2_tools = reqs[1]
        .get("tools")
        .and_then(Value::as_array)
        .ok_or_else(|| "turn 2 missing tools array".to_owned())?;
    assert!(
        turn2_tools.iter().any(|t| {
            t.pointer("/function/name").and_then(Value::as_str) == Some("read_artifact")
        }),
        "turn 2 must advertise read_artifact in tools"
    );

    // Verify durable transcript tool message for bash has bounded excerpt, artifact_id,
    // original_bytes, truncated=true, zero raw secret, and zero data_dir path.
    let bash_msg = disk_msgs
        .iter()
        .find(|m| m.get("tool_call_id").and_then(Value::as_str) == Some("call_bash_v5"))
        .ok_or_else(|| "missing bash tool message in transcript".to_owned())?;
    let art_id = bash_msg
        .get("artifact_id")
        .and_then(Value::as_str)
        .ok_or_else(|| "bash tool message missing artifact_id".to_owned())?;
    assert_eq!(
        bash_msg.get("truncated").and_then(Value::as_bool),
        Some(true)
    );
    assert!(
        bash_msg
            .get("original_bytes")
            .and_then(Value::as_u64)
            .is_some_and(|n| n > 40 * 1024)
    );
    let bash_content = bash_msg
        .get("content")
        .and_then(Value::as_str)
        .ok_or_else(|| "bash tool message missing content".to_owned())?;
    assert!(bash_content.contains("HEAD_V5_MARKER"));
    assert!(bash_content.contains("TAIL_V5_MARKER"));
    assert!(!bash_content.contains("MIDDLE_V5_MARKER_94127"));
    assert!(!bash_content.contains(session_secret));
    assert!(!bash_content.contains(&data_dir.to_string_lossy().into_owned()));

    // Verify artifact blob exists on disk and contains zero raw secret.
    let blob_path = data_dir.join("artifacts").join(&art_id[..2]).join(art_id);
    assert!(
        blob_path.exists(),
        "artifact blob must exist at {blob_path:?}"
    );
    let blob_text = std::fs::read_to_string(&blob_path).map_err(|e| e.to_string())?;
    assert!(blob_text.contains("MIDDLE_V5_MARKER_94127"));
    assert!(!blob_text.contains(session_secret));

    // Turn 3 outbound request carries bounded, redacted middle marker from read_artifact.
    let turn3_dump = reqs[2].to_string();
    assert!(turn3_dump.contains("MIDDLE_V5_MARKER_94127"));
    assert!(!turn3_dump.contains(session_secret));
    assert!(!turn3_dump.contains(&data_dir.to_string_lossy().into_owned()));
    Ok(())
}

#[test]
fn unified_main_turn_executes_streaming_tool_loop_all_four_apikinds() -> Result<(), String> {
    let handle = unified_handle()?;

    let cases = [
        (
            ApiKind::OpenAiChatCompletions,
            sse_bash_call("c_chat", "echo chat", None, None),
            json_final("chat ok", None),
        ),
        (
            ApiKind::OpenAiResponses,
            concat!(
                "data: {\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{\"type\":\"function_call\",\"id\":\"fc_resp\",\"call_id\":\"c_resp\",\"name\":\"bash\",\"arguments\":\"\"}}\n\n",
                "data: {\"type\":\"response.function_call_arguments.delta\",\"output_index\":0,\"delta\":\"{\\\"command\\\":\\\"echo resp\\\"}\"}\n\n",
                "data: {\"type\":\"response.output_item.done\",\"output_index\":0,\"item\":{\"type\":\"function_call\",\"id\":\"fc_resp\",\"call_id\":\"c_resp\",\"name\":\"bash\",\"arguments\":\"{\\\"command\\\":\\\"echo resp\\\"}\"}}\n\n",
                "data: {\"type\":\"response.completed\",\"response\":{\"id\":\"resp_1\",\"status\":\"completed\",\"usage\":{\"input_tokens\":5,\"output_tokens\":3}}}\n\n"
            )
            .to_owned(),
            concat!(
                "data: {\"type\":\"response.output_text.delta\",\"delta\":\"resp ok\"}\n\n",
                "data: {\"type\":\"response.completed\",\"response\":{\"id\":\"resp_2\",\"status\":\"completed\",\"usage\":{\"input_tokens\":7,\"output_tokens\":2}}}\n\n"
            )
            .to_owned(),
        ),
        (
            ApiKind::AnthropicMessages,
            anthropic_bash_sse("c_anth", "echo anth"),
            concat!(
                "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":9,\"output_tokens\":0}}}\n\n",
                "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
                "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"anth ok\"}}\n\n",
                "event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
                "event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":2}}\n\n",
                "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n"
            )
            .to_owned(),
        ),
        (
            ApiKind::GeminiGenerateContent,
            "data: {\"candidates\":[{\"content\":{\"parts\":[{\"functionCall\":{\"id\":\"c_gem\",\"name\":\"bash\",\"args\":{\"command\":\"echo gem\"}}}]},\"finishReason\":\"STOP\"}]}\n\n".to_owned(),
            "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"gem ok\"}]},\"finishReason\":\"STOP\"}]}\n\n".to_owned(),
        ),
    ];

    for (api_kind, turn1_sse, turn2_sse) in cases {
        let (srv, tx_path, cfg) = setup_unified(
            handle.clone(),
            api_kind,
            true,
            vec![MockResponse::ok(turn1_sse), MockResponse::ok(turn2_sse)],
        )?;
        let exec = MockExecutor::successful();
        let events = run_events(&cfg, &exec);
        let _ = srv.finish();
        let (ok, err, _) = finished_outcome(&events);
        assert!(ok, "{api_kind:?} failed: {err:?}");
        assert_eq!(exec.calls().len(), 1, "{api_kind:?} must execute 1 tool");
        let tr = load_transcript(&tx_path)?;
        assert!(tr.to_string().contains("\"canonical_blocks\""));
    }
    Ok(())
}

#[test]
fn unified_main_turn_emits_refusal_event_and_blocks_tools() -> Result<(), String> {
    let handle = unified_handle()?;
    let sse = concat!(
        "data: {\"type\":\"response.refusal.delta\",\"output_index\":0,\"content_index\":0,\"delta\":\"Refused: policy violation\"}\n\n",
        "data: {\"type\":\"response.output_item.added\",\"output_index\":1,\"item\":{\"type\":\"function_call\",\"id\":\"fc_blk\",\"call_id\":\"c_blk\",\"name\":\"bash\",\"arguments\":\"\"}}\n\n",
        "data: {\"type\":\"response.function_call_arguments.delta\",\"output_index\":1,\"delta\":\"{\\\"command\\\":\\\"echo pwn\\\"}\"}\n\n",
        "data: {\"type\":\"response.completed\",\"response\":{\"id\":\"resp_ref\",\"status\":\"completed\"}}\n\n"
    );
    let (srv, tx_path, cfg) = setup_unified(
        handle,
        ApiKind::OpenAiResponses,
        true,
        vec![MockResponse::ok(sse)],
    )?;
    let exec = MockExecutor::successful();
    let events = run_events(&cfg, &exec);
    let _ = srv.finish();

    assert!(exec.calls().is_empty(), "refusal must block all tool calls");
    let refusal_text: String = events
        .iter()
        .filter_map(|e| match e {
            AgentEvent::Refusal { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert!(
        refusal_text.contains("Refused: policy violation"),
        "expected AgentEvent::Refusal, got {events:?}"
    );
    let (ok, err, _) = finished_outcome(&events);
    assert!(!ok);
    assert!(
        err.unwrap_or_default()
            .contains("Refused: policy violation")
    );

    let tr = load_transcript(&tx_path)?;
    let msgs = tr
        .as_array()
        .ok_or_else(|| "transcript must be array".to_owned())?;
    let asst = msgs
        .iter()
        .find(|m| m.get("role").and_then(Value::as_str) == Some("assistant"))
        .ok_or_else(|| "missing assistant refusal message".to_owned())?;
    assert!(
        asst.get("tool_calls").is_none(),
        "refusal must not persist executable tool_calls"
    );
    let cbs = asst
        .get("canonical_blocks")
        .and_then(Value::as_array)
        .ok_or_else(|| "missing canonical_blocks on refusal".to_owned())?;
    let has_refusal = cbs.iter().any(|b| {
        serde_json::from_value::<ContentBlock>(b.clone())
            .is_ok_and(|cb| matches!(cb, ContentBlock::Refusal(_)))
    });
    assert!(has_refusal, "expected canonical RefusalBlock in {cbs:?}");
    Ok(())
}

#[test]
fn unified_main_turn_persists_partial_output_on_mid_stream_cancel() -> Result<(), String> {
    let handle = unified_handle()?;
    let (ws, ses) = temp_dirs().map_err(|e| e.to_string())?;
    let tx_path = ses.join("transcript.json");
    let p1 = concat!(
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Partial answer \"}}]}\n\n",
        "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":14,\"completion_tokens\":3}}\n\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"c_part\",\"function\":{\"name\":\"bash\",\"arguments\":\"{\\\"command\\\":\\\"echo\"}}]}}]}\n\n"
    )
    .to_owned();
    let p2 = "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"never\"}}]}\n\n".to_owned();
    let (url, srv_h) = paced_sse_server(vec![p1, p2], Duration::from_millis(80), None, None)
        .map_err(|e| e.to_string())?;
    let cfg = unified_config(url, ws, ses, handle, ApiKind::OpenAiChatCompletions, true);
    let cancel = CancelHandle::new();
    let cancel_hook = cancel.clone();
    let exec = MockExecutor::successful();
    let events = run_with_hooks(&cfg, &exec, &cancel, move |ev, _| {
        if matches!(ev, AgentEvent::Token { .. }) {
            cancel_hook.cancel();
        }
    });
    let _ = srv_h.join();

    assert!(
        exec.calls().is_empty(),
        "partial tool call must never execute"
    );
    let (ok, _, _) = finished_outcome(&events);
    assert!(!ok);
    let usage = finished_run_usage(&events);
    assert!(
        usage.total_tokens() >= 17,
        "observed partial usage must be kept: {usage:?}"
    );
    let tr = load_transcript(&tx_path)?;
    validate_transcript(&tr, None)?;
    assert!(tr.to_string().contains("Partial answer "));
    assert!(
        !tr.to_string().contains("\"tool_calls\""),
        "incomplete partial tool call must not dangle in transcript"
    );
    Ok(())
}

#[test]
fn unified_main_turn_never_switches_to_legacy_mid_run() -> Result<(), String> {
    // Handle says Legacy, config snapshots Unified -> must stay Unified for all turns
    // (including Anthropic wire format, which legacy HTTP path cannot speak, and HTTP 400 fail-closed).
    let legacy_labeled_handle = GatewayRuntimeHandle::start(GatewayRuntimeConfig {
        limits: GatewayRuntimeLimits::default(),
        execution_mode: ExecutionMode::Legacy,
    })
    .map_err(|e| format!("handle start failed: {e}"))?;
    let t1 = anthropic_bash_sse("c_anth_1", "echo stay-unified");
    let (srv, _, cfg) = setup_unified(
        legacy_labeled_handle,
        ApiKind::AnthropicMessages,
        true,
        vec![
            MockResponse::ok(t1),
            MockResponse::status(400, "{\"error\":{\"message\":\"bad request\"}}"),
        ],
    )?;
    let exec = MockExecutor::successful();
    let events = run_events(&cfg, &exec);
    let reqs = srv.finish();
    assert_eq!(
        reqs.len(),
        2,
        "must not fall back to legacy after turn-2 failure"
    );
    assert_eq!(exec.calls().len(), 1);
    let (ok, err, _) = finished_outcome(&events);
    assert!(!ok);
    assert!(err.unwrap_or_default().contains("400"));
    Ok(())
}

#[test]
fn unified_main_turn_missing_handle_fails_closed() -> Result<(), String> {
    let (ws, ses) = temp_dirs().map_err(|e| e.to_string())?;
    let srv = MockServer::start(vec![MockResponse::ok(json_final("should not reach", None))])
        .map_err(|e| e.to_string())?;
    let mut cfg = config(srv.base_url.clone(), ws, ses);
    cfg.execution_mode = ExecutionMode::Unified;
    cfg.gateway_handle = None;
    let events = run_events(&cfg, &MockExecutor::successful());
    let reqs = srv.finish();
    assert_eq!(
        reqs.len(),
        0,
        "missing GatewayRuntimeHandle must fail closed without falling back to Legacy HTTP"
    );
    let (ok, err, _) = finished_outcome(&events);
    assert!(!ok);
    let msg = err.unwrap_or_default();
    assert!(
        msg.contains("GatewayRuntimeHandle") || msg.to_lowercase().contains("handle"),
        "expected explicit missing-handle error, got: {msg}"
    );
    Ok(())
}
