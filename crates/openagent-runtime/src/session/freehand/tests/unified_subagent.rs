//! Behavioral tests for Task 4.9.1: Unified subagent execution via
//! `GatewayClient::complete_with_partial` + `RecoveryCoordinator`, immediate
//! `PolicyRevoked` abort, `wave.rs` panic/cancel/revocation handling, and billing hygiene.

use super::super::artifacts::{ArtifactScope, ArtifactStore};
use super::*;
use crate::gateway::handle::{ExecutionMode, GatewayRuntimeLimits, PolicyEpochHandle};
use openagent_protocol::HookId;
use openagent_protocol::messages::ApiKind;
use std::sync::Barrier;

#[test]
fn unified_subagent_v6_single_completes_across_all_four_apikinds_with_isolated_context()
-> Result<(), String> {
    assert_eq!(ExecutionMode::default(), ExecutionMode::Unified);
    let handle = unified_subagent_handle()?;
    for (api_kind, p1, s1, s2, p2) in v6_apikind_cases() {
        let (ws, ses) = temp_dirs().map_err(|e| e.to_string())?;
        let srv = MockServer::start(vec![
            MockResponse::ok(p1),
            MockResponse::ok(s1),
            MockResponse::ok(s2),
            MockResponse::ok(p2),
        ])
        .map_err(|e| e.to_string())?;
        let mut cfg = unified_subagent_cfg(
            srv.base_url.clone(),
            ws,
            ses.clone(),
            Some(handle.clone()),
            api_kind,
        );
        cfg.memory_context = Some("PARENT_SECRET_MEMORY_DO_NOT_LEAK".to_owned());
        cfg.workspace_instructions = Some("PARENT_WORKSPACE_INSTRUCTIONS_ONLY".to_owned());
        cfg.initial_transcript = Some(vec![
            json!({ "role": "user", "content": "PRIOR_PARENT_USER_TURN" }),
            json!({ "role": "assistant", "content": "PRIOR_PARENT_ASSISTANT_TURN" }),
        ]);
        cfg.extensions = Some(FreehandExtensions {
            hooks: vec![HookConfig {
                id: HookId::new("hook-sub-test"),
                name: "sub-test".to_owned(),
                trigger: HookTrigger::PreToolUse,
                matcher: String::new(),
                command: "echo should-not-run-in-subagent".to_owned(),
                enabled: true,
                plugin_id: None,
            }],
            ..Default::default()
        });
        let exec = MockExecutor::successful();
        let events = run_events(&cfg, &exec);
        let reqs = srv.finish();
        let (ok, err, _) = finished_outcome(&events);
        assert!(ok, "{api_kind:?} failed: {err:?}");
        assert_eq!(reqs.len(), 4, "{api_kind:?} expected 4 HTTP requests");
        assert_eq!(exec.calls().len(), 1, "{api_kind:?} expected 1 bash exec");
        assert!(
            !events
                .iter()
                .any(|e| matches!(e, AgentEvent::HookExecuted(_))),
            "{api_kind:?} subagent must be hook-free (D3)"
        );

        for sub_req in &reqs[1..=2] {
            let dumped = sub_req.to_string();
            assert!(!dumped.contains("PARENT_SECRET_MEMORY_DO_NOT_LEAK"));
            assert!(!dumped.contains("PARENT_WORKSPACE_INSTRUCTIONS_ONLY"));
            assert!(!dumped.contains("PRIOR_PARENT_USER_TURN"));
            assert!(!dumped.contains("spawn_subagent"));
            assert!(!dumped.contains("update_plan"));
            assert!(dumped.contains("bash"));
            if let Some(stream_flag) = sub_req.get("stream").and_then(Value::as_bool) {
                assert!(!stream_flag, "{api_kind:?} subagent must use complete");
            }
        }
        let sub_dirs: Vec<_> = std::fs::read_dir(ses.join("subagents"))
            .map_err(|e| e.to_string())?
            .filter_map(Result::ok)
            .collect();
        assert_eq!(sub_dirs.len(), 1);
        let child_tr = load_transcript(&sub_dirs[0].path().join("transcript.json"))?;
        assert!(child_tr.to_string().contains("\"canonical_blocks\""));
    }

    // Unified mode with gateway_handle = None must fail closed with 0 HTTP requests.
    let (ws, ses) = temp_dirs().map_err(|e| e.to_string())?;
    let srv = MockServer::start(vec![MockResponse::ok(json_subagent_final("nope", 5))])
        .map_err(|e| e.to_string())?;
    let cfg = unified_subagent_cfg(
        srv.base_url.clone(),
        ws,
        ses.clone(),
        None,
        ApiKind::OpenAiChatCompletions,
    );
    let (results, _, _) = run_wave_with_exec(
        &cfg,
        &MockExecutor::successful(),
        &CancelHandle::new(),
        &[sub_inv(
            0,
            "c_fc",
            "Auditor",
            "must fail closed",
            SubagentMode::ReadOnly,
        )],
        &ses,
        "run_missing_gw",
    )?;
    let reqs = srv.finish();
    assert!(!results[0].ok);
    assert_eq!(
        reqs.len(),
        0,
        "Unified mode without gateway_handle must fail closed"
    );
    Ok(())
}

