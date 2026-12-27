//! Unit tests for `gateway::handle`.

use super::*;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Wake, Waker};
use std::time::Duration;

struct CountingWaker(AtomicUsize);

impl Wake for CountingWaker {
    fn wake(self: Arc<Self>) {
        self.wake_by_ref();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

#[test]
fn handle_start_and_idempotent_shutdown_join_runtime_cleanly() -> Result<(), GatewayPublicError> {
    let handle = GatewayRuntimeHandle::start(GatewayRuntimeConfig {
        limits: GatewayRuntimeLimits::default(),
        execution_mode: ExecutionMode::Unified,
    })?;
    assert_eq!(handle.execution_mode(), ExecutionMode::Unified);
    let cancel = handle.new_cancel_handle();
    assert!(!cancel.is_cancelled());

    assert!(handle.shutdown(Duration::from_secs(5)));
    assert!(handle.inner.runtime.is_shutdown());
    assert!(handle.shutdown(Duration::from_secs(5)));
    Ok(())
}

#[test]
fn cancel_observer_has_no_mutation_and_reflects_cancel() {
    let handle = CancelHandle::new();
    let observer: CancelObserver = handle.observer();
    assert!(!observer.is_cancelled());
    assert!(!handle.is_cancelled());

    handle.cancel_no_unwind();
    assert!(observer.is_cancelled());
    assert!(handle.is_cancelled());
}

#[test]
fn invalid_runtime_limits_return_typed_invalid_config() {
    let cases = [
        GatewayRuntimeLimits {
            max_concurrent_requests: 0,
            ..GatewayRuntimeLimits::default()
        },
        GatewayRuntimeLimits {
            max_queued_requests: 0,
            ..GatewayRuntimeLimits::default()
        },
        GatewayRuntimeLimits {
            admission_timeout: Duration::ZERO,
            ..GatewayRuntimeLimits::default()
        },
        GatewayRuntimeLimits {
            connect_timeout: Duration::ZERO,
            ..GatewayRuntimeLimits::default()
        },
        GatewayRuntimeLimits {
            first_byte_timeout: Duration::ZERO,
            ..GatewayRuntimeLimits::default()
        },
        GatewayRuntimeLimits {
            idle_timeout: Duration::ZERO,
            ..GatewayRuntimeLimits::default()
        },
        GatewayRuntimeLimits {
            shutdown_timeout: Duration::ZERO,
            ..GatewayRuntimeLimits::default()
        },
        GatewayRuntimeLimits {
            idle_timeout: Duration::from_secs(24 * 60 * 60 + 1),
            ..GatewayRuntimeLimits::default()
        },
    ];
    for limits in cases {
        let err = GatewayRuntimeHandle::start(GatewayRuntimeConfig {
            limits,
            execution_mode: ExecutionMode::Legacy,
        });
        assert!(
            matches!(err, Err(GatewayPublicError::InvalidConfig { .. })),
            "expected InvalidConfig, got {err:?}"
        );
    }
}

#[test]
fn policy_epoch_handle_bump_cancels_registered_tokens_without_holding_lock() {
    struct ReentrantWaker {
        epoch: PolicyEpochHandle,
        observed: Arc<Mutex<Option<PolicyGeneration>>>,
        woken: Arc<AtomicBool>,
    }

    impl Wake for ReentrantWaker {
        fn wake(self: Arc<Self>) {
            let live = self.epoch.live_generation();
            if let Ok(mut slot) = self.observed.lock() {
                *slot = Some(live);
            }
            self.woken.store(true, Ordering::SeqCst);
        }
    }

    let epoch = PolicyEpochHandle::new(PolicyGeneration::INITIAL);
    assert_eq!(epoch.live_generation(), PolicyGeneration::INITIAL);

    let token = CancelToken::new();
    let observed = Arc::new(Mutex::new(None));
    let woken = Arc::new(AtomicBool::new(false));
    let waker = Waker::from(Arc::new(ReentrantWaker {
        epoch: epoch.clone(),
        observed: Arc::clone(&observed),
        woken: Arc::clone(&woken),
    }));
    let mut fut = Box::pin(token.cancelled());
    let mut cx = Context::from_waker(&waker);
    assert_eq!(fut.as_mut().poll(&mut cx), Poll::Pending);

    let id = epoch.register_if_current(PolicyGeneration::INITIAL, token.clone());
    assert!(id.is_ok());

    let stale = epoch.register_if_current(PolicyGeneration::new(999), CancelToken::new());
    assert_eq!(stale, Err(PolicyGeneration::INITIAL));

    let next = epoch.bump_and_cancel_all();
    assert_eq!(next, PolicyGeneration::INITIAL.next());
    assert!(token.is_cancelled());
    assert!(woken.load(Ordering::SeqCst));
    assert_eq!(
        observed.lock().ok().and_then(|g| *g),
        Some(PolicyGeneration::INITIAL.next())
    );

    let count_waker = Waker::from(Arc::new(CountingWaker(AtomicUsize::new(0))));
    let mut cx2 = Context::from_waker(&count_waker);
    assert_eq!(fut.as_mut().poll(&mut cx2), Poll::Ready(()));
}
