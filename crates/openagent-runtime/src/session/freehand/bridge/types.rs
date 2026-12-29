use crate::agent::AgentEvent;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};

use super::AGGREGATE_UI_BRIDGE_BYTES;

/// Identity envelope scoping every bridged event to a session, run, and policy generation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunEnvelope<T> {
    /// Owning session identifier.
    pub session_id: String,
    /// Owning run identifier.
    pub run_id: String,
    /// Policy generation pinned when this run started.
    pub policy_generation: u64,
    /// Envelope payload.
    pub payload: T,
}

impl<T> RunEnvelope<T> {
    /// Constructs a new [`RunEnvelope`].
    pub fn new(
        session_id: impl Into<String>,
        run_id: impl Into<String>,
        policy_generation: u64,
        payload: T,
    ) -> Self {
        Self {
            session_id: session_id.into(),
            run_id: run_id.into(),
            policy_generation,
            payload,
        }
    }

    /// Clones the envelope identity with a new payload value.
    pub fn with_payload<U>(&self, payload: U) -> RunEnvelope<U> {
        RunEnvelope {
            session_id: self.session_id.clone(),
            run_id: self.run_id.clone(),
            policy_generation: self.policy_generation,
            payload,
        }
    }
}

/// Outcome of attempting to push a non-coalesceable control event onto [`super::RunEventBridge`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PushOutcome {
    /// Event was accepted into the bridge queue.
    Sent,
    /// Bridge was closed or its paired cancellation token fired.
    ClosedOrCancelled,
    /// Single item exceeded the bridge's configured byte cap and was dropped without closing the stream.
    DroppedOversize,
}

/// Kind of streaming text delta carried by [`BridgeItem::Delta`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DeltaKind {
    /// Assistant response text token.
    Text,
    /// Extended reasoning/thought token.
    Reasoning,
    /// Model refusal text.
    Refusal,
}

/// Non-coalesceable control event delivered in strict FIFO order with deltas.
#[derive(Clone, Debug)]
pub enum ControlEvent {
    /// Display-bounded tool call status/output update.
    ToolUpdate(AgentEvent),
    /// Execution phase change.
    StateChange(AgentEvent),
    /// Assistant message placeholder started.
    MessageStart {
        /// Identifier of the started message.
        message_id: String,
    },
    /// Assistant message finished streaming.
    MessageEnd {
        /// Identifier of the finalized message.
        message_id: String,
        /// `true` if any delta or tool update for this message/run was truncated for display.
        preview_truncated: bool,
    },
    /// Plan, subagent, hook, workspace mutation, or harness notice event.
    Other(AgentEvent),
}

/// Strictly once-delivered terminal lifecycle event for a run.
#[derive(Clone, Debug)]
#[allow(clippy::large_enum_variant)] // Preserves unboxed AgentEvent payload in public enum API.
pub enum TerminalEvent {
    /// Turn finished via [`AgentEvent::Finished`].
    Finished(AgentEvent),
    /// Turn failed with a terminal error message.
    Failed {
        /// Redacted failure detail.
        message: String,
    },
    /// Turn was cancelled.
    Cancelled {
        /// Cancellation reason.
        message: String,
    },
}

/// Ordered item inside [`super::RunEventBridge`]'s FIFO timeline queue.
#[derive(Clone, Debug)]
#[allow(clippy::large_enum_variant)] // Preserves unboxed ControlEvent payload in public enum API.
pub enum BridgeItem {
    /// Coalesceable streaming delta for a single `(session_id, run_id, message_id, kind)`.
    Delta {
        /// Message identifier receiving the delta.
        message_id: String,
        /// Delta channel.
        kind: DeltaKind,
        /// Accumulated UTF-8 text chunk.
        text: String,
        /// `true` if display truncation occurred while buffering this delta.
        preview_truncated: bool,
    },
    /// Ordered control event.
    Control(ControlEvent),
}

/// Shared app-wide retained-byte budget enforced across all active [`super::RunEventBridge`]s.
#[derive(Clone, Debug)]
pub struct AggregateBridgeBudget {
    inner: Arc<Mutex<AggregateInner>>,
}

#[derive(Debug)]
struct AggregateInner {
    limit_bytes: usize,
    used_bytes: usize,
    waiters: Vec<Weak<Condvar>>,
}

impl Default for AggregateBridgeBudget {
    fn default() -> Self {
        Self::new(AGGREGATE_UI_BRIDGE_BYTES)
    }
}

impl AggregateBridgeBudget {
    /// Creates an aggregate budget with the specified byte limit.
    pub fn new(limit_bytes: usize) -> Self {
        let inner = AggregateInner {
            limit_bytes,
            used_bytes: 0,
            waiters: Vec::new(),
        };
        Self {
            inner: Arc::new(Mutex::new(inner)),
        }
    }

    fn lock_inner(&self) -> MutexGuard<'_, AggregateInner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Returns the currently reserved bytes across all live bridges sharing this budget.
    pub fn used_bytes(&self) -> usize {
        self.lock_inner().used_bytes
    }

    /// Returns the configured maximum aggregate byte limit.
    pub fn limit_bytes(&self) -> usize {
        self.lock_inner().limit_bytes
    }

    pub(super) fn register_waiter(&self, cv: &Arc<Condvar>) {
        let mut g = self.lock_inner();
        g.waiters.retain(|w| w.strong_count() > 0);
        g.waiters.push(Arc::downgrade(cv));
    }

    pub(super) fn try_reserve_up_to(&self, wanted: usize, min_bytes: usize) -> usize {
        if wanted == 0 {
            return 0;
        }
        let mut g = self.lock_inner();
        let avail = g.limit_bytes.saturating_sub(g.used_bytes);
        if avail < min_bytes {
            return 0;
        }
        let take = wanted.min(avail);
        g.used_bytes = g.used_bytes.saturating_add(take);
        take
    }

    pub(super) fn release(&self, bytes: usize, notify: bool) {
        if bytes == 0 {
            return;
        }
        let live: Vec<Arc<Condvar>> = {
            let mut g = self.lock_inner();
            g.used_bytes = g.used_bytes.saturating_sub(bytes);
            if !notify {
                return;
            }
            g.waiters.retain(|w| w.strong_count() > 0);
            g.waiters.iter().filter_map(Weak::upgrade).collect()
        };
        for cv in live {
            cv.notify_all();
        }
    }
}

/// Batch returned by [`super::RunEventBridge::drain`].
#[derive(Clone, Debug)]
pub struct DrainedBridgeBatch {
    /// Pending approval request from the dedicated bypass slot, if any.
    pub approval: Option<RunEnvelope<AgentEvent>>,
    /// Ordered timeline items drained from the FIFO queue.
    pub items: Vec<RunEnvelope<BridgeItem>>,
    /// Once-delivered terminal event drained strictly after `items`, if any.
    pub terminal: Option<RunEnvelope<TerminalEvent>>,
    /// `true` if any delta or tool update in this batch was truncated for display.
    pub preview_truncated: bool,
    /// `true` if [`super::RunEventBridge::close`] has been called.
    pub closed: bool,
}