#[test]
fn unified_subagent_v7_parallel_wave_shares_budget_ledger_and_isolates_artifacts()
-> Result<(), String> {
    let handle = unified_subagent_handle()?;
    let (ws, ses) = temp_dirs().map_err(|e| e.to_string())?;
    let data_dir = ses.join("data");
    std::fs::create_dir_all(&data_dir).map_err(|e| e.to_string())?;

    let store = ArtifactStore::open(&data_dir).map_err(|e| e.to_string())?;
    let main_scope = ArtifactScope::new(ws.to_string_lossy(), "sess-v7", "main");
    let main_art = store
        .put(
            &main_scope,
            "run-v7",
            b"MAIN_ONLY_ARTIFACT",
            "text/plain",
            false,
            &[],
        )
        .map_err(|e| e.to_string())?;

    let (base_url, stop, _reqs, srv_handle) = spawn_wave_mock_server(&["A", "B"], 20, 15, 25)?;

    let mut cfg = unified_subagent_cfg(
        base_url,
        ws.clone(),
        ses.clone(),
        Some(handle),
        ApiKind::OpenAiChatCompletions,
    );
    cfg.session_id = SessionId::new("sess-v7");
    cfg.run_id = Some("run-v7".to_owned());
    cfg.data_dir = Some(data_dir);
    cfg.freehand.max_session_tokens = 1500;

    let events = run_events(&cfg, &MockExecutor::successful());
    stop.store(true, Ordering::Relaxed);
    let _ = srv_handle.join();
    let (ok, err, total_tokens) = finished_outcome(&events);
    assert!(ok, "V7 failed: {err:?}");
    assert!(
        total_tokens <= 1500,
        "overspent max_session_tokens: {total_tokens}"
    );

    let sub_ids: Vec<String> = events
        .iter()
        .filter_map(|e| match e {
            AgentEvent::SubagentUpdate(rec) if rec.status == SubagentStatus::Completed => {
                Some(rec.id.as_str().to_owned())
            }
            _ => None,
        })
        .collect();
    assert_eq!(sub_ids.len(), 2);
    assert_ne!(sub_ids[0], sub_ids[1]);

    let read_only_defs = super::super::subagent::subagent_tool_definitions_for_mode(false);
    let write_defs = super::super::subagent::subagent_tool_definitions_for_mode(true);
    for defs in [&read_only_defs, &write_defs] {
        let names: Vec<&str> = defs
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|item| item.pointer("/function/name").and_then(Value::as_str))
            .collect();
        assert_eq!(names, vec!["bash"], "subagents must stay bash-only per D3");
    }

    let cancel_obs = CancelHandle::new().observer();
    for sid in &sub_ids {
        let child_scope = ArtifactScope::new(ws.to_string_lossy(), "sess-v7", sid.as_str());
        let Err(err) = store.read_text_range(
            &child_scope,
            &main_art.artifact_id,
            0,
            64,
            &cancel_obs,
            None,
            &[],
        ) else {
            return Err("child must not read main artifact".to_owned());
        };
        assert_eq!(err, super::super::artifacts::ArtifactError::AccessDenied);
        assert!(
            ses.join("subagents")
                .join(sid)
                .join("transcript.json")
                .exists()
        );
    }
    Ok(())
}

