//! Streaming delivery ordering, backpressure, concurrency, and byte-budget tests.

use super::{make_client, openai_delta_frame, test_request};
use crate::gateway::client::{
    CancelToken, Credential, DecodeMode, GatewayError, GatewayEvent, GatewayLimits,
};
use crate::gateway::tests::mock_http::{MockBehavior, MockMilestone, MockServer};
use crate::gateway::{FinishReason, NormalizedStreamEvent};
use openagent_protocol::{AuthHeaderMode, ProviderSourceKind};
use std::collections::BTreeSet;
use std::sync::{Arc, Barrier, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

#[test]
fn stream_delivers_all_events_before_terminal() -> Result<(), Box<dyn std::error::Error>> {
    let mut frames = Vec::new();
    for idx in 0..5_usize {
        frames.push(openai_delta_frame(
            "chatcmpl-order",
            &format!("chunk-{idx}"),
            None,
            None,
        ));
    }
    frames.push(openai_delta_frame(
        "chatcmpl-order",
        "done",
        Some("stop"),
        Some((12, 8)),
    ));
    frames.push(b"data: [DONE]\n\n".to_vec());

    let mock = MockServer::start(vec![MockBehavior::SseFrames {
        frames,
        frame_delay: Duration::ZERO,
        close_after: true,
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
    req.compiled.aliases = Arc::new(crate::gateway::alias::ToolAliasMap::build_from_names([
        "bash",
    ]));

    let mut texts = Vec::new();
    let mut saw_finish = false;
    let outcome = client.stream(req, &cancel, |ev| {
        let GatewayEvent::Provider(inner) = ev;
        match inner {
            NormalizedStreamEvent::TextDelta(t) => texts.push(t.clone()),
            NormalizedStreamEvent::Finish(FinishReason::Stop) => saw_finish = true,
            _ => {}
        }
    })?;

    assert_eq!(
        texts,
        vec![
            "chunk-0", "chunk-1", "chunk-2", "chunk-3", "chunk-4", "done"
        ]
    );
    assert!(saw_finish);
    assert_eq!(outcome.finish_reason, FinishReason::Stop);
    assert_eq!(outcome.usage.input_tokens, Some(12));
    assert_eq!(outcome.usage.output_tokens, Some(8));
    // OpenAI Chat Completions does not emit `ContinuationUpdate`; only Responses does.
    assert_eq!(outcome.response_id, None);
    assert!(outcome.bytes_received > 0);
    assert_eq!(
        client.admission().available_slots(),
        client.limits().max_concurrent_requests
    );
    assert!(rt.shutdown(Duration::from_secs(5)));
    Ok(())
}

#[test]
fn stream_returns_exactly_one_terminal_on_success_and_error()
-> Result<(), Box<dyn std::error::Error>> {
    let mock = MockServer::start(vec![
        MockBehavior::Response {
            status: 200,
            headers: vec![("content-type".to_owned(), "text/event-stream".to_owned())],
            body: [
                openai_delta_frame("chatcmpl-empty", "", Some("stop"), None),
                b"data: [DONE]\n\n".to_vec(),
            ]
            .concat(),
        },
        MockBehavior::Response {
            status: 500,
            headers: vec![("content-type".to_owned(), "text/plain".to_owned())],
            body: b"upstream boom sk-bf-CANARYERROR500".to_vec(),
        },
    ])?;
    let (rt, client) = make_client(GatewayLimits::default())?;
    let cancel = CancelToken::new();

    let mut events_ok = Vec::new();
    let ok_req = test_request(
        &mock.base_url(),
        ProviderSourceKind::SelfHostedGateway,
        AuthHeaderMode::None,
        Credential::None,
        DecodeMode::Stream,
    );
    let outcome = client.stream(ok_req, &cancel, |ev| {
        let GatewayEvent::Provider(inner) = ev;
        events_ok.push(inner.clone());
    })?;
    assert_eq!(events_ok.len(), 2);
    assert!(matches!(
        events_ok[0],
        NormalizedStreamEvent::Finish(FinishReason::Stop)
    ));
    assert!(matches!(events_ok[1], NormalizedStreamEvent::StreamDone));
    assert_eq!(outcome.finish_reason, FinishReason::Stop);

    let mut events_err = 0_usize;
    let err_req = test_request(
        &mock.base_url(),
        ProviderSourceKind::SelfHostedGateway,
        AuthHeaderMode::None,
        Credential::None,
        DecodeMode::Stream,
    );
    let err = client.stream(err_req, &cancel, |_| events_err += 1);
    assert_eq!(events_err, 0);
    match err {
        Err(GatewayError::Status { code, excerpt, .. }) => {
            assert_eq!(code, reqwest::StatusCode::INTERNAL_SERVER_ERROR);
            assert!(!excerpt.contains("CANARYERROR500"));
        }
        other => return Err(format!("expected Status(500), got {other:?}").into()),
    }

    assert!(rt.shutdown(Duration::from_secs(5)));
    Ok(())
}

#[test]
fn slow_consumer_backpressures_without_dropping_events() -> Result<(), Box<dyn std::error::Error>> {
    let channel_cap = 256_usize;
    let total_frames = 300_usize;
    let mut slow_frames = Vec::with_capacity(total_frames + 2);
    for idx in 0..total_frames {
        slow_frames.push(openai_delta_frame(
            "chatcmpl-slow",
            &format!("e{idx}"),
            None,
            None,
        ));
    }
    slow_frames.push(openai_delta_frame("chatcmpl-slow", "", Some("stop"), None));
    slow_frames.push(b"data: [DONE]\n\n".to_vec());

    let fast_frames = vec![
        openai_delta_frame("chatcmpl-fast", "fast-ok", Some("stop"), None),
        b"data: [DONE]\n\n".to_vec(),
    ];

    let mock = MockServer::start(vec![
        MockBehavior::SseFrames {
            frames: slow_frames,
            frame_delay: Duration::ZERO,
            close_after: true,
        },
        MockBehavior::SseFrames {
            frames: fast_frames,
            frame_delay: Duration::ZERO,
            close_after: true,
        },
    ])?;

    let limits = GatewayLimits {
        event_channel_capacity: channel_cap,
        ..GatewayLimits::default()
    };
    let (rt, client) = make_client(limits)?;
    let cancel = CancelToken::new();

    let slow_req = test_request(
        &mock.base_url(),
        ProviderSourceKind::SelfHostedGateway,
        AuthHeaderMode::None,
        Credential::None,
        DecodeMode::Stream,
    );
    let (mut slow_event_rx, slow_terminal_rx) = client.spawn_stream_raw(slow_req, &cancel)?;

    // Hold consumer completely blocked (0 events consumed) until the mock has
    // emitted past channel capacity and the bounded channel is saturated.
    assert!(
        mock.wait_for(Duration::from_secs(5), |m| {
            matches!(m, MockMilestone::FramesSent(n) if *n >= 260)
        })
        .is_some(),
        "expected mock to emit at least 260 frames"
    );
    let fill_deadline = Instant::now() + Duration::from_secs(5);
    while slow_event_rx.len() < channel_cap && Instant::now() < fill_deadline {
        thread::yield_now();
    }
    assert_eq!(
        slow_event_rx.len(),
        channel_cap,
        "expected slow stream channel to saturate at {channel_cap} slots while consumer is blocked"
    );
    assert!(!slow_event_rx.is_empty());

    // While the slow consumer has still consumed 0 events, a concurrent fast
    // stream must complete cleanly.
    let fast_req = test_request(
        &mock.base_url(),
        ProviderSourceKind::SelfHostedGateway,
        AuthHeaderMode::None,
        Credential::None,
        DecodeMode::Stream,
    );
    let mut fast_texts = Vec::new();
    let fast_outcome = client.stream(fast_req, &cancel, |ev| {
        let GatewayEvent::Provider(inner) = ev;
        if let NormalizedStreamEvent::TextDelta(t) = inner {
            fast_texts.push(t.clone());
        }
    })?;
    assert_eq!(fast_texts, vec!["fast-ok"]);
    assert_eq!(fast_outcome.finish_reason, FinishReason::Stop);

    // Confirm slow consumer still has all 256 buffered events untouched before draining.
    assert_eq!(slow_event_rx.len(), channel_cap);

    let mut received = Vec::with_capacity(total_frames);
    while let Some((GatewayEvent::Provider(inner), ticket)) = slow_event_rx.blocking_recv() {
        if let NormalizedStreamEvent::TextDelta(t) = inner {
            received.push(t);
        }
        drop(ticket);
    }
    drop(slow_event_rx);
    let slow_outcome = slow_terminal_rx
        .blocking_recv()
        .map_err(|_| "slow terminal dropped")??;
    assert_eq!(slow_outcome.finish_reason, FinishReason::Stop);
    let expected: Vec<String> = (0..total_frames).map(|i| format!("e{i}")).collect();
    assert_eq!(received, expected);
    assert_eq!(
        client.admission().available_slots(),
        client.limits().max_concurrent_requests
    );
    assert_eq!(client.aggregate_budget().used(), 0);

    assert!(rt.shutdown(Duration::from_secs(5)));
    Ok(())
}

#[test]
fn slow_consumer_backpressures_small_channel_with_barrier() -> Result<(), Box<dyn std::error::Error>>
{
    let channel_cap = 4_usize;
    let total_frames = 20_usize;
    let mut slow_frames = Vec::with_capacity(total_frames + 2);
    for idx in 0..total_frames {
        slow_frames.push(openai_delta_frame(
            "chatcmpl-slow-small",
            &format!("s{idx}"),
            None,
            None,
        ));
    }
    slow_frames.push(openai_delta_frame(
        "chatcmpl-slow-small",
        "",
        Some("stop"),
        None,
    ));
    slow_frames.push(b"data: [DONE]\n\n".to_vec());

    let fast_frames = vec![
        openai_delta_frame("chatcmpl-fast-small", "fast-small-ok", Some("stop"), None),
        b"data: [DONE]\n\n".to_vec(),
    ];

    let mock = MockServer::start(vec![
        MockBehavior::SseFrames {
            frames: slow_frames,
            frame_delay: Duration::ZERO,
            close_after: true,
        },
        MockBehavior::SseFrames {
            frames: fast_frames,
            frame_delay: Duration::ZERO,
            close_after: true,
        },
    ])?;

    let limits = GatewayLimits {
        event_channel_capacity: channel_cap,
        ..GatewayLimits::default()
    };
    let (rt, client) = make_client(limits)?;
    let cancel = CancelToken::new();

    let slow_req = test_request(
        &mock.base_url(),
        ProviderSourceKind::SelfHostedGateway,
        AuthHeaderMode::None,
        Credential::None,
        DecodeMode::Stream,
    );
    let (mut slow_event_rx, slow_terminal_rx) = client.spawn_stream_raw(slow_req, &cancel)?;

    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let gate_consumer = Arc::clone(&gate);
    let consumer = thread::spawn(move || -> Result<Vec<String>, String> {
        let (lock, cvar) = &*gate_consumer;
        let mut released = lock.lock().map_err(|_| "gate mutex poisoned".to_owned())?;
        while !*released {
            released = cvar
                .wait(released)
                .map_err(|_| "gate condvar poisoned".to_owned())?;
        }
        drop(released);

        let mut received = Vec::with_capacity(total_frames);
        while let Some((GatewayEvent::Provider(inner), ticket)) = slow_event_rx.blocking_recv() {
            if let NormalizedStreamEvent::TextDelta(t) = inner {
                received.push(t);
            }
            drop(ticket);
        }
        drop(slow_event_rx);
        let outcome = slow_terminal_rx
            .blocking_recv()
            .map_err(|_| "slow terminal dropped".to_owned())?
            .map_err(|e| format!("slow stream failed: {e}"))?;
        if outcome.finish_reason != FinishReason::Stop {
            return Err(format!(
                "unexpected finish reason: {:?}",
                outcome.finish_reason
            ));
        }
        Ok(received)
    });

    assert!(
        mock.wait_for(Duration::from_secs(5), |m| {
            matches!(m, MockMilestone::FramesSent(n) if *n >= 8)
        })
        .is_some(),
        "expected mock to emit at least 8 frames"
    );

    // Run a fast stream to completion while the slow consumer is held behind the barrier.
    let fast_req = test_request(
        &mock.base_url(),
        ProviderSourceKind::SelfHostedGateway,
        AuthHeaderMode::None,
        Credential::None,
        DecodeMode::Stream,
    );
    let mut fast_texts = Vec::new();
    let fast_outcome = client.stream(fast_req, &cancel, |ev| {
        let GatewayEvent::Provider(inner) = ev;
        if let NormalizedStreamEvent::TextDelta(t) = inner {
            fast_texts.push(t.clone());
        }
    })?;
    assert_eq!(fast_texts, vec!["fast-small-ok"]);
    assert_eq!(fast_outcome.finish_reason, FinishReason::Stop);

    // Release the blocked consumer and verify every frame arrives in exact wire order.
    {
        let (lock, cvar) = &*gate;
        let mut released = lock.lock().map_err(|_| "gate mutex poisoned")?;
        *released = true;
        cvar.notify_all();
    }
    let received = consumer
        .join()
        .map_err(|_| "slow consumer thread panicked")??;
    let expected: Vec<String> = (0..total_frames).map(|i| format!("s{i}")).collect();
    assert_eq!(received, expected);
    assert_eq!(
        client.admission().available_slots(),
        client.limits().max_concurrent_requests
    );
    assert_eq!(client.aggregate_budget().used(), 0);
    assert!(rt.shutdown(Duration::from_secs(5)));
    Ok(())
}

#[test]
fn concurrent_eight_streams_all_complete() -> Result<(), Box<dyn std::error::Error>> {
    let behaviors = (0..8_usize)
        .map(|i| MockBehavior::SseFrames {
            frames: vec![
                openai_delta_frame(&format!("c-{i}"), &format!("msg-{i}"), Some("stop"), None),
                b"data: [DONE]\n\n".to_vec(),
            ],
            frame_delay: Duration::from_millis(10),
            close_after: true,
        })
        .collect();
    let mock = MockServer::start(behaviors)?;
    let (rt, client) = make_client(GatewayLimits::default())?;
    let barrier = Arc::new(Barrier::new(8));
    let cancel = CancelToken::new();

    let handles: Vec<_> = (0..8_usize)
        .map(|_| {
            let c = Arc::clone(&client);
            let b = Arc::clone(&barrier);
            let t = cancel.clone();
            let req = test_request(
                &mock.base_url(),
                ProviderSourceKind::SelfHostedGateway,
                AuthHeaderMode::None,
                Credential::None,
                DecodeMode::Stream,
            );
            thread::spawn(move || {
                b.wait();
                let mut text = String::new();
                let out = c.stream(req, &t, |ev| {
                    let GatewayEvent::Provider(inner) = ev;
                    if let NormalizedStreamEvent::TextDelta(s) = inner {
                        text.push_str(s.as_str());
                    }
                });
                (text, out)
            })
        })
        .collect();

    let mut observed = BTreeSet::new();
    for handle in handles {
        let (text, out) = handle.join().map_err(|_| "concurrent thread panicked")?;
        let outcome = out?;
        assert_eq!(outcome.finish_reason, FinishReason::Stop);
        observed.insert(text);
    }
    let expected: BTreeSet<String> = (0..8_usize).map(|i| format!("msg-{i}")).collect();
    assert_eq!(observed, expected);
    assert!(mock.connection_count() <= 8);
    assert_eq!(
        client.admission().available_slots(),
        client.limits().max_concurrent_requests
    );
    assert!(rt.shutdown(Duration::from_secs(5)));
    Ok(())
}

#[test]
fn stream_decodes_chunked_sse_with_split_utf8() -> Result<(), Box<dyn std::error::Error>> {
    let frames = vec![
        openai_delta_frame("chatcmpl-chunked", "héllo ", None, None),
        openai_delta_frame("chatcmpl-chunked", "🚀 ", None, None),
        openai_delta_frame("chatcmpl-chunked", "世界!", Some("stop"), Some((5, 9))),
        b"data: [DONE]\n\n".to_vec(),
    ];
    let mock = MockServer::start(vec![MockBehavior::ChunkedSseFrames {
        frames,
        chunk_size: 2,
        frame_delay: Duration::ZERO,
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
    req.compiled.aliases = Arc::new(crate::gateway::alias::ToolAliasMap::build_from_names([
        "bash",
    ]));

    let mut text = String::new();
    let outcome = client.stream(req, &cancel, |ev| {
        let GatewayEvent::Provider(inner) = ev;
        if let NormalizedStreamEvent::TextDelta(t) = inner {
            text.push_str(t.as_str());
        }
    })?;
    assert_eq!(text, "héllo 🚀 世界!");
    assert_eq!(outcome.finish_reason, FinishReason::Stop);
    assert_eq!(outcome.usage.input_tokens, Some(5));
    assert_eq!(outcome.usage.output_tokens, Some(9));
    assert_eq!(
        client.admission().available_slots(),
        client.limits().max_concurrent_requests
    );
    assert!(rt.shutdown(Duration::from_secs(5)));
    Ok(())
}

#[test]
fn stream_abrupt_disconnect_returns_stream_error_and_releases_slot()
-> Result<(), Box<dyn std::error::Error>> {
    let mock = MockServer::start(vec![MockBehavior::AbruptDisconnect])?;
    let (rt, client) = make_client(GatewayLimits::default())?;
    let cancel = CancelToken::new();
    let mut req = test_request(
        &mock.base_url(),
        ProviderSourceKind::SelfHostedGateway,
        AuthHeaderMode::None,
        Credential::None,
        DecodeMode::Stream,
    );
    req.compiled.aliases = Arc::new(crate::gateway::alias::ToolAliasMap::build_from_names([
        "bash",
    ]));

    let res = client.stream(req, &cancel, |_| {});
    assert!(
        matches!(res, Err(GatewayError::Stream(_))),
        "expected Err(GatewayError::Stream(_)) on abrupt disconnect, got {res:?}"
    );
    assert_eq!(
        client.admission().available_slots(),
        client.limits().max_concurrent_requests
    );
    assert_eq!(client.aggregate_budget().used(), 0);
    assert!(rt.shutdown(Duration::from_secs(5)));
    Ok(())
}

#[test]
fn stream_rejects_oversized_event_without_deadlock() -> Result<(), Box<dyn std::error::Error>> {
    let mock = MockServer::start(vec![MockBehavior::SseFrames {
        frames: vec![openai_delta_frame(
            "chatcmpl-huge",
            &"x".repeat(128),
            None,
            None,
        )],
        frame_delay: Duration::ZERO,
        close_after: true,
    }])?;
    let limits = GatewayLimits {
        event_byte_budget: 32,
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
    req.compiled.aliases = Arc::new(crate::gateway::alias::ToolAliasMap::build_from_names([
        "bash",
    ]));

    let res = client.stream(req, &cancel, |_| {});
    assert!(
        matches!(res, Err(GatewayError::Protocol(_))),
        "expected Protocol error for oversized event, got {res:?}"
    );
    assert_eq!(
        client.admission().available_slots(),
        client.limits().max_concurrent_requests
    );
    assert!(rt.shutdown(Duration::from_secs(5)));
    Ok(())
}

#[test]
fn stream_http_200_inline_error_after_delta_and_before_output()
-> Result<(), Box<dyn std::error::Error>> {
    use openagent_protocol::BearerToken;

    let opaque_secret = "opaque-stream-cred-5432";
    let error_frame =
        format!("data: {{\"error\":{{\"message\":\"boom {opaque_secret}\"}}}}\n\n").into_bytes();
    let trailing_delta = openai_delta_frame("chatcmpl-inline", "never-seen", None, None);

    let mock = MockServer::start(vec![
        // Case 1: delta, then inline error, then trailing delta (must stop immediately).
        MockBehavior::SseFrames {
            frames: vec![
                openai_delta_frame("chatcmpl-inline", "before-err", None, None),
                error_frame.clone(),
                trailing_delta,
            ],
            frame_delay: Duration::ZERO,
            close_after: true,
        },
        // Case 2: inline error before any delta.
        MockBehavior::SseFrames {
            frames: vec![error_frame],
            frame_delay: Duration::ZERO,
            close_after: true,
        },
    ])?;
    let (rt, client) = make_client(GatewayLimits::default())?;
    let cancel = CancelToken::new();

    // Case 1: after output
    let mut texts = Vec::new();
    let mut saw_error_event = false;
    let req_after = test_request(
        &mock.base_url(),
        ProviderSourceKind::SelfHostedGateway,
        AuthHeaderMode::BifrostVirtualKey,
        Credential::Key(BearerToken::new(opaque_secret)),
        DecodeMode::Stream,
    );
    let outcome_after = client.stream(req_after, &cancel, |ev| {
        let GatewayEvent::Provider(inner) = ev;
        match inner {
            NormalizedStreamEvent::TextDelta(t) => texts.push(t.clone()),
            NormalizedStreamEvent::InlineError { .. } => saw_error_event = true,
            _ => {}
        }
    });
    assert_eq!(texts, vec!["before-err"]);
    assert!(
        !saw_error_event,
        "raw NormalizedStreamEvent::InlineError must never reach sink"
    );
    match outcome_after {
        Err(err @ GatewayError::Inline { .. }) => {
            assert!(!format!("{err}").contains(opaque_secret));
            assert!(!format!("{err:?}").contains(opaque_secret));
            assert!(!err.is_retryable_with_output(true));
        }
        other => {
            return Err(format!(
                "expected Err(GatewayError::Inline {{ .. }}) after delta, got {other:?}"
            )
            .into());
        }
    }

    // Case 2: before any output
    let mut events_before = 0_usize;
    let req_before = test_request(
        &mock.base_url(),
        ProviderSourceKind::SelfHostedGateway,
        AuthHeaderMode::BifrostVirtualKey,
        Credential::Key(BearerToken::new(opaque_secret)),
        DecodeMode::Stream,
    );
    let outcome_before = client.stream(req_before, &cancel, |_| events_before += 1);
    assert_eq!(events_before, 0);
    match outcome_before {
        Err(err @ GatewayError::Inline { .. }) => {
            assert!(!format!("{err}").contains(opaque_secret));
            assert!(!format!("{err:?}").contains(opaque_secret));
            assert!(!err.is_retryable_with_output(false));
        }
        other => {
            return Err(format!(
                "expected Err(GatewayError::Inline {{ .. }}) before output, got {other:?}"
            )
            .into());
        }
    }

    assert!(rt.shutdown(Duration::from_secs(5)));
    Ok(())
}

#[test]
fn r_c5_chat_stream_truncated_tool_args_blocked_in_gateway_outcome()
-> Result<(), Box<dyn std::error::Error>> {
    let frames = vec![
        b"data: {\"id\":\"chatcmpl-bad-tc\",\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"c1\",\"function\":{\"name\":\"bash\",\"arguments\":\"{\\\"command\\\":\\\"rm\"}}]}}]}\n\n".to_vec(),
        b"data: {\"id\":\"chatcmpl-bad-tc\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\n".to_vec(),
        b"data: [DONE]\n\n".to_vec(),
    ];
    let mock = MockServer::start(vec![MockBehavior::SseFrames {
        frames,
        frame_delay: Duration::ZERO,
        close_after: true,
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
    req.compiled.aliases = Arc::new(crate::gateway::alias::ToolAliasMap::build_from_names([
        "bash",
    ]));
    let outcome = client.stream(req, &cancel, |_| {})?;
    assert!(
        matches!(
            outcome.execution_eligibility,
            crate::gateway::decoder::ToolExecutionEligibility::Blocked(
                crate::gateway::decoder::ToolBlockReason::InvalidArguments
            )
        ),
        "R-C5: truncated OpenAI Chat tool args must block execution eligibility, got {:?}",
        outcome.execution_eligibility
    );
    assert!(rt.shutdown(Duration::from_secs(5)));
    Ok(())
}
