//! Two-stage bounded request admission and aggregate event byte budgeting for
//! the isolated gateway client.
//!
//! Uses `std::future::poll_fn` and `std::pin::pin!` together with
//! [`super::cancel`] helpers so `tokio-macros` is never required.

use super::cancel::{CancelToken, race_cancel, race_cancel_pair};
use super::error::{GatewayError, TimeoutStage};
use super::limits::{GatewayLimits, MAX_CONFIGURED_TIMEOUT};
use std::future::{Future, poll_fn};
use std::pin::pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::task::Poll;
use std::time::Duration;
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore, mpsc};
use tokio::time::Instant;

/// Two-stage bounded admission controller guarding execution concurrency and
/// wait-queue depth.
///
/// When callers reserve a [`QueueTicket`] via [`Self::try_reserve_queue`]
/// before spawning tasks or allocating stream channels, at most
/// `max_concurrent_requests + max_queued_requests` gateway tasks, channels, and
/// request bodies can exist concurrently.
#[derive(Debug)]
pub(crate) struct Admission {
    slots: Arc<Semaphore>,
    queue: Arc<Semaphore>,
    max_concurrent: usize,
    max_queued: usize,
    timeout: Duration,
}

/// Queue reservation acquired synchronously before spawning a gateway task.
///
/// Dropping the ticket releases its queue slot deterministically on every exit
/// path (cancellation, timeout, shutdown, or panic unwind).
#[derive(Debug)]
pub(crate) struct QueueTicket {
    _queue_permit: OwnedSemaphorePermit,
}

/// Execution-slot permit returned by [`Admission::acquire`] or
/// [`Admission::acquire_slot_with_runtime`].
///
/// Dropping the permit deterministically releases its execution slot.
#[derive(Debug)]
pub(crate) struct Permit {
    _slot_permit: OwnedSemaphorePermit,
}

impl Admission {
    /// Creates an admission controller configured from `limits`.
    pub(crate) fn new(limits: &GatewayLimits) -> Self {
        Self {
            slots: Arc::new(Semaphore::new(limits.max_concurrent_requests)),
            queue: Arc::new(Semaphore::new(limits.max_queued_requests)),
            max_concurrent: limits.max_concurrent_requests,
            max_queued: limits.max_queued_requests,
            timeout: limits.admission_timeout,
        }
    }

