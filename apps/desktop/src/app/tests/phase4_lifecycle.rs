use super::super::run_state::{PendingSessionOpKind, RunCoordinator, SessionViewState};
use super::super::shutdown::{
    ShutdownConfig, ShutdownResources, StoreWriter, execute_ordered_shutdown,
};
use super::{AgentExecutionState, SessionId, test_session};
use openagent_protocol::policy::PolicyGeneration;
use openagent_protocol::{
    ChatMessage, HookExecutionRecord, HookId, HookTrigger, MessageId, MessageRole,
    PermissionDecision, PermissionId, PermissionRequest, RunUsage, ToolCallCategory, ToolCallId,
    ToolCallRecord, ToolStatus,
};
use openagent_runtime::db::{AttemptRecord, AttemptState, RetryClass, SqliteStore, SqliteWriter};
use openagent_runtime::{
    AgentEvent, CancelHandle, ControlEvent, ExecutionMode, GatewayRuntimeConfig,
    GatewayRuntimeHandle, GatewayRuntimeLimits, LocalStore, McpConnectionPool, RunEnvelope,
    RunEventBridge, TerminalEvent,
};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Barrier, Mutex, mpsc};
use std::time::Duration;

fn temp_dir(tag: &str) -> std::io::Result<std::path::PathBuf> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let dir = std::env::temp_dir().join(format!(
        "openagent-desktop-p4-{tag}-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

#[test]
fn er_c7_stale_finished_fenced_by_run_id() -> Result<(), Box<dyn std::error::Error>> {
    let dir = temp_dir("er-c7")?;
    let mut store = LocalStore::open(dir.clone());
    store.data_mut().sessions.push(test_session("s1", "gpt-4o"));

    let mut coord = RunCoordinator::default();
    let gen_a = coord.policy_epoch.live_generation().value();
    let cancel_a = CancelHandle::new();
    let (ptx_a, _prx_a) = mpsc::channel();
    let (_dtx_a, drx_a) = mpsc::channel();
    coord.start_run(
        SessionId::new("s1"),
        "run-old".to_owned(),
        gen_a,
        cancel_a,
        ptx_a,
        drx_a,
    );

    let gen_b = coord.policy_epoch.live_generation().value();
    let cancel_b = CancelHandle::new();
    let (ptx_b, _prx_b) = mpsc::channel();
    let (_dtx_b, drx_b) = mpsc::channel();
    coord.start_run(
        SessionId::new("s1"),
        "run-live".to_owned(),
        gen_b,
        cancel_b.clone(),
        ptx_b,
        drx_b,
    );

    let bridge_old = RunEventBridge::with_budget(coord.bridge_budget.clone());
    assert!(bridge_old.send_agent_event(
        &RunEnvelope::new("s1", "run-old", gen_a, ()),
        AgentEvent::MessageStart(ChatMessage {
            id: MessageId::new("m-stale"),
            session_id: SessionId::new("s1"),
            role: MessageRole::Assistant,
            content: String::new(),
            reasoning: None,
            tool_calls: Vec::new(),
            plan: Vec::new(),
            created_at: 0,
            model: None,
            error: None,
            is_streaming: true,
        }),
    ));
    assert!(bridge_old.push_terminal(RunEnvelope::new(
        "s1",
        "run-old",
        gen_a,
        TerminalEvent::Finished(AgentEvent::Finished {
            ok: true,
            error: None,
            session_allowed: BTreeSet::from(["bash".to_owned()]),
            new_permanent_rules: vec!["bash:stale-rule*".to_owned()],
            run_usage: RunUsage {
                run_id: "run-old".to_owned(),
                input_tokens: 999,
                output_tokens: 111,
                ..Default::default()
            },
        }),
    )));

    let mut active_sid = Some(SessionId::new("s1"));
    let mut active_msgs = Vec::new();
    let mut active_plan = Vec::new();
    let mut active_subs = Vec::new();

    let stale_effects = coord.apply_bridge_batch(
        &SessionId::new("s1"),
        "run-old",
        bridge_old.drain(),
        &mut store,
        SessionViewState {
            session_id: &mut active_sid,
            messages: &mut active_msgs,
            plan: &mut active_plan,
            subagents: &mut active_subs,
            model: None,
        },
    );

    assert!(!stale_effects.bump_policy_generation);
    assert_eq!(active_msgs, Vec::new());
    assert_eq!(store.data().allow_rules, Vec::<String>::new());
    assert!(coord.session_allowed_tools.is_empty());
    assert_eq!(store.data().sessions[0].usage.total_runs, 0);
    assert_eq!(store.data().sessions[0].usage.total_input_tokens, 0);
    assert!(!cancel_b.is_cancelled());
    assert_eq!(
        coord.active_run.as_ref().map(|r| r.run_id.as_str()),
        Some("run-live")
    );

    let bridge_live = RunEventBridge::with_budget(coord.bridge_budget.clone());
    assert!(bridge_live.push_terminal(RunEnvelope::new(
        "s1",
        "run-live",
        gen_b,
        TerminalEvent::Finished(AgentEvent::Finished {
            ok: true,
            error: None,
            session_allowed: BTreeSet::from(["update_plan".to_owned()]),
            new_permanent_rules: vec!["bash:cargo test*".to_owned()],
            run_usage: RunUsage {
                run_id: "run-live".to_owned(),
                input_tokens: 25,
                output_tokens: 10,
                ..Default::default()
            },
        }),
    )));

    let live_effects = coord.apply_bridge_batch(
        &SessionId::new("s1"),
        "run-live",
        bridge_live.drain(),
        &mut store,
        SessionViewState {
            session_id: &mut active_sid,
            messages: &mut active_msgs,
            plan: &mut active_plan,
            subagents: &mut active_subs,
            model: None,
        },
    );

    assert!(live_effects.done);
    assert!(live_effects.bump_policy_generation);
    assert_eq!(coord.execution_state, AgentExecutionState::Completed);
    assert_eq!(
        store.data().allow_rules,
        vec!["bash:cargo test*".to_owned()]
    );
    assert_eq!(
        coord.session_allowed_tools,
        BTreeSet::from(["update_plan".to_owned()])
    );
    assert_eq!(store.data().sessions[0].usage.total_runs, 1);
    assert_eq!(store.data().sessions[0].usage.total_input_tokens, 25);
    assert_eq!(
        store.data().sessions[0].applied_run_ids,
        vec!["run-live".to_owned()]
    );

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn er_c8_pending_delete_and_restore_block_send_prompt_and_refuse_timeout()
-> Result<(), Box<dyn std::error::Error>> {
    let dir = temp_dir("er-c8")?;
    let transcript_path = dir.join("transcript.json");
    let store_path = dir.join("store.json");
    std::fs::write(
        &transcript_path,
        b"[{\"role\":\"user\",\"content\":\"keep\"}]",
    )?;
    std::fs::write(&store_path, b"{\"sessions\":[\"s1\"]}")?;

    let mut coord = RunCoordinator::default();
    let (done_tx, done_rx) = mpsc::channel();
    let (ptx, _prx) = mpsc::channel();
    coord.start_run(
        SessionId::new("s1"),
        "run-busy".to_owned(),
        coord.policy_epoch.live_generation().value(),
        CancelHandle::new(),
        ptx,
        done_rx,
    );

    // Pending Delete blocks send_prompt / session mutations and concurrent pending ops.
    coord
        .begin_pending_op(SessionId::new("s1"), PendingSessionOpKind::Delete)
        .map_err(std::io::Error::other)?;
    let blocked_send = coord.check_session_action_allowed();
    assert!(
        blocked_send
            .err()
            .is_some_and(|m| m.contains("delete") && m.contains("in progress")),
        "expected delete-in-progress error"
    );
    assert!(
        coord
            .begin_pending_op(SessionId::new("s1"), PendingSessionOpKind::Restore)
            .is_err()
    );

    let workers = coord.take_session_workers(&SessionId::new("s1"));
    let wait_err = RunCoordinator::wait_for_workers(&workers, Duration::from_millis(25));
    assert!(
        wait_err.is_err(),
        "stuck worker must refuse delete on timeout"
    );
    coord.finish_pending_op();
    assert!(coord.check_session_action_allowed().is_ok());

    // Pending Restore also blocks send_prompt / session mutations and refuses on timeout.
    coord
        .begin_pending_op(SessionId::new("s1"), PendingSessionOpKind::Restore)
        .map_err(std::io::Error::other)?;
    let blocked_restore = coord.check_session_action_allowed();
    assert!(
        blocked_restore
            .err()
            .is_some_and(|m| m.contains("restore") && m.contains("in progress")),
        "expected restore-in-progress error"
    );
    assert!(RunCoordinator::wait_for_workers(&workers, Duration::from_millis(25)).is_err());
    coord.finish_pending_op();

    // Persistence files remain completely intact when worker wait times out.
    assert_eq!(
        std::fs::read(&transcript_path)?,
        b"[{\"role\":\"user\",\"content\":\"keep\"}]"
    );
    assert_eq!(std::fs::read(&store_path)?, b"{\"sessions\":[\"s1\"]}");

    // Once the worker exits, wait_for_workers succeeds cleanly.
    let _ = done_tx.send(());
    RunCoordinator::wait_for_workers(&workers, Duration::from_millis(50))
        .map_err(std::io::Error::other)?;

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn hook_executed_scoped_to_session_and_run() -> Result<(), Box<dyn std::error::Error>> {
    let dir = temp_dir("hooks-scope")?;
    let mut store = LocalStore::open(dir.clone());
    store.data_mut().sessions.push(test_session("s1", "gpt-4o"));
    store.data_mut().sessions.push(test_session("s2", "gpt-4o"));

    let mut coord = RunCoordinator::default();
    let policy_gen = coord.policy_epoch.live_generation().value();

    let (ptx1, _prx1) = mpsc::channel();
    let (_dtx1, drx1) = mpsc::channel();
    coord.start_run(
        SessionId::new("s1"),
        "run-1".to_owned(),
        policy_gen,
        CancelHandle::new(),
        ptx1,
        drx1,
    );

    let bridge1 = RunEventBridge::with_budget(coord.bridge_budget.clone());
    assert!(bridge1.send_agent_event(
        &RunEnvelope::new("s1", "run-1", policy_gen, ()),
        AgentEvent::HookExecuted(HookExecutionRecord {
            hook_id: HookId::new("h-s1-r1"),
            name: "fmt-r1".to_owned(),
            trigger: HookTrigger::PostToolUse,
            ok: true,
            output: "r1".to_owned(),
            duration_ms: 4,
        }),
    ));
    let mut active_sid = Some(SessionId::new("s1"));
    let mut active_msgs = Vec::new();
    let mut active_plan = Vec::new();
    let mut active_subs = Vec::new();
    coord.apply_bridge_batch(
        &SessionId::new("s1"),
        "run-1",
        bridge1.drain(),
        &mut store,
        SessionViewState {
            session_id: &mut active_sid,
            messages: &mut active_msgs,
            plan: &mut active_plan,
            subagents: &mut active_subs,
            model: None,
        },
    );

    // Start run-2 on s1, then push a stale run-1 hook and a live run-2 hook.
    let (ptx2, _prx2) = mpsc::channel();
    let (_dtx2, drx2) = mpsc::channel();
    coord.start_run(
        SessionId::new("s1"),
        "run-2".to_owned(),
        policy_gen,
        CancelHandle::new(),
        ptx2,
        drx2,
    );
    let stale_bridge = RunEventBridge::with_budget(coord.bridge_budget.clone());
    assert!(stale_bridge.send_agent_event(
        &RunEnvelope::new("s1", "run-1", policy_gen, ()),
        AgentEvent::HookExecuted(HookExecutionRecord {
            hook_id: HookId::new("h-stale"),
            name: "stale-should-not-apply".to_owned(),
            trigger: HookTrigger::PostToolUse,
            ok: false,
            output: "stale".to_owned(),
            duration_ms: 1,
        }),
    ));
    coord.apply_bridge_batch(
        &SessionId::new("s1"),
        "run-1",
        stale_bridge.drain(),
        &mut store,
        SessionViewState {
            session_id: &mut active_sid,
            messages: &mut active_msgs,
            plan: &mut active_plan,
            subagents: &mut active_subs,
            model: None,
        },
    );
    assert_eq!(coord.hooks_for_session_run("s1", "run-1").len(), 1);
    assert_eq!(
        coord.hooks_for_active(Some(&SessionId::new("s1"))),
        Vec::new()
    );

    let bridge2 = RunEventBridge::with_budget(coord.bridge_budget.clone());
    assert!(bridge2.send_agent_event(
        &RunEnvelope::new("s1", "run-2", policy_gen, ()),
        AgentEvent::HookExecuted(HookExecutionRecord {
            hook_id: HookId::new("h-s1-r2"),
            name: "clippy-r2".to_owned(),
            trigger: HookTrigger::OnTurnEnd,
            ok: true,
            output: "r2".to_owned(),
            duration_ms: 8,
        }),
    ));
    coord.apply_bridge_batch(
        &SessionId::new("s1"),
        "run-2",
        bridge2.drain(),
        &mut store,
        SessionViewState {
            session_id: &mut active_sid,
            messages: &mut active_msgs,
            plan: &mut active_plan,
            subagents: &mut active_subs,
            model: None,
        },
    );

    // Start s2/run-1 and verify strict per-session/per-run isolation.
    let (ptx3, _prx3) = mpsc::channel();
    let (_dtx3, drx3) = mpsc::channel();
    coord.start_run(
        SessionId::new("s2"),
        "run-1".to_owned(),
        policy_gen,
        CancelHandle::new(),
        ptx3,
        drx3,
    );
    let bridge3 = RunEventBridge::with_budget(coord.bridge_budget.clone());
    assert!(bridge3.send_agent_event(
        &RunEnvelope::new("s2", "run-1", policy_gen, ()),
        AgentEvent::HookExecuted(HookExecutionRecord {
            hook_id: HookId::new("h-s2-r1"),
            name: "s2-hook".to_owned(),
            trigger: HookTrigger::OnSessionStart,
            ok: true,
            output: "s2".to_owned(),
            duration_ms: 2,
        }),
    ));
    coord.apply_bridge_batch(
        &SessionId::new("s2"),
        "run-1",
        bridge3.drain(),
        &mut store,
        SessionViewState {
            session_id: &mut active_sid,
            messages: &mut active_msgs,
            plan: &mut active_plan,
            subagents: &mut active_subs,
            model: None,
        },
    );

    assert_eq!(coord.hooks_for_session_run("s1", "run-1")[0].name, "fmt-r1");
    assert_eq!(
        coord.hooks_for_session_run("s1", "run-2")[0].name,
        "clippy-r2"
    );
    assert_eq!(
        coord.hooks_for_session_run("s2", "run-1")[0].name,
        "s2-hook"
    );
    assert_eq!(
        coord.hooks_for_active(Some(&SessionId::new("s2")))[0].name,
        "s2-hook"
    );

    coord.remove_hooks_for_session("s1");
    assert_eq!(coord.hooks_for_session_run("s1", "run-1"), []);
    assert_eq!(coord.hooks_for_session_run("s1", "run-2"), []);
    assert_eq!(coord.hooks_for_session_run("s2", "run-1").len(), 1);

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn ordered_shutdown_preserves_sqlite_on_timeout() -> Result<(), Box<dyn std::error::Error>> {
    let dir = temp_dir("shutdown-sqlite")?;
    let db_path = dir.join("openagent.sqlite");
    let store_path = dir.join("store.json");
    std::fs::write(&store_path, b"{\"stable\":1}")?;

    let writer = SqliteWriter::start(SqliteStore::open(&db_path)?)?;
    let sqlite_handle = writer.handle();
    let sqlite_writer = Arc::new(Mutex::new(Some(writer)));
    let store_writer = StoreWriter::new();
    let mcp_pool = Arc::new(McpConnectionPool::new());
    let gateway_handle = GatewayRuntimeHandle::start(GatewayRuntimeConfig {
        limits: GatewayRuntimeLimits::default(),
        execution_mode: ExecutionMode::Legacy,
    })?;
    let bridge = Arc::new(RunEventBridge::new());
    bridge.push_control(RunEnvelope::new(
        "s1",
        "run-1",
        1,
        ControlEvent::MessageStart {
            message_id: "m1".to_owned(),
        },
    ));
    let _ = bridge.push_control(RunEnvelope::new(
        "s1",
        "run-1",
        1,
        ControlEvent::ToolUpdate(AgentEvent::ToolUpdate {
            message_id: MessageId::new("m1"),
            record: ToolCallRecord {
                id: ToolCallId::new("tc-1"),
                name: "bash".to_owned(),
                category: ToolCallCategory::Terminal,
                args: BTreeMap::new(),
                status: ToolStatus::Running,
                result: None,
                error: None,
                duration_ms: None,
                exit_code: None,
                diff: None,
                additions: 0,
                deletions: 0,
                server_name: None,
                retry_count: 0,
            },
        }),
    ));

    let run_cancel = CancelHandle::new();
    let (perm_tx, perm_rx) = mpsc::channel();
    let (worker_done_tx, worker_done_rx) = mpsc::channel();
    let mut active_run = super::super::run_state::ActiveRunState {
        session_id: SessionId::new("s1"),
        run_id: "run-1".to_owned(),
        policy_generation: 1,
        cancelled: false,
        cancel_handle: run_cancel.clone(),
        permission_tx: Some(perm_tx),
    };
    let mut pending_perm = Some(PermissionRequest {
        id: PermissionId::new("perm-1"),
        session_id: SessionId::new("s1"),
        tool_name: "bash".to_owned(),
        reason: "test".to_owned(),
        suggested_rule: "bash:echo*".to_owned(),
        origin: None,
        cwd: None,
        policy_generation: Some(PolicyGeneration::INITIAL),
        effective_sandbox: None,
        run_id: Some("run-1".to_owned()),
        tool_call_id: Some("tc-1".to_owned()),
        args_digest: Some("digest-1".to_owned()),
        subagent_chain: Vec::new(),
    });

    let barrier = Arc::new(Barrier::new(2));
    let worker_barrier = Arc::clone(&barrier);
    let worker_store_writer = store_writer.clone();
    let worker_sqlite = sqlite_handle.clone();
    let worker_store_path = store_path.clone();
    let late_sqlite_ok = Arc::new(AtomicBool::new(false));
    let late_sqlite_ok_bg = Arc::clone(&late_sqlite_ok);

    let worker_join = std::thread::spawn(move || {
        worker_barrier.wait();
        let _ = worker_store_writer.write_with(|| {
            std::fs::write(&worker_store_path, b"{\"overwritten\":true}").map_err(|e| e.to_string())
        });
        let res = worker_sqlite.exec(|db| {
            db.prepare_attempt(&AttemptRecord {
                attempt_id: "att-late-after-timeout".to_owned(),
                run_id: "run-1".to_owned(),
                agent_scope: "main".to_owned(),
                logical_turn_id: Some(1),
                tool_call_id: Some("tc-1".to_owned()),
                attempt_seq: 1,
                is_latest: true,
                claim_owner: None,
                claimed_at: None,
                target: "bash".to_owned(),
                class: RetryClass::NonIdempotent,
                state: AttemptState::Prepared,
                dispatch_count: 0,
                idempotency_key: None,
                outcome_status: None,
                created_at: 100,
                updated_at: 100,
            })?;
            db.dispatch_attempt("att-late-after-timeout", 101)?;
            db.mark_attempt_outcome_unknown("att-late-after-timeout", 102)?;
            Ok(())
        });
        late_sqlite_ok_bg.store(res.is_ok(), Ordering::Release);
        let _ = worker_done_tx.send(());
    });

    let shutting_down = AtomicBool::new(false);
    let report = execute_ordered_shutdown(
        ShutdownResources {
            shutting_down: &shutting_down,
            active_run: Some(&mut active_run),
            pending_permission_request: &mut pending_perm,
            active_bridge: Some(&bridge),
            session_workers: vec![worker_done_rx],
            in_flight_waits: Vec::new(),
            background_jobs: Vec::new(),
            mcp_pool: &mcp_pool,
            store_writer: &store_writer,
            sqlite_writer: Some(&sqlite_writer),
            gateway_handle: Some(&gateway_handle),
        },
        ShutdownConfig {
            worker_wait_timeout: Duration::from_millis(50),
            gateway_shutdown_timeout: Duration::from_secs(2),
            flush_telemetry: false,
        },
    );

    assert!(active_run.cancelled);
    assert!(run_cancel.is_cancelled());
    let perm_resp = perm_rx.recv_timeout(Duration::from_secs(1))?;
    assert_eq!(perm_resp.decision, PermissionDecision::Deny);
    assert_eq!(perm_resp.run_id.as_deref(), Some("run-1"));
    assert_eq!(perm_resp.tool_call_id.as_deref(), Some("tc-1"));
    assert!(bridge.is_closed());
    assert_eq!(report.timed_out_workers, 1);
    assert!(report.store_writer_gated);
    assert!(report.sqlite_kept_alive);
    assert!(!report.sqlite_joined);
    assert_eq!(report.gateway_shut_down, Some(true));
    assert!(!sqlite_handle.is_stopped());

    barrier.wait();
    worker_join.join().map_err(|_| "worker panicked")?;

    assert!(late_sqlite_ok.load(Ordering::Acquire));
    assert_eq!(std::fs::read(&store_path)?, b"{\"stable\":1}");

    drop(report.retained_sqlite);
    drop(sqlite_handle);
    if let Ok(mut guard) = sqlite_writer.lock()
        && let Some(w) = guard.take()
    {
        w.shutdown();
    }

    let reopened = SqliteStore::open(&db_path)?;
    let row = reopened
        .attempt_by_id("att-late-after-timeout")?
        .ok_or("expected durable AttemptRecord written after worker timeout")?;
    assert_eq!(row.state, AttemptState::OutcomeUnknown);

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}
