//! Multi-waiter cancellation primitives for the isolated gateway client.
//!
//! Uses a shared `AtomicBool` plus a mutex-protected `HashMap<u64, Waker>` so
//! any number of tasks can await cancellation concurrently without overwriting
//! each other's wakers. Racing helpers use [`std::future::poll_fn`] and
//! [`std::pin::pin!`] so `tokio-macros` is never required.

use super::error::GatewayError;
use std::collections::HashMap;
use std::future::{Future, poll_fn};
use std::pin::{Pin, pin};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll, Waker};

struct WaitersState {
    next_id: u64,
    map: HashMap<u64, Waker>,
}

struct TokenState {
    flag: Arc<AtomicBool>,
    waiters: Mutex<WaitersState>,
}

/// Cloneable, multi-waiter cancellation token shared across a request or runtime.
#[derive(Clone)]
pub(crate) struct CancelToken(Arc<TokenState>);

impl Default for CancelToken {
    fn default() -> Self {
        Self::new()
    }
}

impl From<&Arc<AtomicBool>> for CancelToken {
    /// Wraps an existing shared cancellation flag without copying it.
    ///
    /// Wrapping the same `Arc<AtomicBool>` twice creates separate waiter maps
    /// that cannot wake each other — wrap once and [`Clone`] the token.
    /// Cancellation **must** go through [`CancelToken::cancel`] rather than a
    /// raw `AtomicBool::store`, otherwise waiters registered in the token's
    /// waiter map will not be woken.
    fn from(flag: &Arc<AtomicBool>) -> Self {
        Self(Arc::new(TokenState {
            flag: Arc::clone(flag),
            waiters: Mutex::new(WaitersState {
                next_id: 0,
                map: HashMap::new(),
            }),
        }))
    }
}

impl CancelToken {
    /// Creates an uncancelled token with an empty waiter map.
    pub(crate) fn new() -> Self {
        Self(Arc::new(TokenState {
            flag: Arc::new(AtomicBool::new(false)),
            waiters: Mutex::new(WaitersState {
                next_id: 0,
                map: HashMap::new(),
            }),
        }))
    }

    /// Marks the token cancelled and wakes every currently registered waiter.
    ///
    /// Waiters are drained while holding the lock and woken only after the lock
    /// is released, preventing reentrant deadlocks when a waker re-polls or
    /// schedules on the current thread. Each `wake()` runs inside
    /// `catch_unwind` so a panicking waker never skips remaining waiters; the
    /// first panic payload is resumed after all waiters have been woken.
    pub(crate) fn cancel(&self) {
        if let Some(payload) = self.drain_and_wake() {
            std::panic::resume_unwind(payload);
        }
    }

    /// Marks the token cancelled and wakes all waiters without unwinding on
    /// waker panics, for use in `Drop` and shutdown paths.
    pub(crate) fn cancel_no_unwind(&self) {
        if self.drain_and_wake().is_some() {
            tracing::warn!("cancel waker panicked during non-unwinding cancel");
        }
    }