#[test]
fn unified_subagent_v8_child_cancel_mid_tool_panic_outcome_unknown_and_reconciliation()
-> Result<(), String> {
    let handle = unified_subagent_handle()?;
    let db = open_mem_db()?;
    let (ws, ses) = temp_dirs().map_err(|e| e.to_string())?;
    let srv = MockServer::start(vec![
        MockResponse::ok(sse_tool_call(
            "parent_sub_cancel",
            "spawn_subagent",
            &json!({ "role": "Worker", "task": "run bash", "mode": "read_only" }),
            None,
        )),
        MockResponse::ok(json_subagent_tool_call(
            "bash",
            &json!({ "command": "sleep 5" }),
            10,
        )),
    ])
    .map_err(|e| e.to_string())?;
    let mut cfg = unified_subagent_cfg(
        srv.base_url.clone(),
        ws,
        ses.clone(),
        Some(handle),
        ApiKind::OpenAiChatCompletions,
    );
    cfg.run_id = Some("run_v8_cancel".to_owned());
    cfg.sqlite_store = Some(db.clone());
    let cancel = CancelHandle::new();
    let cancel_exec = cancel.clone();
    let exec = MockExecutor::new(move |_, _, flag| {
        cancel_exec.cancel();
        while !flag.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(BashExecResult {
            output: "partial".to_owned(),
            cancelled: true,
            ..BashExecResult::default()
        })
    });
    let _events = run_events_with_cancel(&cfg, &exec, &cancel);
    let _ = srv.finish();

    let attempts = db
        .exec(|conn| conn.attempts_for_run("run_v8_cancel"))
        .map_err(|e| e.to_string())?;
    assert!(
        attempts.len() >= 2,
        "expected parent + child attempts: {attempts:?}"
    );
    for att in &attempts {
        assert_eq!(
            att.state,
            AttemptState::OutcomeUnknown,
            "mid-tool cancel must reconcile {} attempt to OutcomeUnknown",
            att.agent_scope
        );
    }
    let sub_dir = std::fs::read_dir(ses.join("subagents"))
        .map_err(|e| e.to_string())?
        .find_map(Result::ok)
        .ok_or_else(|| "missing subagent dir".to_owned())?;
    let child_tr = load_transcript(&sub_dir.path().join("transcript.json"))?;
    assert!(
        child_tr
            .to_string()
            .contains("\"outcome\":\"outcome_unknown\"")
    );

    let ledger = super::super::recovery::budgets::RunBudgetLedger::new(500);
    {
        let mut res = ledger.reserve(120).map_err(|e| e.to_string())?;
        res.mark_dispatched();
    }
    let snap = ledger.snapshot();
    assert_eq!(snap.reserved_tokens, 0);
    assert_eq!(snap.outstanding_uncertain_tokens, 120);

    // Also verify child worker panic in Unified mode reconciles parent spawn_subagent attempt to Failed.
    let (ws2, ses2) = temp_dirs().map_err(|e| e.to_string())?;
    let db2 = open_mem_db()?;
    let srv2 = MockServer::start(vec![
        MockResponse::ok(sse_tool_call(
            "p_sub_panic",
            "spawn_subagent",
            &json!({ "role": "Panicker", "task": "panic", "mode": "read_only" }),
            None,
        )),
        MockResponse::ok(json_subagent_tool_call(
            "bash",
            &json!({ "command": "panic_now" }),
            10,
        )),
        MockResponse::ok(json_final("Recovered after panic.", None)),
    ])
    .map_err(|e| e.to_string())?;
    let mut cfg2 = unified_subagent_cfg(
        srv2.base_url.clone(),
        ws2,
        ses2,
        Some(unified_subagent_handle()?),
        ApiKind::OpenAiChatCompletions,
    );
    cfg2.run_id = Some("run_v8_panic".to_owned());
    cfg2.sqlite_store = Some(db2.clone());
    let exec2 = MockExecutor::new(|cmd, _, _| {
        assert!(cmd.is_empty(), "v8 simulated child worker panic");
        Ok(BashExecResult::default())
    });
    let events2 = run_events(&cfg2, &exec2);
    let _ = srv2.finish();
    let (ok2, err2, _) = finished_outcome(&events2);
    assert!(
        ok2,
        "parent should recover after panicked child report: {err2:?}"
    );
    let parent_atts = db2
        .exec(|conn| conn.attempts_for_run("run_v8_panic"))
        .map_err(|e| e.to_string())?;
    assert!(
        parent_atts
            .iter()
            .any(|a| a.agent_scope == "main" && a.state == AttemptState::Failed)
    );
    Ok(())
}

