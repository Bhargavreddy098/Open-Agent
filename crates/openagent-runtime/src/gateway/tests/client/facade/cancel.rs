//! Cancellation, receiver-disconnect, keepalive abort, sink-panic, and shutdown tests.

use super::{make_client, openai_delta_frame, test_request};
use crate::gateway::client::{
    CancelToken, Credential, DecodeMode, GatewayError, GatewayEvent, GatewayLimits,
};
use crate::gateway::tests::mock_http::{MockBehavior, MockMilestone, MockServer};
use crate::gateway::{FinishReason, NormalizedStreamEvent};
use openagent_protocol::{AuthHeaderMode, ProviderSourceKind};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

#[test]
fn cancelled_while_connecting_returns_cancelled() -> Result<(), Box<dyn std::error::Error>> {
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

    let client_bg = Arc::clone(&client);
    let cancel_bg = cancel.clone();
    let handle = thread::spawn(move || client_bg.stream(req, &cancel_bg, |_| {}));

    assert!(
        mock.wait_for(Duration::from_secs(5), |m| {
            matches!(m, MockMilestone::ListenerConnected)
        })
        .is_some()
    );
    cancel.cancel();

    let res = handle.join().map_err(|_| "stream thread panicked")?;
    assert_eq!(res, Err(GatewayError::Cancelled));
    assert_eq!(
        client.admission().available_slots(),
        client.limits().max_concurrent_requests
    );
    assert!(rt.shutdown(Duration::from_secs(5)));
    Ok(())
}

#[test]
fn cancelled_during_first_byte_wait_returns_cancelled() -> Result<(), Box<dyn std::error::Error>> {
    let mock = MockServer::start(vec![MockBehavior::ReadThenHang])?;
    let (rt, client) = make_client(GatewayLimits::default())?;
    let cancel = CancelToken::new();
    let req = test_request(
        &mock.base_url(),
        ProviderSourceKind::SelfHostedGateway,
        AuthHeaderMode::None,
        Credential::None,
        DecodeMode::Stream,
    );

    let client_bg = Arc::clone(&client);
    let cancel_bg = cancel.clone();
    let handle = thread::spawn(move || client_bg.stream(req, &cancel_bg, |_| {}));

    assert!(
        mock.wait_for(Duration::from_secs(5), |m| {
            matches!(m, MockMilestone::RequestReceived(_))
        })
        .is_some()
    );
    cancel.cancel();

    let res = handle.join().map_err(|_| "stream thread panicked")?;
    assert_eq!(res, Err(GatewayError::Cancelled));
    assert!(rt.shutdown(Duration::from_secs(5)));
    Ok(())
}

#[test]
fn cancelled_mid_stream_returns_cancelled_once() -> Result<(), Box<dyn std::error::Error>> {
    let frames = vec![
        openai_delta_frame("chatcmpl-mid", "one", None, None),
        openai_delta_frame("chatcmpl-mid", "two", None, None),
    ];
    let mock = MockServer::start(vec![MockBehavior::SseFrames {
        frames,
        frame_delay: Duration::ZERO,
        close_after: false,
    }])?;
    let (rt, client) = make_client(GatewayLimits::default())?;
    let cancel = CancelToken::new();
    let req = test_request(
        &mock.base_url(),
        ProviderSourceKind::SelfHostedGateway,
        AuthHeaderMode::None,
        Credential::None,
        DecodeMode::Stream,
    );

    let client_bg = Arc::clone(&client);
    let cancel_bg = cancel.clone();
    let handle = thread::spawn(move || {
        let mut count = 0_usize;
        let res = client_bg.stream(req, &cancel_bg, |_| count += 1);
        (count, res)
    });

    assert!(
        mock.wait_for(Duration::from_secs(5), |m| {
            matches!(m, MockMilestone::FramesSent(2))
        })
        .is_some()
    );
    cancel.cancel();

    let (count, res) = handle.join().map_err(|_| "stream thread panicked")?;
    assert_eq!(res, Err(GatewayError::Cancelled));
    assert!(count <= 2);
    assert!(rt.shutdown(Duration::from_secs(5)));
    Ok(())
}

