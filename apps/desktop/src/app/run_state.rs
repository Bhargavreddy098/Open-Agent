//! Desktop run coordinator: `RunEnvelope` + `run_id` fencing, `pending-delete`/`pending-restore`
//! guards, scoped hook history, and bounded bridge drain application.

mod apply;

use super::startup::{finalize_lingering_tools, upsert_subagent_capped};
use openagent_protocol::policy::PolicyGeneration;
use openagent_protocol::{
    AgentExecutionState, ChatMessage, HookExecutionRecord, PermissionDecision, PermissionRequest,
    PermissionResponse, PlanStep, SessionId, SubagentRecord,
};
use openagent_runtime::gateway::handle::PolicyEpochHandle;
use openagent_runtime::{AggregateBridgeBudget, CancelHandle, LocalStore, RunEventBridge};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::time::{Duration, Instant};

const MAX_SCOPED_HOOK_RUNS: usize = 64;
const MAX_HOOKS_PER_RUN: usize = 30;
const WORKER_DISCONNECT_ERROR: &str =
    "Agent worker disconnected unexpectedly before completing the run.";

/// Pending destructive or transcript-rewriting session operation (`ER-C8`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PendingSessionOpKind {
    Delete,
    Restore,
    Compact,
}

impl PendingSessionOpKind {
    const fn label(self) -> &'static str {
        match self {
            Self::Delete => "delete",
            Self::Restore => "restore",
            Self::Compact => "compaction",
        }
    }
}

/// Explicit completion status reported by an in-flight background worker wait (`G-NEW-2`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WaitStatus {
    Done,
    TimedOut,
}

/// Fail-closed completion handle moved into a background worker-wait closure (`G-NEW-2`).
///
/// Signals [`WaitStatus::Done`] ONLY inside the background task after waited workers and
/// post-wait work finish cleanly. Dropping this handle without signaling (e.g. on panic
/// or unwind) disconnects the channel, which shutdown treats conservatively as timed out.
pub(crate) struct WorkerWaitSignal {
    tx: Option<Sender<WaitStatus>>,
}

impl WorkerWaitSignal {
    pub(crate) fn mark_done(&mut self) {
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(WaitStatus::Done);
        }
    }

    pub(crate) fn mark_timed_out(&mut self) {
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(WaitStatus::TimedOut);
        }
    }
}

/// Active session-level delete/restore operation blocking concurrent session mutations.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PendingSessionOp {
    pub(crate) session_id: SessionId,
    pub(crate) kind: PendingSessionOpKind,
}

/// Active turn identity and cancellation/permission endpoints.
pub(crate) struct ActiveRunState {
    pub(crate) session_id: SessionId,
    pub(crate) run_id: String,
    pub(crate) policy_generation: u64,
    pub(crate) cancelled: bool,
    pub(crate) cancel_handle: CancelHandle,
    pub(crate) permission_tx: Option<Sender<PermissionResponse>>,
}

/// Active UI session slices passed into [`RunCoordinator::apply_bridge_batch`].
pub(crate) struct SessionViewState<'a> {
    pub(crate) session_id: &'a mut Option<SessionId>,
    pub(crate) messages: &'a mut Vec<ChatMessage>,
    pub(crate) plan: &'a mut Vec<PlanStep>,
    pub(crate) subagents: &'a mut Vec<SubagentRecord>,
    pub(crate) model: Option<&'a str>,
}

/// Permission UI update emitted by [`RunCoordinator::apply_bridge_batch`].
#[derive(Debug, Default)]
pub(crate) enum PermissionUiUpdate {
    #[default]
    NoChange,
    Clear,
    Set(Box<PermissionRequest>),
}

/// Side-effect flags returned by [`RunCoordinator::apply_bridge_batch`] for GPUI execution.
#[derive(Debug, Default)]
pub(crate) struct DrainEffects {
    pub(crate) persist_active_messages: bool,
    pub(crate) save_store: bool,
    pub(crate) sync_views: bool,
    pub(crate) notice: Option<(String, bool)>,
    pub(crate) workspace_mutated: bool,
    pub(crate) permission_update: PermissionUiUpdate,
    pub(crate) reconcile_truncated: Option<(SessionId, String)>,
    pub(crate) bump_policy_generation: bool,
    pub(crate) done: bool,
}

