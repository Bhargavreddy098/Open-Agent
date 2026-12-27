//! Inline precedence tests for [`super`] stream runners.

use super::*;
use crate::gateway::NormalizedStreamEvent;
use crate::gateway::tests::mock_http::{MockBehavior, MockServer};
use std::time::Duration;

fn build_rt() -> Result<tokio::runtime::Runtime, std::io::Error> {
    tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .enable_time()
        .build()
}

#[test]
fn i11_next_chunk_or_closed_precedence_cancelled_over_shutdown_over_sink_closed()
-> Result<(), Box<dyn std::error::Error>> {
    let mock = MockServer::start(vec![
        MockBehavior::HeadersThenStall {
            status: 200,
            initial_body: Vec::new(),
            stall_duration: Duration::from_secs(10),
        },
        MockBehavior::HeadersThenStall {
            status: 200,
            initial_body: Vec::new(),
            stall_duration: Duration::from_secs(10),
        },
    ])?;
    let rt = build_rt()?;
    let limits = GatewayLimits::default();
    let client = super::super::http::build_async_client(&limits)?;
    let cred = Credential::None;
    let deadlines = ResolvedDeadlines {
        first_byte: Duration::from_secs(5),
        idle: Duration::from_secs(5),
        overall_duration: None,
    };

    for (cancel_req, cancel_rt, expected) in [
        (true, true, Err(GatewayError::Cancelled)),
        (false, true, Err(GatewayError::Shutdown)),
    ] {
        let uncancelled = CancelToken::new();
        let mut resp = rt.block_on(send_with_deadlines(
            client.get(format!("{}/stream", mock.base_url())),
            Duration::from_secs(5),
            None,
            &uncancelled,
            &uncancelled,
            &cred,
        ))?;
        let req_cancel = CancelToken::new();
        let rt_cancel = CancelToken::new();
        if cancel_req {
            req_cancel.cancel();
        }
        if cancel_rt {
            rt_cancel.cancel();
        }
        let (tx, rx) = mpsc::channel(1);
        drop(rx);
        let ctx = TaskContext {
            http: client.clone(),
            limits: limits.clone(),
            admission: Arc::new(Admission::new(&limits)),
            aggregate_budget: ByteBudget::new(limits.aggregate_event_byte_budget),
            req_cancel,
            rt_cancel,
        };
        let actual = rt.block_on(next_chunk_or_closed(
            &mut resp, &deadlines, None, &ctx, &cred, &tx,
        ));
        assert_eq!(actual, expected);
    }
    Ok(())
}

#[test]
fn i11_send_event_cancel_safe_precedence_cancelled_over_shutdown_over_sink_closed()
-> Result<(), Box<dyn std::error::Error>> {
    let rt = build_rt()?;
    let stream_budget = ByteBudget::new(1024);
    let agg_budget = ByteBudget::new(1024);
    let uncancelled = CancelToken::new();

    for (cancel_req, cancel_rt, expected) in [
        (true, true, Err(GatewayError::Cancelled)),
        (false, true, Err(GatewayError::Shutdown)),
        (false, false, Err(GatewayError::SinkClosed)),
    ] {
        let (tx, rx) = mpsc::channel(1);
        drop(rx);
        let req_tok = CancelToken::new();
        let rt_tok = CancelToken::new();
        if cancel_req {
            req_tok.cancel();
        }
        if cancel_rt {
            rt_tok.cancel();
        }
        let ticket = rt.block_on(CompositeEventTicket::acquire_with_runtime(
            &stream_budget,
            &agg_budget,
            16,
            &uncancelled,
            &uncancelled,
            None,
        ))?;
        let actual = rt.block_on(super::emit::send_event_cancel_safe(
            &tx,
            GatewayEvent::Provider(NormalizedStreamEvent::TextDelta("x".to_owned())),
            ticket,
            &req_tok,
            &rt_tok,
            Some(Instant::now()),
        ));
        assert_eq!(actual, expected);
    }
    Ok(())
}