#[test]
fn subagent_policy_revocation_aborts_immediately_without_next_model_turn() -> Result<(), String> {
    let handle = unified_subagent_handle()?;
    let (ws, ses) = temp_dirs().map_err(|e| e.to_string())?;
    let srv = MockServer::start(vec![
        MockResponse::ok(sse_tool_call(
            "p_rev",
            "spawn_subagent",
            &json!({ "role": "Revoked", "task": "run cmd", "mode": "read_only" }),
            None,
        )),
        MockResponse::ok(json_subagent_tool_call(
            "bash",
            &json!({ "command": "echo check" }),
            10,
        )),
        MockResponse::ok(json_subagent_final("SHOULD_NOT_BE_REACHED", 10)),
        MockResponse::ok(json_final("Parent done.", None)),
    ])
    .map_err(|e| e.to_string())?;

    let epoch = PolicyEpochHandle::new(PolicyGeneration::initial());
    let mut cfg = unified_subagent_cfg(
        srv.base_url.clone(),
        ws,
        ses,
        Some(handle),
        ApiKind::OpenAiChatCompletions,
    );
    cfg.pinned_policy_generation = Some(PolicyGeneration::initial());
    cfg.policy_epoch = Some(epoch.clone());

    let cancel = CancelHandle::new();
    let exec = MockExecutor::new(move |_, _, _| {
        let _ = epoch.bump_and_cancel_all();
        Ok(BashExecResult {
            output: "ran".to_owned(),
            exit_code: Some(0),
            ..BashExecResult::default()
        })
    });
    let events = run_events_with_cancel(&cfg, &exec, &cancel);
    let reqs = srv.finish();

    assert_eq!(
        reqs.len(),
        2,
        "must abort immediately without next model turn"
    );
    let sub_failed = events.iter().rev().find_map(|e| match e {
        AgentEvent::SubagentUpdate(rec) => Some(rec.clone()),
        _ => None,
    });
    assert!(sub_failed.is_some_and(|r| r.status == SubagentStatus::Failed));
    Ok(())
}

#[test]
fn wave_worker_panic_preserves_sub_id_and_emits_failed_update() -> Result<(), String> {
    let (ws, ses) = temp_dirs().map_err(|e| e.to_string())?;
    init_temp_git_repo(&ws).map_err(|e| e.to_string())?;

    for (mode, role_name, cmd_name) in [
        (SubagentMode::ReadOnly, "Panicker", "panic_me"),
        (SubagentMode::Write, "WritePanicker", "panic_write"),
    ] {
        let (base_url, stop, _reqs, srv_handle) = multi_thread_server(move |body, _| {
            if request_has_tool_result(&body) {
                MockResponse::ok(json_subagent_final("sibling ok", 5))
            } else if body.to_string().contains(role_name) {
                MockResponse::ok(json_subagent_tool_call(
                    "bash",
                    &json!({ "command": cmd_name }),
                    5,
                ))
            } else {
                MockResponse::ok(json_subagent_tool_call(
                    "bash",
                    &json!({ "command": "ok_cmd" }),
                    5,
                ))
            }
        })
        .map_err(|e| e.to_string())?;
        let cfg = config(base_url, ws.clone(), ses.clone());
        let exec = MockExecutor::new(move |cmd, _, _| {
            assert!(!cmd.contains(cmd_name), "simulated worker panic");
            Ok(BashExecResult {
                output: "ok".to_owned(),
                exit_code: Some(0),
                ..BashExecResult::default()
            })
        });
        let cancel = CancelHandle::new();
        let mut invs = vec![sub_inv(0, "c0", role_name, "t0", mode)];
        if mode == SubagentMode::ReadOnly {
            invs.push(sub_inv(1, "c1", "Survivor", "t1", mode));
        }
        let (results, events, recorded) =
            run_wave_with_exec(&cfg, &exec, &cancel, &invs, &ses, "run_panic")?;
        stop.store(true, Ordering::Relaxed);
        let _ = srv_handle.join();

        let started_id = events
            .iter()
            .find_map(|e| match e {
                AgentEvent::SubagentUpdate(rec) if rec.role == role_name => Some(rec.id.clone()),
                _ => None,
            })
            .ok_or_else(|| format!("missing Starting update for {role_name}"))?;
        assert!(events.iter().any(|e| match e {
            AgentEvent::SubagentUpdate(rec) => {
                rec.id == started_id && rec.status == SubagentStatus::Failed
            }
            _ => false,
        }));
        assert!(
            recorded
                .iter()
                .any(|(idx, sid, ok)| *idx == 0 && *sid == started_id && !ok),
            "on_child_done must be called for panicked slot 0: {recorded:?}"
        );
        assert_eq!(results[0].sub_id, started_id);
        assert!(!results[0].ok);
    }
    Ok(())
}