/// Pure-Rust desktop run coordinator shared by `OpenAgentShell` and unit tests.
pub(crate) struct RunCoordinator {
    pub(crate) bridge_budget: AggregateBridgeBudget,
    pub(crate) active_run: Option<ActiveRunState>,
    pub(crate) active_bridge: Option<Arc<RunEventBridge>>,
    pub(crate) session_workers: BTreeMap<String, Vec<Receiver<()>>>,
    pub(crate) next_wait_id: u64,
    pub(crate) in_flight_waits: BTreeMap<u64, Receiver<WaitStatus>>,
    pub(crate) pending_session_op: Option<PendingSessionOp>,
    pub(crate) scoped_hooks: BTreeMap<(String, String), Vec<HookExecutionRecord>>,
    pub(crate) pending_permission_request: Option<PermissionRequest>,
    pub(crate) streaming: bool,
    pub(crate) execution_state: AgentExecutionState,
    pub(crate) session_allowed_tools: BTreeSet<String>,
    pub(crate) policy_epoch: PolicyEpochHandle,
    pub(crate) live_policy_generation: Arc<AtomicU64>,
}

impl Default for RunCoordinator {
    fn default() -> Self {
        let initial = PolicyGeneration::initial();
        Self::new(
            PolicyEpochHandle::new(initial),
            Arc::new(AtomicU64::new(initial.value())),
        )
    }
}

impl RunCoordinator {
    pub(crate) fn new(
        policy_epoch: PolicyEpochHandle,
        live_policy_generation: Arc<AtomicU64>,
    ) -> Self {
        Self {
            bridge_budget: AggregateBridgeBudget::default(),
            active_run: None,
            active_bridge: None,
            session_workers: BTreeMap::new(),
            next_wait_id: 0,
            in_flight_waits: BTreeMap::new(),
            pending_session_op: None,
            scoped_hooks: BTreeMap::new(),
            pending_permission_request: None,
            streaming: false,
            execution_state: AgentExecutionState::Idle,
            session_allowed_tools: BTreeSet::new(),
            policy_epoch,
            live_policy_generation,
        }
    }

    pub(crate) fn start_run(
        &mut self,
        session_id: SessionId,
        run_id: String,
        policy_generation: u64,
        cancel_handle: CancelHandle,
        permission_tx: Sender<PermissionResponse>,
        worker_done_rx: Receiver<()>,
    ) {
        self.register_worker_done(&session_id, worker_done_rx);
        self.streaming = true;
        self.execution_state = AgentExecutionState::Preparing;
        self.pending_permission_request = None;
        self.active_run = Some(ActiveRunState {
            session_id,
            run_id,
            policy_generation,
            cancelled: false,
            cancel_handle,
            permission_tx: Some(permission_tx),
        });
    }

    pub(crate) fn register_worker_done(
        &mut self,
        session_id: &SessionId,
        worker_done_rx: Receiver<()>,
    ) {
        let entry = self
            .session_workers
            .entry(session_id.as_str().to_owned())
            .or_default();
        entry.retain(|rx| matches!(rx.try_recv(), Err(TryRecvError::Empty)));
        entry.push(worker_done_rx);
    }

    pub(crate) fn set_active_bridge(&mut self, bridge: Arc<RunEventBridge>) {
        self.active_bridge = Some(bridge);
    }

    pub(crate) fn drain_all_workers(&mut self) -> Vec<Receiver<()>> {
        let mut all = Vec::new();
        for (_, mut list) in std::mem::take(&mut self.session_workers) {
            list.retain(|rx| matches!(rx.try_recv(), Err(TryRecvError::Empty)));
            all.extend(list);
        }
        all
    }

    pub(crate) fn drain_in_flight_waits(&mut self) -> Vec<Receiver<WaitStatus>> {
        let mut pending = Vec::new();
        for (_, rx) in std::mem::take(&mut self.in_flight_waits) {
            if !matches!(rx.try_recv(), Ok(WaitStatus::Done)) {
                pending.push(rx);
            }
        }
        pending
    }

