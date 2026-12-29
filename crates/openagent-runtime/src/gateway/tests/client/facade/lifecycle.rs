//! Behavioral regression tests for Phase 2 Batch R3:
//! cancellation, deadlines, sink-closed racing, waker unwind/drop safety,
//! and runtime lifecycle (I-6, I-8, I-9, I-10).

use super::{make_client, openai_delta_frame, test_request};
use crate::gateway::NormalizedStreamEvent;
use crate::gateway::client::{
    CancelToken, Credential, DeadlineConfig, DecodeMode, GatewayError, GatewayEvent, GatewayLimits,
    GatewayRuntime, TimeoutStage, estimate_event_bytes,
};
use crate::gateway::tests::mock_http::{MockBehavior, MockMilestone, MockServer};
use openagent_protocol::{AuthHeaderMode, ProviderSourceKind};
use std::future::Future;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::task::{Context, Poll, Wake, Waker};
use std::thread;
use std::time::{Duration, Instant};

fn wait_with_timeout<T: Send + 'static>(
    timeout: Duration,
    label: &str,
    f: impl FnOnce() -> T + Send + 'static,
) -> Result<T, Box<dyn std::error::Error>> {
    let (tx, rx) = mpsc::channel();
    let handle = thread::spawn(move || {
        let _ = tx.send(f());
    });
    match rx.recv_timeout(timeout) {
        Ok(val) => {
            let _ = handle.join();
            Ok(val)
        }
        Err(_) => Err(format!("timed out after {timeout:?}: {label}").into()),
    }
}

// ---------------------------------------------------------------------------
// I-6: overall_deadline starts AFTER admission & covers ByteBudget / reserve()
// ---------------------------------------------------------------------------