    /// Returns the number of currently free execution slots.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn available_slots(&self) -> usize {
        self.slots.available_permits()
    }

    /// Returns the number of currently free queue slots.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn available_queue(&self) -> usize {
        self.queue.available_permits()
    }

    /// Attempts to reserve a wait-queue slot without blocking or spawning.
    ///
    /// Returns [`GatewayError::Overloaded`] immediately when the wait queue is
    /// saturated so callers never allocate channels or tasks under overload.
    pub(crate) fn try_reserve_queue(&self) -> Result<QueueTicket, GatewayError> {
        match Arc::clone(&self.queue).try_acquire_owned() {
            Ok(permit) => Ok(QueueTicket {
                _queue_permit: permit,
            }),
            Err(_) => Err(GatewayError::Overloaded {
                max_concurrent: self.max_concurrent,
                max_queued: self.max_queued,
            }),
        }
    }

    /// Waits for an execution slot while holding a pre-reserved
    /// [`QueueTicket`], dropping the queue ticket only after the execution
    /// slot is secured.
    ///
    /// Poll precedence when multiple events are ready simultaneously:
    /// `Cancelled > Shutdown > SinkClosed > PermitReady > Overloaded`.
    /// Checking `PermitReady` before `Overloaded` ensures a permit already
    /// available at the instant the admission timeout expires is not spuriously
    /// discarded as overloaded.
    pub(crate) async fn acquire_slot_with_runtime<T>(
        &self,
        queue_ticket: QueueTicket,
        cancel: &CancelToken,
        runtime_cancel: &CancelToken,
        sink_tx: Option<&mpsc::Sender<T>>,
    ) -> Result<Permit, GatewayError> {
        if cancel.is_cancelled() {
            return Err(GatewayError::Cancelled);
        }
        if runtime_cancel.is_cancelled() {
            return Err(GatewayError::Shutdown);
        }
        if sink_tx.is_some_and(mpsc::Sender::is_closed) {
            return Err(GatewayError::SinkClosed);
        }
        let deadline = clamped_deadline(self.timeout);
        let mut acquire = pin!(Arc::clone(&self.slots).acquire_owned());
        let mut sleep = pin!(tokio::time::sleep_until(deadline));
        let mut req_cancelled = pin!(cancel.cancelled());
        let mut rt_cancelled = pin!(runtime_cancel.cancelled());
        let mut closed = pin!(async {
            if let Some(tx) = sink_tx {
                tx.closed().await;
            } else {
                std::future::pending::<()>().await;
            }
        });
        let max_concurrent = self.max_concurrent;
        let max_queued = self.max_queued;
        let slot_permit = poll_fn(|cx| {
            if req_cancelled.as_mut().poll(cx).is_ready() {
                return Poll::Ready(Err(GatewayError::Cancelled));
            }
            if rt_cancelled.as_mut().poll(cx).is_ready() {
                return Poll::Ready(Err(GatewayError::Shutdown));
            }
            if sink_tx.is_some() && closed.as_mut().poll(cx).is_ready() {
                return Poll::Ready(Err(GatewayError::SinkClosed));
            }
            if let Poll::Ready(result) = acquire.as_mut().poll(cx) {
                return Poll::Ready(result.map_err(|_| GatewayError::Shutdown));
            }
            if sleep.as_mut().poll(cx).is_ready() {
                return Poll::Ready(Err(GatewayError::Overloaded {
                    max_concurrent,
                    max_queued,
                }));
            }
            Poll::Pending
        })
        .await?;
        drop(queue_ticket);
        Ok(Permit {
            _slot_permit: slot_permit,
        })
    }

    /// Acquires a queue slot, waits for an execution slot within
    /// `admission_timeout`, drops the queue slot, and returns a [`Permit`].
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) async fn acquire(&self, cancel: &CancelToken) -> Result<Permit, GatewayError> {
        self.acquire_inner(cancel, None).await
    }

    /// Same as [`Self::acquire`], also returning `Err(GatewayError::Cancelled)`
    /// if `runtime_cancel` fires. Callers that need `GatewayError::Shutdown`
    /// on runtime cancellation should use [`Self::acquire_slot_with_runtime`].
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) async fn acquire_with_runtime(
        &self,
        cancel: &CancelToken,
        runtime_cancel: &CancelToken,
    ) -> Result<Permit, GatewayError> {
        self.acquire_inner(cancel, Some(runtime_cancel)).await
    }

    #[cfg_attr(not(test), allow(dead_code))]
    async fn acquire_inner(
        &self,
        cancel: &CancelToken,
        runtime_cancel: Option<&CancelToken>,
    ) -> Result<Permit, GatewayError> {
        if cancel.is_cancelled() || runtime_cancel.is_some_and(CancelToken::is_cancelled) {
            return Err(GatewayError::Cancelled);
        }

        // A single finite deadline covers both queue and execution-slot waits
        // so the total admission wait never exceeds `admission_timeout`.
        let deadline = clamped_deadline(self.timeout);

        let queue_permit = self
            .acquire_stage(&self.queue, deadline, cancel, runtime_cancel)
            .await?;

        let slot_permit = self
            .acquire_stage(&self.slots, deadline, cancel, runtime_cancel)
            .await?;

        // Release the queue slot only after the execution slot is secured.
        drop(queue_permit);
        Ok(Permit {
            _slot_permit: slot_permit,
        })
    }

    #[cfg_attr(not(test), allow(dead_code))]
    async fn acquire_stage(
        &self,
        semaphore: &Arc<Semaphore>,
        deadline: Instant,
        cancel: &CancelToken,
        runtime_cancel: Option<&CancelToken>,
    ) -> Result<OwnedSemaphorePermit, GatewayError> {
        let wait = acquire_semaphore_with_deadline(
            semaphore,
            deadline,
            self.max_concurrent,
            self.max_queued,
        );
        match runtime_cancel {
            Some(rt_cancel) => race_cancel_pair(cancel, rt_cancel, wait).await?,
            None => race_cancel(cancel, wait).await?,
        }
    }
}

fn clamped_deadline(timeout: Duration) -> Instant {
    let capped = timeout.min(MAX_CONFIGURED_TIMEOUT);
    Instant::now()
        .checked_add(capped)
        .unwrap_or_else(Instant::now)
}

