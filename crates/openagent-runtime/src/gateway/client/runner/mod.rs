//! Async task runners backing [`super::GatewayClient`] synchronous facades.
//!
//! Keeps all Tokio I/O, admission control, deadline enforcement, bounded SSE
//! decoding, and cancel-safe channel delivery isolated on the dedicated
//! [`super::runtime::GatewayRuntime`] thread.

mod complete;
mod discover;
mod emit;

pub(super) use complete::run_complete;
#[cfg(test)]
pub(crate) use discover::sanitize_origin_label;
pub(super) use discover::{run_discover, run_probe, run_readiness_probe};

use super::admission::{Admission, ByteBudget, CompositeEventTicket, Permit, QueueTicket};
use super::cancel::CancelToken;
use super::decode::{BoundedSse, SSE_UTF8_SLICE_BYTES};
use super::error::{GatewayCallFailure, GatewayError, TimeoutStage};
use super::http::{
    ResponseStatusClass, classify_response_status, next_chunk_with_deadlines,
    send_with_deadlines_signal, try_apply_auth_async,
};
use super::limits::{GatewayLimits, MAX_CONFIGURED_TIMEOUT};
use super::request::{Credential, GatewayRequest};
use super::{GatewayEvent, GatewayOutcome};
use emit::{
    StreamFoldState, emit_events, emit_frame, empty_outcome, map_cancel_err, read_error_or_cancel,
};
use std::future::{Future, poll_fn};
use std::pin::pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::task::Poll;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::Instant;

static NEXT_SYNTHETIC_ID_SEED: AtomicU64 = AtomicU64::new(1);

/// Shared transport and cancellation handles cloned into each spawned task.
pub(super) struct TaskContext {
    pub(super) http: reqwest::Client,
    pub(super) limits: GatewayLimits,
    pub(super) admission: Arc<Admission>,
    pub(super) aggregate_budget: Arc<ByteBudget>,
    pub(super) req_cancel: CancelToken,
    pub(super) rt_cancel: CancelToken,
    pub(super) dispatched: Arc<AtomicBool>,
}

pub(super) struct StreamSink<'a> {
    pub(super) stream_budget: &'a Arc<ByteBudget>,
    pub(super) aggregate_budget: &'a Arc<ByteBudget>,
    pub(super) event_tx: &'a mpsc::Sender<(GatewayEvent, CompositeEventTicket)>,
    pub(super) req_cancel: &'a CancelToken,
    pub(super) rt_cancel: &'a CancelToken,
    pub(super) overall: Option<Instant>,
}

pub(super) struct ResolvedDeadlines {
    pub(super) first_byte: Duration,
    pub(super) idle: Duration,
    pub(super) overall_duration: Option<Duration>,
}

impl ResolvedDeadlines {
    fn from_limits(limits: &GatewayLimits) -> Self {
        Self {
            first_byte: limits.first_byte_timeout.min(MAX_CONFIGURED_TIMEOUT),
            idle: limits.idle_timeout.min(MAX_CONFIGURED_TIMEOUT),
            overall_duration: limits.overall_deadline,
        }
    }

    fn from_request(req: &GatewayRequest, limits: &GatewayLimits) -> Self {
        Self {
            first_byte: req
                .deadlines
                .resolve_first_byte(limits)
                .min(MAX_CONFIGURED_TIMEOUT),
            idle: req
                .deadlines
                .resolve_idle(limits)
                .min(MAX_CONFIGURED_TIMEOUT),
            overall_duration: req.deadlines.resolve_overall(limits),
        }
    }

    /// Starts the `overall_deadline` clock immediately after admission succeeds
    /// (spec §10.1).
    fn start_overall(&self) -> Option<Instant> {
        self.overall_duration.map(clamped_overall_instant)
    }
}

fn clamped_overall_instant(d: Duration) -> Instant {
    Instant::now()
        .checked_add(d.min(MAX_CONFIGURED_TIMEOUT))
        .unwrap_or_else(Instant::now)
}