#[test]
fn cancelled_while_blocked_on_full_channel_returns_cancelled()
-> Result<(), Box<dyn std::error::Error>> {
    let frames: Vec<Vec<u8>> = (0..6_usize)
        .map(|i| openai_delta_frame("chatcmpl-full", &format!("f{i}"), None, None))
        .collect();
    let mock = MockServer::start(vec![MockBehavior::SseFrames {
        frames,
        frame_delay: Duration::ZERO,
        close_after: false,
    }])?;
    let limits = GatewayLimits {
        event_channel_capacity: 2,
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
    assert!(
        mock.wait_for(Duration::from_secs(5), |m| {
            matches!(m, MockMilestone::FramesSent(6))
        })
        .is_some()
    );
    // Allow the runtime task to pull frames from the loopback socket until the
    // bounded channel (capacity 2) is saturated and the producer parks on send.
    thread::sleep(Duration::from_millis(30));
    cancel.cancel();

    let mut drained = 0_usize;
    while let Some((_ev, ticket)) = event_rx.blocking_recv() {
        drained += 1;
        drop(ticket);
    }
    assert!(drained <= 2, "expected channel cap 2, drained {drained}");
    assert_eq!(terminal_rx.blocking_recv()?, Err(GatewayError::Cancelled));
    assert_eq!(
        client.admission().available_slots(),
        client.limits().max_concurrent_requests
    );
    assert!(rt.shutdown(Duration::from_secs(5)));
    Ok(())
}

#[test]
fn mock_observes_connection_close_after_cancel() -> Result<(), Box<dyn std::error::Error>> {
    let frames = vec![
        openai_delta_frame("chatcmpl-close", "one", None, None),
        openai_delta_frame("chatcmpl-close", "two", None, None),
    ];
    let mock = MockServer::start(vec![MockBehavior::SseFrames {
        frames,
        frame_delay: Duration::ZERO,
        close_after: false,
    }])?;
    let (rt, client) = make_client(GatewayLimits::default())?;
    let cancel = CancelToken::new();
    let req = test_request(
        &mock.base_url(),
        ProviderSourceKind::SelfHostedGateway,
        AuthHeaderMode::None,
        Credential::None,
        DecodeMode::Stream,
    );

    let client_bg = Arc::clone(&client);
    let cancel_bg = cancel.clone();
    let handle = thread::spawn(move || client_bg.stream(req, &cancel_bg, |_| {}));

    assert!(
        mock.wait_for(Duration::from_secs(5), |m| {
            matches!(m, MockMilestone::FramesSent(2))
        })
        .is_some()
    );

    let started = Instant::now();
    cancel.cancel();
    let closed = mock.wait_for(Duration::from_secs(5), |m| {
        matches!(m, MockMilestone::ConnectionClosed)
    });
    let elapsed = started.elapsed();
    eprintln!("T-cancel-5 observed close latency: {elapsed:?}");
    assert!(
        closed.is_some(),
        "mock did not observe ConnectionClosed within 5s"
    );

    let res = handle.join().map_err(|_| "stream thread panicked")?;
    assert_eq!(res, Err(GatewayError::Cancelled));
    assert!(rt.shutdown(Duration::from_secs(5)));
    Ok(())
}

#[test]
fn dropping_the_receiver_aborts_the_request() -> Result<(), Box<dyn std::error::Error>> {
    let frames: Vec<Vec<u8>> = (0..10_usize)
        .map(|i| openai_delta_frame("chatcmpl-drop", &format!("d{i}"), None, None))
        .collect();
    let mock = MockServer::start(vec![MockBehavior::SseFrames {
        frames,
        frame_delay: Duration::from_millis(20),
        close_after: false,
    }])?;
    let (rt, client) = make_client(GatewayLimits::default())?;
    let cancel = CancelToken::new();
    let req = test_request(
        &mock.base_url(),
        ProviderSourceKind::SelfHostedGateway,
        AuthHeaderMode::None,
        Credential::None,
        DecodeMode::Stream,
    );

    let (mut event_rx, terminal_rx) = client.spawn_stream_raw(req, &cancel)?;
    let first = event_rx.blocking_recv();
    assert!(first.is_some(), "expected at least one event before drop");
    drop(first);
    drop(event_rx);

    assert_eq!(terminal_rx.blocking_recv()?, Err(GatewayError::SinkClosed));
    assert!(
        mock.wait_for(Duration::from_secs(5), |m| {
            matches!(m, MockMilestone::ConnectionClosed)
        })
        .is_some()
    );
    assert_eq!(
        client.admission().available_slots(),
        client.limits().max_concurrent_requests
    );
    assert!(rt.shutdown(Duration::from_secs(5)));
    Ok(())
}

#[test]
fn dropping_receiver_aborts_keepalive_only_stream() -> Result<(), Box<dyn std::error::Error>> {
    let mock = MockServer::start(vec![MockBehavior::KeepaliveStream {
        count: 500,
        interval: Duration::from_millis(20),
        final_frame: None,
    }])?;
    let limits = GatewayLimits {
        idle_timeout: Duration::from_secs(30),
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
            matches!(m, MockMilestone::FramesSent(2))
        })
        .is_some()
    );

    let started = Instant::now();
    drop(event_rx);

    assert_eq!(terminal_rx.blocking_recv()?, Err(GatewayError::SinkClosed));
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "expected prompt abort on keepalive-only stream, took {:?}",
        started.elapsed()
    );
    assert!(
        mock.wait_for(Duration::from_secs(2), |m| {
            matches!(m, MockMilestone::ConnectionClosed)
        })
        .is_some()
    );
    assert_eq!(
        client.admission().available_slots(),
        client.limits().max_concurrent_requests
    );
    assert!(rt.shutdown(Duration::from_secs(5)));
    Ok(())
}

