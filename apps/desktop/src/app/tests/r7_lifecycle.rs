use super::super::automations::run_with_lease_then_signal;
use super::super::mcp::invalidate_workspace_instructions_cache;
use super::super::run_state::{PendingSessionOpKind, RunCoordinator};
use super::super::shutdown::{
    ShutdownConfig, ShutdownResources, StoreWriter, execute_ordered_shutdown,
};
use super::super::turn::run_worker_with_catch_unwind;
use super::SessionId;
use openagent_protocol::RunUsage;
use openagent_runtime::db::{SqliteStore, SqliteWriter};
use openagent_runtime::{
    AgentEvent, AggregateBridgeBudget, CancelHandle, HarnessNotice, HarnessNoticeKind,
    MAX_BRIDGE_BYTES, McpConnectionPool, PushOutcome, RunEnvelope, RunEventBridge, TerminalEvent,
};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

fn temp_dir(tag: &str) -> std::io::Result<PathBuf> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let dir = std::env::temp_dir().join(format!(
        "openagent-desktop-r7-{tag}-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

#[test]
fn crit3_timeout_retains_worker_handles_across_delete_restore_and_shutdown()
-> Result<(), Box<dyn std::error::Error>> {
    let dir = temp_dir("crit3-retain")?;
    let transcript_path = dir.join("transcript.json");
    let store_path = dir.join("store.json");
    std::fs::write(
        &transcript_path,
        b"[{\"role\":\"user\",\"content\":\"safe\"}]",
    )?;
    std::fs::write(&store_path, b"{\"sessions\":[\"s1\"]}")?;

    let mut coord = RunCoordinator::default();
    let sid = SessionId::new("s1");
    let (done_tx, done_rx) = mpsc::channel();
    let (ptx, _prx) = mpsc::channel();
    coord.start_run(
        sid.clone(),
        "run-hung".to_owned(),
        coord.policy_epoch.live_generation().value(),
        CancelHandle::new(),
        ptx,
        done_rx,
    );

    for attempt in 1..=2 {
        coord
            .begin_pending_op(sid.clone(), PendingSessionOpKind::Delete)
            .map_err(std::io::Error::other)?;
        let workers = coord.take_session_workers(&sid);
        assert_eq!(
            workers.len(),
            1,
            "delete attempt {attempt} must see hung worker"
        );
        let Err((_msg, remaining)) =
            RunCoordinator::wait_for_workers_retaining(workers, Duration::from_millis(20))
        else {
            return Err(format!("delete attempt {attempt} unexpectedly succeeded").into());
        };
        assert_eq!(remaining.len(), 1);
        coord.restore_session_workers(&sid, remaining);
        coord.finish_pending_op();
    }

    for attempt in 1..=2 {
        coord
            .begin_pending_op(sid.clone(), PendingSessionOpKind::Restore)
            .map_err(std::io::Error::other)?;
        let workers = coord.take_session_workers(&sid);
        assert_eq!(
            workers.len(),
            1,
            "restore attempt {attempt} must see hung worker"
        );
        let Err((_msg, remaining)) =
            RunCoordinator::wait_for_workers_retaining(workers, Duration::from_millis(20))
        else {
            return Err(format!("restore attempt {attempt} unexpectedly succeeded").into());
        };
        assert_eq!(remaining.len(), 1);
        coord.restore_session_workers(&sid, remaining);
        coord.finish_pending_op();
    }

    let writer = SqliteWriter::start(SqliteStore::open_in_memory()?)?;
    let sqlite_writer = Arc::new(Mutex::new(Some(writer)));
    let store_writer = StoreWriter::new();
    let mcp_pool = Arc::new(McpConnectionPool::new());
    let shutting_down = AtomicBool::new(false);
    let mut pending_perm = None;
    let session_workers = coord.drain_all_workers();
    let in_flight_waits = coord.drain_in_flight_waits();
    let report = execute_ordered_shutdown(
        ShutdownResources {
            shutting_down: &shutting_down,
            active_run: coord.active_run.as_mut(),
            pending_permission_request: &mut pending_perm,
            active_bridge: None,
            session_workers,
            in_flight_waits,
            background_jobs: Vec::new(),
            mcp_pool: &mcp_pool,
            store_writer: &store_writer,
            sqlite_writer: Some(&sqlite_writer),
            gateway_handle: None,
        },
        ShutdownConfig {
            worker_wait_timeout: Duration::from_millis(30),
            gateway_shutdown_timeout: Duration::from_secs(1),
            flush_telemetry: false,
        },
    );
    assert_eq!(report.timed_out_workers, 1);
    assert!(report.store_writer_gated);
    assert!(report.sqlite_kept_alive);
    assert!(!report.sqlite_joined);

    assert_eq!(
        std::fs::read(&transcript_path)?,
        b"[{\"role\":\"user\",\"content\":\"safe\"}]"
    );
    assert_eq!(std::fs::read(&store_path)?, b"{\"sessions\":[\"s1\"]}");

    let _ = done_tx.send(());
    drop(report.retained_sqlite);
    if let Ok(mut guard) = sqlite_writer.lock()
        && let Some(w) = guard.take()
    {
        w.shutdown();
    }
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
#[allow(clippy::panic)]
fn imp32a_worker_panic_cancels_child_token_and_oversized_notice_preserves_relay() {
    let bridge = RunEventBridge::new();
    let env = RunEnvelope::new("s1", "run-child-panic", 1, ());
    let parent_cancel = CancelHandle::new();
    let child_cancel = parent_cancel.clone();
    let (done_tx, done_rx) = mpsc::channel();
    run_worker_with_catch_unwind(&bridge, &env, &parent_cancel, &done_tx, move |_tx| {
        assert!(!child_cancel.is_cancelled());
        panic!("child worker boom");
    });
    assert!(parent_cancel.is_cancelled());
    assert!(done_rx.try_recv().is_ok());
    let batch = bridge.drain();
    assert!(matches!(
        batch.terminal,
        Some(RunEnvelope {
            payload: TerminalEvent::Failed { .. },
            ..
        })
    ));

    let notice_bridge = RunEventBridge::new();
    let notice_env = RunEnvelope::new("s1", "run-big-notice", 1, ());
    let notice_cancel = CancelHandle::new();
    let (nd_tx, nd_rx) = mpsc::channel();
    run_worker_with_catch_unwind(&notice_bridge, &notice_env, &notice_cancel, &nd_tx, |tx| {
        let _ = tx.send(AgentEvent::HarnessNotice(HarnessNotice {
            kind: HarnessNoticeKind::CrossStoreReconciliationPending,
            message: "x".repeat(MAX_BRIDGE_BYTES + 4096),
        }));
        let _ = tx.send(AgentEvent::Finished {
            ok: true,
            error: None,
            session_allowed: BTreeSet::new(),
            new_permanent_rules: Vec::new(),
            run_usage: RunUsage::default(),
        });
    });
    assert!(nd_rx.try_recv().is_ok());
    let nbatch = notice_bridge.drain();
    assert_eq!(nbatch.items.len(), 1);
    assert!(matches!(
        nbatch.terminal,
        Some(RunEnvelope {
            payload: TerminalEvent::Finished(_),
            ..
        })
    ));

    let tiny_bridge = RunEventBridge::with_limits(AggregateBridgeBudget::new(20), 4, 20, None);
    let tiny_env = RunEnvelope::new("s1", "run-tiny-bridge", 1, ());
    assert_eq!(
        tiny_bridge.send_agent_event_outcome(
            &tiny_env,
            AgentEvent::HarnessNotice(HarnessNotice {
                kind: HarnessNoticeKind::CrossStoreReconciliationPending,
                message: "too big for 20-byte bridge".to_owned(),
            }),
        ),
        PushOutcome::DroppedOversize
    );
    let tiny_cancel = CancelHandle::new();
    let (td_tx, td_rx) = mpsc::channel();
    run_worker_with_catch_unwind(&tiny_bridge, &tiny_env, &tiny_cancel, &td_tx, |tx| {
        let _ = tx.send(AgentEvent::HarnessNotice(HarnessNotice {
            kind: HarnessNoticeKind::CrossStoreReconciliationPending,
            message: "oversize dropped".to_owned(),
        }));
        let _ = tx.send(AgentEvent::Finished {
            ok: true,
            error: None,
            session_allowed: BTreeSet::new(),
            new_permanent_rules: Vec::new(),
            run_usage: RunUsage::default(),
        });
    });
    assert!(td_rx.try_recv().is_ok());
    let tbatch = tiny_bridge.drain();
    assert!(matches!(
        tbatch.terminal,
        Some(RunEnvelope {
            payload: TerminalEvent::Finished(_),
            ..
        })
    ));
}

#[test]
#[allow(clippy::panic)]
fn imp32b_lease_guard_drops_strictly_before_done_signal() -> Result<(), Box<dyn std::error::Error>>
{
    struct OrderGuard {
        events: Arc<Mutex<Vec<&'static str>>>,
        done_rx: Arc<Mutex<mpsc::Receiver<()>>>,
    }
    impl Drop for OrderGuard {
        fn drop(&mut self) {
            if let Ok(rx) = self.done_rx.lock() {
                assert!(
                    matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)),
                    "done_tx must NOT have fired before lease_guard dropped"
                );
            }
            if let Ok(mut g) = self.events.lock() {
                g.push("lease_dropped");
            }
        }
    }

    let events = Arc::new(Mutex::new(Vec::new()));
    let (done_tx, done_rx) = mpsc::channel();
    let done_rx = Arc::new(Mutex::new(done_rx));
    let guard = OrderGuard {
        events: Arc::clone(&events),
        done_rx: Arc::clone(&done_rx),
    };
    let val = run_with_lease_then_signal(done_tx, guard, || 42);
    assert_eq!(val, 42);
    assert_eq!(
        done_rx.lock().map_err(|_| "lock poisoned")?.try_recv(),
        Ok(())
    );
    assert_eq!(
        *events.lock().map_err(|_| "lock poisoned")?,
        vec!["lease_dropped"]
    );

    let panic_events = Arc::new(Mutex::new(Vec::new()));
    let (pdone_tx, pdone_rx) = mpsc::channel();
    let pdone_rx = Arc::new(Mutex::new(pdone_rx));
    let pguard = OrderGuard {
        events: Arc::clone(&panic_events),
        done_rx: Arc::clone(&pdone_rx),
    };
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        run_with_lease_then_signal(pdone_tx, pguard, || -> () {
            panic!("automation panic");
        });
    }));
    assert!(res.is_err());
    assert_eq!(
        pdone_rx.lock().map_err(|_| "lock poisoned")?.try_recv(),
        Ok(())
    );
    assert_eq!(
        *panic_events.lock().map_err(|_| "lock poisoned")?,
        vec!["lease_dropped"]
    );
    Ok(())
}