    pub(crate) fn take_session_workers_for_wait(
        &mut self,
        session_id: &SessionId,
    ) -> (Vec<Receiver<()>>, u64, WorkerWaitSignal) {
        let workers = self.take_session_workers(session_id);
        let wait_id = self.next_wait_id;
        self.next_wait_id = self.next_wait_id.saturating_add(1);
        let (tx, rx) = std::sync::mpsc::channel();
        self.in_flight_waits.insert(wait_id, rx);
        (workers, wait_id, WorkerWaitSignal { tx: Some(tx) })
    }

    pub(crate) fn finish_session_worker_wait(&mut self, wait_id: u64) {
        self.in_flight_waits.remove(&wait_id);
    }

    pub(crate) fn take_session_workers(&mut self, session_id: &SessionId) -> Vec<Receiver<()>> {
        let mut list = self
            .session_workers
            .remove(session_id.as_str())
            .unwrap_or_default();
        list.retain(|rx| matches!(rx.try_recv(), Err(TryRecvError::Empty)));
        list
    }

    pub(crate) fn restore_session_workers(
        &mut self,
        session_id: &SessionId,
        workers: Vec<Receiver<()>>,
    ) {
        for rx in workers {
            self.register_worker_done(session_id, rx);
        }
    }

    pub(crate) fn check_session_action_allowed(&self) -> Result<(), String> {
        if let Some(op) = &self.pending_session_op {
            return Err(format!(
                "Session `{}` {} is in progress; please wait.",
                op.session_id.as_str(),
                op.kind.label()
            ));
        }
        Ok(())
    }

    pub(crate) fn begin_pending_op(
        &mut self,
        session_id: SessionId,
        kind: PendingSessionOpKind,
    ) -> Result<(), String> {
        self.check_session_action_allowed()?;
        self.pending_session_op = Some(PendingSessionOp { session_id, kind });
        Ok(())
    }

    pub(crate) fn finish_pending_op(&mut self) {
        self.pending_session_op = None;
    }

    /// Waits up to `timeout` for all tracked worker threads of a session to signal exit.
    ///
    /// Returns `Err` if any worker fails to finish before `timeout` elapses, enabling
    /// delete/restore callers to refuse cleanly with zero mutation (`ER-C8`).
    #[cfg(test)]
    pub(crate) fn wait_for_workers(
        receivers: &[Receiver<()>],
        timeout: Duration,
    ) -> Result<(), String> {
        let deadline = Instant::now() + timeout;
        for rx in receivers {
            match rx.try_recv() {
                Ok(()) | Err(TryRecvError::Disconnected) => continue,
                Err(TryRecvError::Empty) => {}
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err("Active worker did not finish before timeout.".to_owned());
            }
            match rx.recv_timeout(remaining) {
                Ok(()) | Err(RecvTimeoutError::Disconnected) => {}
                Err(RecvTimeoutError::Timeout) => {
                    return Err("Active worker did not finish before timeout.".to_owned());
                }
            }
        }
        Ok(())
    }

    /// Waits up to `timeout` for all owned worker receivers to complete, returning any
    /// still-running receivers inside `Err` so callers can re-register them (`CRIT-3`).
    pub(crate) fn wait_for_workers_retaining(
        receivers: Vec<Receiver<()>>,
        timeout: Duration,
    ) -> Result<(), (String, Vec<Receiver<()>>)> {
        let deadline = Instant::now() + timeout;
        let mut pending = Vec::new();
        for rx in receivers {
            match rx.try_recv() {
                Ok(()) | Err(TryRecvError::Disconnected) => continue,
                Err(TryRecvError::Empty) => {}
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                pending.push(rx);
                continue;
            }
            match rx.recv_timeout(remaining) {
                Ok(()) | Err(RecvTimeoutError::Disconnected) => {}
                Err(RecvTimeoutError::Timeout) => pending.push(rx),
            }
        }
        if pending.is_empty() {
            Ok(())
        } else {
            Err((
                "Active worker did not finish before timeout.".to_owned(),
                pending,
            ))
        }
    }

    pub(crate) fn hooks_for_session_run(
        &self,
        session_id: &str,
        run_id: &str,
    ) -> &[HookExecutionRecord] {
        self.scoped_hooks
            .iter()
            .find_map(|((sid, rid), list)| {
                (sid == session_id && rid == run_id).then_some(list.as_slice())
            })
            .unwrap_or(&[])
    }

