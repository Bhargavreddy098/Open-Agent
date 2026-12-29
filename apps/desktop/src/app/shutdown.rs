//! Ordered 8-step desktop shutdown and gated `StoreWriter` teardown.
//!
//! # Legacy `I15` Waived Limitation
//!
//! In `ExecutionMode::Legacy`, blocking SSE socket reads inside
//! `openagent_runtime::gateway::transport::events::spawn_line_reader` and
//! `transport::stream` cannot be forcibly interrupted until the underlying
//! socket times out or the peer closes (`I15`). During shutdown, Step 4 bounds
//! the worker wait to `2s`, and Steps 5–6 gate `StoreWriter` and keep
//! `SqliteWriter` alive if any worker outlives the wait window. This `I15`
//! blocking reader-thread leak is a `Legacy`-only waived limitation until
//! Phase 6 retires `Legacy`.

use super::BackgroundJob;
use super::run_state::{ActiveRunState, WaitStatus};
use openagent_protocol::{PermissionDecision, PermissionRequest, PermissionResponse};
use openagent_runtime::db::SqliteWriter;
use openagent_runtime::{GatewayRuntimeHandle, McpConnectionPool, RunEventBridge, telemetry};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, TryRecvError};
use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

const DEFAULT_WORKER_WAIT_TIMEOUT: Duration = Duration::from_secs(2);
const DEFAULT_GATEWAY_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(3);

type RetainedSqliteWriterSlot = Arc<Mutex<Option<SqliteWriter>>>;

static RETAINED_SQLITE_ON_TIMEOUT: OnceLock<Mutex<Vec<RetainedSqliteWriterSlot>>> = OnceLock::new();

pub(crate) fn retain_sqlite_writer_on_timeout(writer: RetainedSqliteWriterSlot) {
    let bucket = RETAINED_SQLITE_ON_TIMEOUT.get_or_init(|| Mutex::new(Vec::new()));
    if let Ok(mut guard) = bucket.lock() {
        guard.push(writer);
    }
}

/// Serialized `store.json` write gate preventing timed-out background workers
/// from overwriting persistence after ordered shutdown begins.
#[derive(Clone, Default)]
pub(crate) struct StoreWriter {
    inner: Arc<StoreWriterInner>,
}

#[derive(Default)]
struct StoreWriterState {
    in_flight: usize,
}

#[derive(Default)]
struct StoreWriterInner {
    shutting_down: AtomicBool,
    gated: AtomicBool,
    skipped_writes: AtomicUsize,
    state: Mutex<StoreWriterState>,
    cv: Condvar,
}

struct InFlightGuard<'a>(&'a StoreWriterInner);

impl Drop for InFlightGuard<'_> {
    fn drop(&mut self) {
        let mut state = self.0.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.in_flight = state.in_flight.saturating_sub(1);
        drop(state);
        self.0.cv.notify_all();
    }
}

impl StoreWriter {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn is_gated(&self) -> bool {
        self.inner.gated.load(Ordering::Acquire)
    }

    #[cfg(test)]
    pub(crate) fn skipped_write_count(&self) -> usize {
        self.inner.skipped_writes.load(Ordering::Acquire)
    }

    pub(crate) fn gate_on_timeout(&self) {
        self.inner.shutting_down.store(true, Ordering::Release);
        self.inner.gated.store(true, Ordering::Release);
        self.inner.cv.notify_all();
    }

