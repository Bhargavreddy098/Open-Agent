//! Parallel subagent `agent_scope` uniqueness and CAS pre-dispatch retry tests.

use super::support::{
    MockBashExecutor, MockHttpServer, MockResponse, TempDirGuard, finished_outcome, run_events,
    unified_config, unified_handle,
};
use openagent_protocol::SubagentStatus;
use openagent_protocol::messages::ApiKind;
use openagent_runtime::db::{
    AttemptExecutionKey, AttemptState, RetryClass, SqliteError, SqliteStore, SqliteWriterHandle,
};
use openagent_runtime::{AgentEvent, BashExecResult};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Barrier};

#[test]
fn b1_agent_scope_parallel_subagent_unique_and_cas_retry() -> Result<(), String> {
    let dir = TempDirGuard::new("agent-scope-cas")?;
    let (ws, ses) = dir.workspace_and_session()?;
    let db_path = dir.path.join("authority.sqlite");
    let writer = SqliteWriterHandle::from_store(
        SqliteStore::open(&db_path).map_err(|e| format!("open db: {e}"))?,
    )
    .map_err(|e| format!("start writer: {e}"))?;

    let handle = unified_handle()?;
    let srv = MockHttpServer::start_with_handler(|body, _seq| {
        let is_stream = body.get("stream").and_then(Value::as_bool).unwrap_or(false);
        let s = body.to_string();
        let has_tool_result = body
            .get("messages")
            .and_then(Value::as_array)
            .is_some_and(|msgs| {
                msgs.iter()
                    .any(|m| m.get("role").and_then(Value::as_str) == Some("tool"))
            });
        if is_stream {
            if s.contains("sub_a") && has_tool_result {
                MockResponse::ok_sse(format!(
                    "data: {}\n\ndata: [DONE]\n\n",
                    json!({
                        "choices": [{ "index": 0, "delta": { "content": "parallel parent done" }, "finish_reason": "stop" }]
                    })
                ))
            } else if has_tool_result {
                MockResponse::ok_sse(format!(
                    "data: {}\n\ndata: [DONE]\n\n",
                    json!({
                        "choices": [{
                            "index": 0,
                            "delta": {
                                "tool_calls": [
                                    { "index": 0, "id": "sub_a", "function": { "name": "spawn_subagent", "arguments": "{\"role\":\"SubA\",\"task\":\"run A\",\"mode\":\"read_only\"}" } },
                                    { "index": 1, "id": "sub_b", "function": { "name": "spawn_subagent", "arguments": "{\"role\":\"SubB\",\"task\":\"run B\",\"mode\":\"read_only\"}" } }
                                ]
                            },
                            "finish_reason": "tool_calls"
                        }]
                    })
                ))
            } else {
                MockResponse::ok_sse(format!(
                    "data: {}\n\ndata: [DONE]\n\n",
                    json!({
                        "choices": [{
                            "index": 0,
                            "delta": {
                                "tool_calls": [
                                    { "index": 0, "id": "main_init", "function": { "name": "bash", "arguments": "{\"command\":\"echo init_lease\"}" } }
                                ]
                            },
                            "finish_reason": "tool_calls"
                        }]
                    })
                ))
            }
        } else if has_tool_result {
            MockResponse::ok_json(
                json!({
                    "choices": [{ "index": 0, "finish_reason": "stop", "message": { "role": "assistant", "content": "sub done" } }],
                    "usage": { "prompt_tokens": 5, "completion_tokens": 3 }
                })
                .to_string(),
            )
        } else {
            let cmd = if s.contains("run A") {
                "cmd_a"
            } else {
                "cmd_b"
            };
            MockResponse::ok_json(
                json!({
                    "choices": [{
                        "index": 0,
                        "finish_reason": "tool_calls",
                        "message": {
                            "role": "assistant",
                            "content": Value::Null,
                            "tool_calls": [{
                                "id": format!("tc_{cmd}"),
                                "type": "function",
                                "function": { "name": "bash", "arguments": format!("{{\"command\":\"{cmd}\"}}") }
                            }]
                        }
                    }],
                    "usage": { "prompt_tokens": 5, "completion_tokens": 4 }
                })
                .to_string(),
            )
        }
    })?;

    let mut cfg = unified_config(
        srv.base_url.clone(),
        ws,
        ses,
        Some(handle.clone()),
        ApiKind::OpenAiChatCompletions,
        true,
    );
    cfg.run_id = Some("run_b1_scope".to_owned());
    cfg.sqlite_store = Some(writer.clone());

    let gate = Arc::new((std::sync::Mutex::new(0usize), std::sync::Condvar::new()));
    let gate_exec = Arc::clone(&gate);
    let exec = MockBashExecutor(move |cmd: &str, _cancel: &AtomicBool| {
        if cmd != "echo init_lease" {
            let (lock, cv) = &*gate_exec;
            if let Ok(mut arrived) = lock.lock() {
                *arrived += 1;
                if *arrived >= 2 {
                    cv.notify_all();
                } else {
                    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
                    while *arrived < 2 {
                        let rem = deadline.saturating_duration_since(std::time::Instant::now());
                        if rem.is_zero() {
                            return Err("parallel bash rendezvous timed out".to_owned());
                        }
                        let Ok((g, _)) = cv.wait_timeout(arrived, rem) else {
                            return Err("rendezvous poisoned".to_owned());
                        };
                        arrived = g;
                    }
                }
            }
        }
        Ok(BashExecResult {
            output: format!("ok:{cmd}"),
            exit_code: Some(0),
            ..BashExecResult::default()
        })
    });
    let events = run_events(&cfg, &exec);
    let _ = srv.finish();
    let (ok, err, _) = finished_outcome(&events)?;
    assert!(ok, "parallel subagent run failed: {err:?}");
    let completed_subs: Vec<String> = events
        .iter()
        .filter_map(|e| match e {
            AgentEvent::SubagentUpdate(rec) if rec.status == SubagentStatus::Completed => {
                Some(rec.id.as_str().to_owned())
            }
            _ => None,
        })
        .collect();
    assert_eq!(completed_subs.len(), 2);
    assert_ne!(completed_subs[0], completed_subs[1]);

    let attempts = writer
        .exec(|db| db.attempts_for_run("run_b1_scope"))
        .map_err(|e| format!("query attempts: {e}"))?;
    let scopes: BTreeSet<String> = attempts.iter().map(|a| a.agent_scope.clone()).collect();
    assert!(scopes.contains("main"), "missing main scope: {scopes:?}");
    for sid in &completed_subs {
        assert!(
            scopes.contains(sid),
            "missing child scope {sid}: {scopes:?}"
        );
    }
    assert!(
        attempts.iter().all(|a| a.state == AttemptState::Confirmed),
        "expected all Confirmed attempts, got: {attempts:?}; events={events:?}"
    );
    drop(cfg);
    drop(writer);
    assert!(handle.shutdown(std::time::Duration::from_secs(5)));

    let cas_db_path = dir.path.join("cas.sqlite");
    drop(SqliteStore::open(&cas_db_path).map_err(|e| format!("init cas db: {e}"))?);
    let mut db_a = SqliteStore::open(&cas_db_path).map_err(|e| e.to_string())?;
    let mut db_b = SqliteStore::open(&cas_db_path).map_err(|e| e.to_string())?;
    let cas_key = AttemptExecutionKey {
        run_id: "run_cas".to_owned(),
        agent_scope: "main".to_owned(),
        logical_turn_id: 1,
        tool_call_id: "tc_cas_1".to_owned(),
    };
    let race_barrier = Arc::new(Barrier::new(2));
    let b_a = Arc::clone(&race_barrier);
    let k_a = cas_key.clone();
    let h_a = std::thread::spawn(move || {
        b_a.wait();
        db_a.claim_fresh_attempt(
            &k_a,
            "att_cas_a",
            "worker_a",
            "bash",
            RetryClass::NonIdempotent,
            None,
            1_000,
        )
    });
    let b_b = Arc::clone(&race_barrier);
    let k_b = cas_key.clone();
    let h_b = std::thread::spawn(move || {
        b_b.wait();
        db_b.claim_fresh_attempt(
            &k_b,
            "att_cas_b",
            "worker_b",
            "bash",
            RetryClass::NonIdempotent,
            None,
            1_000,
        )
    });
    let r0 = h_a.join().map_err(|_| "cas thread 0 panicked".to_owned())?;
    let r1 = h_b.join().map_err(|_| "cas thread 1 panicked".to_owned())?;
    let (winner, loser_err) = match (r0, r1) {
        (Ok(w), Err(e)) | (Err(e), Ok(w)) => (w, e),
        other => return Err(format!("expected 1 winner + 1 loser, got {other:?}")),
    };
    assert!(matches!(loser_err, SqliteError::AlreadyClaimed { .. }));

    let mut db = SqliteStore::open(&cas_db_path).map_err(|e| e.to_string())?;
    let winner_owner = winner
        .claim_owner
        .clone()
        .ok_or_else(|| "winner missing claim_owner".to_owned())?;
    assert!(matches!(
        db.claim_dispatch_owner(&winner.attempt_id, "wrong_owner", 1_001),
        Err(SqliteError::ClaimOwnershipLost { .. })
    ));
    let pre_failed = db
        .fail_pre_dispatch(&winner.attempt_id, &winner_owner, Some("pre_err"), 1_002)
        .map_err(|e| e.to_string())?;
    assert_eq!(pre_failed.state, AttemptState::FailedPreDispatch);
    let retried = db
        .retry_failed_pre_dispatch(
            &cas_key,
            &winner.attempt_id,
            "att_cas_retry_2",
            "worker_retry",
            "bash",
            RetryClass::NonIdempotent,
            None,
            1_003,
        )
        .map_err(|e| e.to_string())?;
    assert_eq!(retried.attempt_seq, 2);
    assert!(retried.is_latest);
    Ok(())
}