#[test]
fn wave_checks_cancel_and_revocation_before_worktree_creation() -> Result<(), String> {
    let (ws, ses) = temp_dirs().map_err(|e| e.to_string())?;
    init_temp_git_repo(&ws).map_err(|e| e.to_string())?;
    let wt_base = ses.join("worktrees");

    let srv = MockServer::start(vec![MockResponse::ok(json_subagent_final("never", 5))])
        .map_err(|e| e.to_string())?;
    let cfg = config(srv.base_url.clone(), ws, ses.clone());
    let cancel = CancelHandle::new();
    cancel.cancel();
    let (results, _, recorded) = run_wave_with_exec(
        &cfg,
        &MockExecutor::successful(),
        &cancel,
        &[sub_inv(0, "c_wt", "Writer", "write", SubagentMode::Write)],
        &ses,
        "run_cancel_wt",
    )?;
    let reqs = srv.finish();
    assert_eq!(reqs.len(), 0);
    assert_eq!(recorded.len(), 1);
    assert!(!recorded[0].2);
    assert!(!results[0].ok);
    assert!(
        !wt_base.exists(),
        "cancelled wave must NOT create worktree directory"
    );

    let (ws2, ses2) = temp_dirs().map_err(|e| e.to_string())?;
    init_temp_git_repo(&ws2).map_err(|e| e.to_string())?;
    let wt_base2 = ses2.join("worktrees");
    let epoch2 = PolicyEpochHandle::new(PolicyGeneration::initial());
    let (url2, stop2, _reqs2, h2) = multi_thread_server(|body, _| {
        if request_has_tool_result(&body) {
            MockResponse::ok(json_subagent_final("chunk1 done", 5))
        } else {
            MockResponse::ok(json_subagent_tool_call(
                "bash",
                &json!({ "command": "echo chunk1" }),
                5,
            ))
        }
    })
    .map_err(|e| e.to_string())?;
    let mut cfg2 = config(url2, ws2, ses2.clone());
    cfg2.pinned_policy_generation = Some(PolicyGeneration::initial());
    cfg2.policy_epoch = Some(epoch2.clone());
    let exec2 = MockExecutor::new(move |_, _, _| {
        let _ = epoch2.bump_and_cancel_all();
        Ok(BashExecResult {
            output: "ok".to_owned(),
            exit_code: Some(0),
            ..BashExecResult::default()
        })
    });
    let invs2: Vec<_> = (0..5)
        .map(|i| {
            sub_inv(
                i,
                &format!("cw_{i}"),
                &format!("W{i}"),
                "write",
                SubagentMode::Write,
            )
        })
        .collect();
    let (res2, _, _) = run_wave_with_exec(
        &cfg2,
        &exec2,
        &CancelHandle::new(),
        &invs2,
        &ses2,
        "run_revoke_chunk",
    )?;
    stop2.store(true, Ordering::Relaxed);
    let _ = h2.join();
    assert!(!res2[4].ok);
    assert!(res2[4].worktree_path.is_none());
    let wt_entries = std::fs::read_dir(&wt_base2)
        .map_err(|e| e.to_string())?
        .filter_map(Result::ok)
        .count();
    assert!(
        wt_entries <= MAX_CONCURRENT_SUBAGENTS,
        "chunk 2 created extra worktrees: {wt_entries}"
    );
    Ok(())
}