    pub(crate) fn write_with<F>(&self, op: F) -> Result<bool, String>
    where
        F: FnOnce() -> Result<(), String>,
    {
        let _in_flight_guard = {
            let mut state = self
                .inner
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            while state.in_flight > 0 {
                if self.inner.gated.load(Ordering::Acquire)
                    || self.inner.shutting_down.load(Ordering::Acquire)
                {
                    self.inner.skipped_writes.fetch_add(1, Ordering::AcqRel);
                    return Ok(false);
                }
                state = self
                    .inner
                    .cv
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner);
            }
            if self.inner.gated.load(Ordering::Acquire)
                || self.inner.shutting_down.load(Ordering::Acquire)
            {
                self.inner.skipped_writes.fetch_add(1, Ordering::AcqRel);
                return Ok(false);
            }
            state.in_flight += 1;
            InFlightGuard(&self.inner)
        };
        op()?;
        Ok(true)
    }

    pub(crate) fn flush(&self, timeout: Duration) -> bool {
        self.inner.shutting_down.store(true, Ordering::Release);
        self.inner.cv.notify_all();
        let deadline = Instant::now() + timeout;
        let mut state = self
            .inner
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        while state.in_flight > 0 {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return false;
            }
            let (next_state, wait_res) = self
                .inner
                .cv
                .wait_timeout(state, remaining)
                .unwrap_or_else(PoisonError::into_inner);
            state = next_state;
            if wait_res.timed_out() && state.in_flight > 0 {
                return false;
            }
        }
        !self.is_gated()
    }
}

/// Configurable timeouts and telemetry behavior for [`execute_ordered_shutdown`].
#[derive(Clone, Copy, Debug)]
pub(crate) struct ShutdownConfig {
    pub(crate) worker_wait_timeout: Duration,
    pub(crate) gateway_shutdown_timeout: Duration,
    pub(crate) flush_telemetry: bool,
}

impl Default for ShutdownConfig {
    fn default() -> Self {
        Self {
            worker_wait_timeout: DEFAULT_WORKER_WAIT_TIMEOUT,
            gateway_shutdown_timeout: DEFAULT_GATEWAY_SHUTDOWN_TIMEOUT,
            flush_telemetry: true,
        }
    }
}

/// Summary returned by [`execute_ordered_shutdown`].
#[derive(Default)]
pub(crate) struct ShutdownReport {
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) already_shutting_down: bool,
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) timed_out_workers: usize,
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) store_writer_gated: bool,
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) sqlite_kept_alive: bool,
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) sqlite_joined: bool,
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) gateway_shut_down: Option<bool>,
    pub(crate) retained_sqlite: Option<RetainedSqliteWriterSlot>,
}

/// Borrowed handles coordinated by the 8-step ordered shutdown sequence.
pub(crate) struct ShutdownResources<'a> {
    pub(crate) shutting_down: &'a AtomicBool,
    pub(crate) active_run: Option<&'a mut ActiveRunState>,
    pub(crate) pending_permission_request: &'a mut Option<PermissionRequest>,
    pub(crate) active_bridge: Option<&'a Arc<RunEventBridge>>,
    pub(crate) session_workers: Vec<Receiver<()>>,
    pub(crate) in_flight_waits: Vec<Receiver<WaitStatus>>,
    pub(crate) background_jobs: Vec<BackgroundJob>,
    pub(crate) mcp_pool: &'a Arc<McpConnectionPool>,
    pub(crate) store_writer: &'a StoreWriter,
    pub(crate) sqlite_writer: Option<&'a Arc<Mutex<Option<SqliteWriter>>>>,
    pub(crate) gateway_handle: Option<&'a GatewayRuntimeHandle>,
}

fn wait_for_worker_receivers(
    receivers: &[Receiver<()>],
    in_flight_waits: &[Receiver<WaitStatus>],
    timeout: Duration,
) -> usize {
    let deadline = Instant::now() + timeout;
    let mut timed_out = 0usize;
    for rx in receivers {
        match rx.try_recv() {
            Ok(()) | Err(TryRecvError::Disconnected) => continue,
            Err(TryRecvError::Empty) => {}
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            timed_out += 1;
            continue;
        }
        match rx.recv_timeout(remaining) {
            Ok(()) | Err(RecvTimeoutError::Disconnected) => {}
            Err(RecvTimeoutError::Timeout) => {
                timed_out += 1;
            }
        }
    }
    for rx in in_flight_waits {
        match rx.try_recv() {
            Ok(WaitStatus::Done) => continue,
            Ok(WaitStatus::TimedOut) | Err(TryRecvError::Disconnected) => {
                timed_out += 1;
                continue;
            }
            Err(TryRecvError::Empty) => {}
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            timed_out += 1;
            continue;
        }
        match rx.recv_timeout(remaining) {
            Ok(WaitStatus::Done) => {}
            Ok(WaitStatus::TimedOut)
            | Err(RecvTimeoutError::Disconnected | RecvTimeoutError::Timeout) => {
                timed_out += 1;
            }
        }
    }
    timed_out
}

