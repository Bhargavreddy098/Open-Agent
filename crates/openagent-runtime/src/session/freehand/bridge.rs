//! Bounded GPUI event bridge (`RunEventBridge`) with count, per-run byte, and
//! app-wide aggregate byte caps, tail-only delta coalescing, display-only tool
//! truncation, dedicated approval slot, and strictly once-delivered terminal slot.
//!
//! **Honest admission-permit note (`HR5-7`):** If a minimized or stalled UI
//! stops calling [`RunEventBridge::drain`], a worker thread pushing a
//! non-coalesceable [`ControlEvent`] blocks on the bridge condition variable
//! until drained, closed, or cancelled, which can hold an LLM admission permit
//! until cancel or stall timeout.

mod display;
mod types;

pub use types::{
    AggregateBridgeBudget, BridgeItem, ControlEvent, DeltaKind, DrainedBridgeBatch, PushOutcome,
    RunEnvelope, TerminalEvent,
};

use crate::agent::AgentEvent;
use crate::gateway::handle::CancelObserver;
use display::{
    estimate_control_bytes, floor_char_boundary, truncate_harness_notice_for_display,
    truncate_tool_update_for_display,
};
use std::collections::{HashSet, VecDeque};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// Maximum number of non-coalesceable control items buffered per run bridge.
pub const MAX_CONTROL_ITEMS: usize = 128;
/// Maximum UTF-8 byte length of a single coalesced [`BridgeItem::Delta`] payload.
pub const MAX_DELTA_COALESCE_BYTES: usize = 64 * 1024;
/// Maximum retained UTF-8/estimated bytes per [`RunEventBridge`] instance.
pub const MAX_BRIDGE_BYTES: usize = 4 * 1024 * 1024;
/// Maximum retained bytes across all active [`RunEventBridge`] instances app-wide.
pub const AGGREGATE_UI_BRIDGE_BYTES: usize = 16 * 1024 * 1024;
/// Maximum estimated UTF-8 bytes for a single [`ControlEvent::ToolUpdate`] display payload.
/// Authoritative `transcript.json` on disk remains lossless.
pub const MAX_DISPLAY_TOOL_UPDATE_BYTES: usize = 64 * 1024;
/// Maximum UTF-8 bytes for a single [`AgentEvent::HarnessNotice`] display message.
pub const MAX_DISPLAY_NOTICE_BYTES: usize = 64 * 1024;

const MAX_TRACKED_TRUNCATED_MESSAGES: usize = 256;
const CANCEL_POLL_SLICE: Duration = Duration::from_millis(25);

#[derive(Debug, Default)]
struct BridgeState {
    timeline: VecDeque<RunEnvelope<BridgeItem>>,
    control_items: usize,
    retained_bytes: usize,
    approval: Option<RunEnvelope<AgentEvent>>,
    terminal: Option<RunEnvelope<TerminalEvent>>,
    terminal_recorded: bool,
    batch_preview_truncated: bool,
    truncated_messages: HashSet<(String, String, String)>,
    any_truncated_overflow: bool,
    closed: bool,
}

impl BridgeState {
    fn record_truncation(&mut self, session_id: &str, run_id: &str, message_id: &str) {
        self.batch_preview_truncated = true;
        if self.truncated_messages.len() < MAX_TRACKED_TRUNCATED_MESSAGES {
            self.truncated_messages.insert((
                session_id.to_owned(),
                run_id.to_owned(),
                message_id.to_owned(),
            ));
        } else {
            self.any_truncated_overflow = true;
        }
    }

    fn mark_delta_truncated(&mut self, session_id: &str, run_id: &str, message_id: &str) {
        self.record_truncation(session_id, run_id, message_id);
        if let Some(RunEnvelope {
            session_id: ts,
            run_id: tr,
            payload:
                BridgeItem::Delta {
                    message_id: tm,
                    preview_truncated,
                    ..
                },
            ..
        }) = self.timeline.back_mut()
            && ts == session_id
            && tr == run_id
            && tm == message_id
        {
            *preview_truncated = true;
        }
    }

    fn consume_truncation(&mut self, session_id: &str, run_id: &str, message_id: &str) -> bool {
        let key = (
            session_id.to_owned(),
            run_id.to_owned(),
            message_id.to_owned(),
        );
        self.truncated_messages.remove(&key) || self.any_truncated_overflow
    }
}

/// Bounded per-run event bridge between background worker threads and the GPUI UI loop.
pub struct RunEventBridge {
    state: Mutex<BridgeState>,
    cv: Arc<Condvar>,
    budget: AggregateBridgeBudget,
    max_control_items: usize,
    max_bridge_bytes: usize,
    cancel: Option<CancelObserver>,
}