#[cfg_attr(not(test), allow(dead_code))]
async fn acquire_semaphore_with_deadline(
    semaphore: &Arc<Semaphore>,
    deadline: Instant,
    max_concurrent: usize,
    max_queued: usize,
) -> Result<OwnedSemaphorePermit, GatewayError> {
    let mut acquire = pin!(Arc::clone(semaphore).acquire_owned());
    let mut sleep = pin!(tokio::time::sleep_until(deadline));
    poll_fn(|cx| {
        if let Poll::Ready(result) = acquire.as_mut().poll(cx) {
            return Poll::Ready(result.map_err(|_| GatewayError::Shutdown));
        }
        if sleep.as_mut().poll(cx).is_ready() {
            return Poll::Ready(Err(GatewayError::Overloaded {
                max_concurrent,
                max_queued,
            }));
        }
        Poll::Pending
    })
    .await
}

/// Aggregate in-flight byte budget bounding buffered stream events.
#[derive(Debug)]
pub(crate) struct ByteBudget {
    cap: usize,
    used: AtomicUsize,
    notify: Notify,
}

/// Reservation ticket charged against a [`ByteBudget`].
///
/// Dropping the ticket releases its bytes and wakes waiting producers.
#[derive(Debug)]
pub(crate) struct EventTicket {
    budget: Arc<ByteBudget>,
    bytes: usize,
}

/// Combined reservation charging both a stream's local [`ByteBudget`] and the
/// client-wide aggregate [`ByteBudget`].
///
/// Field declaration order ensures `_aggregate` drops before `_stream` (strict
/// reverse of acquisition order: stream first, aggregate second).
#[derive(Debug)]
pub(crate) struct CompositeEventTicket {
    _aggregate: EventTicket,
    _stream: EventTicket,
}

impl CompositeEventTicket {
    /// Acquires `n` bytes from `stream_budget` first and then
    /// `aggregate_budget`, enforcing optional `overall_deadline`.
    ///
    /// Acquiring the per-stream budget first rejects events larger than the
    /// stream cap before touching the shared aggregate budget, and prevents a
    /// single stalled stream from monopolizing the aggregate pool.
    pub(crate) async fn acquire_with_runtime(
        stream_budget: &Arc<ByteBudget>,
        aggregate_budget: &Arc<ByteBudget>,
        n: usize,
        cancel: &CancelToken,
        runtime_cancel: &CancelToken,
        overall_deadline: Option<Instant>,
    ) -> Result<Self, GatewayError> {
        let stream_ticket = stream_budget
            .acquire_with_runtime(n, cancel, runtime_cancel, overall_deadline)
            .await?;
        let aggregate_ticket = aggregate_budget
            .acquire_with_runtime(n, cancel, runtime_cancel, overall_deadline)
            .await?;
        Ok(Self {
            _aggregate: aggregate_ticket,
            _stream: stream_ticket,
        })
    }
}

impl Drop for EventTicket {
    fn drop(&mut self) {
        if self.bytes > 0 {
            self.budget.used.fetch_sub(self.bytes, Ordering::Release);
            self.budget.notify.notify_waiters();
        }
    }
}

impl ByteBudget {
    /// Creates a new shared byte budget with maximum capacity `cap`.
    pub(crate) fn new(cap: usize) -> Arc<Self> {
        Arc::new(Self {
            cap,
            used: AtomicUsize::new(0),
            notify: Notify::new(),
        })
    }