    fn drain_and_wake(&self) -> Option<Box<dyn std::any::Any + Send>> {
        self.0.flag.store(true, Ordering::Release);
        let wakers: Vec<Waker> = {
            let mut waiters = self
                .0
                .waiters
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            waiters.map.drain().map(|(_, waker)| waker).collect()
        };
        let mut first_panic = None;
        for waker in wakers {
            if let Err(payload) =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| waker.wake()))
            {
                first_panic.get_or_insert(payload);
            }
        }
        first_panic
    }

    /// Returns a cloned handle to the underlying cancellation flag for read-only observers.
    pub(crate) fn observer_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.0.flag)
    }

    /// Borrows the underlying cancellation flag for crate-internal legacy bridges.
    pub(crate) fn raw_flag_ref(&self) -> &AtomicBool {
        &self.0.flag
    }

    /// Returns `true` if cancellation has been requested.
    pub(crate) fn is_cancelled(&self) -> bool {
        self.0.flag.load(Ordering::Acquire)
    }

    /// Returns an `Unpin` future that resolves once this token is cancelled.
    pub(crate) fn cancelled(&self) -> Cancelled<'_> {
        Cancelled {
            token: self,
            waiter_id: None,
        }
    }

    /// Polls cancellation state, registering `cx.waker()` under `*id` if pending.
    ///
    /// # Lost-wakeup proof (§9.2)
    ///
    /// `cancel()` performs:
    ///   (B1) `flag.store(true, Release)`
    ///   (B2) `lock(waiters)` → `drain()` → `unlock(waiters)` → `wake()`
    ///
    /// `poll_cancelled()` performs:
    ///   (A1) `flag.load(Acquire)` fast path
    ///   (A2) `lock(waiters)` → insert/update waker → re-check `flag.load(Acquire)` → `unlock(waiters)`
    ///
    /// Because both (B2) and (A2) serialize on the same `waiters` mutex:
    /// - If (A2) acquires the lock before (B2), the waiter entry is guaranteed
    ///   to be present when (B2) drains `waiters`, so its waker is woken.
    /// - If (B2) acquires the lock before (A2), (B1) happens-before (B2)'s
    ///   unlock, which synchronizes-with (A2)'s lock, so the re-check inside
    ///   (A2) is guaranteed to observe `flag == true`, remove the entry, and
    ///   return `Poll::Ready(())` immediately without leaking a waiter.
    pub(crate) fn poll_cancelled(&self, id: &mut Option<u64>, cx: &mut Context<'_>) -> Poll<()> {
        if self.0.flag.load(Ordering::Acquire) {
            if let Some(waiter_id) = id.take() {
                let removed = {
                    let mut waiters = self
                        .0
                        .waiters
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner);
                    waiters.map.remove(&waiter_id)
                };
                drop(removed);
            }
            return Poll::Ready(());
        }

        // Clone before acquiring the lock and hoist every displaced/removed
        // Waker drop strictly outside the mutex scope so custom wakers that
        // re-enter this token on clone or drop can never deadlock.
        let mut new_waker = Some(cx.waker().clone());
        let mut displaced: Option<Waker> = None;
        let (ready, removed) = {
            let mut waiters = self
                .0
                .waiters
                .lock()
                .unwrap_or_else(PoisonError::into_inner);

            let waiter_id = *id.get_or_insert_with(|| {
                let assigned = waiters.next_id;
                waiters.next_id = waiters.next_id.wrapping_add(1);
                assigned
            });
            match waiters.map.get_mut(&waiter_id) {
                Some(existing) => {
                    if let Some(w) = new_waker.as_ref()
                        && !existing.will_wake(w)
                    {
                        displaced = new_waker.take().map(|w| std::mem::replace(existing, w));
                    }
                }
                None => {
                    if let Some(w) = new_waker.take() {
                        waiters.map.insert(waiter_id, w);
                    }
                }
            }

            if self.0.flag.load(Ordering::Acquire) {
                *id = None;
                (true, waiters.map.remove(&waiter_id))
            } else {
                (false, None)
            }
        };
        drop(new_waker);
        drop(displaced);
        drop(removed);

        if ready {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    }

    fn remove_waiter(&self, id: u64) {
        let removed = {
            let mut waiters = self
                .0
                .waiters
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            waiters.map.remove(&id)
        };
        drop(removed);
    }

    #[cfg(test)]
    pub(crate) fn waiter_count(&self) -> usize {
        self.0
            .waiters
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .map
            .len()
    }
}

/// Future returned by [`CancelToken::cancelled`].
///
/// Unregisters its waiter entry on [`Drop`] so cancelled or completed races
/// never leak entries in the token's waiter map.
#[must_use = "futures do nothing unless you `.await` or poll them"]
pub(crate) struct Cancelled<'a> {
    token: &'a CancelToken,
    waiter_id: Option<u64>,
}

impl Future for Cancelled<'_> {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = &mut *self;
        this.token.poll_cancelled(&mut this.waiter_id, cx)
    }
}

impl Drop for Cancelled<'_> {
    fn drop(&mut self) {
        if let Some(waiter_id) = self.waiter_id.take() {
            self.token.remove_waiter(waiter_id);
        }
    }
}