#[test]
fn i6_overall_deadline_starts_after_admission_and_succeeds()
-> Result<(), Box<dyn std::error::Error>> {
    let mock = MockServer::start(vec![
        MockBehavior::ReadThenHang,
        MockBehavior::SseFrames {
            frames: vec![
                openai_delta_frame("chatcmpl-i6-ok", "after-queue", Some("stop"), None),
                b"data: [DONE]\n\n".to_vec(),
            ],
            frame_delay: Duration::ZERO,
            close_after: true,
        },
    ])?;
    let limits = GatewayLimits {
        max_concurrent_requests: 1,
        max_queued_requests: 1,
        admission_timeout: Duration::from_secs(5),
        ..GatewayLimits::default()
    };
    let (rt, client) = make_client(limits)?;

    // Request 1 occupies the sole execution slot.
    let cancel1 = CancelToken::new();
    let c1 = Arc::clone(&client);
    let t1 = cancel1.clone();
    let r1 = test_request(
        &mock.base_url(),
        ProviderSourceKind::SelfHostedGateway,
        AuthHeaderMode::None,
        Credential::None,
        DecodeMode::Stream,
    );
    let h1 = thread::spawn(move || c1.stream(r1, &t1, |_| {}));
    assert!(
        mock.wait_for(Duration::from_secs(5), |m| {
            matches!(m, MockMilestone::RequestReceived(_))
        })
        .is_some()
    );

    // Request 2 has a 200ms overall deadline. Hold req1 for 300ms after req2 queues
    // so an overall deadline started pre-admission expires while queued.
    let cancel2 = CancelToken::new();
    let c2 = Arc::clone(&client);
    let t2 = cancel2.clone();
    let mut r2 = test_request(
        &mock.base_url(),
        ProviderSourceKind::SelfHostedGateway,
        AuthHeaderMode::None,
        Credential::None,
        DecodeMode::Stream,
    );
    r2.deadlines = DeadlineConfig {
        overall_deadline: Some(Duration::from_millis(200)),
        ..DeadlineConfig::default()
    };
    let h2 = thread::spawn(move || {
        let mut texts = Vec::new();
        let res = c2.stream(r2, &t2, |ev| {
            let GatewayEvent::Provider(inner) = ev;
            if let NormalizedStreamEvent::TextDelta(t) = inner {
                texts.push(t.clone());
            }
        });
        (texts, res)
    });

    let queue_deadline = Instant::now() + Duration::from_secs(2);
    while client.admission().available_queue() != 0 && Instant::now() < queue_deadline {
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(client.admission().available_queue(), 0);

    thread::sleep(Duration::from_millis(300));
    cancel1.cancel();
    let _ = h1.join().map_err(|_| "req1 thread panicked")?;

    let (texts, res2) = h2.join().map_err(|_| "req2 thread panicked")?;
    assert!(
        res2.is_ok(),
        "expected req2 to receive its full post-admission overall_deadline window, got {res2:?}"
    );
    assert_eq!(texts, vec!["after-queue"]);
    assert_eq!(
        client.admission().available_slots(),
        client.limits().max_concurrent_requests
    );
    assert!(rt.shutdown(Duration::from_secs(5)));
    Ok(())
}

#[test]
fn i6_overall_deadline_covers_stalled_byte_budget_and_releases_slot()
-> Result<(), Box<dyn std::error::Error>> {
    let sample = NormalizedStreamEvent::TextDelta("a".repeat(256));
    let single_est = estimate_event_bytes(&sample);

    let mock = MockServer::start(vec![MockBehavior::SseFrames {
        frames: vec![
            openai_delta_frame("c-i6-budget-1", &"a".repeat(256), None, None),
            openai_delta_frame("c-i6-budget-2", &"b".repeat(256), None, None),
            openai_delta_frame("c-i6-budget-3", &"c".repeat(256), Some("stop"), None),
            b"data: [DONE]\n\n".to_vec(),
        ],
        frame_delay: Duration::ZERO,
        close_after: true,
    }])?;

    let limits = GatewayLimits {
        max_concurrent_requests: 1,
        event_channel_capacity: 1,
        event_byte_budget: single_est,
        aggregate_event_byte_budget: single_est,
        idle_timeout: Duration::from_secs(10),
        ..GatewayLimits::default()
    };
    let (rt, client) = make_client(limits)?;
    let cancel = CancelToken::new();
    let mut req = test_request(
        &mock.base_url(),
        ProviderSourceKind::SelfHostedGateway,
        AuthHeaderMode::None,
        Credential::None,
        DecodeMode::Stream,
    );
    req.deadlines = DeadlineConfig {
        overall_deadline: Some(Duration::from_millis(200)),
        ..DeadlineConfig::default()
    };

    let (mut event_rx, terminal_rx) = client.spawn_stream_raw(req, &cancel)?;
    // Hold event 1 and its ticket so producer blocks on ByteBudget / reserve().
    let held = event_rx.blocking_recv();
    assert!(held.is_some(), "expected first event");

    let term_res = wait_with_timeout(
        Duration::from_secs(2),
        "producer blocked on ByteBudget must fail with Timeout(Overall)",
        move || terminal_rx.blocking_recv(),
    )??;

    assert_eq!(term_res, Err(GatewayError::Timeout(TimeoutStage::Overall)));
    let slot_deadline = Instant::now() + Duration::from_secs(2);
    while client.admission().available_slots() != 1 && Instant::now() < slot_deadline {
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(client.admission().available_slots(), 1);
    drop(held);
    drop(event_rx);
    assert_eq!(client.aggregate_budget().used(), 0);
    assert!(rt.shutdown(Duration::from_secs(5)));
    Ok(())
}

#[test]
fn i6_overall_deadline_covers_stalled_channel_reserve() -> Result<(), Box<dyn std::error::Error>> {
    // Enough byte budget for many events, but channel capacity is 1 so producer
    // blocks inside `event_tx.reserve()` once event 1 sits in the buffer.
    let mock = MockServer::start(vec![MockBehavior::SseFrames {
        frames: vec![
            openai_delta_frame("c-i6-chan-1", "one", None, None),
            openai_delta_frame("c-i6-chan-2", "two", None, None),
            openai_delta_frame("c-i6-chan-3", "three", Some("stop"), None),
            b"data: [DONE]\n\n".to_vec(),
        ],
        frame_delay: Duration::ZERO,
        close_after: true,
    }])?;

    let limits = GatewayLimits {
        max_concurrent_requests: 1,
        event_channel_capacity: 1,
        idle_timeout: Duration::from_secs(10),
        ..GatewayLimits::default()
    };
    let (rt, client) = make_client(limits)?;
    let cancel = CancelToken::new();
    let mut req = test_request(
        &mock.base_url(),
        ProviderSourceKind::SelfHostedGateway,
        AuthHeaderMode::None,
        Credential::None,
        DecodeMode::Stream,
    );
    req.deadlines = DeadlineConfig {
        overall_deadline: Some(Duration::from_millis(200)),
        ..DeadlineConfig::default()
    };

    let (event_rx, terminal_rx) = client.spawn_stream_raw(req, &cancel)?;
    // Do NOT drain `event_rx` so the producer blocks in `event_tx.reserve()`.
    let term_res = wait_with_timeout(
        Duration::from_secs(2),
        "producer blocked on event_tx.reserve() must fail with Timeout(Overall)",
        move || terminal_rx.blocking_recv(),
    )??;

    assert_eq!(term_res, Err(GatewayError::Timeout(TimeoutStage::Overall)));
    let slot_deadline = Instant::now() + Duration::from_secs(2);
    while client.admission().available_slots() != 1 && Instant::now() < slot_deadline {
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(client.admission().available_slots(), 1);
    drop(event_rx);
    assert_eq!(client.aggregate_budget().used(), 0);
    assert!(rt.shutdown(Duration::from_secs(5)));
    Ok(())
}

// ---------------------------------------------------------------------------
// I-8: Unwind-safe GatewayRuntime::shutdown() & CancelToken::cancel()
// ---------------------------------------------------------------------------

struct PanicFirstThenCountWaker {
    panicked: AtomicBool,
    after_count: AtomicUsize,
}

impl Wake for PanicFirstThenCountWaker {
    fn wake(self: Arc<Self>) {
        self.wake_by_ref();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        if self.panicked.swap(true, Ordering::SeqCst) {
            self.after_count.fetch_add(1, Ordering::SeqCst);
            return;
        }
        resume_unwind(Box::new("simulated waker panic"));
    }
}

#[test]
fn i8_cancel_token_wakes_all_remaining_waiters_after_waker_panic() {
    let token = CancelToken::new();
    let shared = Arc::new(PanicFirstThenCountWaker {
        panicked: AtomicBool::new(false),
        after_count: AtomicUsize::new(0),
    });
    let waker = Waker::from(Arc::clone(&shared));
    let mut cx = Context::from_waker(&waker);

    let mut f1 = token.cancelled();
    let mut f2 = token.cancelled();
    let mut f3 = token.cancelled();
    assert_eq!(Pin::new(&mut f1).poll(&mut cx), Poll::Pending);
    assert_eq!(Pin::new(&mut f2).poll(&mut cx), Poll::Pending);
    assert_eq!(Pin::new(&mut f3).poll(&mut cx), Poll::Pending);
    assert_eq!(token.waiter_count(), 3);

    let res = catch_unwind(AssertUnwindSafe(|| token.cancel()));
    assert!(res.is_err(), "expected first waker panic to propagate");
    assert!(shared.panicked.load(Ordering::SeqCst));
    assert_eq!(
        shared.after_count.load(Ordering::SeqCst),
        2,
        "all remaining waiters must still be woken after the first waker panics"
    );
    assert_eq!(token.waiter_count(), 0);
}

#[test]
fn i8_runtime_shutdown_completes_after_waker_panic() -> Result<(), Box<dyn std::error::Error>> {
    let rt = GatewayRuntime::new()?;
    let rt_cancel = rt.cancellation_token();
    let shared = Arc::new(PanicFirstThenCountWaker {
        panicked: AtomicBool::new(false),
        after_count: AtomicUsize::new(0),
    });
    let waker = Waker::from(Arc::clone(&shared));
    let mut cx = Context::from_waker(&waker);
    let mut waiter = rt_cancel.cancelled();
    assert_eq!(Pin::new(&mut waiter).poll(&mut cx), Poll::Pending);

    // Phase 4 (HPE-2 / HR1-4): `GatewayRuntime::shutdown` uses `cancel_no_unwind`
    // so a panicking waker never aborts during shutdown or `Drop`.
    let first = catch_unwind(AssertUnwindSafe(|| rt.shutdown(Duration::from_secs(5))));
    assert!(
        matches!(first, Ok(true)),
        "expected shutdown to swallow waker panic and complete cleanly, got {first:?}"
    );
    assert!(shared.panicked.load(Ordering::SeqCst));

    let second = rt.shutdown(Duration::from_secs(2));
    assert!(
        second,
        "second rt.shutdown() must return true promptly even after a waker panicked"
    );
    assert!(rt.is_shutdown());
    Ok(())
}

// ---------------------------------------------------------------------------
// I-9: Race event_tx.closed() across ALL run_stream stages
// ---------------------------------------------------------------------------

#[test]
fn i9_dropping_receiver_while_queued_returns_sink_closed_without_dispatch()
-> Result<(), Box<dyn std::error::Error>> {
    let mock = MockServer::start(vec![MockBehavior::ReadThenHang, MockBehavior::ReadThenHang])?;
    let limits = GatewayLimits {
        max_concurrent_requests: 1,
        max_queued_requests: 1,
        admission_timeout: Duration::from_secs(5),
        ..GatewayLimits::default()
    };
    let (rt, client) = make_client(limits)?;
    let cancel1 = CancelToken::new();
    let cancel2 = CancelToken::new();

    // Hold the sole execution slot with req1.
    let c1 = Arc::clone(&client);
    let t1 = cancel1.clone();
    let r1 = test_request(
        &mock.base_url(),
        ProviderSourceKind::SelfHostedGateway,
        AuthHeaderMode::None,
        Credential::None,
        DecodeMode::Stream,
    );
    let h1 = thread::spawn(move || c1.stream(r1, &t1, |_| {}));
    assert!(
        mock.wait_for(Duration::from_secs(5), |m| {
            matches!(m, MockMilestone::RequestReceived(_))
        })
        .is_some()
    );

    // Queue req2 behind req1.
    let r2 = test_request(
        &mock.base_url(),
        ProviderSourceKind::SelfHostedGateway,
        AuthHeaderMode::None,
        Credential::None,
        DecodeMode::Stream,
    );
    let (event_rx2, terminal_rx2) = client.spawn_stream_raw(r2, &cancel2)?;
    let q_deadline = Instant::now() + Duration::from_secs(2);
    while client.admission().available_queue() != 0 && Instant::now() < q_deadline {
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(client.admission().available_queue(), 0);

    // Drop consumer while req2 is still queued.
    drop(event_rx2);
    let term2 = wait_with_timeout(
        Duration::from_secs(2),
        "queued stream must abort immediately with SinkClosed when event_rx drops",
        move || terminal_rx2.blocking_recv(),
    )??;

    assert_eq!(term2, Err(GatewayError::SinkClosed));
    assert_eq!(
        mock.connection_count(),
        1,
        "queued stream must never open a mock connection after event_rx drops"
    );
    assert_eq!(client.admission().available_queue(), 1);

    cancel1.cancel();
    let _ = h1.join();
    assert!(rt.shutdown(Duration::from_secs(5)));
    Ok(())
}

#[test]
fn i9_dropping_receiver_while_connecting_returns_sink_closed()
-> Result<(), Box<dyn std::error::Error>> {
    let mock = MockServer::start(vec![MockBehavior::AcceptAndHang])?;
    let (rt, client) = make_client(GatewayLimits::default())?;
    let cancel = CancelToken::new();
    let req = test_request(
        &mock.base_url(),
        ProviderSourceKind::SelfHostedGateway,
        AuthHeaderMode::None,
        Credential::None,
        DecodeMode::Stream,
    );

    let (event_rx, terminal_rx) = client.spawn_stream_raw(req, &cancel)?;
    assert!(
        mock.wait_for(Duration::from_secs(5), |m| {
            matches!(m, MockMilestone::ListenerConnected)
        })
        .is_some()
    );

    let started = Instant::now();
    drop(event_rx);
    let term = wait_with_timeout(
        Duration::from_secs(2),
        "stream hanging during connect must abort with SinkClosed when event_rx drops",
        move || terminal_rx.blocking_recv(),
    )??;

    assert_eq!(term, Err(GatewayError::SinkClosed));
    assert!(started.elapsed() < Duration::from_secs(2));
    assert_eq!(
        client.admission().available_slots(),
        client.limits().max_concurrent_requests
    );
    assert!(rt.shutdown(Duration::from_secs(5)));
    Ok(())
}

#[test]
fn i9_dropping_receiver_during_stalled_error_body_returns_sink_closed()
-> Result<(), Box<dyn std::error::Error>> {
    let mock = MockServer::start(vec![MockBehavior::HeadersThenStall {
        status: 500,
        initial_body: b"partial error".to_vec(),
        stall_duration: Duration::from_secs(10),
    }])?;
    let limits = GatewayLimits {
        idle_timeout: Duration::from_secs(10),
        ..GatewayLimits::default()
    };
    let (rt, client) = make_client(limits)?;
    let cancel = CancelToken::new();
    let req = test_request(
        &mock.base_url(),
        ProviderSourceKind::SelfHostedGateway,
        AuthHeaderMode::None,
        Credential::None,
        DecodeMode::Stream,
    );

    let (event_rx, terminal_rx) = client.spawn_stream_raw(req, &cancel)?;
    assert!(
        mock.wait_for(Duration::from_secs(5), |m| {
            matches!(m, MockMilestone::HeadersSent)
        })
        .is_some()
    );

    drop(event_rx);
    let term = wait_with_timeout(
        Duration::from_secs(2),
        "stream stalled reading error body must abort with SinkClosed when event_rx drops",
        move || terminal_rx.blocking_recv(),
    )??;

    assert_eq!(term, Err(GatewayError::SinkClosed));
    assert_eq!(
        client.admission().available_slots(),
        client.limits().max_concurrent_requests
    );
    assert!(rt.shutdown(Duration::from_secs(5)));
    Ok(())
}

#[test]
fn i9_dropping_receiver_while_blocked_on_stream_event_byte_budget_returns_sink_closed()
-> Result<(), Box<dyn std::error::Error>> {
    let sample = NormalizedStreamEvent::TextDelta("a".repeat(256));
    let single_est = estimate_event_bytes(&sample);

    let mock = MockServer::start(vec![MockBehavior::SseFrames {
        frames: vec![
            openai_delta_frame("c-i9-sb-1", &"a".repeat(256), None, None),
            openai_delta_frame("c-i9-sb-2", &"b".repeat(256), None, None),
            b"data: [DONE]\n\n".to_vec(),
        ],
        frame_delay: Duration::ZERO,
        close_after: false,
    }])?;

    let limits = GatewayLimits {
        max_concurrent_requests: 1,
        event_byte_budget: single_est,
        aggregate_event_byte_budget: single_est * 4,
        ..GatewayLimits::default()
    };
    let (rt, client) = make_client(limits)?;
    let cancel = CancelToken::new();
    let req = test_request(
        &mock.base_url(),
        ProviderSourceKind::SelfHostedGateway,
        AuthHeaderMode::None,
        Credential::None,
        DecodeMode::Stream,
    );

    let (mut event_rx, terminal_rx) = client.spawn_stream_raw(req, &cancel)?;
    let held1 = event_rx.blocking_recv();
    assert!(held1.is_some(), "expected first event");

    // Drop receiver without dropping ticket1.
    drop(event_rx);
    let term = wait_with_timeout(
        Duration::from_secs(2),
        "stream blocked on per-stream event_byte_budget must return SinkClosed",
        move || terminal_rx.blocking_recv(),
    )??;

    assert_eq!(term, Err(GatewayError::SinkClosed));
    let slot_deadline = Instant::now() + Duration::from_secs(2);
    while client.admission().available_slots() != 1 && Instant::now() < slot_deadline {
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(client.admission().available_slots(), 1);
    drop(held1);
    assert_eq!(client.aggregate_budget().used(), 0);
    assert!(rt.shutdown(Duration::from_secs(5)));
    Ok(())
}

// ---------------------------------------------------------------------------
// I-10: Hoist Waker clone and drop outside CancelToken's waiters mutex
// ---------------------------------------------------------------------------

struct ReentrantDropWaker {
    wake_count: AtomicUsize,
    on_drop: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

impl Wake for ReentrantDropWaker {
    fn wake(self: Arc<Self>) {
        self.wake_by_ref();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        self.wake_count.fetch_add(1, Ordering::SeqCst);
    }
}

impl Drop for ReentrantDropWaker {
    fn drop(&mut self) {
        if let Some(cb) = self
            .on_drop
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            cb();
        }
    }
}

#[test]
fn i10_waker_drop_reentering_cancel_token_does_not_deadlock()
-> Result<(), Box<dyn std::error::Error>> {
    // (a) Cancelled::drop removes a waiter whose Waker::drop calls token.cancel().
    wait_with_timeout(
        Duration::from_secs(2),
        "Cancelled::drop deadlocked when Waker::drop called token.cancel()",
        || {
            let token = CancelToken::new();
            let tok_for_drop = token.clone();
            let mut fut = token.cancelled();
            {
                let waker = Waker::from(Arc::new(ReentrantDropWaker {
                    wake_count: AtomicUsize::new(0),
                    on_drop: Mutex::new(Some(Box::new(move || tok_for_drop.cancel()))),
                }));
                let mut cx = Context::from_waker(&waker);
                assert_eq!(Pin::new(&mut fut).poll(&mut cx), Poll::Pending);
            }
            // Only the token's waiter map holds the Arc now.
            drop(fut);
            assert!(token.is_cancelled());
            assert_eq!(token.waiter_count(), 0);
        },
    )?;

    // (b) Updating a waiter replaces the old waker whose drop calls token.cancel().
    wait_with_timeout(
        Duration::from_secs(2),
        "poll_cancelled replace deadlocked when displaced Waker::drop called token.cancel()",
        || {
            let token = CancelToken::new();
            let tok_for_drop = token.clone();
            let mut fut = token.cancelled();
            {
                let waker1 = Waker::from(Arc::new(ReentrantDropWaker {
                    wake_count: AtomicUsize::new(0),
                    on_drop: Mutex::new(Some(Box::new(move || tok_for_drop.cancel()))),
                }));
                let mut cx1 = Context::from_waker(&waker1);
                assert_eq!(Pin::new(&mut fut).poll(&mut cx1), Poll::Pending);
            }
            let waker2 = Waker::noop().clone();
            let mut cx2 = Context::from_waker(&waker2);
            let _ = Pin::new(&mut fut).poll(&mut cx2);
            assert!(token.is_cancelled());
        },
    )?;

    // (c) Fast-path A1 removes a waiter whose Waker::drop calls token.waiter_count() / cancel().
    wait_with_timeout(
        Duration::from_secs(2),
        "fast-path A1 deadlocked when removed Waker::drop re-entered token",
        || {
            let token = CancelToken::new();
            let flag = Arc::new(AtomicBool::new(false));
            let shared = CancelToken::from(&flag);
            let tok_for_drop = shared.clone();
            let dropped = Arc::new(AtomicBool::new(false));
            let dropped_flag = Arc::clone(&dropped);
            let mut fut = shared.cancelled();
            {
                let waker = Waker::from(Arc::new(ReentrantDropWaker {
                    wake_count: AtomicUsize::new(0),
                    on_drop: Mutex::new(Some(Box::new(move || {
                        dropped_flag.store(true, Ordering::SeqCst);
                        // Re-enter waiters mutex on the same token.
                        assert_eq!(tok_for_drop.waiter_count(), 0);
                        tok_for_drop.cancel();
                    }))),
                }));
                let mut cx = Context::from_waker(&waker);
                assert_eq!(Pin::new(&mut fut).poll(&mut cx), Poll::Pending);
            }
            // Simulate flag flip before A1 fast path (bypassing cancel() so waiter stays).
            flag.store(true, Ordering::Release);
            let mut cx_done = Context::from_waker(Waker::noop());
            assert_eq!(Pin::new(&mut fut).poll(&mut cx_done), Poll::Ready(()));
            assert!(dropped.load(Ordering::SeqCst));
            drop(token);
        },
    )?;

    Ok(())
}

// ---------------------------------------------------------------------------
// I-12: Distinguish unexpected task panic from actual GatewayRuntime shutdown
// ---------------------------------------------------------------------------

#[test]
fn i12_lost_terminal_distinguishes_task_panic_from_runtime_shutdown()
-> Result<(), Box<dyn std::error::Error>> {
    let mock = MockServer::start(vec![MockBehavior::Response {
        status: 200,
        headers: Vec::new(),
        body: b"{}".to_vec(),
    }])?;
    let (rt, client) = make_client(GatewayLimits::default())?;

    // Spawn a real task on the runtime thread that unwinds before sending on `tx`.
    let (tx, rx) = tokio::sync::oneshot::channel::<Result<(), GatewayError>>();
    let jh = rt.handle().spawn(async move {
        let _tx = tx;
        std::panic::resume_unwind(Box::new("simulated task panic"));
    });
    // Wait for the panicked task to terminate using a short-lived runtime block.
    let local_rt = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()?;
    let join_res = local_rt.block_on(jh);
    assert!(
        matches!(join_res, Err(ref err) if err.is_panic()),
        "expected JoinError::is_panic, got {join_res:?}"
    );
    drop(local_rt);

    // Lost terminal on a healthy runtime must NOT report `Shutdown`.
    let mapped = rx
        .blocking_recv()
        .unwrap_or_else(|_| Err(client.map_lost_terminal()));
    assert!(
        matches!(mapped, Err(GatewayError::Protocol(_))),
        "expected Protocol error for unexpected task abort on healthy runtime, got {mapped:?}"
    );
    assert!(!rt.is_shutdown());

    // Subsequent requests on the same runtime/client must continue to succeed.
    let cancel = CancelToken::new();
    let probe_res = client.probe(
        crate::gateway::client::DiscoveryRequest {
            provider_id: openagent_protocol::ProviderId::new("prov-probe"),
            provider_name: "Probe".to_owned(),
            source_kind: ProviderSourceKind::SelfHostedGateway,
            api_kind: openagent_protocol::messages::ApiKind::OpenAiChatCompletions,
            base_url: mock.base_url(),
            auth_mode: AuthHeaderMode::None,
            credential: Credential::None,
            max_body_bytes: None,
        },
        &cancel,
    )?;
    assert_eq!(
        probe_res,
        crate::gateway::client::ProbeOutcome::Healthy { status: 200 }
    );

    // Once the runtime actually shuts down, lost terminal reports `Shutdown`.
    assert!(rt.shutdown(Duration::from_secs(5)));
    assert_eq!(client.map_lost_terminal(), GatewayError::Shutdown);
    Ok(())
}

#[test]
fn error_body_cancel_shutdown_sink_closed_overall_precedence()
-> Result<(), Box<dyn std::error::Error>> {
    for (cancel_req, cancel_rt, expected) in [
        (true, true, Err(GatewayError::Cancelled)),
        (false, true, Err(GatewayError::Shutdown)),
        (false, false, Err(GatewayError::SinkClosed)),
    ] {
        let mock = MockServer::start(vec![MockBehavior::HeadersThenStall {
            status: 500,
            initial_body: b"err".to_vec(),
            stall_duration: Duration::from_secs(5),
        }])?;
        let (rt, client) = make_client(GatewayLimits::default())?;
        let cancel = CancelToken::new();
        let mut req = test_request(
            &mock.base_url(),
            ProviderSourceKind::SelfHostedGateway,
            AuthHeaderMode::None,
            Credential::None,
            DecodeMode::Stream,
        );
        req.deadlines = DeadlineConfig {
            overall_deadline: Some(Duration::from_secs(5)),
            ..DeadlineConfig::default()
        };
        let (event_rx, terminal_rx) = client.spawn_stream_raw(req, &cancel)?;
        assert!(
            mock.wait_for(Duration::from_secs(5), |m| {
                matches!(m, MockMilestone::HeadersSent)
            })
            .is_some()
        );
        if cancel_req {
            cancel.cancel();
        }
        if cancel_rt {
            rt.cancellation_token().cancel();
        }
        drop(event_rx);
        let term = wait_with_timeout(Duration::from_secs(2), "error body race", move || {
            terminal_rx.blocking_recv()
        })??;
        assert_eq!(term, expected);
        assert!(rt.shutdown(Duration::from_secs(5)));
    }
    Ok(())
}