#[test]
fn subagent_empty_usage_object_records_estimated_not_provider_and_propagates_flag()
-> Result<(), String> {
    let handle = unified_subagent_handle()?;
    let db = open_mem_db()?;
    let (ws, ses) = temp_dirs().map_err(|e| e.to_string())?;
    let srv = MockServer::start(vec![
        MockResponse::ok(sse_tool_call(
            "sub_est",
            "spawn_subagent",
            &json!({ "role": "Estimator", "task": "check empty usage", "mode": "read_only" }),
            Some(json!({ "prompt_tokens": 10, "completion_tokens": 5 })),
        )),
        MockResponse::status(503, "transient error"),
        MockResponse::ok(
            json!({
                "choices": [{
                    "index": 0,
                    "finish_reason": "stop",
                    "message": { "role": "assistant", "content": "Estimated subagent output." }
                }],
                "usage": {}
            })
            .to_string(),
        ),
        MockResponse::ok(json_final(
            "Parent done.",
            Some(json!({ "prompt_tokens": 20, "completion_tokens": 5 })),
        )),
    ])
    .map_err(|e| e.to_string())?;

    let mut cfg = unified_subagent_cfg(
        srv.base_url.clone(),
        ws,
        ses,
        Some(handle),
        ApiKind::OpenAiChatCompletions,
    );
    cfg.session_id = SessionId::new("sess-sub-est");
    cfg.run_id = None;
    cfg.sqlite_store = Some(db.clone());
    let events = run_events(&cfg, &MockExecutor::successful());
    let _ = srv.finish();
    let (ok, err, _) = finished_outcome(&events);
    assert!(ok, "failed: {err:?}");

    let run_usage = finished_run_usage(&events);
    assert!(
        run_usage.estimated,
        "parent run_usage.estimated must propagate child.estimated"
    );
    let rows = db
        .exec(|conn| conn.usage_rows_for_session("sess-sub-est"))
        .map_err(|e| e.to_string())?;
    let sub_row = rows
        .iter()
        .find(|r| r.request_id.contains(":sub-"))
        .ok_or_else(|| format!("missing subagent billed_usage row in {rows:?}"))?;
    assert_eq!(sub_row.source, UsageSource::Estimated);
    assert_eq!(sub_row.run_id, run_usage.run_id);
    assert!(
        sub_row.request_id.ends_with(":attempt-1"),
        "retried subagent must record attempt index, got {}",
        sub_row.request_id
    );
    Ok(())
}

#[test]
fn subagent_concurrent_wave_shares_budget_ledger_without_overspend() -> Result<(), String> {
    let limits = GatewayRuntimeLimits {
        max_concurrent_requests: 2,
        max_queued_requests: 16,
        ..GatewayRuntimeLimits::default()
    };
    let handle = unified_subagent_handle_with_limits(limits)?;
    let (ws, ses) = temp_dirs().map_err(|e| e.to_string())?;
    let barrier = Arc::new(Barrier::new(4));
    let barrier_exec = Arc::clone(&barrier);
    let handle_exec = handle.clone();
    let saw_full_slots = Arc::new(AtomicBool::new(true));
    let saw_full_exec = Arc::clone(&saw_full_slots);
    let exec = MockExecutor::new(move |_, _, _| {
        barrier_exec.wait();
        if handle_exec.inner.client.admission().available_slots() != 2 {
            saw_full_exec.store(false, Ordering::SeqCst);
        }
        Ok(BashExecResult {
            output: "ok".to_owned(),
            exit_code: Some(0),
            ..BashExecResult::default()
        })
    });

    let (base_url, stop, _reqs, srv_handle) =
        spawn_wave_mock_server(&["C1", "C2", "C3", "C4"], 20, 120, 100)?;

    let mut cfg = unified_subagent_cfg(
        base_url,
        ws,
        ses,
        Some(handle),
        ApiKind::OpenAiChatCompletions,
    );
    cfg.freehand.max_session_tokens = 1500;
    let events = run_events(&cfg, &exec);
    stop.store(true, Ordering::Relaxed);
    let _ = srv_handle.join();

    assert!(
        saw_full_slots.load(Ordering::SeqCst),
        "gateway permits must not be held during bash"
    );
    assert_eq!(exec.calls().len(), 4);
    let usage = finished_run_usage(&events);
    assert!(
        usage.total_tokens() <= 1500,
        "overspent max_session_tokens: {}",
        usage.total_tokens()
    );
    Ok(())
}

