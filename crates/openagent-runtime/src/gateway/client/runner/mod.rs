//! Async task runners backing [`super::GatewayClient`] synchronous facades.
//!
//! Keeps all Tokio I/O, admission control, deadline enforcement, bounded SSE
//! decoding, and cancel-safe channel delivery isolated on the dedicated
//! [`super::runtime::GatewayRuntime`] thread.

mod emit;

use super::admission::{Admission, ByteBudget, CompositeEventTicket, Permit, QueueTicket};
use super::cancel::CancelToken;
use super::decode::{BoundedSse, SSE_UTF8_SLICE_BYTES};
use super::error::{GatewayError, TimeoutStage};
use super::http::{
    ResponseStatusClass, classify_response_status, next_chunk_with_deadlines, read_bounded_body,
    send_with_deadlines, try_apply_auth_async,
};
use super::limits::{GatewayLimits, MAX_CONFIGURED_TIMEOUT};
use super::request::{Credential, DiscoveryRequest, GatewayRequest};
use super::{CompletionOutcome, DecodedCompletion, GatewayEvent, GatewayOutcome, ProbeOutcome};
use crate::gateway::{NormalizedStreamEvent, ProviderAdapter};
use emit::{
    StreamFoldState, emit_events, emit_frame, empty_outcome, map_cancel_err, read_error_or_cancel,
};
use openagent_protocol::messages::ApiKind;
use openagent_protocol::{ModelConfig, ProviderId};
use std::collections::BTreeSet;
use std::future::{Future, poll_fn};
use std::pin::pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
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

pub(super) async fn run_probe(
    ctx: TaskContext,
    queue_ticket: QueueTicket,
    url: String,
) -> Result<ProbeOutcome, GatewayError> {
    let deadlines = ResolvedDeadlines::from_limits(&ctx.limits);
    let _permit = acquire_admission(&ctx, queue_ticket, None).await?;
    let overall = deadlines.start_overall();
    // `probe` deliberately never attaches credentials (spec §5.2).
    let no_cred = Credential::None;
    let mut resp = send_with_deadlines(
        ctx.http.get(&url),
        deadlines.first_byte,
        overall,
        &ctx.req_cancel,
        &ctx.rt_cancel,
        &no_cred,
    )
    .await?;

    let status = resp.status();
    match classify_response_status(status) {
        ResponseStatusClass::Ok => Ok(ProbeOutcome::Healthy {
            status: status.as_u16(),
        }),
        ResponseStatusClass::Redirect(code) => Err(GatewayError::Redirect(code)),
        ResponseStatusClass::Error(code) if matches!(code.as_u16(), 404 | 405) => {
            Ok(ProbeOutcome::Unsupported {
                status: code.as_u16(),
            })
        }
        ResponseStatusClass::Error(code) => Err(read_error_or_cancel(
            &ctx, &mut resp, code, &deadlines, overall, &no_cred, None,
        )
        .await),
    }
}

