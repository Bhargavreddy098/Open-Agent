//! Unit tests for bounded request admission (`Admission`, `Permit`) and
//! aggregate event byte budgeting (`ByteBudget`, `EventTicket`).

use crate::gateway::client::{
    Admission, ByteBudget, CancelToken, EventTicket, GatewayError, GatewayLimits, Permit,
};
use std::future::Future;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::pin::pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::task::{Context, Waker};
use std::time::Duration;

fn noop_waker() -> &'static Waker {
    Waker::noop()
}

fn build_current_thread_rt() -> Result<tokio::runtime::Runtime, std::io::Error> {
    tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
}

fn assert_send_static<T: Send + 'static>() {}

fn limits_with(
    max_concurrent_requests: usize,
    max_queued_requests: usize,
    admission_timeout: Duration,
) -> GatewayLimits {
    GatewayLimits {
        max_concurrent_requests,
        max_queued_requests,
        admission_timeout,
        ..GatewayLimits::default()
    }
}

async fn yield_until(mut cond: impl FnMut() -> bool) -> bool {
    for _ in 0..1_000 {
        if cond() {
            return true;
        }
        tokio::task::yield_now().await;
    }
    cond()
}

#[test]
fn admission_types_are_send_and_static() {
    assert_send_static::<Admission>();
    assert_send_static::<Permit>();
    assert_send_static::<ByteBudget>();
    assert_send_static::<EventTicket>();
}

#[test]
fn admission_limits_concurrency_and_releases_permits() -> Result<(), Box<dyn std::error::Error>> {
    let rt = build_current_thread_rt()?;
    let limits = limits_with(2, 4, Duration::from_secs(2));
    let admission = Arc::new(Admission::new(&limits));
    let cancel = CancelToken::new();

    rt.block_on(async {
        let p1 = admission.acquire(&cancel).await?;
        let p2 = admission.acquire(&cancel).await?;
        assert_eq!(admission.available_slots(), 0);
        assert_eq!(admission.available_queue(), 4);

        let third_entered = Arc::new(AtomicBool::new(false));
        let third_entered_flag = Arc::clone(&third_entered);
        let third_adm = Arc::clone(&admission);
        let third_cancel = cancel.clone();

        let (release_tx, release_rx) = tokio::sync::oneshot::channel::<()>();
        let third_task = tokio::spawn(async move {
            let permit = third_adm.acquire(&third_cancel).await?;
            third_entered_flag.store(true, Ordering::SeqCst);
            let _ = release_rx.await;
            drop(permit);
            Ok::<(), GatewayError>(())
        });

        // Yield until the third task enters the queue and parks on slots.
        assert!(yield_until(|| admission.available_queue() == 3).await);
        assert!(
            !third_entered.load(Ordering::SeqCst),
            "third request must wait while both execution slots are held"
        );
        assert_eq!(admission.available_slots(), 0);
        assert_eq!(admission.available_queue(), 3);

        // Release one slot: the queued request should advance and drop its queue permit.
        drop(p1);
        assert!(
            yield_until(|| third_entered.load(Ordering::SeqCst)).await,
            "third request must proceed once a slot is released"
        );
        assert_eq!(admission.available_slots(), 0);
        assert_eq!(
            admission.available_queue(),
            4,
            "queue permit must be dropped after execution permit is acquired"
        );

        let _ = release_tx.send(());
        drop(p2);
        let task_res = third_task.await?;
        assert_eq!(task_res, Ok(()));
        assert_eq!(admission.available_slots(), 2);
        assert_eq!(admission.available_queue(), 4);

        Ok::<(), Box<dyn std::error::Error>>(())
    })
}

#[test]
fn admission_overloads_when_queue_is_full() -> Result<(), Box<dyn std::error::Error>> {
    let rt = build_current_thread_rt()?;
    let limits = limits_with(2, 1, Duration::from_millis(100));
    let admission = Arc::new(Admission::new(&limits));
    let cancel = CancelToken::new();

    rt.block_on(async {
        let p1 = admission.acquire(&cancel).await?;
        let p2 = admission.acquire(&cancel).await?;
        assert_eq!(admission.available_slots(), 0);
        assert_eq!(admission.available_queue(), 1);

        // Request 3 occupies the single queue slot and waits for an execution slot.
        let req3_adm = Arc::clone(&admission);
        let req3_cancel = cancel.clone();
        let req3_task = tokio::spawn(async move { req3_adm.acquire(&req3_cancel).await });

        assert!(yield_until(|| admission.available_queue() == 0).await);
        assert_eq!(admission.available_slots(), 0);
        assert_eq!(admission.available_queue(), 0);

        // Request 4 cannot enter the full queue before admission_timeout expires.
        let req4 = admission.acquire(&cancel).await;
        assert!(
            matches!(
                req4,
                Err(GatewayError::Overloaded {
                    max_concurrent: 2,
                    max_queued: 1,
                })
            ),
            "expected Overloaded(2, 1), got {req4:?}"
        );

        // Wait for req3 to time out waiting on slots before releasing p1/p2 so
        // its Overloaded outcome is deterministic and never races with drop.
        let req3_res = req3_task.await?;
        assert!(
            matches!(
                req3_res,
                Err(GatewayError::Overloaded {
                    max_concurrent: 2,
                    max_queued: 1,
                })
            ),
            "expected Overloaded(2, 1) for req3, got {req3_res:?}"
        );
        drop(p1);
        drop(p2);
        assert_eq!(admission.available_slots(), 2);
        assert_eq!(admission.available_queue(), 1);
        Ok::<(), Box<dyn std::error::Error>>(())
    })
}