#[test]
fn panicking_sink_releases_budget_and_aborts() -> Result<(), Box<dyn std::error::Error>> {
    let mock = MockServer::start(vec![
        MockBehavior::SseFrames {
            frames: vec![
                openai_delta_frame("chatcmpl-panic", "boom", None, None),
                openai_delta_frame("chatcmpl-panic", "never", None, None),
            ],
            frame_delay: Duration::from_millis(50),
            close_after: false,
        },
        MockBehavior::SseFrames {
            frames: vec![
                openai_delta_frame("chatcmpl-after", "recovered", Some("stop"), None),
                b"data: [DONE]\n\n".to_vec(),
            ],
            frame_delay: Duration::ZERO,
            close_after: true,
        },
    ])?;
    let (rt, client) = make_client(GatewayLimits::default())?;
    let cancel = CancelToken::new();

    let panic_req = test_request(
        &mock.base_url(),
        ProviderSourceKind::SelfHostedGateway,
        AuthHeaderMode::None,
        Credential::None,
        DecodeMode::Stream,
    );
    let unwind_res = catch_unwind(AssertUnwindSafe(|| {
        let _ = client.stream(panic_req, &cancel, |_| {
            std::panic::resume_unwind(Box::new("intentional sink panic test"));
        });
    }));
    assert!(unwind_res.is_err(), "expected sink panic to unwind");

    assert!(
        mock.wait_for(Duration::from_secs(5), |m| {
            matches!(m, MockMilestone::ConnectionClosed)
        })
        .is_some()
    );
    let deadline = Instant::now() + Duration::from_secs(2);
    while client.admission().available_slots() != client.limits().max_concurrent_requests
        && Instant::now() < deadline
    {
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        client.admission().available_slots(),
        client.limits().max_concurrent_requests
    );

    let next_req = test_request(
        &mock.base_url(),
        ProviderSourceKind::SelfHostedGateway,
        AuthHeaderMode::None,
        Credential::None,
        DecodeMode::Stream,
    );
    let mut got = Vec::new();
    let outcome = client.stream(next_req, &cancel, |ev| {
        let GatewayEvent::Provider(inner) = ev;
        if let NormalizedStreamEvent::TextDelta(t) = inner {
            got.push(t.clone());
        }
    })?;
    assert_eq!(got, vec!["recovered"]);
    assert_eq!(outcome.finish_reason, FinishReason::Stop);

    assert!(rt.shutdown(Duration::from_secs(5)));
    Ok(())
}