pub(super) async fn run_discover(
    ctx: TaskContext,
    queue_ticket: QueueTicket,
    req: DiscoveryRequest,
    url: String,
    extra_headers: Vec<(String, String)>,
) -> Result<Vec<ModelConfig>, GatewayError> {
    let deadlines = ResolvedDeadlines::from_limits(&ctx.limits);
    let _permit = acquire_admission(&ctx, queue_ticket, None).await?;
    let overall = deadlines.start_overall();

    let cap = req
        .max_body_bytes
        .unwrap_or(ctx.limits.max_complete_body_bytes)
        .min(ctx.limits.max_complete_body_bytes);
    let provider_label = sanitize_origin_label(&req.base_url);
    let provider_id = ProviderId::new("discovered");
    let mut all_models = Vec::new();
    let mut page_token: Option<String> = None;
    let mut seen_tokens: BTreeSet<String> = BTreeSet::new();
    let mut exhausted_pages = true;

    for _page in 0..crate::gateway::discovery::MAX_DISCOVERY_PAGES {
        let page_url = match (req.api_kind, page_token.as_deref()) {
            (ApiKind::GeminiGenerateContent, Some(tok)) if !tok.is_empty() => {
                let mut parsed = reqwest::Url::parse(&url).map_err(|_| {
                    GatewayError::protocol_with_credential(
                        "invalid discovery URL",
                        req.credential.expose_secret(),
                    )
                })?;
                parsed.query_pairs_mut().append_pair("pageToken", tok);
                parsed.to_string()
            }
            _ => url.clone(),
        };

        let mut builder = try_apply_auth_async(
            ctx.http.get(&page_url),
            &req.credential,
            req.auth_mode,
            &req.base_url,
        )?;
        for (name, value) in &extra_headers {
            builder = builder.header(name.as_str(), value.as_str());
        }

        let mut resp = send_with_deadlines(
            builder,
            deadlines.first_byte,
            overall,
            &ctx.req_cancel,
            &ctx.rt_cancel,
            &req.credential,
        )
        .await?;

        match classify_response_status(resp.status()) {
            ResponseStatusClass::Ok => {}
            ResponseStatusClass::Redirect(code) => return Err(GatewayError::Redirect(code)),
            ResponseStatusClass::Error(code) => {
                return Err(read_error_or_cancel(
                    &ctx,
                    &mut resp,
                    code,
                    &deadlines,
                    overall,
                    &req.credential,
                    None,
                )
                .await);
            }
        }

        let bytes = read_bounded_body(
            &mut resp,
            cap,
            deadlines.idle,
            overall,
            &ctx.req_cancel,
            &ctx.rt_cancel,
            &req.credential,
        )
        .await?;

        if bytes.len() > ctx.limits.decoder.max_temp_json_bytes {
            return Err(GatewayError::from_decode_error(
                crate::gateway::limits::DecodeError::LimitExceeded {
                    limit: "max_temp_json_bytes",
                    max: ctx.limits.decoder.max_temp_json_bytes,
                },
                req.credential.expose_secret(),
            ));
        }
        let payload: serde_json::Value = serde_json::from_slice(&bytes).map_err(|err| {
            GatewayError::protocol_with_credential(
                &format!("invalid models JSON payload: {err}"),
                req.credential.expose_secret(),
            )
        })?;

        // `DiscoveryRequest` omits provider display name and ID; Phase 4 callers
        // populate those fields when committing discovered models to the store.
        let page_models = crate::gateway::discovery::parse_models_payload(
            &provider_label,
            &provider_id,
            req.api_kind,
            &provider_label,
            &payload,
        );
        if all_models.len().saturating_add(page_models.len())
            > crate::gateway::discovery::MAX_DISCOVERY_MODELS
        {
            tracing::warn!(
                max_models = crate::gateway::discovery::MAX_DISCOVERY_MODELS,
                "Discovery stopped after reaching aggregate model limit"
            );
            all_models.extend(
                page_models
                    .into_iter()
                    .take(crate::gateway::discovery::MAX_DISCOVERY_MODELS - all_models.len()),
            );
            exhausted_pages = false;
            break;
        }
        all_models.extend(page_models);
        if req.api_kind != ApiKind::GeminiGenerateContent {
            exhausted_pages = false;
            break;
        }
        let next = payload
            .get("nextPageToken")
            .and_then(serde_json::Value::as_str)
            .filter(|s| !s.is_empty());
        match next {
            Some(tok) if tok.len() > crate::gateway::discovery::MAX_PAGE_TOKEN_BYTES => {
                tracing::warn!(
                    token_len = tok.len(),
                    "Gemini discovery nextPageToken exceeded limit; stopping pagination"
                );
                exhausted_pages = false;
                break;
            }
            Some(tok) if !seen_tokens.insert(tok.to_owned()) => {
                tracing::warn!(
                    "Gemini discovery returned cyclic nextPageToken; stopping pagination"
                );
                exhausted_pages = false;
                break;
            }
            Some(tok) => {
                page_token = Some(tok.to_owned());
            }
            None => {
                exhausted_pages = false;
                break;
            }
        }
    }
    if exhausted_pages {
        tracing::warn!(
            max_pages = crate::gateway::discovery::MAX_DISCOVERY_PAGES,
            "Gemini discovery stopped after reaching page limit"
        );
    }
    all_models.sort_by(|a, b| {
        b.is_favorite
            .cmp(&a.is_favorite)
            .then_with(|| a.id.cmp(&b.id))
    });
    all_models.dedup_by(|a, b| a.id == b.id);
    Ok(all_models)
}

