//! Behavioral regression tests for Phase 2 Batch R2 resource bounding
//! (I-3 DOM sizing & aggregate budgets, I-4 limits validation, I-5 pre-spawn admission).

use super::{make_client, openai_delta_frame, test_request};
use crate::gateway::client::{
    CancelToken, Credential, DecodeMode, DiscoveryRequest, GatewayError, GatewayLimits,
    estimate_event_bytes,
};
use crate::gateway::tests::mock_http::{MockBehavior, MockMilestone, MockServer};
use crate::gateway::{NormalizedStreamEvent, NormalizedUsage};
use openagent_protocol::messages::ApiKind;
use openagent_protocol::{AuthHeaderMode, ProviderSourceKind};
use serde_json::{Value, json};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

#[test]
fn stream_rejects_json_dom_amplification_beyond_event_byte_budget()
-> Result<(), Box<dyn std::error::Error>> {
    // 10_000 zeroes serialize to ~20 KiB, but each `serde_json::Value` occupies
    // >= 24..32 bytes in memory (>= 240 KiB). A 64 KiB budget must reject it.
    let arr: Vec<u8> = vec![0; 10_000];
    let frame = format!(
        "data: {}\n\n",
        json!({
            "id": "chatcmpl-dom-amp",
            "choices": [{ "index": 0, "delta": {}, "finish_reason": "stop" }],
            "usage": {
                "prompt_tokens": 1,
                "completion_tokens": 1,
                "extra": arr,
            },
        })
    )
    .into_bytes();

    let mock = MockServer::start(vec![MockBehavior::SseFrames {
        frames: vec![frame, b"data: [DONE]\n\n".to_vec()],
        frame_delay: Duration::ZERO,
        close_after: true,
    }])?;
    let limits = GatewayLimits {
        event_byte_budget: 64 * 1024,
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

    let res = client.stream(req, &cancel, |_| {});
    assert!(
        matches!(res, Err(GatewayError::Protocol(_))),
        "expected Protocol error for JSON DOM amplification exceeding budget, got {res:?}"
    );
    assert!(rt.shutdown(Duration::from_secs(5)));
    Ok(())
}

#[test]
fn invalid_limits_return_protocol_error_without_panic_or_hang()
-> Result<(), Box<dyn std::error::Error>> {
    let cases = [
        (
            "event_channel_capacity=0",
            GatewayLimits {
                event_channel_capacity: 0,
                ..GatewayLimits::default()
            },
        ),
        (
            "max_concurrent_requests=0",
            GatewayLimits {
                max_concurrent_requests: 0,
                admission_timeout: Duration::from_millis(100),
                ..GatewayLimits::default()
            },
        ),
        (
            "first_byte_timeout=ZERO",
            GatewayLimits {
                first_byte_timeout: Duration::ZERO,
                ..GatewayLimits::default()
            },
        ),
        (
            "admission_timeout=MAX",
            GatewayLimits {
                admission_timeout: Duration::MAX,
                ..GatewayLimits::default()
            },
        ),
        (
            "aggregate_event_byte_budget<event_byte_budget",
            GatewayLimits {
                event_byte_budget: 2048,
                aggregate_event_byte_budget: 1024,
                ..GatewayLimits::default()
            },
        ),
    ];

    for (label, limits) in cases {
        let (rt, client) = make_client(limits)?;
        let cancel = CancelToken::new();
        let req = test_request(
            "http://127.0.0.1:1/v1",
            ProviderSourceKind::SelfHostedGateway,
            AuthHeaderMode::None,
            Credential::None,
            DecodeMode::Stream,
        );
        let res = client.stream(req, &cancel, |_| {});
        assert!(
            matches!(res, Err(GatewayError::Protocol(_))),
            "{label}: stream expected Err(GatewayError::Protocol(_)), got {res:?}"
        );
        let probe_res = client.probe(
            DiscoveryRequest {
                provider_id: openagent_protocol::ProviderId::new("prov-b1"),
                provider_name: "Bounds".to_owned(),
                source_kind: ProviderSourceKind::SelfHostedGateway,
                api_kind: ApiKind::OpenAiChatCompletions,
                base_url: "http://127.0.0.1:1/v1".to_owned(),
                auth_mode: AuthHeaderMode::None,
                credential: Credential::None,
                max_body_bytes: None,
            },
            &cancel,
        );
        assert!(
            matches!(probe_res, Err(GatewayError::Protocol(_))),
            "{label}: probe expected Err(GatewayError::Protocol(_)), got {probe_res:?}"
        );
        let disc_res = client.discover(
            DiscoveryRequest {
                provider_id: openagent_protocol::ProviderId::new("prov-b2"),
                provider_name: "Bounds".to_owned(),
                source_kind: ProviderSourceKind::SelfHostedGateway,
                api_kind: ApiKind::OpenAiChatCompletions,
                base_url: "http://127.0.0.1:1/v1".to_owned(),
                auth_mode: AuthHeaderMode::None,
                credential: Credential::None,
                max_body_bytes: None,
            },
            &cancel,
        );
        assert!(
            matches!(disc_res, Err(GatewayError::Protocol(_))),
            "{label}: discover expected Err(GatewayError::Protocol(_)), got {disc_res:?}"
        );
        let complete_req = test_request(
            "http://127.0.0.1:1/v1",
            ProviderSourceKind::SelfHostedGateway,
            AuthHeaderMode::None,
            Credential::None,
            DecodeMode::Complete,
        );
        assert!(
            matches!(
                client.complete(complete_req, &cancel),
                Err(GatewayError::Protocol(_))
            ),
            "{label}: complete expected Err(GatewayError::Protocol(_))"
        );
        assert!(rt.shutdown(Duration::from_secs(5)));
    }
    Ok(())
}

#[test]
fn estimate_event_bytes_counts_array_dom_and_handles_deep_nesting() {
    let big_array = Value::Array(vec![Value::from(0); 10_000]);
    let arr_event = NormalizedStreamEvent::Usage(NormalizedUsage {
        input_tokens: Some(0),
        output_tokens: Some(0),
        cached_read_tokens: Some(0),
        cache_write_tokens: Some(0),
        reasoning_tokens: Some(0),
        total_tokens_reported: None,
        raw_json: big_array,
    });
    let est = estimate_event_bytes(&arr_event);
    assert!(
        est >= 10_000 * std::mem::size_of::<Value>(),
        "expected >= {} bytes for 10_000-element JSON array, got {est}",
        10_000 * std::mem::size_of::<Value>()
    );

    // 500 levels of nesting must not overflow the call stack.
    let mut nested = Value::from(1);
    for _ in 0..500 {
        nested = Value::Array(vec![nested]);
    }
    let nested_event = NormalizedStreamEvent::ToolCallComplete {
        index: 0,
        id: "call_1".to_owned(),
        item_id: None,
        name: "deep".to_owned(),
        arguments: crate::gateway::ToolCallArguments::Parsed(nested),
        thought_signature: None,
    };
    let nested_est = estimate_event_bytes(&nested_event);
    assert!(nested_est >= 500 * std::mem::size_of::<Value>());
}

#[test]
fn estimate_json_value_bytes_does_not_double_count_array() {
    use crate::gateway::client::admission::estimate_json_value_bytes;
    let count = 1_000_usize;
    let arr = Value::Array(vec![Value::from(0); count]);
    let est = estimate_json_value_bytes(&arr);
    let value_size = std::mem::size_of::<Value>();
    let max_expected = value_size.saturating_mul(count.saturating_add(16));
    assert!(
        est <= max_expected,
        "array DOM estimate double-counted elements: got {est}, max expected {max_expected} (value_size={value_size})"
    );
}

#[test]
fn aggregate_event_byte_budget_caps_total_inflight_bytes_across_streams()
-> Result<(), Box<dyn std::error::Error>> {
    let sample_event = NormalizedStreamEvent::TextDelta("a".repeat(256));
    let single_est = estimate_event_bytes(&sample_event);
    // Allow 1 event per stream individually, but only 1 event total across the
    // entire client so the second stream blocks until the first releases.
    let per_stream = single_est;
    let aggregate = single_est + (single_est / 2);

    let mock = MockServer::start(vec![
        MockBehavior::SseFrames {
            frames: vec![
                openai_delta_frame("c-agg-1", &"a".repeat(256), Some("stop"), None),
                b"data: [DONE]\n\n".to_vec(),
            ],
            frame_delay: Duration::ZERO,
            close_after: true,
        },
        MockBehavior::SseFrames {
            frames: vec![
                openai_delta_frame("c-agg-2", &"b".repeat(256), Some("stop"), None),
                b"data: [DONE]\n\n".to_vec(),
            ],
            frame_delay: Duration::ZERO,
            close_after: true,
        },
    ])?;

    let limits = GatewayLimits {
        max_concurrent_requests: 2,
        max_queued_requests: 2,
        event_byte_budget: per_stream,
        aggregate_event_byte_budget: aggregate,
        ..GatewayLimits::default()
    };
    let (rt, client) = make_client(limits)?;
    let cancel = CancelToken::new();

    let r1 = test_request(
        &mock.base_url(),
        ProviderSourceKind::SelfHostedGateway,
        AuthHeaderMode::None,
        Credential::None,
        DecodeMode::Stream,
    );
    let r2 = test_request(
        &mock.base_url(),
        ProviderSourceKind::SelfHostedGateway,
        AuthHeaderMode::None,
        Credential::None,
        DecodeMode::Stream,
    );

    let (mut rx1, term1) = client.spawn_stream_raw(r1, &cancel)?;
    let first = rx1.blocking_recv();
    assert!(first.is_some(), "expected first event from stream 1");
    let used_after_first = client.aggregate_budget().used();
    assert!(used_after_first >= single_est);
    assert!(used_after_first <= aggregate);

    let (mut rx2, term2) = client.spawn_stream_raw(r2, &cancel)?;
    // Give stream 2 a chance to decode and block on the aggregate budget.
    thread::sleep(Duration::from_millis(50));
    assert!(
        client.aggregate_budget().used() <= aggregate,
        "aggregate budget exceeded: {} > {aggregate}",
        client.aggregate_budget().used()
    );
    assert!(
        rx2.try_recv().is_err(),
        "stream 2 must wait on aggregate budget while stream 1 holds its ticket"
    );

    // Dropping stream 1's ticket releases aggregate capacity and unblocks stream 2.
    drop(first);
    while let Some((_ev, ticket)) = rx1.blocking_recv() {
        drop(ticket);
    }
    let _ = term1.blocking_recv()??;

    let mut received2 = 0_usize;
    while let Some((_ev, ticket)) = rx2.blocking_recv() {
        received2 += 1;
        drop(ticket);
    }
    let _ = term2.blocking_recv()??;
    assert!(received2 >= 1);
    assert_eq!(client.aggregate_budget().used(), 0);
    assert!(rt.shutdown(Duration::from_secs(5)));
    Ok(())
}

#[test]
fn dropping_receiver_while_waiting_on_aggregate_budget_returns_sink_closed()
-> Result<(), Box<dyn std::error::Error>> {
    let sample_event = NormalizedStreamEvent::TextDelta("a".repeat(256));
    let single_est = estimate_event_bytes(&sample_event);
    let per_stream = single_est;
    let aggregate = single_est + (single_est / 2);

    let mock = MockServer::start(vec![
        MockBehavior::SseFrames {
            frames: vec![
                openai_delta_frame("c-drop-agg-1", &"a".repeat(256), None, None),
                b"data: [DONE]\n\n".to_vec(),
            ],
            frame_delay: Duration::ZERO,
            close_after: false,
        },
        MockBehavior::SseFrames {
            frames: vec![
                openai_delta_frame("c-drop-agg-2", &"b".repeat(256), None, None),
                b"data: [DONE]\n\n".to_vec(),
            ],
            frame_delay: Duration::ZERO,
            close_after: false,
        },
    ])?;

    let limits = GatewayLimits {
        max_concurrent_requests: 2,
        max_queued_requests: 2,
        event_byte_budget: per_stream,
        aggregate_event_byte_budget: aggregate,
        ..GatewayLimits::default()
    };
    let (rt, client) = make_client(limits)?;
    let cancel = CancelToken::new();

    // Stream 1 saturates the client-wide aggregate budget and stays parked.
    let r1 = test_request(
        &mock.base_url(),
        ProviderSourceKind::SelfHostedGateway,
        AuthHeaderMode::None,
        Credential::None,
        DecodeMode::Stream,
    );
    let (mut rx1, term1) = client.spawn_stream_raw(r1, &cancel)?;
    let held1 = rx1.blocking_recv();
    assert!(held1.is_some(), "expected first event from stream 1");
    let used1 = client.aggregate_budget().used();
    assert!(used1 >= single_est && used1 <= aggregate);

    // Stream 2 blocks waiting on `aggregate_budget`.
    let r2 = test_request(
        &mock.base_url(),
        ProviderSourceKind::SelfHostedGateway,
        AuthHeaderMode::None,
        Credential::None,
        DecodeMode::Stream,
    );
    let (rx2, term2) = client.spawn_stream_raw(r2, &cancel)?;
    thread::sleep(Duration::from_millis(50));
    assert_eq!(client.admission().available_slots(), 0);

    // Dropping rx2 must abort Stream 2 promptly with SinkClosed WITHOUT draining Stream 1.
    drop(rx2);
    let (tx_done, rx_done) = std::sync::mpsc::channel();
    let join2 = thread::spawn(move || {
        let res = term2.blocking_recv();
        let _ = tx_done.send(res);
    });
    let term2_res = rx_done
        .recv_timeout(Duration::from_secs(2))
        .map_err(|_| "stream 2 hung after rx2 drop while blocked on aggregate budget")??;
    let _ = join2.join();
    assert_eq!(term2_res, Err(GatewayError::SinkClosed));

    // Stream 2's execution permit must be restored while Stream 1 still holds its permit.
    let slot_deadline = Instant::now() + Duration::from_secs(2);
    while client.admission().available_slots() != 1 && Instant::now() < slot_deadline {
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(client.admission().available_slots(), 1);
    assert_eq!(client.aggregate_budget().used(), used1);

    // Clean up Stream 1.
    cancel.cancel();
    drop(held1);
    drop(rx1);
    let _ = term1.blocking_recv()?;
    assert_eq!(client.aggregate_budget().used(), 0);
    assert!(rt.shutdown(Duration::from_secs(5)));
    Ok(())
}

#[test]
fn invalid_request_deadlines_return_protocol_error() -> Result<(), Box<dyn std::error::Error>> {
    use crate::gateway::client::DeadlineConfig;

    let mock = MockServer::start(vec![])?;
    let (rt, client) = make_client(GatewayLimits::default())?;
    let cancel = CancelToken::new();

    let bad_deadlines = [
        (
            "overall=MAX",
            DeadlineConfig {
                overall_deadline: Some(Duration::MAX),
                ..DeadlineConfig::default()
            },
        ),
        (
            "overall=ZERO",
            DeadlineConfig {
                overall_deadline: Some(Duration::ZERO),
                ..DeadlineConfig::default()
            },
        ),
        (
            "first_byte=ZERO",
            DeadlineConfig {
                first_byte_timeout: Some(Duration::ZERO),
                ..DeadlineConfig::default()
            },
        ),
        (
            "idle=MAX",
            DeadlineConfig {
                idle_timeout: Some(Duration::MAX),
                ..DeadlineConfig::default()
            },
        ),
    ];

    for (label, deadlines) in bad_deadlines {
        let mut s_req = test_request(
            &mock.base_url(),
            ProviderSourceKind::SelfHostedGateway,
            AuthHeaderMode::None,
            Credential::None,
            DecodeMode::Stream,
        );
        s_req.deadlines = deadlines.clone();
        assert!(
            matches!(
                client.stream(s_req, &cancel, |_| {}),
                Err(GatewayError::Protocol(_))
            ),
            "{label}: stream expected Err(GatewayError::Protocol(_))"
        );

        let mut c_req = test_request(
            &mock.base_url(),
            ProviderSourceKind::SelfHostedGateway,
            AuthHeaderMode::None,
            Credential::None,
            DecodeMode::Complete,
        );
        c_req.deadlines = deadlines;
        assert!(
            matches!(
                client.complete(c_req, &cancel),
                Err(GatewayError::Protocol(_))
            ),
            "{label}: complete expected Err(GatewayError::Protocol(_))"
        );
    }

    assert_eq!(mock.connection_count(), 0);
    assert!(rt.shutdown(Duration::from_secs(5)));
    Ok(())
}

#[test]
fn overload_burst_fails_fast_before_spawning_or_hitting_server()
-> Result<(), Box<dyn std::error::Error>> {
    let mock = MockServer::start(vec![MockBehavior::ReadThenHang, MockBehavior::ReadThenHang])?;
    let limits = GatewayLimits {
        max_concurrent_requests: 1,
        max_queued_requests: 1,
        admission_timeout: Duration::from_secs(5),
        ..GatewayLimits::default()
    };
    let (rt, client) = make_client(limits)?;
    let cancel = CancelToken::new();

    // Request 1 holds the single execution slot.
    let c1 = Arc::clone(&client);
    let t1 = cancel.clone();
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

    // Request 2 holds the single queue slot waiting for Request 1.
    let c2 = Arc::clone(&client);
    let t2 = cancel.clone();
    let r2 = test_request(
        &mock.base_url(),
        ProviderSourceKind::SelfHostedGateway,
        AuthHeaderMode::None,
        Credential::None,
        DecodeMode::Stream,
    );
    let h2 = thread::spawn(move || c2.stream(r2, &t2, |_| {}));
    let queue_deadline = Instant::now() + Duration::from_secs(2);
    while client.admission().available_queue() != 0 && Instant::now() < queue_deadline {
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(client.admission().available_slots(), 0);
    assert_eq!(client.admission().available_queue(), 0);

    // 20 additional requests must immediately return Overloaded(1, 1) without
    // waiting for admission_timeout (5s) or hitting the mock server.
    let started = Instant::now();
    for i in 0..20_usize {
        let req = test_request(
            &mock.base_url(),
            ProviderSourceKind::SelfHostedGateway,
            AuthHeaderMode::None,
            Credential::None,
            DecodeMode::Stream,
        );
        let res = client.stream(req, &cancel, |_| {});
        assert!(
            matches!(
                res,
                Err(GatewayError::Overloaded {
                    max_concurrent: 1,
                    max_queued: 1,
                })
            ),
            "burst request {i}: expected Overloaded(1, 1), got {res:?}"
        );
        assert!(
            started.elapsed() < Duration::from_millis(500),
            "overload burst request {i} took {:?}; expected immediate fast-fail",
            started.elapsed()
        );
    }
    let elapsed = started.elapsed();
    assert!(
        elapsed < Duration::from_millis(500),
        "overload burst took {elapsed:?}; expected immediate fast-fail"
    );
    assert_eq!(mock.connection_count(), 1);

    cancel.cancel();
    let _ = h1.join();
    let _ = h2.join();
    assert!(rt.shutdown(Duration::from_secs(5)));
    Ok(())
}