#[test]
fn admission_cancel_while_queued_never_dispatches() -> Result<(), Box<dyn std::error::Error>> {
    let rt = build_current_thread_rt()?;
    let limits = limits_with(1, 2, Duration::from_secs(5));
    let admission = Arc::new(Admission::new(&limits));
    let holder_cancel = CancelToken::new();
    let queued_cancel = CancelToken::new();

    rt.block_on(async {
        let p1 = admission.acquire(&holder_cancel).await?;
        assert_eq!(admission.available_slots(), 0);
        assert_eq!(admission.available_queue(), 2);

        let dispatched = Arc::new(AtomicBool::new(false));
        let dispatched_flag = Arc::clone(&dispatched);
        let waiter_adm = Arc::clone(&admission);
        let waiter_cancel = queued_cancel.clone();
        let waiter_task = tokio::spawn(async move {
            let permit = waiter_adm.acquire(&waiter_cancel).await?;
            dispatched_flag.store(true, Ordering::SeqCst);
            drop(permit);
            Ok::<(), GatewayError>(())
        });

        assert!(yield_until(|| admission.available_queue() == 1).await);
        assert_eq!(admission.available_queue(), 1);

        queued_cancel.cancel();
        let waiter_res = tokio::time::timeout(Duration::from_secs(2), waiter_task).await??;
        assert_eq!(waiter_res, Err(GatewayError::Cancelled));
        assert!(!dispatched.load(Ordering::SeqCst));
        assert_eq!(admission.available_slots(), 0);
        assert_eq!(admission.available_queue(), 2);

        drop(p1);
        assert_eq!(admission.available_slots(), 1);
        assert_eq!(admission.available_queue(), 2);
        Ok::<(), Box<dyn std::error::Error>>(())
    })
}

#[test]
fn admission_releases_permits_on_every_exit_path() -> Result<(), Box<dyn std::error::Error>> {
    let rt = build_current_thread_rt()?;
    let limits = limits_with(2, 2, Duration::from_millis(100));
    let admission = Arc::new(Admission::new(&limits));

    rt.block_on(async {
        // 1. Success path.
        let cancel = CancelToken::new();
        {
            let _permit = admission.acquire(&cancel).await?;
            assert_eq!(admission.available_slots(), 1);
        }
        assert_eq!(admission.available_slots(), 2);
        assert_eq!(admission.available_queue(), 2);

        // 2. Early error return path while holding permit.
        let err_res: Result<(), &'static str> = {
            let _permit = admission.acquire(&cancel).await?;
            assert_eq!(admission.available_slots(), 1);
            Err("boom")
        };
        assert_eq!(err_res, Err("boom"));
        assert_eq!(admission.available_slots(), 2);
        assert_eq!(admission.available_queue(), 2);

        // 3. Pre-cancelled and runtime-cancelled paths.
        let pre_cancelled = CancelToken::new();
        pre_cancelled.cancel();
        assert_eq!(
            admission.acquire(&pre_cancelled).await.err(),
            Some(GatewayError::Cancelled)
        );
        let rt_cancelled = CancelToken::new();
        rt_cancelled.cancel();
        assert_eq!(
            admission
                .acquire_with_runtime(&cancel, &rt_cancelled)
                .await
                .err(),
            Some(GatewayError::Cancelled)
        );
        assert_eq!(admission.available_slots(), 2);
        assert_eq!(admission.available_queue(), 2);

        // 4. Dropped future before completion while queued on slots.
        let p1 = admission.acquire(&cancel).await?;
        let p2 = admission.acquire(&cancel).await?;
        {
            let mut queued_fut = pin!(admission.acquire(&cancel));
            let mut cx = Context::from_waker(noop_waker());
            assert!(queued_fut.as_mut().poll(&mut cx).is_pending());
            assert_eq!(admission.available_queue(), 1);
            // queued_fut dropped here while holding a queue permit.
        }
        assert_eq!(admission.available_queue(), 2);
        drop(p1);
        drop(p2);
        assert_eq!(admission.available_slots(), 2);
        assert_eq!(admission.available_queue(), 2);

        Ok::<(), Box<dyn std::error::Error>>(())
    })
}