pub(super) async fn run_complete(
    ctx: TaskContext,
    queue_ticket: QueueTicket,
    req: GatewayRequest,
) -> Result<CompletionOutcome, GatewayError> {
    let deadlines = ResolvedDeadlines::from_request(&req, &ctx.limits);
    let (mut resp, _permit, overall) =
        send_inference_request(&ctx, queue_ticket, &req, &deadlines, None).await?;

    let bytes = read_bounded_body(
        &mut resp,
        ctx.limits.max_complete_body_bytes,
        deadlines.idle,
        overall,
        &ctx.req_cancel,
        &ctx.rt_cancel,
        &req.credential,
    )
    .await?;

    let body_str = std::str::from_utf8(&bytes)
        .map_err(|_| GatewayError::protocol("invalid UTF-8 in completion body"))?;
    let trimmed = body_str.trim();
    if trimmed == "[DONE]" {
        return Err(GatewayError::protocol(
            "non-streaming completion body must be a JSON object, not SSE [DONE]",
        ));
    }
    if trimmed.len() > ctx.limits.decoder.max_temp_json_bytes {
        return Err(GatewayError::from_decode_error(
            crate::gateway::limits::DecodeError::LimitExceeded {
                limit: "max_temp_json_bytes",
                max: ctx.limits.decoder.max_temp_json_bytes,
            },
            req.credential.expose_secret(),
        ));
    }
    let payload: serde_json::Value = serde_json::from_str(trimmed).map_err(|err| {
        GatewayError::protocol_with_credential(
            &format!("invalid JSON in completion body: {err}"),
            req.credential.expose_secret(),
        )
    })?;
    if !payload.is_object() {
        return Err(GatewayError::protocol(
            "non-streaming completion body must be a JSON object",
        ));
    }

    let is_recognized_envelope = |api_kind: ApiKind,
                                  obj: &serde_json::Map<String, serde_json::Value>|
     -> bool {
        if obj.get("error").is_some_and(|e| !e.is_null()) {
            return true;
        }
        match api_kind {
            ApiKind::OpenAiChatCompletions => obj.contains_key("choices"),
            ApiKind::OpenAiResponses => {
                obj.contains_key("output")
                    || obj
                        .get("response")
                        .and_then(|r| r.get("error"))
                        .is_some_and(|e| !e.is_null())
                    || obj.get("type").and_then(serde_json::Value::as_str)
                        == Some("response.failed")
                    || matches!(
                        obj.get("status").and_then(serde_json::Value::as_str),
                        Some("failed" | "incomplete" | "cancelled" | "completed" | "in_progress")
                    )
            }
            ApiKind::AnthropicMessages => {
                matches!(
                    obj.get("type").and_then(serde_json::Value::as_str),
                    Some("message" | "error")
                ) || obj.get("content").is_some_and(serde_json::Value::is_array)
            }
            ApiKind::GeminiGenerateContent => {
                obj.contains_key("candidates") || obj.contains_key("promptFeedback")
            }
        }
    };
    if let Some(obj) = payload.as_object()
        && !is_recognized_envelope(req.target.api_kind, obj)
    {
        return Ok(CompletionOutcome {
            decoded: DecodedCompletion::Unrecognized {
                detail: "unrecognized provider response envelope",
            },
            raw_body: req.retain_raw_body.then_some(bytes),
        });
    }

    let id_seed = NEXT_SYNTHETIC_ID_SEED.fetch_add(1, Ordering::Relaxed);
    let events = ProviderAdapter::for_api_kind(req.target.api_kind)
        .decode_completion_json_with_provenance(
            &req.target,
            &payload,
            &ctx.limits.decoder,
            Some(req.compiled.aliases.as_ref()),
            req.compiled.connection_id.as_deref(),
            id_seed,
        )
        .map_err(|err| GatewayError::from_decode_error(err, req.credential.expose_secret()))?;
    if let Some((err_msg, code, kind, retryable_hint)) = events.iter().find_map(|ev| match ev {
        NormalizedStreamEvent::InlineError {
            message,
            code,
            kind,
            retryable_hint,
        } => Some((
            message.as_str(),
            code.as_deref(),
            kind.as_deref(),
            *retryable_hint,
        )),
        _ => None,
    }) {
        return Err(GatewayError::inline_detailed(
            err_msg,
            code,
            kind,
            retryable_hint,
            req.credential.expose_secret(),
        ));
    }

    let mut acc = crate::gateway::accumulate::EventAccumulator::new(ctx.limits.decoder.clone());
    for event in events {
        acc.push(event)
            .map_err(|err| GatewayError::from_decode_error(err, req.credential.expose_secret()))?;
    }
    let completed = acc.finalize(true);
    let outcome = GatewayOutcome {
        finish_reason: completed.finish_reason,
        usage: completed.usage,
        response_id: completed.response_id,
        omitted_blocks: req.compiled.omitted_blocks.clone(),
        bytes_received: bytes.len() as u64,
        execution_eligibility: completed.execution_eligibility,
    };
    let decoded = DecodedCompletion::Normalized(crate::gateway::client::CompletionResult {
        outcome,
        blocks: completed.blocks,
        text: completed.text,
        reasoning: completed.reasoning,
        tool_calls: completed.tool_calls,
        opaque_blocks: completed.opaque_blocks,
        refusal: completed.refusal,
        execution_eligibility: completed.execution_eligibility,
    });

    // Retain raw bytes solely in `CompletionOutcome.raw_body` (spec §5.8).
    Ok(CompletionOutcome {
        decoded,
        raw_body: req.retain_raw_body.then_some(bytes),
    })
}