pub(super) async fn run_stream(
    ctx: TaskContext,
    queue_ticket: QueueTicket,
    req: GatewayRequest,
    stream_budget: Arc<ByteBudget>,
    event_tx: &mpsc::Sender<(GatewayEvent, CompositeEventTicket)>,
) -> Result<GatewayOutcome, GatewayCallFailure> {
    let deadlines = ResolvedDeadlines::from_request(&req, &ctx.limits);
    check_stream_preconditions(&ctx, Some(event_tx))
        .map_err(GatewayCallFailure::without_partial)?;
    let (mut resp, _permit, overall) =
        send_inference_request(&ctx, queue_ticket, &req, &deadlines, Some(event_tx))
            .await
            .map_err(GatewayCallFailure::without_partial)?;
    check_stream_preconditions(&ctx, Some(event_tx))
        .map_err(GatewayCallFailure::without_partial)?;

    let mut outcome = empty_outcome(&req);
    let mut fold_state = StreamFoldState::new(ctx.limits.decoder.clone());
    if let Err(error) = run_stream_loop(
        &ctx,
        &req,
        &deadlines,
        overall,
        &mut resp,
        &stream_budget,
        event_tx,
        &mut outcome,
        &mut fold_state,
    )
    .await
    {
        let partial = fold_state.into_snapshot(&outcome, &error);
        return Err(GatewayCallFailure::with_partial(error, partial));
    }
    Ok(outcome)
}

#[allow(clippy::too_many_arguments)]
async fn run_stream_loop(
    ctx: &TaskContext,
    req: &GatewayRequest,
    deadlines: &ResolvedDeadlines,
    overall: Option<Instant>,
    resp: &mut reqwest::Response,
    stream_budget: &Arc<ByteBudget>,
    event_tx: &mpsc::Sender<(GatewayEvent, CompositeEventTicket)>,
    outcome: &mut GatewayOutcome,
    fold_state: &mut StreamFoldState,
) -> Result<(), GatewayError> {
    let mut sse = BoundedSse::with_data_line_limit(
        ctx.limits.max_sse_line_bytes,
        ctx.limits.max_sse_frame_bytes,
        ctx.limits.max_sse_data_lines,
    );
    let id_seed = NEXT_SYNTHETIC_ID_SEED.fetch_add(1, Ordering::Relaxed);
    let mut decoder = crate::gateway::decoder::StreamDecoder::new(
        &req.target,
        ctx.limits.decoder.clone(),
        id_seed,
    )
    .with_tool_aliases(Arc::clone(&req.compiled.aliases))
    .with_provenance(req.compiled.connection_id.clone());
    let sink = StreamSink {
        stream_budget,
        aggregate_budget: &ctx.aggregate_budget,
        event_tx,
        req_cancel: &ctx.req_cancel,
        rt_cancel: &ctx.rt_cancel,
        overall,
    };

    loop {
        if let Some(chunk) =
            next_chunk_or_closed(resp, deadlines, overall, ctx, &req.credential, event_tx).await?
        {
            outcome.bytes_received = outcome.bytes_received.saturating_add(chunk.len() as u64);
            for slice in chunk.chunks(SSE_UTF8_SLICE_BYTES) {
                let text = sse.decode_utf8_slice(slice)?;
                let mut remaining = text.as_str();
                while let Some(frame) = sse.push_text_next(&mut remaining)? {
                    emit_frame(
                        &mut decoder,
                        &req.credential,
                        frame,
                        outcome,
                        fold_state,
                        &ctx.limits.decoder,
                        &sink,
                    )
                    .await?;
                }
            }
        } else {
            check_stream_preconditions(ctx, Some(event_tx))?;
            for frame in sse.finish()? {
                emit_frame(
                    &mut decoder,
                    &req.credential,
                    frame,
                    outcome,
                    fold_state,
                    &ctx.limits.decoder,
                    &sink,
                )
                .await?;
            }
            let final_events = decoder.finish_stream().map_err(|err| {
                GatewayError::from_decode_error(err, req.credential.expose_secret())
            })?;
            emit_events(
                final_events,
                &req.credential,
                outcome,
                fold_state,
                &ctx.limits.decoder,
                &sink,
            )
            .await?;
            check_stream_preconditions(ctx, Some(event_tx))?;
            fold_state.finalize(outcome);
            break;
        }
    }

    Ok(())
}