/// Executes the 8-step ordered desktop shutdown sequence:
/// 1. Cancel active turn, automations, hooks, and managed catalog sync.
/// 2. Close active `RunEventBridge`.
/// 3. Shut down MCP pool (`try_lock()`).
/// 4. Wait up to `config.worker_wait_timeout` (`2s` default) for active workers.
/// 5. If any worker timed out, gate `StoreWriter` teardown and keep `SqliteWriter` alive.
/// 6. If all workers finished, flush `StoreWriter` and drain & join `SqliteWriter` cleanly.
/// 7. Shut down `GatewayRuntimeHandle` within bounded timeout.
/// 8. Flush telemetry and release remaining locks.
pub(crate) fn execute_ordered_shutdown(
    res: ShutdownResources<'_>,
    config: ShutdownConfig,
) -> ShutdownReport {
    if res.shutting_down.swap(true, Ordering::AcqRel) {
        return ShutdownReport {
            already_shutting_down: true,
            ..ShutdownReport::default()
        };
    }

    // Step 1: Cancel active turn, pending permission, automations, hooks, and managed sync.
    let pending = res.pending_permission_request.take();
    if let Some(run) = res.active_run {
        run.cancelled = true;
        run.cancel_handle.cancel_no_unwind();
        if let Some(tx) = run.permission_tx.take() {
            let resp = pending.as_ref().map_or_else(
                || PermissionResponse::new(PermissionDecision::Deny, None),
                |req| {
                    PermissionResponse::new(PermissionDecision::Deny, req.policy_generation)
                        .with_identity(req)
                },
            );
            let _ = tx.send(resp);
        }
    }
    for job in &res.background_jobs {
        job.cancel.cancel_no_unwind();
    }

    // Step 2: Close active RunEventBridge to unblock any worker waiting on full queue.
    if let Some(bridge) = res.active_bridge {
        bridge.close();
    }

    // Step 3: Shut down MCP pool without blocking on busy HTTP slots (`try_lock()`).
    res.mcp_pool.shutdown_all();

    // Step 4: Wait up to worker_wait_timeout (2s default) for active workers.
    let mut receivers = res.session_workers;
    receivers.extend(res.background_jobs.into_iter().map(|job| job.done));
    let timed_out_workers =
        wait_for_worker_receivers(&receivers, &res.in_flight_waits, config.worker_wait_timeout);

    // Step 5 & Step 6: Gate StoreWriter & retain SqliteWriter on timeout, or drain & join cleanly.
    let mut store_writer_gated = false;
    let mut sqlite_kept_alive = false;
    let mut sqlite_joined = false;
    let mut retained_sqlite = None;

    if timed_out_workers > 0 {
        res.store_writer.gate_on_timeout();
        store_writer_gated = true;
        if let Some(writer_arc) = res.sqlite_writer {
            retained_sqlite = Some(Arc::clone(writer_arc));
            sqlite_kept_alive = true;
        }
        eprintln!(
            "[shutdown] {timed_out_workers} worker(s) exceeded {:?} wait; gated StoreWriter and kept SQLite writer alive.",
            config.worker_wait_timeout
        );
    } else if !res.store_writer.flush(config.worker_wait_timeout) {
        res.store_writer.gate_on_timeout();
        store_writer_gated = true;
        if let Some(writer_arc) = res.sqlite_writer {
            retained_sqlite = Some(Arc::clone(writer_arc));
            sqlite_kept_alive = true;
        }
        eprintln!(
            "[shutdown] StoreWriter flush exceeded {:?} wait; gated StoreWriter and kept SQLite writer alive.",
            config.worker_wait_timeout
        );
    } else if let Some(writer_arc) = res.sqlite_writer
        && let Ok(mut guard) = writer_arc.lock()
        && let Some(writer) = guard.take()
    {
        writer.shutdown();
        sqlite_joined = true;
    }

    // Step 7: Shut down GatewayRuntimeHandle within bounded timeout.
    let gateway_shut_down = res
        .gateway_handle
        .map(|handle| handle.shutdown(config.gateway_shutdown_timeout));

    // Step 8: Flush telemetry and release remaining locks.
    if config.flush_telemetry {
        telemetry::flush_telemetry();
    }

    ShutdownReport {
        already_shutting_down: false,
        timed_out_workers,
        store_writer_gated,
        sqlite_kept_alive,
        sqlite_joined,
        gateway_shut_down,
        retained_sqlite,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openagent_runtime::db::{AttemptRecord, AttemptState, RetryClass, SqliteStore};
    use openagent_runtime::{
        CancelHandle, ExecutionMode, GatewayRuntimeConfig, GatewayRuntimeLimits,
    };
    use std::sync::{Barrier, mpsc};

    fn temp_test_dir(tag: &str) -> std::io::Result<std::path::PathBuf> {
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

    #[test]
    fn shutdown_gates_store_writer_and_keeps_sqlite_alive_on_timed_out_worker()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = temp_test_dir("shutdown-gate")?;
        let store_path = dir.join("store.json");
        std::fs::write(&store_path, b"{\"initial\":true}")?;

        let writer = SqliteWriter::start(SqliteStore::open_in_memory()?)?;
        let sqlite_handle = writer.handle();
        let sqlite_writer = Arc::new(Mutex::new(Some(writer)));
        let store_writer = StoreWriter::new();
        let mcp_pool = Arc::new(McpConnectionPool::new());
        let gateway_handle = GatewayRuntimeHandle::start(GatewayRuntimeConfig {
            limits: GatewayRuntimeLimits::default(),
            execution_mode: ExecutionMode::Legacy,
        })?;
        let bridge = Arc::new(RunEventBridge::new());
        let shutting_down = AtomicBool::new(false);

        let barrier = Arc::new(Barrier::new(2));
        let worker_barrier = Arc::clone(&barrier);
        let worker_store_writer = store_writer.clone();
        let worker_sqlite_handle = sqlite_handle.clone();
        let worker_store_path = store_path.clone();
        let worker_cancel = CancelHandle::new();
        let (done_tx, done_rx) = mpsc::channel();
        let worker_wrote = Arc::new(AtomicBool::new(false));
        let worker_wrote_bg = Arc::clone(&worker_wrote);
        let worker_sqlite_ok = Arc::new(AtomicBool::new(false));
        let worker_sqlite_ok_bg = Arc::clone(&worker_sqlite_ok);

        let worker_join = std::thread::spawn(move || {
            worker_barrier.wait();
            let wrote = worker_store_writer
                .write_with(|| {
                    std::fs::write(&worker_store_path, b"{\"corrupted_by_late_worker\":true}")
                        .map_err(|e| e.to_string())
                })
                .unwrap_or(false);
            worker_wrote_bg.store(wrote, Ordering::Release);
            let sqlite_alive = !worker_sqlite_handle.is_stopped()
                && worker_sqlite_handle
                    .exec(|db| db.schema_version().map(|_| ()))
                    .is_ok();
            worker_sqlite_ok_bg.store(sqlite_alive, Ordering::Release);
            let _ = done_tx.send(());
        });

        let mut pending_perm = None;
        let report = execute_ordered_shutdown(
            ShutdownResources {
                shutting_down: &shutting_down,
                active_run: None,
                pending_permission_request: &mut pending_perm,
                active_bridge: Some(&bridge),
                session_workers: Vec::new(),
                in_flight_waits: Vec::new(),
                background_jobs: vec![BackgroundJob {
                    cancel: worker_cancel.clone(),
                    done: done_rx,
                }],
                mcp_pool: &mcp_pool,
                store_writer: &store_writer,
                sqlite_writer: Some(&sqlite_writer),
                gateway_handle: Some(&gateway_handle),
            },
            ShutdownConfig {
                worker_wait_timeout: Duration::from_millis(60),
                gateway_shutdown_timeout: Duration::from_secs(2),
                flush_telemetry: false,
            },
        );

        assert!(worker_cancel.is_cancelled());
        assert!(bridge.is_closed());
        assert!(!report.already_shutting_down);
        assert_eq!(report.timed_out_workers, 1);
        assert!(report.store_writer_gated);
        assert!(report.sqlite_kept_alive);
        assert!(!report.sqlite_joined);
        assert_eq!(report.gateway_shut_down, Some(true));
        assert!(store_writer.is_gated());
        assert!(!sqlite_handle.is_stopped());

        let mut dummy_perm = None;
        let second = execute_ordered_shutdown(
            ShutdownResources {
                shutting_down: &shutting_down,
                active_run: None,
                pending_permission_request: &mut dummy_perm,
                active_bridge: None,
                session_workers: Vec::new(),
                in_flight_waits: Vec::new(),
                background_jobs: Vec::new(),
                mcp_pool: &mcp_pool,
                store_writer: &store_writer,
                sqlite_writer: Some(&sqlite_writer),
                gateway_handle: Some(&gateway_handle),
            },
            ShutdownConfig {
                worker_wait_timeout: Duration::from_millis(10),
                gateway_shutdown_timeout: Duration::from_secs(1),
                flush_telemetry: false,
            },
        );
        assert!(second.already_shutting_down);

        barrier.wait();
        worker_join
            .join()
            .map_err(|_| "worker panicked after shutdown")?;

        assert!(!worker_wrote.load(Ordering::Acquire));
        assert!(store_writer.skipped_write_count() >= 1);
        assert!(worker_sqlite_ok.load(Ordering::Acquire));
        assert_eq!(
            std::fs::read(&store_path)?,
            b"{\"initial\":true}",
            "timed-out worker must not overwrite store.json after shutdown gates StoreWriter"
        );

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
    fn startup_reconciles_stranded_prepared_attempts_into_warnings()
    -> Result<(), Box<dyn std::error::Error>> {
        use super::super::startup::open_sqlite_authority_with_writer;

        let dir = temp_test_dir("startup-reconcile")?;
        let db_path = dir.join("openagent.sqlite");
        {
            let mut db = SqliteStore::open(&db_path)?;
            db.prepare_attempt(&AttemptRecord {
                attempt_id: "att-stranded".to_owned(),
                run_id: "run-crash".to_owned(),
                agent_scope: "main".to_owned(),
                logical_turn_id: Some(1),
                tool_call_id: Some("tc-stranded".to_owned()),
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
                created_at: 10,
                updated_at: 10,
            })?;
        }

        let mut warnings = Vec::new();
        let (writer_opt, handle_opt, blocked, integrity_failed) =
            open_sqlite_authority_with_writer(&db_path, &mut warnings);
        assert!(blocked.is_none());
        assert!(!integrity_failed);
        let handle = handle_opt.ok_or("expected SqliteWriterHandle")?;
        assert!(
            warnings
                .iter()
                .any(|w| w.contains("att-stranded") && w.contains("failed_pre_dispatch")),
            "expected startup_warnings to report reconciled attempt, got {warnings:?}"
        );
        let row = handle
            .exec(|db| db.attempt_by_id("att-stranded"))?
            .ok_or("expected att-stranded row")?;
        assert_eq!(row.state, AttemptState::FailedPreDispatch);
        if let Some(writer) = writer_opt {
            writer.shutdown();
        }
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn imp32d_store_writer_flush_bounds_timeout_and_blocks_late_writes_after_clean_shutdown()
    -> Result<(), Box<dyn std::error::Error>> {
        // Part 1: flush(timeout) must return false boundedly when a write hangs past timeout.
        let writer = StoreWriter::new();
        let entered = Arc::new(Barrier::new(2));
        let release = Arc::new(Barrier::new(2));
        let entered_bg = Arc::clone(&entered);
        let release_bg = Arc::clone(&release);
        let writer_bg = writer.clone();
        let handle = std::thread::spawn(move || {
            writer_bg.write_with(|| {
                entered_bg.wait();
                release_bg.wait();
                Ok(())
            })
        });

        entered.wait();
        let writer_flush = writer.clone();
        let (flush_tx, flush_rx) = mpsc::channel();
        let flush_thread = std::thread::spawn(move || {
            let start = Instant::now();
            let flushed = writer_flush.flush(Duration::from_millis(60));
            let _ = flush_tx.send((flushed, start.elapsed()));
        });
        let flush_res = flush_rx.recv_timeout(Duration::from_millis(400));
        release.wait();
        assert_eq!(handle.join().map_err(|_| "writer panicked")?, Ok(true));
        let _ = flush_thread.join();
        let (flushed, elapsed) = flush_res
            .map_err(|_| "flush ignored timeout deadline and blocked while write was in flight")?;
        assert!(
            !flushed,
            "flush must return false when an in-flight write exceeds timeout"
        );
        assert!(
            elapsed < Duration::from_secs(1),
            "flush ignored timeout deadline: elapsed={elapsed:?}"
        );

        // Part 2: clean shutdown via flush() sets shutting_down so late writes return Ok(false).
        let clean_writer = StoreWriter::new();
        assert!(clean_writer.flush(Duration::from_millis(50)));
        let wrote_after_flush = clean_writer.write_with(|| Ok(()))?;
        assert!(
            !wrote_after_flush,
            "write_with must return Ok(false) after clean shutdown flush()"
        );
        Ok(())
    }

    #[test]
    fn shutdown_gates_and_retains_sqlite_when_store_writer_flush_times_out()
    -> Result<(), Box<dyn std::error::Error>> {
        let writer = StoreWriter::new();
        let entered = Arc::new(Barrier::new(2));
        let release = Arc::new(Barrier::new(2));
        let entered_bg = Arc::clone(&entered);
        let release_bg = Arc::clone(&release);
        let writer_bg = writer.clone();
        let handle = std::thread::spawn(move || {
            writer_bg.write_with(|| {
                entered_bg.wait();
                release_bg.wait();
                Ok(())
            })
        });

        entered.wait();
        let sqlite_writer = Arc::new(Mutex::new(Some(SqliteWriter::start(
            SqliteStore::open_in_memory()?,
        )?)));
        let mcp_pool = Arc::new(McpConnectionPool::new());
        let shutting_down = AtomicBool::new(false);
        let mut pending_perm = None;
        let report = execute_ordered_shutdown(
            ShutdownResources {
                shutting_down: &shutting_down,
                active_run: None,
                pending_permission_request: &mut pending_perm,
                active_bridge: None,
                session_workers: Vec::new(),
                in_flight_waits: Vec::new(),
                background_jobs: Vec::new(),
                mcp_pool: &mcp_pool,
                store_writer: &writer,
                sqlite_writer: Some(&sqlite_writer),
                gateway_handle: None,
            },
            ShutdownConfig {
                worker_wait_timeout: Duration::from_millis(50),
                gateway_shutdown_timeout: Duration::from_secs(1),
                flush_telemetry: false,
            },
        );
        assert_eq!(report.timed_out_workers, 0);
        assert!(report.store_writer_gated);
        assert!(report.sqlite_kept_alive);
        assert!(!report.sqlite_joined);
        assert!(writer.is_gated());

        release.wait();
        assert_eq!(handle.join().map_err(|_| "writer panicked")?, Ok(true));
        drop(report.retained_sqlite);
        if let Ok(mut guard) = sqlite_writer.lock()
            && let Some(w) = guard.take()
        {
            w.shutdown();
        }
        Ok(())
    }
}