#[test]
fn shared_token_cancels_two_concurrent_requests() -> Result<(), Box<dyn std::error::Error>> {
    let mock = MockServer::start(vec![MockBehavior::ReadThenHang, MockBehavior::ReadThenHang])?;
    let (rt, client) = make_client(GatewayLimits::default())?;
    let shared = CancelToken::new();

    let c1 = Arc::clone(&client);
    let t1 = shared.clone();
    let r1 = test_request(
        &mock.base_url(),
        ProviderSourceKind::SelfHostedGateway,
        AuthHeaderMode::None,
        Credential::None,
        DecodeMode::Stream,
    );
    let h1 = thread::spawn(move || c1.stream(r1, &t1, |_| {}));

    let c2 = Arc::clone(&client);
    let t2 = shared.clone();
    let r2 = test_request(
        &mock.base_url(),
        ProviderSourceKind::SelfHostedGateway,
        AuthHeaderMode::None,
        Credential::None,
        DecodeMode::Stream,
    );
    let h2 = thread::spawn(move || c2.stream(r2, &t2, |_| {}));

    let mut seen = 0_usize;
    while seen < 2 {
        assert!(
            mock.wait_for(Duration::from_secs(5), |m| {
                matches!(m, MockMilestone::RequestReceived(_))
            })
            .is_some()
        );
        seen += 1;
    }

    shared.cancel();
    assert_eq!(
        h1.join().map_err(|_| "thread 1 panicked")?,
        Err(GatewayError::Cancelled)
    );
    assert_eq!(
        h2.join().map_err(|_| "thread 2 panicked")?,
        Err(GatewayError::Cancelled)
    );
    assert_eq!(shared.waiter_count(), 0);
    assert!(rt.shutdown(Duration::from_secs(5)));
    Ok(())
}

#[test]
fn shutdown_with_inflight_stream_returns_true_within_bound()
-> Result<(), Box<dyn std::error::Error>> {
    let mock = MockServer::start(vec![MockBehavior::ReadThenHang])?;
    let (rt, client) = make_client(GatewayLimits::default())?;
    let cancel = CancelToken::new();
    let req = test_request(
        &mock.base_url(),
        ProviderSourceKind::SelfHostedGateway,
        AuthHeaderMode::None,
        Credential::None,
        DecodeMode::Stream,
    );

    let c_bg = Arc::clone(&client);
    let t_bg = cancel.clone();
    let handle = thread::spawn(move || c_bg.stream(req, &t_bg, |_| {}));

    assert!(
        mock.wait_for(Duration::from_secs(5), |m| {
            matches!(m, MockMilestone::RequestReceived(_))
        })
        .is_some()
    );
    assert!(rt.shutdown(Duration::from_secs(5)));

    let res = handle.join().map_err(|_| "stream thread panicked")?;
    assert!(
        matches!(res, Err(GatewayError::Shutdown | GatewayError::Cancelled)),
        "expected Shutdown or Cancelled, got {res:?}"
    );
    Ok(())
}

#[test]
fn spawn_stream_raw_reentrant_call_returns_error() -> Result<(), Box<dyn std::error::Error>> {
    let (rt, client) = make_client(GatewayLimits::default())?;
    let local_rt = tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .enable_time()
        .build()?;
    let cancel = CancelToken::new();

    local_rt.block_on(async {
        let req = test_request(
            "http://127.0.0.1:1/v1",
            ProviderSourceKind::SelfHostedGateway,
            AuthHeaderMode::None,
            Credential::None,
            DecodeMode::Stream,
        );
        let res = client.spawn_stream_raw(req, &cancel);
        assert!(matches!(res, Err(GatewayError::ReentrantCall)));
    });

    assert!(rt.shutdown(Duration::from_secs(5)));
    Ok(())
}