async fn send_inference_request(
    ctx: &TaskContext,
    queue_ticket: QueueTicket,
    req: &GatewayRequest,
    deadlines: &ResolvedDeadlines,
    sink_tx: Option<&mpsc::Sender<(GatewayEvent, CompositeEventTicket)>>,
) -> Result<(reqwest::Response, Permit, Option<Instant>), GatewayError> {
    let permit = acquire_admission(ctx, queue_ticket, sink_tx).await?;
    // Spec §10.1: `overall_deadline` starts only after admission succeeds.
    let overall = deadlines.start_overall();
    check_stream_preconditions(ctx, sink_tx)?;

    let body_bytes = serde_json::to_vec(&req.compiled.body).map_err(|err| {
        GatewayError::protocol_with_credential(
            &format!("failed to encode request JSON: {err}"),
            req.credential.expose_secret(),
        )
    })?;
    // G6 site 11: final outbound secret-policy gate before bytes cross the wire.
    let extra_secrets: Vec<String> = req
        .credential
        .expose_secret()
        .map(|s| vec![s.to_owned()])
        .unwrap_or_default();
    let body_bytes = match std::str::from_utf8(&body_bytes) {
        Ok(raw_json) => match crate::secrets::protect_outbound_text(raw_json, &extra_secrets, true)
        {
            crate::secrets::SecretProtectionOutcome::Scrubbed {
                text,
                redacted_count,
            } => {
                if redacted_count > 0 || text.as_bytes() != body_bytes.as_slice() {
                    text.into_bytes()
                } else {
                    body_bytes
                }
            }
            crate::secrets::SecretProtectionOutcome::BlockOutbound { reason } => {
                return Err(GatewayError::secret_blocked(&reason));
            }
        },
        Err(_) => body_bytes,
    };
    if body_bytes.len() > crate::gateway::MAX_OUTBOUND_REQUEST_BYTES {
        return Err(GatewayError::protocol_with_credential(
            &format!(
                "outbound request body ({} bytes) exceeds maximum allowed limit ({} bytes)",
                body_bytes.len(),
                crate::gateway::MAX_OUTBOUND_REQUEST_BYTES
            ),
            req.credential.expose_secret(),
        ));
    }

    let mut builder = ctx
        .http
        .post(&req.compiled.url)
        .header(reqwest::header::CONTENT_TYPE, "application/json");
    for (name, value) in &req.compiled.headers {
        builder = builder.header(name, value);
    }
    builder = try_apply_auth_async(
        builder,
        &req.credential,
        req.target.auth_mode,
        &req.compiled.url,
    )?
    .body(body_bytes);

    let mut resp = race_with_sink_and_deadline(
        send_with_deadlines_signal(
            builder,
            deadlines.first_byte,
            overall,
            &ctx.req_cancel,
            &ctx.rt_cancel,
            &req.credential,
            Some(&ctx.dispatched),
        ),
        &ctx.req_cancel,
        &ctx.rt_cancel,
        sink_tx,
        overall,
    )
    .await?;

    match classify_response_status(resp.status()) {
        ResponseStatusClass::Ok => Ok((resp, permit, overall)),
        ResponseStatusClass::Redirect(code) => Err(GatewayError::Redirect(code)),
        ResponseStatusClass::Error(code) => Err(read_error_or_cancel(
            ctx,
            &mut resp,
            code,
            deadlines,
            overall,
            &req.credential,
            sink_tx,
        )
        .await),
    }
}

