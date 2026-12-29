//! Dedicated single-threaded Tokio runtime owning gateway async I/O.
//!
//! Spawns a named OS thread (`"openagent-gateway-rt"`) running a
//! current-thread Tokio runtime, with an explicit three-state shutdown machine,
//! a self-thread guard to prevent reentrant deadlock, bounded waits, and a
//! runtime-wide [`CancelToken`] shared by every spawned request.

use super::cancel::CancelToken;
use super::error::GatewayError;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError, mpsc};
use std::thread;
use std::time::{Duration, Instant};
use tokio::sync::oneshot;

const STATE_RUNNING: u8 = 0;
const STATE_SHUTTING_DOWN: u8 = 1;
const STATE_STOPPED: u8 = 2;

struct ShutdownSignalGuard(Option<oneshot::Sender<()>>);

impl Drop for ShutdownSignalGuard {
    fn drop(&mut self) {
        if let Some(tx) = self.0.take() {
            let _ = tx.send(());
        }
    }
}

struct RuntimeControl {
    shutdown_tx: Option<oneshot::Sender<()>>,
    done_rx: Option<mpsc::Receiver<()>>,
    thread: Option<thread::JoinHandle<()>>,
}

/// Isolated async runtime hosted on a dedicated OS thread.
pub(crate) struct GatewayRuntime {
    handle: tokio::runtime::Handle,
    state: AtomicU8,
    runtime_cancel: CancelToken,
    thread_id: thread::ThreadId,
    // Lock order: `stopped_mu` must always be acquired before `inner`.
    stopped_mu: Mutex<bool>,
    stopped_cv: Condvar,
    inner: Mutex<RuntimeControl>,
}

impl GatewayRuntime {
    /// Builds a current-thread Tokio runtime and spawns its owner thread.
    pub(crate) fn new() -> Result<Arc<Self>, GatewayError> {
        let rt = tokio::runtime::Builder::new_current_thread()
            // `tokio/net` is enabled transitively by `reqwest`/`hyper-util`
            // (no additional crate compiled beyond the workspace lockfile).
            .enable_io()
            .enable_time()
            .build()
            .map_err(|err| {
                GatewayError::protocol(&format!("failed to build gateway runtime: {err}"))
            })?;
        let handle = rt.handle().clone();
        let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
        let (done_tx, done_rx) = mpsc::channel::<()>();

        let thread = thread::Builder::new()
            .name("openagent-gateway-rt".to_owned())
            .spawn(move || {
                rt.block_on(async move {
                    let _ = shutdown_rx.await;
                });
                // Drop the runtime on its own thread before signalling exit so
                // callers only join once Tokio teardown has finished.
                drop(rt);
                let _ = done_tx.send(());
            })
            .map_err(|err| {
                GatewayError::protocol(&format!("failed to spawn gateway runtime thread: {err}"))
            })?;
        let thread_id = thread.thread().id();

        Ok(Arc::new(Self {
            handle,
            state: AtomicU8::new(STATE_RUNNING),
            runtime_cancel: CancelToken::new(),
            thread_id,
            stopped_mu: Mutex::new(false),
            stopped_cv: Condvar::new(),
            inner: Mutex::new(RuntimeControl {
                shutdown_tx: Some(shutdown_tx),
                done_rx: Some(done_rx),
                thread: Some(thread),
            }),
        }))
    }

    /// Returns a handle for spawning tasks onto this runtime thread.
    pub(crate) fn handle(&self) -> &tokio::runtime::Handle {
        &self.handle
    }

    /// Returns `true` once shutdown has started or completed.
    pub(crate) fn is_shutdown(&self) -> bool {
        self.state.load(Ordering::Acquire) != STATE_RUNNING
    }

    /// Returns a clone of the runtime-wide cancellation token.
    pub(crate) fn cancellation_token(&self) -> CancelToken {
        self.runtime_cancel.clone()
    }