    pub(crate) fn hooks_for_active(
        &self,
        active_session_id: Option<&SessionId>,
    ) -> Vec<HookExecutionRecord> {
        let Some(sid) = active_session_id else {
            return Vec::new();
        };
        if let Some(run) = &self.active_run
            && &run.session_id == sid
        {
            return self
                .hooks_for_session_run(sid.as_str(), &run.run_id)
                .to_vec();
        }
        let mut combined = Vec::new();
        for ((hook_sid, _), list) in &self.scoped_hooks {
            if hook_sid == sid.as_str() {
                combined.extend(list.iter().cloned());
            }
        }
        combined.truncate(MAX_HOOKS_PER_RUN);
        combined
    }

    pub(crate) fn remove_hooks_for_session(&mut self, session_id: &str) {
        self.scoped_hooks.retain(|(sid, _), _| sid != session_id);
    }

    fn record_hook(&mut self, session_id: &str, run_id: &str, rec: HookExecutionRecord) {
        let key = (session_id.to_owned(), run_id.to_owned());
        if !self.scoped_hooks.contains_key(&key) && self.scoped_hooks.len() >= MAX_SCOPED_HOOK_RUNS
        {
            let active_key = self
                .active_run
                .as_ref()
                .map(|r| (r.session_id.as_str().to_owned(), r.run_id.clone()));
            if let Some(evict_key) = self
                .scoped_hooks
                .keys()
                .find(|k| active_key.as_ref() != Some(*k))
                .cloned()
            {
                self.scoped_hooks.remove(&evict_key);
            }
        }
        let list = self.scoped_hooks.entry(key).or_default();
        list.insert(0, rec);
        list.truncate(MAX_HOOKS_PER_RUN);
    }

    pub(crate) fn deny_pending_permission(&mut self) {
        let pending = self.pending_permission_request.take();
        if let Some(tx) = self
            .active_run
            .as_mut()
            .and_then(|run| run.permission_tx.take())
        {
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

    pub(crate) fn stop_streaming(
        &mut self,
        store: &mut LocalStore,
        active_session_id: Option<&SessionId>,
        active_messages: &mut [ChatMessage],
    ) {
        let run_session_id = self.active_run.as_ref().map(|r| r.session_id.clone());
        if let Some(run) = self.active_run.as_mut() {
            run.cancelled = true;
            run.cancel_handle.cancel_no_unwind();
        }
        self.deny_pending_permission();
        self.streaming = false;
        self.execution_state = AgentExecutionState::Interrupted;

        let target_sid = run_session_id.as_ref().or(active_session_id);
        if let Some(sid) = target_sid {
            if let Some(sess) = store.data_mut().sessions.iter_mut().find(|s| &s.id == sid) {
                sess.last_state = AgentExecutionState::Interrupted;
            }
            if active_session_id == Some(sid) {
                finalize_lingering_tools(
                    active_messages,
                    false,
                    Some("Generation stopped by user."),
                );
            } else if let Some(msgs) = store.data_mut().messages.get_mut(sid.as_str()) {
                finalize_lingering_tools(msgs, false, Some("Generation stopped by user."));
            }
        } else {
            finalize_lingering_tools(active_messages, false, Some("Generation stopped by user."));
        }
    }

    pub(crate) fn resolve_permission(&mut self, decision: PermissionDecision) {
        let pending = self.pending_permission_request.take();
        if let Some(tx) = self
            .active_run
            .as_ref()
            .and_then(|run| run.permission_tx.as_ref())
        {
            let resp = pending.as_ref().map_or_else(
                || PermissionResponse::user_confirmed(decision, None),
                |req| {
                    PermissionResponse::user_confirmed(decision, req.policy_generation)
                        .with_identity(req)
                },
            );
            let _ = tx.send(resp);
        }
    }

    pub(crate) fn bump_policy_generation(
        &mut self,
        store: &mut LocalStore,
        active_session_id: Option<&SessionId>,
        active_messages: &mut [ChatMessage],
    ) -> bool {
        let next = self.policy_epoch.bump_and_cancel_all();
        self.live_policy_generation
            .store(next.value(), Ordering::Release);
        if self.streaming {
            self.stop_streaming(store, active_session_id, active_messages);
            return true;
        }
        false
    }
}