#[test]
fn byte_budget_blocks_then_releases_on_ticket_drop() -> Result<(), Box<dyn std::error::Error>> {
    let rt = build_current_thread_rt()?;
    let budget = ByteBudget::new(1024);
    let cancel = CancelToken::new();
    assert_eq!(budget.cap(), 1024);
    assert_eq!(budget.used(), 0);

    rt.block_on(async {
        let t1 = budget.acquire(1024, &cancel).await?;
        assert_eq!(budget.used(), 1024);

        let acquired = Arc::new(AtomicUsize::new(0));
        let acquired_flag = Arc::clone(&acquired);
        let budget_clone = Arc::clone(&budget);
        let cancel_clone = cancel.clone();

        // Confirm direct first poll is Pending before spawning background waiter.
        {
            let mut blocked = pin!(budget.acquire(512, &cancel));
            let mut cx = Context::from_waker(noop_waker());
            assert!(blocked.as_mut().poll(&mut cx).is_pending());
        }

        let waiter = tokio::spawn(async move {
            let t2 = budget_clone.acquire(512, &cancel_clone).await?;
            acquired_flag.store(1, Ordering::SeqCst);
            assert_eq!(budget_clone.used(), 512);
            drop(t2);
            Ok::<(), GatewayError>(())
        });

        // Confirm the spawned waiter has polled and parked before dropping t1.
        for _ in 0..8 {
            tokio::task::yield_now().await;
        }
        assert_eq!(acquired.load(Ordering::SeqCst), 0);

        drop(t1);
        let waiter_res = tokio::time::timeout(Duration::from_secs(2), waiter).await??;
        assert_eq!(waiter_res, Ok(()));
        assert_eq!(acquired.load(Ordering::SeqCst), 1);
        assert_eq!(budget.used(), 0);

        Ok::<(), Box<dyn std::error::Error>>(())
    })
}

#[test]
fn byte_budget_rejects_oversized_event() -> Result<(), Box<dyn std::error::Error>> {
    let rt = build_current_thread_rt()?;
    let budget = ByteBudget::new(256);
    let cancel = CancelToken::new();

    rt.block_on(async {
        let res =
            tokio::time::timeout(Duration::from_secs(1), budget.acquire(257, &cancel)).await?;
        assert!(
            matches!(res, Err(GatewayError::Protocol(_))),
            "expected Protocol error for oversized event, got {res:?}"
        );
        assert_eq!(budget.used(), 0);

        // Zero-byte events succeed cleanly even when budget is at capacity.
        let full = budget.acquire(256, &cancel).await?;
        let zero = budget.acquire(0, &cancel).await?;
        assert_eq!(budget.used(), 256);
        drop(zero);
        assert_eq!(budget.used(), 256);
        drop(full);
        assert_eq!(budget.used(), 0);
        Ok::<(), Box<dyn std::error::Error>>(())
    })
}

#[test]
fn byte_budget_acquire_is_cancellable_while_blocked() -> Result<(), Box<dyn std::error::Error>> {
    let rt = build_current_thread_rt()?;
    let budget = ByteBudget::new(100);
    let hold_cancel = CancelToken::new();
    let waiter_cancel = CancelToken::new();

    rt.block_on(async {
        let t1 = budget.acquire(100, &hold_cancel).await?;
        assert_eq!(budget.used(), 100);

        let budget_clone = Arc::clone(&budget);
        let cancel_clone = waiter_cancel.clone();
        let waiter = tokio::spawn(async move { budget_clone.acquire(50, &cancel_clone).await });

        // Yield until the spawned waiter parks on the full budget before cancelling.
        for _ in 0..8 {
            tokio::task::yield_now().await;
        }
        waiter_cancel.cancel();

        let waiter_res = tokio::time::timeout(Duration::from_secs(2), waiter).await??;
        assert!(
            matches!(waiter_res, Err(GatewayError::Cancelled)),
            "expected Cancelled while blocked on byte budget, got {waiter_res:?}"
        );
        assert_eq!(budget.used(), 100);

        drop(t1);
        assert_eq!(budget.used(), 0);
        Ok::<(), Box<dyn std::error::Error>>(())
    })
}

#[test]
fn byte_budget_releases_on_ticket_drop_during_unwind() -> Result<(), Box<dyn std::error::Error>> {
    let rt = build_current_thread_rt()?;
    let budget = ByteBudget::new(512);
    let cancel = CancelToken::new();

    let ticket = rt.block_on(budget.acquire(300, &cancel))?;
    assert_eq!(budget.used(), 300);

    let result = catch_unwind(AssertUnwindSafe(move || {
        let _held = ticket;
        resume_unwind(Box::new("simulated unwind"));
    }));
    assert!(result.is_err());
    assert_eq!(budget.used(), 0);
    Ok(())
}
