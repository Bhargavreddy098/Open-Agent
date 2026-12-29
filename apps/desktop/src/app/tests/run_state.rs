use super::{AgentExecutionState, SessionId, test_session};

fn temp_store_dir(tag: &str) -> std::io::Result<std::path::PathBuf> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let dir = std::env::temp_dir().join(format!(
        "openagent-desktop-{tag}-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

fn empty_chat_msg(id: &str, session_id: &str, streaming: bool) -> openagent_protocol::ChatMessage {
    openagent_protocol::ChatMessage {
        id: openagent_protocol::MessageId::new(id),
        session_id: SessionId::new(session_id),
        role: openagent_protocol::MessageRole::Assistant,
        content: String::new(),
        reasoning: None,
        tool_calls: Vec::new(),
        plan: Vec::new(),
        created_at: 0,
        model: None,
        error: None,
        is_streaming: streaming,
    }
}

fn running_tool(id: &str) -> openagent_protocol::ToolCallRecord {
    openagent_protocol::ToolCallRecord {
        id: openagent_protocol::ToolCallId::new(id),
        name: "bash".to_owned(),
        category: openagent_protocol::ToolCallCategory::Terminal,
        args: std::collections::BTreeMap::new(),
        status: openagent_protocol::ToolStatus::Running,
        result: None,
        error: None,
        duration_ms: None,
        exit_code: None,
        diff: None,
        additions: 0,
        deletions: 0,
        server_name: None,
        retry_count: 0,
    }
}

#[test]
fn stale_run_a_finished_cannot_mutate_allow_rules_or_cancel_run_b() -> std::io::Result<()> {
    use super::super::run_state::{RunCoordinator, SessionViewState};
    use openagent_runtime::{
        AgentEvent, CancelHandle, LocalStore, RunEnvelope, RunEventBridge, TerminalEvent,
    };
    use std::collections::BTreeSet;
    use std::sync::mpsc;

    let dir = temp_store_dir("stale-run-a")?;
    let mut store = LocalStore::open(dir.clone());
    store.data_mut().sessions.push(test_session("s1", "gpt-4o"));

    let mut coord = RunCoordinator::default();
    let cancel_a = CancelHandle::new();
    let (perm_tx_a, _perm_rx_a) = mpsc::channel();
    let (_done_tx_a, done_rx_a) = mpsc::channel();
    let gen_a = coord.policy_epoch.live_generation().value();
    coord.start_run(
        SessionId::new("s1"),
        "run-A".to_owned(),
        gen_a,
        cancel_a,
        perm_tx_a,
        done_rx_a,
    );

    // Run B supersedes Run A on s1.
    let cancel_b = CancelHandle::new();
    let (perm_tx_b, _perm_rx_b) = mpsc::channel();
    let (_done_tx_b, done_rx_b) = mpsc::channel();
    let gen_b = coord.policy_epoch.live_generation().value();
    coord.start_run(
        SessionId::new("s1"),
        "run-B".to_owned(),
        gen_b,
        cancel_b.clone(),
        perm_tx_b,
        done_rx_b,
    );

    let bridge_a = RunEventBridge::with_budget(coord.bridge_budget.clone());
    assert!(bridge_a.push_terminal(RunEnvelope::new(
        "s1",
        "run-A",
        gen_a,
        TerminalEvent::Finished(AgentEvent::Finished {
            ok: true,
            error: None,
            session_allowed: BTreeSet::from(["bash".to_owned()]),
            new_permanent_rules: vec!["bash:rm -rf *".to_owned()],
            run_usage: openagent_protocol::RunUsage {
                run_id: "run-A".to_owned(),
                input_tokens: 10,
                output_tokens: 5,
                ..Default::default()
            },
        }),
    )));

    let mut active_sid = Some(SessionId::new("s1"));
    let mut active_msgs = Vec::new();
    let mut active_plan = Vec::new();
    let mut active_subs = Vec::new();

    let effects = coord.apply_bridge_batch(
        &SessionId::new("s1"),
        "run-A",
        bridge_a.drain(),
        &mut store,
        SessionViewState {
            session_id: &mut active_sid,
            messages: &mut active_msgs,
            plan: &mut active_plan,
            subagents: &mut active_subs,
            model: None,
        },
    );

    assert_eq!(store.data().allow_rules, Vec::<String>::new());
    assert!(!effects.bump_policy_generation);
    assert!(!cancel_b.is_cancelled());
    assert!(coord.streaming);
    assert_eq!(
        coord.active_run.as_ref().map(|r| r.run_id.as_str()),
        Some("run-B")
    );

    // Also verify policy_generation mismatch and cancelled==true fences.
    let gen_mismatch = gen_b + 99;
    let bridge_b = RunEventBridge::with_budget(coord.bridge_budget.clone());
    assert!(bridge_b.push_terminal(RunEnvelope::new(
        "s1",
        "run-B",
        gen_mismatch,
        TerminalEvent::Finished(AgentEvent::Finished {
            ok: true,
            error: None,
            session_allowed: BTreeSet::new(),
            new_permanent_rules: vec!["bash:cat *".to_owned()],
            run_usage: openagent_protocol::RunUsage::default(),
        }),
    )));
    let effects_b = coord.apply_bridge_batch(
        &SessionId::new("s1"),
        "run-B",
        bridge_b.drain(),
        &mut store,
        SessionViewState {
            session_id: &mut active_sid,
            messages: &mut active_msgs,
            plan: &mut active_plan,
            subagents: &mut active_subs,
            model: None,
        },
    );
    assert_eq!(store.data().allow_rules, Vec::<String>::new());
    assert!(!effects_b.bump_policy_generation);

    // Cancelled Run C cannot mutate allow_rules even if run_id and policy_generation match.
    let cancel_c = CancelHandle::new();
    let (perm_tx_c, _perm_rx_c) = mpsc::channel();
    let (_done_tx_c, done_rx_c) = mpsc::channel();
    let gen_c = coord.policy_epoch.live_generation().value();
    coord.start_run(
        SessionId::new("s1"),
        "run-C".to_owned(),
        gen_c,
        cancel_c,
        perm_tx_c,
        done_rx_c,
    );
    coord.stop_streaming(&mut store, active_sid.as_ref(), &mut active_msgs);
    let bridge_c = RunEventBridge::with_budget(coord.bridge_budget.clone());
    assert!(bridge_c.push_terminal(RunEnvelope::new(
        "s1",
        "run-C",
        gen_c,
        TerminalEvent::Finished(AgentEvent::Finished {
            ok: true,
            error: None,
            session_allowed: BTreeSet::new(),
            new_permanent_rules: vec!["bash:echo *".to_owned()],
            run_usage: openagent_protocol::RunUsage::default(),
        }),
    )));
    let _ = coord.apply_bridge_batch(
        &SessionId::new("s1"),
        "run-C",
        bridge_c.drain(),
        &mut store,
        SessionViewState {
            session_id: &mut active_sid,
            messages: &mut active_msgs,
            plan: &mut active_plan,
            subagents: &mut active_subs,
            model: None,
        },
    );
    assert_eq!(store.data().allow_rules, Vec::<String>::new());

    // Deleted session cannot mutate allow_rules even if run_id and policy_generation match.
    let cancel_d = CancelHandle::new();
    let (perm_tx_d, _perm_rx_d) = mpsc::channel();
    let (_done_tx_d, done_rx_d) = mpsc::channel();
    let gen_d = coord.policy_epoch.live_generation().value();
    coord.start_run(
        SessionId::new("s1"),
        "run-D".to_owned(),
        gen_d,
        cancel_d,
        perm_tx_d,
        done_rx_d,
    );
    store.data_mut().sessions.clear();
    let bridge_d = RunEventBridge::with_budget(coord.bridge_budget.clone());
    assert!(bridge_d.push_terminal(RunEnvelope::new(
        "s1",
        "run-D",
        gen_d,
        TerminalEvent::Finished(AgentEvent::Finished {
            ok: true,
            error: None,
            session_allowed: BTreeSet::new(),
            new_permanent_rules: vec!["bash:pwd".to_owned()],
            run_usage: openagent_protocol::RunUsage::default(),
        }),
    )));
    let effects_d = coord.apply_bridge_batch(
        &SessionId::new("s1"),
        "run-D",
        bridge_d.drain(),
        &mut store,
        SessionViewState {
            session_id: &mut active_sid,
            messages: &mut active_msgs,
            plan: &mut active_plan,
            subagents: &mut active_subs,
            model: None,
        },
    );
    assert_eq!(store.data().allow_rules, Vec::<String>::new());
    assert!(!effects_d.bump_policy_generation);
    assert_eq!(coord.bridge_budget.used_bytes(), 0);

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn applied_run_ids_applies_usage_exactly_once_for_duplicate_run_id() -> std::io::Result<()> {
    use super::super::run_state::{RunCoordinator, SessionViewState};
    use openagent_protocol::RunUsage;
    use openagent_runtime::{
        AgentEvent, CancelHandle, LocalStore, RunEnvelope, RunEventBridge, TerminalEvent,
    };
    use std::collections::BTreeSet;
    use std::sync::mpsc;

    let dir = temp_store_dir("dup-run-id")?;
    let mut store = LocalStore::open(dir.clone());
    store.data_mut().sessions.push(test_session("s1", "gpt-4o"));

    let mut coord = RunCoordinator::default();
    let mut active_sid = Some(SessionId::new("s1"));
    let mut active_msgs = Vec::new();
    let mut active_plan = Vec::new();
    let mut active_subs = Vec::new();

    for _ in 0..2 {
        let cancel = CancelHandle::new();
        let (perm_tx, _perm_rx) = mpsc::channel();
        let (_done_tx, done_rx) = mpsc::channel();
        let policy_gen = coord.policy_epoch.live_generation().value();
        coord.start_run(
            SessionId::new("s1"),
            "run-dup".to_owned(),
            policy_gen,
            cancel,
            perm_tx,
            done_rx,
        );
        let bridge = RunEventBridge::with_budget(coord.bridge_budget.clone());
        assert!(bridge.push_terminal(RunEnvelope::new(
            "s1",
            "run-dup",
            policy_gen,
            TerminalEvent::Finished(AgentEvent::Finished {
                ok: true,
                error: None,
                session_allowed: BTreeSet::new(),
                new_permanent_rules: Vec::new(),
                run_usage: RunUsage {
                    run_id: String::new(),
                    turns: 1,
                    input_tokens: 100,
                    output_tokens: 50,
                    cost_usd: 0.25,
                    ..Default::default()
                },
            }),
        )));
        coord.apply_bridge_batch(
            &SessionId::new("s1"),
            "run-dup",
            bridge.drain(),
            &mut store,
            SessionViewState {
                session_id: &mut active_sid,
                messages: &mut active_msgs,
                plan: &mut active_plan,
                subagents: &mut active_subs,
                model: None,
            },
        );
    }

    let sess = &store.data().sessions[0];
    assert_eq!(sess.usage.total_runs, 1);
    assert_eq!(sess.usage.total_input_tokens, 100);
    assert_eq!(sess.usage.total_output_tokens, 50);
    assert_eq!(sess.applied_run_ids, vec!["run-dup".to_owned()]);
    assert_eq!(store.data().usage.total_requests, 1);
    assert_eq!(store.data().usage.total_tokens, 150);

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn applied_run_ids_reuses_max_200_and_documents_eviction() -> std::io::Result<()> {
    use super::super::run_state::{RunCoordinator, SessionViewState};
    use openagent_protocol::{MAX_APPLIED_RUN_IDS, RunUsage};
    use openagent_runtime::{
        AgentEvent, CancelHandle, LocalStore, RunEnvelope, RunEventBridge, TerminalEvent,
    };
    use std::collections::BTreeSet;
    use std::sync::mpsc;

    assert_eq!(MAX_APPLIED_RUN_IDS, 200);
    let dir = temp_store_dir("max-200-run-ids")?;
    let mut store = LocalStore::open(dir.clone());
    store.data_mut().sessions.push(test_session("s1", "gpt-4o"));

    let mut coord = RunCoordinator::default();
    let mut active_sid = Some(SessionId::new("s1"));
    let mut active_msgs = Vec::new();
    let mut active_plan = Vec::new();
    let mut active_subs = Vec::new();

    for i in 0..205 {
        let rid = format!("run-{i}");
        let cancel = CancelHandle::new();
        let (perm_tx, _perm_rx) = mpsc::channel();
        let (_done_tx, done_rx) = mpsc::channel();
        let policy_gen = coord.policy_epoch.live_generation().value();
        coord.start_run(
            SessionId::new("s1"),
            rid.clone(),
            policy_gen,
            cancel,
            perm_tx,
            done_rx,
        );
        let bridge = RunEventBridge::with_budget(coord.bridge_budget.clone());
        assert!(bridge.push_terminal(RunEnvelope::new(
            "s1",
            rid.clone(),
            policy_gen,
            TerminalEvent::Finished(AgentEvent::Finished {
                ok: true,
                error: None,
                session_allowed: BTreeSet::new(),
                new_permanent_rules: Vec::new(),
                run_usage: RunUsage {
                    run_id: rid.clone(),
                    input_tokens: 1,
                    ..Default::default()
                },
            }),
        )));
        coord.apply_bridge_batch(
            &SessionId::new("s1"),
            &rid,
            bridge.drain(),
            &mut store,
            SessionViewState {
                session_id: &mut active_sid,
                messages: &mut active_msgs,
                plan: &mut active_plan,
                subagents: &mut active_subs,
                model: None,
            },
        );
    }

    let sess = &store.data().sessions[0];
    assert_eq!(sess.applied_run_ids.len(), MAX_APPLIED_RUN_IDS);
    assert_eq!(
        sess.applied_run_ids.first().map(String::as_str),
        Some("run-5")
    );
    assert_eq!(
        sess.applied_run_ids.last().map(String::as_str),
        Some("run-204")
    );
    assert_eq!(sess.usage.total_runs, 205);

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn delete_and_restore_reject_send_prompt_and_refuse_on_worker_timeout() {
    use super::super::run_state::{PendingSessionOpKind, RunCoordinator};
    use openagent_runtime::CancelHandle;
    use std::sync::mpsc;
    use std::time::Duration;

    let mut coord = RunCoordinator::default();
    assert!(
        coord
            .begin_pending_op(SessionId::new("s1"), PendingSessionOpKind::Delete)
            .is_ok()
    );
    assert!(coord.check_session_action_allowed().is_err());
    coord.finish_pending_op();
    assert!(coord.check_session_action_allowed().is_ok());

    assert!(
        coord
            .begin_pending_op(SessionId::new("s1"), PendingSessionOpKind::Restore)
            .is_ok()
    );
    assert!(coord.check_session_action_allowed().is_err());
    coord.finish_pending_op();

    let cancel = CancelHandle::new();
    let (perm_tx, _perm_rx) = mpsc::channel();
    let (_never_sent_tx, never_done_rx) = mpsc::channel();
    coord.start_run(
        SessionId::new("s1"),
        "run-stuck".to_owned(),
        0,
        cancel,
        perm_tx,
        never_done_rx,
    );
    let workers = coord.take_session_workers(&SessionId::new("s1"));
    let wait_res = RunCoordinator::wait_for_workers(&workers, Duration::from_millis(20));
    assert!(wait_res.is_err());
}

#[test]
fn session_actions_blocked_during_pending_delete_or_restore() {
    use super::super::run_state::{PendingSessionOpKind, RunCoordinator};

    let mut coord = RunCoordinator::default();
    for kind in [PendingSessionOpKind::Delete, PendingSessionOpKind::Restore] {
        assert!(coord.begin_pending_op(SessionId::new("s1"), kind).is_ok());
        let blocked = coord.check_session_action_allowed();
        assert!(
            blocked.is_err(),
            "session actions must be blocked during {kind:?}"
        );
        coord.finish_pending_op();
        assert!(coord.check_session_action_allowed().is_ok());
    }
}

#[test]
fn stop_streaming_finalizes_interrupted_and_lingering_tools() -> std::io::Result<()> {
    use super::super::run_state::{RunCoordinator, SessionViewState};
    use openagent_protocol::ToolStatus;
    use openagent_runtime::{
        AgentEvent, CancelHandle, LocalStore, RunEnvelope, RunEventBridge, TerminalEvent,
    };
    use std::collections::BTreeSet;
    use std::sync::mpsc;

    let dir = temp_store_dir("stop-streaming")?;
    let mut store = LocalStore::open(dir.clone());
    store.data_mut().sessions.push(test_session("s1", "gpt-4o"));

    let mut coord = RunCoordinator::default();
    let cancel = CancelHandle::new();
    let (perm_tx, _perm_rx) = mpsc::channel();
    let (_done_tx, done_rx) = mpsc::channel();
    let policy_gen = coord.policy_epoch.live_generation().value();
    coord.start_run(
        SessionId::new("s1"),
        "run-1".to_owned(),
        policy_gen,
        cancel,
        perm_tx,
        done_rx,
    );

    let mut msg = empty_chat_msg("m1", "s1", true);
    msg.tool_calls.push(running_tool("tc1"));
    let mut active_msgs = vec![msg];
    let active_sid = Some(SessionId::new("s1"));

    coord.stop_streaming(&mut store, active_sid.as_ref(), &mut active_msgs);

    assert!(!coord.streaming);
    assert_eq!(coord.execution_state, AgentExecutionState::Interrupted);
    assert_eq!(
        store.data().sessions[0].last_state,
        AgentExecutionState::Interrupted
    );
    assert!(!active_msgs[0].is_streaming);
    assert_eq!(active_msgs[0].tool_calls[0].status, ToolStatus::Cancelled);

    let mut msg2 = empty_chat_msg("m2", "s1", true);
    msg2.tool_calls.push(running_tool("tc2"));
    active_msgs.push(msg2);
    let bridge = RunEventBridge::with_budget(coord.bridge_budget.clone());
    assert!(bridge.push_terminal(RunEnvelope::new(
        "s1",
        "run-1",
        policy_gen,
        TerminalEvent::Finished(AgentEvent::Finished {
            ok: true,
            error: None,
            session_allowed: BTreeSet::new(),
            new_permanent_rules: Vec::new(),
            run_usage: openagent_protocol::RunUsage::default(),
        }),
    )));
    let mut sid_mut = active_sid;
    let mut active_plan = Vec::new();
    let mut active_subs = Vec::new();
    coord.apply_bridge_batch(
        &SessionId::new("s1"),
        "run-1",
        bridge.drain(),
        &mut store,
        SessionViewState {
            session_id: &mut sid_mut,
            messages: &mut active_msgs,
            plan: &mut active_plan,
            subagents: &mut active_subs,
            model: None,
        },
    );
    assert_eq!(coord.execution_state, AgentExecutionState::Interrupted);
    assert_eq!(
        store.data().sessions[0].last_state,
        AgentExecutionState::Interrupted
    );
    assert_eq!(active_msgs[1].tool_calls[0].status, ToolStatus::Cancelled);

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn hook_executed_scoped_to_session_and_run_in_desktop() -> std::io::Result<()> {
    use super::super::run_state::{RunCoordinator, SessionViewState};
    use openagent_protocol::{HookExecutionRecord, HookId, HookTrigger};
    use openagent_runtime::{AgentEvent, CancelHandle, LocalStore, RunEnvelope, RunEventBridge};
    use std::sync::mpsc;

    let dir = temp_store_dir("hook-scoped")?;
    let mut store = LocalStore::open(dir.clone());
    store.data_mut().sessions.push(test_session("s1", "gpt-4o"));
    store.data_mut().sessions.push(test_session("s2", "gpt-4o"));

    let mut coord = RunCoordinator::default();
    let cancel1 = CancelHandle::new();
    let (ptx1, _prx1) = mpsc::channel();
    let (_dtx1, drx1) = mpsc::channel();
    let policy_gen = coord.policy_epoch.live_generation().value();
    coord.start_run(
        SessionId::new("s1"),
        "run-1".to_owned(),
        policy_gen,
        cancel1,
        ptx1,
        drx1,
    );

    let bridge = RunEventBridge::with_budget(coord.bridge_budget.clone());
    assert!(bridge.send_agent_event(
        &RunEnvelope::new("s1", "run-1", policy_gen, ()),
        AgentEvent::HookExecuted(HookExecutionRecord {
            hook_id: HookId::new("h1"),
            name: "lint-s1".to_owned(),
            trigger: HookTrigger::PostToolUse,
            ok: true,
            output: "ok".to_owned(),
            duration_ms: 5,
        }),
    ));
    let mut active_sid = Some(SessionId::new("s1"));
    let mut active_msgs = Vec::new();
    let mut active_plan = Vec::new();
    let mut active_subs = Vec::new();
    coord.apply_bridge_batch(
        &SessionId::new("s1"),
        "run-1",
        bridge.drain(),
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
    assert_eq!(coord.hooks_for_session_run("s1", "run-2"), []);
    assert_eq!(coord.hooks_for_session_run("s2", "run-1"), []);
    assert_eq!(
        coord.hooks_for_active(Some(&SessionId::new("s2"))),
        Vec::new()
    );

    // Starting run-2 on s1 isolates the active view from run-1's hooks.
    let cancel2 = CancelHandle::new();
    let (ptx2, _prx2) = mpsc::channel();
    let (_dtx2, drx2) = mpsc::channel();
    coord.start_run(
        SessionId::new("s1"),
        "run-2".to_owned(),
        policy_gen,
        cancel2,
        ptx2,
        drx2,
    );
    assert_eq!(
        coord.hooks_for_active(Some(&SessionId::new("s1"))),
        Vec::new()
    );
    coord.remove_hooks_for_session("s1");
    assert_eq!(coord.hooks_for_session_run("s1", "run-1"), []);

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn disconnect_without_terminal_sets_error_and_finalizes_lingering_tools() -> std::io::Result<()> {
    use super::super::run_state::{RunCoordinator, SessionViewState};
    use openagent_protocol::ToolStatus;
    use openagent_runtime::{CancelHandle, LocalStore, RunEventBridge};
    use std::sync::mpsc;

    let dir = temp_store_dir("disconnect-no-term")?;
    let mut store = LocalStore::open(dir.clone());
    store.data_mut().sessions.push(test_session("s1", "gpt-4o"));

    let mut coord = RunCoordinator::default();
    let cancel = CancelHandle::new();
    let (ptx, _prx) = mpsc::channel();
    let (_dtx, drx) = mpsc::channel();
    let policy_gen = coord.policy_epoch.live_generation().value();
    coord.start_run(
        SessionId::new("s1"),
        "run-1".to_owned(),
        policy_gen,
        cancel,
        ptx,
        drx,
    );

    let bridge = RunEventBridge::with_budget(coord.bridge_budget.clone());
    bridge.close();

    let mut msg = empty_chat_msg("m1", "s1", true);
    msg.tool_calls.push(running_tool("tc1"));
    let mut active_sid = Some(SessionId::new("s1"));
    let mut active_msgs = vec![msg];
    let mut active_plan = Vec::new();
    let mut active_subs = Vec::new();

    let effects = coord.apply_bridge_batch(
        &SessionId::new("s1"),
        "run-1",
        bridge.drain(),
        &mut store,
        SessionViewState {
            session_id: &mut active_sid,
            messages: &mut active_msgs,
            plan: &mut active_plan,
            subagents: &mut active_subs,
            model: None,
        },
    );

    assert!(effects.done);
    assert!(!coord.streaming);
    assert!(coord.active_run.is_none());
    assert_eq!(coord.execution_state, AgentExecutionState::Error);
    assert_eq!(
        store.data().sessions[0].last_state,
        AgentExecutionState::Error
    );
    assert!(!active_msgs[0].is_streaming);
    assert_eq!(active_msgs[0].tool_calls[0].status, ToolStatus::Error);

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
#[allow(clippy::panic)]
fn worker_panic_delivers_single_terminal_failed_event() {
    use super::super::turn::run_worker_with_catch_unwind;
    use openagent_runtime::{CancelHandle, RunEnvelope, RunEventBridge, TerminalEvent};
    use std::sync::mpsc;

    let bridge = RunEventBridge::new();
    let env = RunEnvelope::new("s1", "run-panic", 1, ());
    let cancel = CancelHandle::new();
    let (done_tx, done_rx) = mpsc::channel();

    run_worker_with_catch_unwind(&bridge, &env, &cancel, &done_tx, |_tx| {
        panic!("boom sk-or-v1-1234567890abcdef");
    });

    assert!(cancel.is_cancelled());
    assert!(done_rx.try_recv().is_ok());
    assert!(bridge.is_closed());
    let batch = bridge.drain();
    match batch.terminal {
        Some(RunEnvelope {
            run_id,
            payload: TerminalEvent::Failed { message },
            ..
        }) => {
            assert_eq!(run_id, "run-panic");
            assert!(message.contains("panicked"));
            assert!(!message.contains("1234567890"));
        }
        other => panic!("expected TerminalEvent::Failed, got {other:?}"),
    }
}