#[test]
fn min19_invalidate_workspace_instructions_clears_cache() {
    let mut cache = Some((
        PathBuf::from("/repo"),
        Some("stale instructions".to_owned()),
    ));
    invalidate_workspace_instructions_cache(&mut cache);
    assert!(cache.is_none());
}

#[test]
fn g_new_2_drain_all_workers_sees_in_flight_wait_lease() -> Result<(), Box<dyn std::error::Error>> {
    let mut coord = RunCoordinator::default();
    let sid = SessionId::new("s-wait");
    let (done_tx, done_rx) = mpsc::channel();
    let (ptx, _prx) = mpsc::channel();
    coord.start_run(
        sid.clone(),
        "run-wait".to_owned(),
        coord.policy_epoch.live_generation().value(),
        CancelHandle::new(),
        ptx,
        done_rx,
    );

    // Case 1: healthy background wait calls mark_done() before UI thread polls -> clean shutdown.
    let (workers, wait_id, mut wait_signal) = coord.take_session_workers_for_wait(&sid);
    assert_eq!(workers.len(), 1);
    let waits = coord.drain_in_flight_waits();
    assert_eq!(waits.len(), 1);
    wait_signal.mark_done();
    let writer = SqliteWriter::start(SqliteStore::open_in_memory()?)?;
    let sqlite_writer = Arc::new(Mutex::new(Some(writer)));
    let store_writer = StoreWriter::new();
    let mcp_pool = Arc::new(McpConnectionPool::new());
    let shutting_down = AtomicBool::new(false);
    let mut pending_perm = None;
    let ok_report = execute_ordered_shutdown(
        ShutdownResources {
            shutting_down: &shutting_down,
            active_run: None,
            pending_permission_request: &mut pending_perm,
            active_bridge: None,
            session_workers: Vec::new(),
            in_flight_waits: waits,
            background_jobs: Vec::new(),
            mcp_pool: &mcp_pool,
            store_writer: &store_writer,
            sqlite_writer: Some(&sqlite_writer),
            gateway_handle: None,
        },
        ShutdownConfig {
            worker_wait_timeout: Duration::from_millis(50),
            gateway_shutdown_timeout: Duration::from_secs(1),
            flush_telemetry: false,
        },
    );
    assert_eq!(ok_report.timed_out_workers, 0);
    assert!(!ok_report.store_writer_gated);
    assert!(ok_report.sqlite_joined);
    coord.finish_session_worker_wait(wait_id);

    // Case 2: background panic/unwind drops signal without mark_done -> fail-closed timeout!
    let (_w2, wait_id2, panic_signal) = coord.take_session_workers_for_wait(&sid);
    let waits2 = coord.drain_in_flight_waits();
    drop(panic_signal);
    let writer2 = SqliteWriter::start(SqliteStore::open_in_memory()?)?;
    let sqlite_writer2 = Arc::new(Mutex::new(Some(writer2)));
    let store_writer2 = StoreWriter::new();
    let shutting_down2 = AtomicBool::new(false);
    let mut pending_perm2 = None;
    let panic_report = execute_ordered_shutdown(
        ShutdownResources {
            shutting_down: &shutting_down2,
            active_run: None,
            pending_permission_request: &mut pending_perm2,
            active_bridge: None,
            session_workers: Vec::new(),
            in_flight_waits: waits2,
            background_jobs: Vec::new(),
            mcp_pool: &mcp_pool,
            store_writer: &store_writer2,
            sqlite_writer: Some(&sqlite_writer2),
            gateway_handle: None,
        },
        ShutdownConfig {
            worker_wait_timeout: Duration::from_millis(50),
            gateway_shutdown_timeout: Duration::from_secs(1),
            flush_telemetry: false,
        },
    );
    assert_eq!(panic_report.timed_out_workers, 1);
    assert!(panic_report.store_writer_gated);
    assert!(panic_report.sqlite_kept_alive);
    coord.finish_session_worker_wait(wait_id2);
    drop(panic_report.retained_sqlite);
    if let Ok(mut guard) = sqlite_writer2.lock()
        && let Some(w) = guard.take()
    {
        w.shutdown();
    }

    // Case 3: explicit mark_timed_out -> fail-closed timeout!
    let (_w3, wait_id3, mut timeout_signal) = coord.take_session_workers_for_wait(&sid);
    let waits3 = coord.drain_in_flight_waits();
    timeout_signal.mark_timed_out();
    let writer3 = SqliteWriter::start(SqliteStore::open_in_memory()?)?;
    let sqlite_writer3 = Arc::new(Mutex::new(Some(writer3)));
    let store_writer3 = StoreWriter::new();
    let shutting_down3 = AtomicBool::new(false);
    let mut pending_perm3 = None;
    let timeout_report = execute_ordered_shutdown(
        ShutdownResources {
            shutting_down: &shutting_down3,
            active_run: None,
            pending_permission_request: &mut pending_perm3,
            active_bridge: None,
            session_workers: Vec::new(),
            in_flight_waits: waits3,
            background_jobs: Vec::new(),
            mcp_pool: &mcp_pool,
            store_writer: &store_writer3,
            sqlite_writer: Some(&sqlite_writer3),
            gateway_handle: None,
        },
        ShutdownConfig {
            worker_wait_timeout: Duration::from_millis(50),
            gateway_shutdown_timeout: Duration::from_secs(1),
            flush_telemetry: false,
        },
    );
    assert_eq!(timeout_report.timed_out_workers, 1);
    assert!(timeout_report.store_writer_gated);
    assert!(timeout_report.sqlite_kept_alive);
    coord.finish_session_worker_wait(wait_id3);
    drop(timeout_report.retained_sqlite);
    if let Ok(mut guard) = sqlite_writer3.lock()
        && let Some(w) = guard.take()
    {
        w.shutdown();
    }

    let _ = done_tx.send(());
    Ok(())
}

#[test]
fn g_new_1_prepare_compacted_transcript_validates_without_mutating() {
    let bad = super::super::checkpoints::prepare_compacted_transcript("{not valid");
    assert!(bad.is_err());
    let not_array = super::super::checkpoints::prepare_compacted_transcript("{}");
    assert!(not_array.is_err());
}