pub(super) async fn run_stream(
    ctx: TaskContext,
    queue_ticket: QueueTicket,
    req: GatewayRequest,
    stream_budget: Arc<ByteBudget>,
    event_tx: &mpsc::Sender<(GatewayEvent, CompositeEventTicket)>,
) -> Result<GatewayOutcome, GatewayError> {
    let deadlines = ResolvedDeadlines::from_request(&req, &ctx.limits);
    check_stream_preconditions(&ctx, Some(event_tx))?;
    let (mut resp, _permit, overall) =
        send_inference_request(&ctx, queue_ticket, &req, &deadlines, Some(event_tx)).await?;
    check_stream_preconditions(&ctx, Some(event_tx))?;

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
    let mut outcome = empty_outcome(&req);
    let mut fold_state = StreamFoldState::default();
    let sink = StreamSink {
        stream_budget: &stream_budget,
        aggregate_budget: &ctx.aggregate_budget,
        event_tx,
        req_cancel: &ctx.req_cancel,
        rt_cancel: &ctx.rt_cancel,
        overall,
    };

    loop {
        if let Some(chunk) = next_chunk_or_closed(
            &mut resp,
            &deadlines,
            overall,
            &ctx,
            &req.credential,
            event_tx,
        )
        .await?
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
                        &mut outcome,
                        &mut fold_state,
                        &ctx.limits.decoder,
                        &sink,
                    )
                    .await?;
                }
            }
        } else {
            check_stream_preconditions(&ctx, Some(event_tx))?;
            for frame in sse.finish()? {
                emit_frame(
                    &mut decoder,
                    &req.credential,
                    frame,
                    &mut outcome,
                    &mut fold_state,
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
                &mut outcome,
                &mut fold_state,
                &ctx.limits.decoder,
                &sink,
            )
            .await?;
            check_stream_preconditions(&ctx, Some(event_tx))?;
            fold_state.finalize(&mut outcome);
            break;
        }
    }

    Ok(outcome)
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
        send_with_deadlines(
            builder,
            deadlines.first_byte,
            overall,
            &ctx.req_cancel,
            &ctx.rt_cancel,
            &req.credential,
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

/// Strips userinfo, query parameters, and fragments from a URL before using it
/// as a provider label in discovered [`ModelConfig`] rows.
pub(crate) fn sanitize_origin_label(raw: &str) -> String {
    let trimmed = raw.trim();
    let cleaned = if let Ok(mut parsed) = reqwest::Url::parse(trimmed) {
        let _ = parsed.set_username("");
        let _ = parsed.set_password(None);
        parsed.set_query(None);
        parsed.set_fragment(None);
        let origin = parsed.origin().ascii_serialization();
        let path = parsed.path().trim_end_matches('/');
        if path.is_empty() {
            origin
        } else {
            format!("{origin}{path}")
        }
    } else {
        let without_qf = trimmed
            .split_once(['?', '#'])
            .map_or(trimmed, |(prefix, _)| prefix);
        if let Some((scheme, rest)) = without_qf.split_once("://") {
            let authority_end = rest.find('/').unwrap_or(rest.len());
            let (authority, path) = rest.split_at(authority_end);
            let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
            format!("{scheme}://{host}{}", path.trim_end_matches('/'))
        } else {
            without_qf.trim_end_matches('/').to_owned()
        }
    };
    crate::secrets::redact_secrets(&cleaned)
}

#[cfg(test)]
#[path = "tests.rs"]
mod precedence_tests;