#[test]
fn subagent_ask_passes_tool_call_id_and_scrubs_secrets_on_ok_and_err() -> Result<(), String> {
    let handle = unified_subagent_handle()?;
    let (ws, ses) = temp_dirs().map_err(|e| e.to_string())?;
    let srv = MockServer::start(vec![
        MockResponse::ok(sse_tool_call(
            "p_ask",
            "spawn_subagent",
            &json!({ "role": "AskCheck", "task": "ask", "mode": "read_only" }),
            None,
        )),
        MockResponse::ok(json_subagent_tool_call(
            "bash",
            &json!({ "command": "rm -rf /tmp/never" }),
            10,
        )),
        MockResponse::ok(json_subagent_final("Ask denied.", 10)),
        MockResponse::ok(json_final("Done.", None)),
    ])
    .map_err(|e| e.to_string())?;
    let mut cfg = unified_subagent_cfg(
        srv.base_url.clone(),
        ws,
        ses,
        Some(handle.clone()),
        ApiKind::OpenAiChatCompletions,
    );
    cfg.permission_mode = PermissionMode::Ask;
    cfg.bypass_enabled = false;
    let exec = MockExecutor::successful();
    let events = run_events(&cfg, &exec);
    let _ = srv.finish();
    assert_eq!(exec.calls(), [] as [(String, u64); 0]);
    let (ok, err, _) = finished_outcome(&events);
    assert!(ok, "{err:?}");

    let (ws2, ses2) = temp_dirs().map_err(|e| e.to_string())?;
    let api_secret = "sk-parent-api-secret-canary-491";
    let snap_secret = "TOK_EXT_SNAPSHOT_CANARY_491";
    let srv2 = MockServer::start(vec![
        MockResponse::ok(sse_tool_call(
            "p_scrub",
            "spawn_subagent",
            &json!({ "role": "Scrubber", "task": "scrub ok and err", "mode": "read_only" }),
            None,
        )),
        MockResponse::ok(json_subagent_tool_call(
            "bash",
            &json!({ "command": "echo ok_secret" }),
            10,
        )),
        MockResponse::ok(json_subagent_tool_call(
            "bash",
            &json!({ "command": "echo err_secret" }),
            10,
        )),
        MockResponse::ok(json_subagent_final("Scrubbed.", 10)),
        MockResponse::ok(json_final("Done.", None)),
    ])
    .map_err(|e| e.to_string())?;
    let mut cfg2 = unified_subagent_cfg(
        srv2.base_url.clone(),
        ws2,
        ses2.clone(),
        Some(handle),
        ApiKind::OpenAiChatCompletions,
    );
    cfg2.api_key = Some(api_secret.to_owned());
    cfg2.freehand.max_tool_result_chars = 180;
    let mut secret_snapshot = BTreeMap::new();
    secret_snapshot.insert("MY_TOKEN".to_owned(), snap_secret.to_owned());
    cfg2.extensions = Some(FreehandExtensions {
        secret_snapshot,
        ..Default::default()
    });
    let exec2 = MockExecutor::new(move |cmd, _, _| {
        if cmd.contains("ok_secret") {
            Ok(BashExecResult {
                output: format!("OK:{api_secret}:{snap_secret}:{}", "x".repeat(400)),
                exit_code: Some(0),
                ..BashExecResult::default()
            })
        } else {
            Err(format!(
                "ERR:{api_secret}:{snap_secret}:{}",
                "y".repeat(400)
            ))
        }
    });
    let events2 = run_events(&cfg2, &exec2);
    let reqs2 = srv2.finish();
    let (ok2, err2, _) = finished_outcome(&events2);
    assert!(ok2, "{err2:?}");

    for req in &reqs2 {
        let dump = req.to_string();
        assert!(!dump.contains(api_secret), "api_key leaked into request");
        assert!(
            !dump.contains(snap_secret),
            "secret_snapshot leaked into request"
        );
    }
    let sub_dir = std::fs::read_dir(ses2.join("subagents"))
        .map_err(|e| e.to_string())?
        .find_map(Result::ok)
        .ok_or_else(|| "missing subagent dir".to_owned())?;
    let child_tr = load_transcript(&sub_dir.path().join("transcript.json"))?;
    let tool_msgs: Vec<&str> = child_tr
        .as_array()
        .into_iter()
        .flatten()
        .filter(|m| m.get("role").and_then(Value::as_str) == Some("tool"))
        .filter_map(|m| m.get("content").and_then(Value::as_str))
        .collect();
    assert_eq!(tool_msgs.len(), 2);
    for content in tool_msgs {
        assert!(!content.contains(api_secret));
        assert!(!content.contains(snap_secret));
        assert!(
            content.chars().count() <= 180,
            "expected <= 180 chars, got {}",
            content.chars().count()
        );
    }
    Ok(())
}