fn check_stream_preconditions(
    ctx: &TaskContext,
    sink_tx: Option<&mpsc::Sender<(GatewayEvent, CompositeEventTicket)>>,
) -> Result<(), GatewayError> {
    if ctx.req_cancel.is_cancelled() {
        return Err(GatewayError::Cancelled);
    }
    if ctx.rt_cancel.is_cancelled() {
        return Err(GatewayError::Shutdown);
    }
    if sink_tx.is_some_and(mpsc::Sender::is_closed) {
        return Err(GatewayError::SinkClosed);
    }
    Ok(())
}

async fn acquire_admission(
    ctx: &TaskContext,
    queue_ticket: QueueTicket,
    sink_tx: Option<&mpsc::Sender<(GatewayEvent, CompositeEventTicket)>>,
) -> Result<Permit, GatewayError> {
    check_stream_preconditions(ctx, sink_tx)?;
    ctx.admission
        .acquire_slot_with_runtime(queue_ticket, &ctx.req_cancel, &ctx.rt_cancel, sink_tx)
        .await
        .map_err(|err| map_cancel_err(err, &ctx.req_cancel, &ctx.rt_cancel))
}

/// Races `fut` under the canonical simultaneous-ready precedence rule:
/// `Cancelled > Shutdown > SinkClosed > Timeout(Overall) > fut`.
pub(super) async fn race_with_sink_and_deadline<F, T>(
    fut: F,
    req_cancel: &CancelToken,
    rt_cancel: &CancelToken,
    sink_tx: Option<&mpsc::Sender<(GatewayEvent, CompositeEventTicket)>>,
    overall: Option<Instant>,
) -> Result<T, GatewayError>
where
    F: Future<Output = Result<T, GatewayError>>,
{
    let mut fut = pin!(fut);
    let mut req_cancelled = pin!(req_cancel.cancelled());
    let mut rt_cancelled = pin!(rt_cancel.cancelled());
    let mut closed = pin!(async {
        if let Some(tx) = sink_tx {
            tx.closed().await;
        } else {
            std::future::pending::<()>().await;
        }
    });
    let mut overall_sleep = pin!(async {
        if let Some(at) = overall {
            tokio::time::sleep_until(at).await;
        } else {
            std::future::pending::<()>().await;
        }
    });
    poll_fn(|cx| {
        if req_cancelled.as_mut().poll(cx).is_ready() {
            return Poll::Ready(Err(GatewayError::Cancelled));
        }
        if rt_cancelled.as_mut().poll(cx).is_ready() {
            return Poll::Ready(Err(GatewayError::Shutdown));
        }
        if sink_tx.is_some() && closed.as_mut().poll(cx).is_ready() {
            return Poll::Ready(Err(GatewayError::SinkClosed));
        }
        if overall.is_some() && overall_sleep.as_mut().poll(cx).is_ready() {
            return Poll::Ready(Err(GatewayError::Timeout(TimeoutStage::Overall)));
        }
        fut.as_mut().poll(cx)
    })
    .await
}

/// Races the next response chunk against cancellation, runtime shutdown,
/// consumer disconnect, and overall deadline in canonical precedence order.
async fn next_chunk_or_closed(
    resp: &mut reqwest::Response,
    deadlines: &ResolvedDeadlines,
    overall: Option<Instant>,
    ctx: &TaskContext,
    credential: &Credential,
    event_tx: &mpsc::Sender<(GatewayEvent, CompositeEventTicket)>,
) -> Result<Option<Vec<u8>>, GatewayError> {
    race_with_sink_and_deadline(
        next_chunk_with_deadlines(
            resp,
            deadlines.idle,
            overall,
            &ctx.req_cancel,
            &ctx.rt_cancel,
            credential,
        ),
        &ctx.req_cancel,
        &ctx.rt_cancel,
        Some(event_tx),
        overall,
    )
    .await
}

#[cfg(test)]
#[path = "tests.rs"]
mod precedence_tests;