impl std::fmt::Debug for RunEventBridge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RunEventBridge")
            .field("max_control_items", &self.max_control_items)
            .field("max_bridge_bytes", &self.max_bridge_bytes)
            .field("has_cancel", &self.cancel.is_some())
            .finish_non_exhaustive()
    }
}

impl Default for RunEventBridge {
    fn default() -> Self {
        Self::new()
    }
}

impl RunEventBridge {
    /// Creates a new bridge with a standalone default [`AggregateBridgeBudget`].
    pub fn new() -> Self {
        Self::with_budget(AggregateBridgeBudget::default())
    }

    /// Creates a new bridge sharing the given app-wide [`AggregateBridgeBudget`].
    pub fn with_budget(budget: AggregateBridgeBudget) -> Self {
        Self::with_limits(budget, MAX_CONTROL_ITEMS, MAX_BRIDGE_BYTES, None)
    }

    /// Creates a bridge with explicit limits and an optional cancellation observer.
    pub fn with_limits(
        budget: AggregateBridgeBudget,
        max_control_items: usize,
        max_bridge_bytes: usize,
        cancel: Option<CancelObserver>,
    ) -> Self {
        let cv = Arc::new(Condvar::new());
        budget.register_waiter(&cv);
        Self {
            state: Mutex::new(BridgeState::default()),
            cv,
            budget,
            max_control_items,
            max_bridge_bytes,
            cancel,
        }
    }

