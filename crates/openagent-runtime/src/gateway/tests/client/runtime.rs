//! Runtime lifecycle tests for `GatewayRuntime`.

use crate::gateway::client::{GatewayError, GatewayRuntime};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Barrier, mpsc};
use std::thread;
use std::time::Duration;

#[test]
fn runtime_starts_and_shuts_down() -> Result<(), GatewayError> {
    let rt = GatewayRuntime::new()?;
    assert!(!rt.is_shutdown());
    assert!(!rt.cancellation_token().is_cancelled());

    assert!(rt.shutdown(Duration::from_secs(5)));
    assert!(rt.is_shutdown());
    assert!(rt.cancellation_token().is_cancelled());
    Ok(())
}

#[test]
fn runtime_shutdown_is_idempotent_and_concurrent() -> Result<(), GatewayError> {
    let rt = GatewayRuntime::new()?;
    let barrier = Arc::new(Barrier::new(2));

    let rt_a = Arc::clone(&rt);
    let b_a = Arc::clone(&barrier);
    let t_a = thread::spawn(move || {
        b_a.wait();
        rt_a.shutdown(Duration::from_secs(5))
    });

    let rt_b = Arc::clone(&rt);
    let b_b = Arc::clone(&barrier);
    let t_b = thread::spawn(move || {
        b_b.wait();
        rt_b.shutdown(Duration::from_secs(5))
    });

    assert!(matches!(t_a.join(), Ok(true)));
    assert!(matches!(t_b.join(), Ok(true)));
    assert!(rt.shutdown(Duration::from_secs(5)));
    assert!(rt.is_shutdown());
    Ok(())
}

#[test]
fn runtime_shutdown_from_its_own_thread_returns_false() -> Result<(), Box<dyn std::error::Error>> {
    let rt = GatewayRuntime::new()?;
    let rt_clone = Arc::clone(&rt);
    let (tx, rx) = mpsc::sync_channel::<bool>(1);

    let _jh = rt.handle().spawn(async move {
        let result = rt_clone.shutdown(Duration::from_secs(5));
        let _ = tx.send(result);
    });

    let from_self = rx.recv_timeout(Duration::from_secs(5))?;
    assert!(!from_self, "shutdown from runtime thread must return false");
    assert!(
        !rt.is_shutdown(),
        "self-thread shutdown must not transition state"
    );
    assert!(rt.shutdown(Duration::from_secs(5)));
    assert!(rt.is_shutdown());
    Ok(())
}

#[test]
fn runtime_rejects_work_after_shutdown() -> Result<(), Box<dyn std::error::Error>> {
    let rt = GatewayRuntime::new()?;
    assert!(rt.shutdown(Duration::from_secs(5)));
    assert!(rt.cancellation_token().is_cancelled());

    let ran = Arc::new(AtomicBool::new(false));
    let ran_clone = Arc::clone(&ran);
    let jh = rt.handle().spawn(async move {
        ran_clone.store(true, Ordering::SeqCst);
    });

    let local_rt = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()?;
    let join_res = local_rt.block_on(jh);
    assert!(
        matches!(join_res, Err(ref err) if err.is_cancelled()),
        "spawn after shutdown should yield cancelled JoinError, got {join_res:?}"
    );
    assert!(!ran.load(Ordering::SeqCst));
    Ok(())
}

#[test]
fn runtime_drop_without_explicit_shutdown_does_not_hang() -> Result<(), GatewayError> {
    let rt = GatewayRuntime::new()?;
    let token = rt.cancellation_token();
    assert!(!token.is_cancelled());
    drop(rt);
    assert!(token.is_cancelled());
    Ok(())
}