    /// Returns the maximum byte capacity of this budget.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn cap(&self) -> usize {
        self.cap
    }

    /// Returns the number of bytes currently reserved.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn used(&self) -> usize {
        self.used.load(Ordering::Acquire)
    }

    fn try_reserve(&self, n: usize) -> bool {
        if n == 0 {
            return true;
        }
        let mut cur = self.used.load(Ordering::Acquire);
        loop {
            let Some(next) = cur.checked_add(n) else {
                return false;
            };
            if next > self.cap {
                return false;
            }
            match self
                .used
                .compare_exchange_weak(cur, next, Ordering::AcqRel, Ordering::Acquire)
            {
                Ok(_) => return true,
                Err(actual) => cur = actual,
            }
        }
    }

    /// Reserves `n` bytes from the budget, waiting until space frees or
    /// `cancel` fires.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) async fn acquire(
        self: &Arc<Self>,
        n: usize,
        cancel: &CancelToken,
    ) -> Result<EventTicket, GatewayError> {
        self.acquire_inner(n, cancel, None, None).await
    }

    /// Same as [`Self::acquire`], also cancelling on `runtime_cancel` or
    /// expiring at `overall_deadline`.
    pub(crate) async fn acquire_with_runtime(
        self: &Arc<Self>,
        n: usize,
        cancel: &CancelToken,
        runtime_cancel: &CancelToken,
        overall_deadline: Option<Instant>,
    ) -> Result<EventTicket, GatewayError> {
        self.acquire_inner(n, cancel, Some(runtime_cancel), overall_deadline)
            .await
    }

    async fn acquire_inner(
        self: &Arc<Self>,
        n: usize,
        cancel: &CancelToken,
        runtime_cancel: Option<&CancelToken>,
        overall_deadline: Option<Instant>,
    ) -> Result<EventTicket, GatewayError> {
        if n > self.cap {
            return Err(GatewayError::protocol(&format!(
                "event size {n} bytes exceeds byte budget {}",
                self.cap
            )));
        }
        if cancel.is_cancelled() {
            return Err(GatewayError::Cancelled);
        }
        if runtime_cancel.is_some_and(CancelToken::is_cancelled) {
            return Err(GatewayError::Shutdown);
        }
        if overall_deadline.is_some_and(|at| Instant::now() >= at) {
            return Err(GatewayError::Timeout(TimeoutStage::Overall));
        }
        if self.try_reserve(n) {
            return Ok(EventTicket {
                budget: Arc::clone(self),
                bytes: n,
            });
        }

        loop {
            // Register the waiter BEFORE re-checking `try_reserve` so a
            // concurrent `EventTicket::drop` cannot cause a lost wakeup.
            let mut notified = pin!(self.notify.notified());
            notified.as_mut().enable();
            // Re-check cancellation and deadline right before `try_reserve` so
            // a woken retry never returns `Ok(EventTicket)` after cancel/shutdown.
            if cancel.is_cancelled() {
                return Err(GatewayError::Cancelled);
            }
            if runtime_cancel.is_some_and(CancelToken::is_cancelled) {
                return Err(GatewayError::Shutdown);
            }
            if overall_deadline.is_some_and(|at| Instant::now() >= at) {
                return Err(GatewayError::Timeout(TimeoutStage::Overall));
            }
            if self.try_reserve(n) {
                return Ok(EventTicket {
                    budget: Arc::clone(self),
                    bytes: n,
                });
            }
            let mut req_cancelled = pin!(cancel.cancelled());
            let mut rt_cancelled = pin!(async {
                if let Some(rt) = runtime_cancel {
                    rt.cancelled().await;
                } else {
                    std::future::pending::<()>().await;
                }
            });
            let mut overall_sleep = pin!(async {
                if let Some(at) = overall_deadline {
                    tokio::time::sleep_until(at).await;
                } else {
                    std::future::pending::<()>().await;
                }
            });
            poll_fn(|cx| {
                if req_cancelled.as_mut().poll(cx).is_ready() {
                    return Poll::Ready(Err(GatewayError::Cancelled));
                }
                if runtime_cancel.is_some() && rt_cancelled.as_mut().poll(cx).is_ready() {
                    return Poll::Ready(Err(GatewayError::Shutdown));
                }
                if overall_deadline.is_some() && overall_sleep.as_mut().poll(cx).is_ready() {
                    return Poll::Ready(Err(GatewayError::Timeout(TimeoutStage::Overall)));
                }
                if notified.as_mut().poll(cx).is_ready() {
                    return Poll::Ready(Ok(()));
                }
                Poll::Pending
            })
            .await?;
        }
    }
}

/// Conservative iterative memory estimate for a decoded `serde_json::Value`.
///
/// Uses an explicit stack so deeply nested JSON cannot overflow the call stack.
/// Counts container capacities, map node overhead, and `size_of::<Value>()` per
/// node; excludes OS allocator fragmentation and metadata.
pub(crate) fn estimate_json_value_bytes(val: &serde_json::Value) -> usize {
    const MAP_ENTRY_OVERHEAD: usize = 64;
    let value_size = std::mem::size_of::<serde_json::Value>();
    let string_size = std::mem::size_of::<String>();
    let mut total = 0_usize;
    let mut stack = vec![val];

    while let Some(node) = stack.pop() {
        total = total.saturating_add(value_size);
        match node {
            serde_json::Value::String(s) => {
                total = total.saturating_add(s.capacity());
            }
            serde_json::Value::Array(arr) => {
                // Count spare vector capacity only; each occupied element is
                // charged `size_of::<Value>()` once when popped from `stack`.
                let spare = arr.capacity().saturating_sub(arr.len());
                total = total.saturating_add(spare.saturating_mul(value_size));
                stack.extend(arr.iter());
            }
            serde_json::Value::Object(map) => {
                for (k, v) in map {
                    total = total
                        .saturating_add(k.capacity())
                        .saturating_add(string_size)
                        .saturating_add(MAP_ENTRY_OVERHEAD);
                    stack.push(v);
                }
            }
            serde_json::Value::Null | serde_json::Value::Bool(_) | serde_json::Value::Number(_) => {
            }
        }
    }
    total
}