    fn lock_state(&self) -> MutexGuard<'_, BridgeState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn is_cancelled(&self) -> bool {
        self.cancel
            .as_ref()
            .is_some_and(CancelObserver::is_cancelled)
    }

    /// Maps an [`AgentEvent`] into the bridge's approval, terminal, delta, or control path.
    pub fn send_agent_event(&self, env: &RunEnvelope<()>, event: AgentEvent) -> bool {
        self.send_agent_event_outcome(env, event) == PushOutcome::Sent
    }

    /// Like [`Self::send_agent_event`], but distinguishes an oversized dropped
    /// control event from bridge closure or cancellation so relay loops keep running.
    pub fn send_agent_event_outcome(
        &self,
        env: &RunEnvelope<()>,
        event: AgentEvent,
    ) -> PushOutcome {
        let ok_or_closed = |pushed: bool| {
            if pushed {
                PushOutcome::Sent
            } else {
                PushOutcome::ClosedOrCancelled
            }
        };
        match event {
            AgentEvent::Token { message_id, delta } => {
                ok_or_closed(self.push_delta(env, message_id.as_str(), DeltaKind::Text, delta))
            }
            AgentEvent::Reasoning { message_id, delta } => {
                ok_or_closed(self.push_delta(env, message_id.as_str(), DeltaKind::Reasoning, delta))
            }
            AgentEvent::Refusal { message_id, text } => {
                ok_or_closed(self.push_delta(env, message_id.as_str(), DeltaKind::Refusal, text))
            }
            AgentEvent::PermissionNeeded { .. } => {
                ok_or_closed(self.push_approval(env.with_payload(event)))
            }
            AgentEvent::Finished { .. } => {
                ok_or_closed(self.push_terminal(env.with_payload(TerminalEvent::Finished(event))))
            }
            AgentEvent::ToolUpdate { .. } => {
                self.push_control_outcome(env.with_payload(ControlEvent::ToolUpdate(event)))
            }
            AgentEvent::StateChange(_) => {
                self.push_control_outcome(env.with_payload(ControlEvent::StateChange(event)))
            }
            AgentEvent::MessageStart(msg) => {
                let outcome =
                    self.push_control_outcome(env.with_payload(ControlEvent::MessageStart {
                        message_id: msg.id.as_str().to_owned(),
                    }));
                if outcome == PushOutcome::Sent && !msg.content.is_empty() {
                    ok_or_closed(self.push_delta(
                        env,
                        msg.id.as_str(),
                        DeltaKind::Text,
                        msg.content,
                    ))
                } else {
                    outcome
                }
            }
            AgentEvent::MessageEnd { message_id, .. } => {
                self.push_control_outcome(env.with_payload(ControlEvent::MessageEnd {
                    message_id: message_id.as_str().to_owned(),
                    preview_truncated: false,
                }))
            }
            AgentEvent::PlanUpdate(_)
            | AgentEvent::SubagentUpdate(_)
            | AgentEvent::HookExecuted(_)
            | AgentEvent::WorkspaceMutated
            | AgentEvent::HarnessNotice(_) => {
                self.push_control_outcome(env.with_payload(ControlEvent::Other(event)))
            }
        }
    }

    /// Pushes a streaming delta into the FIFO queue with tail-only coalescing.
    pub fn push_delta(
        &self,
        env: &RunEnvelope<()>,
        message_id: impl Into<String>,
        kind: DeltaKind,
        text: impl Into<String>,
    ) -> bool {
        let message_id = message_id.into();
        let text = text.into();
        let mut s = self.lock_state();
        if s.closed || self.is_cancelled() {
            return false;
        }
        let mut rest = text.as_str();
        while !rest.is_empty() {
            let tail_room = tail_coalesce_room(&s, env, &message_id, kind);
            let run_room = self.max_bridge_bytes.saturating_sub(s.retained_bytes);
            let overhead = if tail_room > 0 {
                0
            } else {
                env.session_id
                    .len()
                    .saturating_add(env.run_id.len())
                    .saturating_add(message_id.len())
            };
            if run_room <= overhead {
                s.mark_delta_truncated(&env.session_id, &env.run_id, &message_id);
                break;
            }
            let max_text = if tail_room > 0 {
                tail_room
            } else {
                MAX_DELTA_COALESCE_BYTES
            };
            let wanted = rest.len().min(max_text.min(run_room - overhead));
            let cut = self.reserve_utf8_prefix(rest, wanted, overhead);
            if cut == 0 {
                s.mark_delta_truncated(&env.session_id, &env.run_id, &message_id);
                break;
            }
            if tail_room > 0 {
                if let Some(RunEnvelope {
                    payload: BridgeItem::Delta { text: t, .. },
                    ..
                }) = s.timeline.back_mut()
                {
                    t.push_str(&rest[..cut]);
                }
            } else {
                s.timeline.push_back(env.with_payload(BridgeItem::Delta {
                    message_id: message_id.clone(),
                    kind,
                    text: rest[..cut].to_owned(),
                    preview_truncated: false,
                }));
            }
            s.retained_bytes = s.retained_bytes.saturating_add(overhead + cut);
            rest = &rest[cut..];
            if cut < wanted && !rest.is_empty() {
                s.mark_delta_truncated(&env.session_id, &env.run_id, &message_id);
                break;
            }
        }
        true
    }

    fn reserve_utf8_prefix(&self, text: &str, wanted_text: usize, overhead: usize) -> usize {
        if wanted_text == 0 {
            return 0;
        }
        let reserved = self.budget.try_reserve_up_to(
            overhead.saturating_add(wanted_text),
            overhead.saturating_add(1),
        );
        if reserved <= overhead {
            self.budget.release(reserved, false);
            return 0;
        }
        let cut = floor_char_boundary(text, reserved - overhead);
        if cut == 0 {
            self.budget.release(reserved, false);
            return 0;
        }
        self.budget
            .release(reserved.saturating_sub(overhead + cut), false);
        cut
    }

    /// Pushes a non-coalesceable [`ControlEvent`], blocking if count/byte caps are full.
    pub fn push_control(&self, env: RunEnvelope<ControlEvent>) -> bool {
        self.push_control_outcome(env) == PushOutcome::Sent
    }

    /// Like [`Self::push_control`], returning [`PushOutcome::DroppedOversize`] instead of
    /// conflating an oversized single item with bridge closure/cancellation.
    pub fn push_control_outcome(&self, mut env: RunEnvelope<ControlEvent>) -> PushOutcome {
        let mut truncated_msg: Option<String> = None;
        let max_tool_bytes = MAX_DISPLAY_TOOL_UPDATE_BYTES
            .min(self.max_bridge_bytes.saturating_sub(32))
            .min(self.budget.limit_bytes().saturating_sub(32));
        let max_notice_bytes = MAX_DISPLAY_NOTICE_BYTES
            .min(self.max_bridge_bytes.saturating_sub(32))
            .min(self.budget.limit_bytes().saturating_sub(32));
        match env.payload {
            ControlEvent::ToolUpdate(event) => {
                let (bounded, was_truncated, msg_id) =
                    truncate_tool_update_for_display(event, max_tool_bytes);
                if was_truncated {
                    truncated_msg = msg_id;
                }
                env.payload = ControlEvent::ToolUpdate(bounded);
            }
            ControlEvent::Other(AgentEvent::HarnessNotice(notice)) => {
                let (bounded, _) = truncate_harness_notice_for_display(
                    AgentEvent::HarnessNotice(notice),
                    max_notice_bytes,
                );
                env.payload = ControlEvent::Other(bounded);
            }
            other => {
                env.payload = other;
            }
        }
        let item_bytes = estimate_control_bytes(&env.payload);
        if item_bytes > self.max_bridge_bytes || item_bytes > self.budget.limit_bytes() {
            return PushOutcome::DroppedOversize;
        }
        let mut s = self.lock_state();
        loop {
            if s.closed || self.is_cancelled() {
                return PushOutcome::ClosedOrCancelled;
            }
            let count_ok = s.control_items < self.max_control_items;
            let run_ok = s
                .retained_bytes
                .checked_add(item_bytes)
                .is_some_and(|n| n <= self.max_bridge_bytes);
            if count_ok
                && run_ok
                && self.budget.try_reserve_up_to(item_bytes, item_bytes) == item_bytes
            {
                if let Some(msg_id) = truncated_msg.as_deref() {
                    s.record_truncation(&env.session_id, &env.run_id, msg_id);
                }
                if let ControlEvent::MessageEnd {
                    message_id,
                    preview_truncated,
                } = &mut env.payload
                    && s.consume_truncation(&env.session_id, &env.run_id, message_id)
                {
                    *preview_truncated = true;
                }
                s.timeline.push_back(RunEnvelope {
                    session_id: env.session_id,
                    run_id: env.run_id,
                    policy_generation: env.policy_generation,
                    payload: BridgeItem::Control(env.payload),
                });
                s.control_items = s.control_items.saturating_add(1);
                s.retained_bytes = s.retained_bytes.saturating_add(item_bytes);
                return PushOutcome::Sent;
            }
            s = if self.cancel.is_some() {
                self.cv
                    .wait_timeout(s, CANCEL_POLL_SLICE)
                    .unwrap_or_else(PoisonError::into_inner)
                    .0
            } else {
                self.cv.wait(s).unwrap_or_else(PoisonError::into_inner)
            };
        }
    }

    /// Delivers a permission request via the dedicated approval bypass slot.
    pub fn push_approval(&self, env: RunEnvelope<AgentEvent>) -> bool {
        let mut s = self.lock_state();
        if s.closed || self.is_cancelled() {
            return false;
        }
        s.approval = Some(env);
        true
    }

    /// Delivers a terminal event via the strictly once-delivered terminal bypass slot.
    pub fn push_terminal(&self, env: RunEnvelope<TerminalEvent>) -> bool {
        let mut s = self.lock_state();
        if s.closed || s.terminal_recorded {
            return false;
        }
        s.terminal_recorded = true;
        s.terminal = Some(env);
        true
    }

    /// Drains all buffered items, releasing retained bytes back to [`AggregateBridgeBudget`].
    pub fn drain(&self) -> DrainedBridgeBatch {
        let (batch, released) = {
            let mut s = self.lock_state();
            let released = std::mem::take(&mut s.retained_bytes);
            s.control_items = 0;
            let batch = DrainedBridgeBatch {
                approval: s.approval.take(),
                items: s.timeline.drain(..).collect(),
                terminal: s.terminal.take(),
                preview_truncated: std::mem::take(&mut s.batch_preview_truncated),
                closed: s.closed,
            };
            (batch, released)
        };
        self.budget.release(released, true);
        self.cv.notify_all();
        batch
    }

    /// Marks the bridge closed and wakes all blocked producer threads immediately.
    pub fn close(&self) {
        self.lock_state().closed = true;
        self.cv.notify_all();
    }

    /// Returns `true` after [`Self::close`] has been called.
    pub fn is_closed(&self) -> bool {
        self.lock_state().closed
    }

    /// Returns the number of retained bytes currently held by this bridge.
    pub fn retained_bytes(&self) -> usize {
        self.lock_state().retained_bytes
    }

    /// Returns the number of buffered control items currently in the FIFO queue.
    pub fn control_len(&self) -> usize {
        self.lock_state().control_items
    }

    /// Returns the shared [`AggregateBridgeBudget`] backing this bridge.
    pub fn budget(&self) -> &AggregateBridgeBudget {
        &self.budget
    }
}

impl Drop for RunEventBridge {
    fn drop(&mut self) {
        let released = {
            let mut s = self.lock_state();
            s.closed = true;
            s.timeline.clear();
            s.control_items = 0;
            s.approval = None;
            s.terminal = None;
            std::mem::take(&mut s.retained_bytes)
        };
        self.budget.release(released, true);
        self.cv.notify_all();
    }
}

fn tail_coalesce_room(
    state: &BridgeState,
    env: &RunEnvelope<()>,
    msg_id: &str,
    kind: DeltaKind,
) -> usize {
    match state.timeline.back() {
        Some(RunEnvelope {
            session_id,
            run_id,
            payload:
                BridgeItem::Delta {
                    message_id: tm,
                    kind: tk,
                    text,
                    ..
                },
            ..
        }) if session_id == &env.session_id
            && run_id == &env.run_id
            && tm == msg_id
            && *tk == kind =>
        {
            MAX_DELTA_COALESCE_BYTES.saturating_sub(text.len())
        }
        _ => 0,
    }
}

#[cfg(test)]
mod tests;