/// Races `fut` against `token`, polling cancellation first on every wakeup.
///
/// Returns `Err(GatewayError::Cancelled)` if `token` is cancelled before `fut`
/// completes. The pinned [`Cancelled`] future removes its waiter entry on drop
/// regardless of which branch wins.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) async fn race_cancel<F, T>(token: &CancelToken, fut: F) -> Result<T, GatewayError>
where
    F: Future<Output = T>,
{
    let mut fut = pin!(fut);
    let mut cancelled = pin!(token.cancelled());
    poll_fn(|cx| {
        if cancelled.as_mut().poll(cx).is_ready() {
            return Poll::Ready(Err(GatewayError::Cancelled));
        }
        match fut.as_mut().poll(cx) {
            Poll::Ready(value) => Poll::Ready(Ok(value)),
            Poll::Pending => Poll::Pending,
        }
    })
    .await
}

/// Races `fut` against both a per-request token and a runtime-wide token.
///
/// Returns `Err(GatewayError::Cancelled)` if either `request_token` or
/// `runtime_token` fires before `fut` completes (callers that need to
/// distinguish runtime shutdown should inspect `runtime_token.is_cancelled()`
/// or use [`super::admission::Admission::acquire_slot_with_runtime`]).
///
/// Polling both pinned [`Cancelled`] futures before `fut` guarantees that
/// either token can preempt `fut` with zero lost wakeups and zero leaked
/// waiter entries.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) async fn race_cancel_pair<F, T>(
    request_token: &CancelToken,
    runtime_token: &CancelToken,
    fut: F,
) -> Result<T, GatewayError>
where
    F: Future<Output = T>,
{
    let mut fut = pin!(fut);
    let mut req_cancelled = pin!(request_token.cancelled());
    let mut rt_cancelled = pin!(runtime_token.cancelled());
    poll_fn(|cx| {
        if req_cancelled.as_mut().poll(cx).is_ready() || rt_cancelled.as_mut().poll(cx).is_ready() {
            return Poll::Ready(Err(GatewayError::Cancelled));
        }
        match fut.as_mut().poll(cx) {
            Poll::Ready(value) => Poll::Ready(Ok(value)),
            Poll::Pending => Poll::Pending,
        }
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use std::task::Wake;

    struct PanickingWaker(Arc<AtomicUsize>);

    impl Wake for PanickingWaker {
        #[allow(clippy::panic)] // Intentional panic to test non-unwinding cancel.
        fn wake(self: Arc<Self>) {
            self.0.fetch_add(1, Ordering::SeqCst);
            panic!("intentional waker panic");
        }
    }

    struct CountingWaker(Arc<AtomicUsize>);

    impl Wake for CountingWaker {
        fn wake(self: Arc<Self>) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[test]
    fn cancel_no_unwind_swallows_panicking_waker_and_wakes_all_waiters() {
        let token = CancelToken::new();
        let panic_hits = Arc::new(AtomicUsize::new(0));
        let count_hits = Arc::new(AtomicUsize::new(0));
        let w1 = Waker::from(Arc::new(PanickingWaker(Arc::clone(&panic_hits))));
        let w2 = Waker::from(Arc::new(CountingWaker(Arc::clone(&count_hits))));
        let w3 = Waker::from(Arc::new(CountingWaker(Arc::clone(&count_hits))));
        let mut f1 = token.cancelled();
        let mut f2 = token.cancelled();
        let mut f3 = token.cancelled();
        assert_eq!(
            Pin::new(&mut f1).poll(&mut Context::from_waker(&w1)),
            Poll::Pending
        );
        assert_eq!(
            Pin::new(&mut f2).poll(&mut Context::from_waker(&w2)),
            Poll::Pending
        );
        assert_eq!(
            Pin::new(&mut f3).poll(&mut Context::from_waker(&w3)),
            Poll::Pending
        );
        assert_eq!(token.waiter_count(), 3);

        token.cancel_no_unwind();

        assert!(token.is_cancelled());
        assert_eq!(panic_hits.load(Ordering::SeqCst), 1);
        assert_eq!(count_hits.load(Ordering::SeqCst), 2);
        assert_eq!(token.waiter_count(), 0);
    }
}