/// Conservative memory estimate for a queued [`crate::gateway::NormalizedStreamEvent`].
///
/// Intended solely for stream and aggregate backpressure accounting; excludes
/// allocator overhead, transport buffers, and caller-retained copies.
pub(crate) fn estimate_event_bytes(event: &crate::gateway::NormalizedStreamEvent) -> usize {
    use crate::gateway::NormalizedStreamEvent;
    let base = std::mem::size_of::<NormalizedStreamEvent>();
    match event {
        NormalizedStreamEvent::TextDelta(s)
        | NormalizedStreamEvent::ReasoningDelta(s)
        | NormalizedStreamEvent::RefusalDelta(s) => base.saturating_add(s.capacity().max(s.len())),
        NormalizedStreamEvent::TextSignature { signature, .. } => {
            base.saturating_add(signature.capacity().max(signature.len()))
        }
        NormalizedStreamEvent::InlineError {
            code,
            kind,
            message,
            ..
        } => base
            .saturating_add(code.as_ref().map_or(0, |s| s.capacity().max(s.len())))
            .saturating_add(kind.as_ref().map_or(0, |s| s.capacity().max(s.len())))
            .saturating_add(message.capacity().max(message.len())),
        NormalizedStreamEvent::ExtensionEvent { name } => {
            base.saturating_add(name.capacity().max(name.len()))
        }
        NormalizedStreamEvent::OpaqueBlockComplete(block) => base
            .saturating_add(std::mem::size_of::<openagent_protocol::messages::OpaqueBlock>())
            .saturating_add(block.provider_id.as_str().len())
            .saturating_add(
                block
                    .connection_id
                    .as_ref()
                    .map_or(0, |s| s.capacity().max(s.len())),
            )
            .saturating_add(
                block
                    .model_id
                    .as_ref()
                    .map_or(0, |s| s.capacity().max(s.len())),
            )
            .saturating_add(block.block_type.capacity().max(block.block_type.len()))
            .saturating_add(estimate_json_value_bytes(&block.raw_json)),
        NormalizedStreamEvent::ToolCallDelta {
            id,
            item_id,
            name,
            arguments_delta,
            thought_signature,
            ..
        } => base
            .saturating_add(id.as_ref().map_or(0, |s| s.capacity().max(s.len())))
            .saturating_add(item_id.as_ref().map_or(0, |s| s.capacity().max(s.len())))
            .saturating_add(name.as_ref().map_or(0, |s| s.capacity().max(s.len())))
            .saturating_add(arguments_delta.capacity().max(arguments_delta.len()))
            .saturating_add(
                thought_signature
                    .as_ref()
                    .map_or(0, |s| s.capacity().max(s.len())),
            ),
        NormalizedStreamEvent::ToolCallComplete {
            id,
            item_id,
            name,
            arguments,
            thought_signature,
            ..
        } => {
            let args_bytes = match arguments {
                crate::gateway::ToolCallArguments::Parsed(val) => estimate_json_value_bytes(val),
                crate::gateway::ToolCallArguments::InvalidRaw { raw, error } => raw
                    .capacity()
                    .max(raw.len())
                    .saturating_add(error.capacity().max(error.len())),
            };
            base.saturating_add(id.capacity().max(id.len()))
                .saturating_add(item_id.as_ref().map_or(0, |s| s.capacity().max(s.len())))
                .saturating_add(name.capacity().max(name.len()))
                .saturating_add(args_bytes)
                .saturating_add(
                    thought_signature
                        .as_ref()
                        .map_or(0, |s| s.capacity().max(s.len())),
                )
        }
        NormalizedStreamEvent::Usage(usage) => {
            base.saturating_add(estimate_json_value_bytes(&usage.raw_json))
        }
        NormalizedStreamEvent::ContinuationUpdate { response_id } => {
            base.saturating_add(response_id.capacity().max(response_id.len()))
        }
        NormalizedStreamEvent::Finish(_) | NormalizedStreamEvent::StreamDone => base,
    }
}