    /// Signals shutdown and waits up to `timeout` for the runtime thread to exit.
    ///
    /// Returns `false` immediately when called from the runtime thread itself
    /// (avoiding self-join deadlock) or when `timeout` elapses before the
    /// thread exits. Returns `true` once the runtime thread has exited and been
    /// joined, including for concurrent or repeated callers.
    pub(crate) fn shutdown(&self, timeout: Duration) -> bool {
        if thread::current().id() == self.thread_id {
            return false;
        }
        if self.state.load(Ordering::Acquire) == STATE_STOPPED {
            return true;
        }

        if self
            .state
            .compare_exchange(
                STATE_RUNNING,
                STATE_SHUTTING_DOWN,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_ok()
        {
            // Claim `shutdown_tx` inside a drop guard before cancelling waiters
            // so a panicking waker can never strand the runtime in
            // `STATE_SHUTTING_DOWN`.
            let shutdown_guard = ShutdownSignalGuard(
                self.inner
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .shutdown_tx
                    .take(),
            );
            self.runtime_cancel.cancel_no_unwind();
            drop(shutdown_guard);
        }

        self.wait_for_stop(timeout)
    }

    fn wait_for_stop(&self, timeout: Duration) -> bool {
        let deadline = Instant::now().checked_add(timeout);
        loop {
            let done_rx = {
                let stopped_guard = self
                    .stopped_mu
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                if *stopped_guard {
                    return true;
                }
                let maybe_rx = self
                    .inner
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .done_rx
                    .take();
                if let Some(rx) = maybe_rx {
                    Some(rx)
                } else {
                    let (guard, timed_out) = if let Some(d) = deadline {
                        let remaining = d.saturating_duration_since(Instant::now());
                        if remaining.is_zero() {
                            return self.state.load(Ordering::Acquire) == STATE_STOPPED;
                        }
                        let (guard, res) = self
                            .stopped_cv
                            .wait_timeout(stopped_guard, remaining)
                            .unwrap_or_else(PoisonError::into_inner);
                        (guard, res.timed_out())
                    } else {
                        let guard = self
                            .stopped_cv
                            .wait(stopped_guard)
                            .unwrap_or_else(PoisonError::into_inner);
                        (guard, false)
                    };
                    if *guard {
                        return true;
                    }
                    if timed_out {
                        return self.state.load(Ordering::Acquire) == STATE_STOPPED;
                    }
                    None
                }
            };

            if let Some(rx) = done_rx {
                let recv_res = match deadline {
                    Some(d) => rx.recv_timeout(d.saturating_duration_since(Instant::now())),
                    None => rx.recv().map_err(|_| mpsc::RecvTimeoutError::Disconnected),
                };
                match recv_res {
                    Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                        self.finish_shutdown();
                        return true;
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        // Return `done_rx` under `stopped_mu` before notifying so
                        // a waiting caller with a longer deadline can claim it
                        // without a lost wakeup.
                        let _stopped_guard = self
                            .stopped_mu
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner);
                        self.inner
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner)
                            .done_rx = Some(rx);
                        self.stopped_cv.notify_all();
                        return false;
                    }
                }
            }
        }
    }

    fn finish_shutdown(&self) {
        let thread = self
            .inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .thread
            .take();
        if let Some(handle) = thread {
            let _ = handle.join();
        }
        self.state.store(STATE_STOPPED, Ordering::Release);
        let mut stopped = self
            .stopped_mu
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *stopped = true;
        self.stopped_cv.notify_all();
    }
}

impl Drop for GatewayRuntime {
    fn drop(&mut self) {
        if self.state.load(Ordering::Acquire) != STATE_STOPPED {
            self.state.store(STATE_SHUTTING_DOWN, Ordering::Release);
            let shutdown_guard = ShutdownSignalGuard(
                self.inner
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .shutdown_tx
                    .take(),
            );
            self.runtime_cancel.cancel_no_unwind();
            drop(shutdown_guard);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;
    use std::task::{Context, Poll, Wake, Waker};

    struct PanickingWaker(Arc<AtomicBool>);

    impl Wake for PanickingWaker {
        #[allow(clippy::panic)] // Intentional panic to test Drop does not unwind.
        fn wake(self: Arc<Self>) {
            self.0.store(true, Ordering::SeqCst);
            panic!("intentional runtime drop waker panic");
        }
    }

    #[test]
    fn runtime_drop_does_not_unwind_when_waker_panics() -> Result<(), GatewayError> {
        let rt = GatewayRuntime::new()?;
        let token = rt.cancellation_token();
        let fired = Arc::new(AtomicBool::new(false));
        let waker = Waker::from(Arc::new(PanickingWaker(Arc::clone(&fired))));
        let mut fut = std::pin::pin!(token.cancelled());
        assert_eq!(
            fut.as_mut().poll(&mut Context::from_waker(&waker)),
            Poll::Pending
        );

        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| drop(rt)));
        assert!(res.is_ok(), "GatewayRuntime::drop must not unwind");
        assert!(fired.load(Ordering::SeqCst));
        assert!(token.is_cancelled());
        Ok(())
    }
}
