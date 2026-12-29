//! Streaming gateway execution loop with retries, `Retry-After`, stall
//! detection, cancellation, and strict pre-delta fallback.

use super::events::{
    BLOCKING_MAX_SSE_LINE_BYTES, LineReadError, STREAM_POLL_SLICE, completed_tool_calls_to_json,
    spawn_line_reader,
};
use super::{
    GatewayExecutionConfig, GatewayStreamResult, ProviderFallbackTarget, build_gateway_client,
};
use crate::agent::{sleep_with_cancel, try_apply_auth};
use crate::gateway::accumulate::EventAccumulator;
use crate::gateway::decoder::{StreamDecoder, ToolExecutionEligibility};
use crate::gateway::limits::{DecodeError, DecoderLimits};
use crate::gateway::router::{
    RouteDecision, classify_http_failure, decide_after_failure, parse_retry_after,
};
use crate::gateway::sse::BoundedSseDecoder;
use crate::gateway::{
    CompileOptions, FinishReason, NormalizedStreamEvent, NormalizedUsage, ProviderAdapter,
    ProviderTarget,
};
use crate::secrets::scrub_text_with_registry;

fn read_bounded_error_body(mut resp: reqwest::blocking::Response, cap: usize) -> String {
    use std::io::Read as _;
    let mut buf = Vec::with_capacity(cap.min(4096));
    if resp
        .by_ref()
        .take((cap as u64).saturating_add(1))
        .read_to_end(&mut buf)
        .is_err()
    {
        return "[error body omitted: read failed]".to_owned();
    }
    if buf.len() > cap {
        return format!("[error body omitted: exceeded {cap} byte limit]");
    }
    String::from_utf8_lossy(&buf).into_owned()
}
use openagent_protocol::messages::{ApiKind, CanonicalMessage};
use openagent_protocol::{AuthHeaderMode, EffortLevel, FallbackReason};
use serde_json::Value;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant};

fn scrub_with_key(text: &str, api_key: Option<&str>) -> String {
    match api_key.filter(|k| !k.is_empty()) {
        Some(k) => scrub_text_with_registry(text, &[k.to_owned()]),
        None => scrub_text_with_registry(text, &[]),
    }
}

const BLOCKING_MAX_SSE_FRAME_BYTES: usize = 4 * 1024 * 1024;
const BLOCKING_MAX_SSE_DATA_LINES: usize = 4_096;
const BLOCKING_MAX_ERROR_BODY_BYTES: usize = 64 * 1024;

static NEXT_SYNTHETIC_ID_SEED: AtomicU64 = AtomicU64::new(1);

fn push_fallback_notice(
    notices: &mut Vec<String>,
    candidate: &ProviderTarget,
    verb: &str,
    reason: FallbackReason,
    next: &ProviderTarget,
) {
    notices.push(format!(
        "Fallback: {} ({}) {verb} ({}) -> switching to {} ({}).",
        candidate.provider_id,
        candidate.model_id,
        reason.label(),
        next.provider_id,
        next.model_id
    ));
}

fn empty_stream_result(
    candidate: &ProviderFallbackTarget,
    served_connection_id: Option<&str>,
    attempt: u32,
    omitted_blocks: Vec<openagent_protocol::messages::OmittedBlock>,
    fallback_notices: Vec<String>,
    cancelled: bool,
) -> GatewayStreamResult {
    GatewayStreamResult {
        served_by: candidate.target.clone(),
        served_connection_id: crate::gateway::target::normalize_connection_id(served_connection_id),
        served_pricing: candidate.pricing,
        accepted_attempt: attempt,
        text: String::new(),
        reasoning: String::new(),
        refusal: None,
        output_blocks: Vec::new(),
        opaque_blocks: Vec::new(),
        tool_calls: Vec::new(),
        execution_eligibility: ToolExecutionEligibility::Blocked(
            crate::gateway::decoder::ToolBlockReason::Cancelled,
        ),
        usage: NormalizedUsage::default(),
        response_id: None,
        finish_reason: FinishReason::Stop,
        omitted_blocks,
        fallback_notices,
        cancelled,
    }
}

/// Dispatches a streaming request through the resolved fallback chain using
/// per-attempt stateful [`StreamDecoder`] + bounded [`EventAccumulator`] (R1).
///
/// Retries and fallbacks happen strictly before any content, reasoning, refusal,
/// or tool delta has been emitted.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub fn execute_gateway_stream<F>(
    primary: ProviderFallbackTarget,
    fallbacks: &[ProviderFallbackTarget],
    stored_messages: &[CanonicalMessage],
    system_prompt: &str,
    tools: &[Value],
    gw_cfg: &GatewayExecutionConfig,
    max_retries: u32,
    reasoning_effort: Option<EffortLevel>,
    cancel: &AtomicBool,
    mut on_delta: F,
) -> Result<GatewayStreamResult, String>
where
    F: FnMut(&NormalizedStreamEvent),
{
    let client = build_gateway_client(gw_cfg.timeout_ms)?;
    let stall_limit = Duration::from_secs(gw_cfg.stream_stall_timeout_secs.max(1));
    let mut chain = Vec::with_capacity(1 + fallbacks.len());
    chain.push(primary);
    chain.extend(fallbacks.iter().cloned());

    let mut fallback_notices = Vec::new();
    let mut last_err = String::new();

    for (target_idx, candidate) in chain.iter().enumerate() {
        let has_next = target_idx + 1 < chain.len();
        let adapter = ProviderAdapter::for_api_kind(candidate.target.api_kind);
        if !candidate.target.capabilities.streaming {
            let msg = format!(
                "Provider `{}` model `{}` does not support streaming",
                candidate.target.provider_id.as_str(),
                candidate.target.model_id
            );
            if has_next {
                push_fallback_notice(
                    &mut fallback_notices,
                    &candidate.target,
                    "skipped",
                    FallbackReason::ModelUnavailable,
                    &chain[target_idx + 1].target,
                );
                continue;
            }
            return Err(msg);
        }

        let continuation = gw_cfg.continuation.as_ref().filter(|c| {
            c.provider_id == candidate.target.provider_id && c.api_kind == candidate.target.api_kind
        });
        let effective_conn_id = candidate
            .connection_id
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(str::to_owned)
            .or_else(|| {
                if target_idx == 0 {
                    gw_cfg
                        .connection_id
                        .as_deref()
                        .filter(|s| !s.trim().is_empty())
                        .map(str::to_owned)
                } else {
                    None
                }
            });
        let reasoning_mode =
            reasoning_effort.map(|effort| crate::gateway::ReasoningMode::Enabled {
                effort: Some(effort),
                budget_tokens: None,
            });
        let compile_opts = CompileOptions {
            system_prompt: system_prompt.to_owned(),
            tools: tools.to_vec(),
            stream: true,
            reasoning_mode,
            stream_reasoning: gw_cfg.stream_reasoning,
            enable_parallel_tool_calls: gw_cfg.enable_parallel_tool_calls,
            generation: gw_cfg.generation.clone(),
            reasoning_effort,
            stateless_responses: candidate.target.api_kind == ApiKind::OpenAiResponses
                && continuation.is_none(),
            connection_id: effective_conn_id,
            continuation: continuation.cloned(),
            ..Default::default()
        };
        let mut compiled = adapter.compile(&candidate.target, stored_messages, &compile_opts)?;
        let mut stream_options_stripped = false;

        if candidate.api_key.is_none()
            && candidate.target.auth_mode != AuthHeaderMode::None
            && has_next
        {
            push_fallback_notice(
                &mut fallback_notices,
                &candidate.target,
                "skipped",
                FallbackReason::AuthOrMissingKey,
                &chain[target_idx + 1].target,
            );
            continue;
        }

        let mut attempt = 0u32;
        while attempt <= max_retries {
            if cancel.load(Ordering::Relaxed) {
                return Ok(empty_stream_result(
                    candidate,
                    compiled.connection_id.as_deref(),
                    attempt,
                    compiled.omitted_blocks.clone(),
                    fallback_notices,
                    true,
                ));
            }

            let mut req = try_apply_auth(
                client.post(&compiled.url).json(&compiled.body),
                candidate.api_key.as_deref(),
                candidate.target.auth_mode,
                &candidate.target.base_url,
            )
            .map_err(|err| err.to_string())?;
            for (k, v) in &compiled.headers {
                req = req.header(k, v);
            }

            match req.send() {
                Ok(resp) if resp.status().is_success() => {
                    let mut sse = BoundedSseDecoder::new(
                        BLOCKING_MAX_SSE_LINE_BYTES,
                        BLOCKING_MAX_SSE_FRAME_BYTES,
                        BLOCKING_MAX_SSE_DATA_LINES,
                    );
                    let id_seed = NEXT_SYNTHETIC_ID_SEED.fetch_add(1, Ordering::Relaxed);
                    let limits = DecoderLimits::default();
                    let mut stream_decoder =
                        StreamDecoder::new(&candidate.target, limits.clone(), id_seed)
                            .with_tool_aliases(std::sync::Arc::clone(&compiled.aliases))
                            .with_provenance(compiled.connection_id.clone());
                    let mut acc = EventAccumulator::new(limits);
                    let mut emitted_any = false;
                    let mut inline_err: Option<(String, bool)> = None;
                    let mut decode_err: Option<DecodeError> = None;
                    let mut stream_read_err: Option<String> = None;
                    let mut stream_stalled = false;
                    let mut cancelled = false;

                    let (line_rx, reader_stop) = spawn_line_reader(resp);
                    let mut last_chunk = Instant::now();

                    let mut handle_events = |events: Vec<NormalizedStreamEvent>,
                                             acc: &mut EventAccumulator,
                                             emitted_any: &mut bool,
                                             inline_err: &mut Option<(String, bool)>,
                                             decode_err: &mut Option<DecodeError>|
                     -> Result<(), ()> {
                        for ev in events {
                            if let NormalizedStreamEvent::InlineError {
                                message,
                                retryable_hint,
                                ..
                            } = &ev
                            {
                                *inline_err = Some((message.clone(), *retryable_hint));
                                let _ = acc.push(ev);
                                return Err(());
                            }
                            if let Err(err) = acc.push(ev.clone()) {
                                *decode_err = Some(err);
                                return Err(());
                            }
                            if matches!(
                                ev,
                                NormalizedStreamEvent::TextDelta(_)
                                    | NormalizedStreamEvent::ReasoningDelta(_)
                                    | NormalizedStreamEvent::RefusalDelta(_)
                                    | NormalizedStreamEvent::TextSignature { .. }
                                    | NormalizedStreamEvent::OpaqueBlockComplete(_)
                                    | NormalizedStreamEvent::ToolCallDelta { .. }
                                    | NormalizedStreamEvent::ToolCallComplete { .. }
                            ) {
                                *emitted_any = true;
                            }
                            on_delta(&ev);
                        }
                        Ok(())
                    };

                    loop {
                        if cancel.load(Ordering::Relaxed) {
                            cancelled = true;
                            acc.mark_cancelled();
                            reader_stop.store(true, Ordering::Relaxed);
                            break;
                        }
                        match line_rx.recv_timeout(STREAM_POLL_SLICE) {
                            Ok(Ok(line)) => {
                                last_chunk = Instant::now();
                                let mut stop_loop = false;
                                let frames = match sse.push_chunk(&line) {
                                    Ok(f) => f,
                                    Err(err) => {
                                        decode_err = Some(DecodeError::Protocol(err));
                                        reader_stop.store(true, Ordering::Relaxed);
                                        break;
                                    }
                                };
                                for frame in frames {
                                    if cancel.load(Ordering::Relaxed) {
                                        cancelled = true;
                                        acc.mark_cancelled();
                                        stop_loop = true;
                                        break;
                                    }
                                    match stream_decoder
                                        .push_frame(frame.event.as_deref(), &frame.data)
                                    {
                                        Ok(events) => {
                                            if handle_events(
                                                events,
                                                &mut acc,
                                                &mut emitted_any,
                                                &mut inline_err,
                                                &mut decode_err,
                                            )
                                            .is_err()
                                            {
                                                stop_loop = true;
                                                break;
                                            }
                                        }
                                        Err(err) => {
                                            decode_err = Some(err);
                                            stop_loop = true;
                                            break;
                                        }
                                    }
                                }
                                if stop_loop {
                                    reader_stop.store(true, Ordering::Relaxed);
                                    break;
                                }
                            }
                            Ok(Err(LineReadError::Oversized)) => {
                                decode_err = Some(DecodeError::Protocol(format!(
                                    "SSE line exceeded limit of {BLOCKING_MAX_SSE_LINE_BYTES} bytes"
                                )));
                                reader_stop.store(true, Ordering::Relaxed);
                                break;
                            }
                            Ok(Err(LineReadError::Io(err))) => {
                                stream_read_err = Some(scrub_with_key(
                                    &format!("Stream read error: {err}"),
                                    candidate.api_key.as_deref(),
                                ));
                                break;
                            }
                            Err(RecvTimeoutError::Timeout) => {
                                if last_chunk.elapsed() >= stall_limit {
                                    stream_stalled = true;
                                    reader_stop.store(true, Ordering::Relaxed);
                                    break;
                                }
                            }
                            Err(RecvTimeoutError::Disconnected) => {
                                let mut stop_eof = false;
                                let frames = match sse.finish() {
                                    Ok(f) => f,
                                    Err(err) => {
                                        decode_err = Some(DecodeError::Protocol(err));
                                        break;
                                    }
                                };
                                for frame in frames {
                                    if cancel.load(Ordering::Relaxed) {
                                        cancelled = true;
                                        acc.mark_cancelled();
                                        stop_eof = true;
                                        break;
                                    }
                                    match stream_decoder
                                        .push_frame(frame.event.as_deref(), &frame.data)
                                    {
                                        Ok(events) => {
                                            if handle_events(
                                                events,
                                                &mut acc,
                                                &mut emitted_any,
                                                &mut inline_err,
                                                &mut decode_err,
                                            )
                                            .is_err()
                                            {
                                                stop_eof = true;
                                                break;
                                            }
                                        }
                                        Err(err) => {
                                            decode_err = Some(err);
                                            stop_eof = true;
                                            break;
                                        }
                                    }
                                }
                                if !stop_eof && cancel.load(Ordering::Relaxed) {
                                    cancelled = true;
                                    acc.mark_cancelled();
                                    stop_eof = true;
                                }
                                if !stop_eof {
                                    match stream_decoder.finish_stream() {
                                        Ok(events) => {
                                            let _ = handle_events(
                                                events,
                                                &mut acc,
                                                &mut emitted_any,
                                                &mut inline_err,
                                                &mut decode_err,
                                            );
                                        }
                                        Err(err) => {
                                            decode_err = Some(err);
                                        }
                                    }
                                }
                                break;
                            }
                        }
                    }

                    reader_stop.store(true, Ordering::Relaxed);
                    if cancelled || cancel.load(Ordering::Relaxed) {
                        return Ok(empty_stream_result(
                            candidate,
                            compiled.connection_id.as_deref(),
                            attempt,
                            compiled.omitted_blocks.clone(),
                            fallback_notices,
                            true,
                        ));
                    }

                    let failure = if stream_stalled {
                        let stall_secs = gw_cfg.stream_stall_timeout_secs.max(1);
                        if emitted_any {
                            return Err(format!(
                                "Provider stream stalled after partial output (no SSE data for {stall_secs}s); automatic replay suppressed."
                            ));
                        }
                        Some((
                            format!(
                                "Provider stream stalled: no SSE data received for {stall_secs}s."
                            ),
                            FallbackReason::Timeout,
                            true,
                        ))
                    } else if let Some(read_err) = stream_read_err {
                        if emitted_any {
                            return Err(format!(
                                "{read_err} (stream interrupted after partial output; automatic replay suppressed)"
                            ));
                        }
                        Some((read_err, FallbackReason::ConnectError, true))
                    } else if let Some((err_msg, retryable_hint)) = inline_err {
                        let redacted = scrub_with_key(&err_msg, candidate.api_key.as_deref());
                        if emitted_any {
                            return Err(redacted);
                        }
                        Some((redacted, FallbackReason::ServerError, retryable_hint))
                    } else if let Some(err) = decode_err {
                        let redacted =
                            scrub_with_key(&err.to_string(), candidate.api_key.as_deref());
                        if emitted_any {
                            return Err(redacted);
                        }
                        let is_stream = matches!(err, DecodeError::Stream(_));
                        Some((redacted, FallbackReason::ServerError, is_stream))
                    } else {
                        None
                    };

                    if let Some((err_msg, reason, retryable)) = failure {
                        last_err = err_msg;
                        match decide_after_failure(
                            false,
                            attempt,
                            max_retries,
                            reason,
                            retryable,
                            None,
                            has_next,
                        ) {
                            RouteDecision::RetrySame { delay } => {
                                if sleep_with_cancel(delay, cancel) {
                                    return Ok(empty_stream_result(
                                        candidate,
                                        compiled.connection_id.as_deref(),
                                        attempt,
                                        compiled.omitted_blocks.clone(),
                                        fallback_notices,
                                        true,
                                    ));
                                }
                                attempt += 1;
                                continue;
                            }
                            RouteDecision::Fallback(r) => {
                                push_fallback_notice(
                                    &mut fallback_notices,
                                    &candidate.target,
                                    "failed",
                                    r,
                                    &chain[target_idx + 1].target,
                                );
                                break;
                            }
                            RouteDecision::HardStop => return Err(last_err),
                        }
                    }

                    let completed = acc.finalize(true);
                    return Ok(GatewayStreamResult {
                        served_by: candidate.target.clone(),
                        served_connection_id: crate::gateway::target::normalize_connection_id(
                            compiled.connection_id.as_deref(),
                        ),
                        served_pricing: candidate.pricing,
                        accepted_attempt: attempt,
                        text: completed.text,
                        reasoning: completed.reasoning,
                        refusal: completed.refusal,
                        output_blocks: completed.blocks,
                        opaque_blocks: completed.opaque_blocks,
                        tool_calls: completed_tool_calls_to_json(completed.tool_calls),
                        execution_eligibility: completed.execution_eligibility,
                        usage: completed.usage,
                        response_id: completed.response_id,
                        finish_reason: completed.finish_reason,
                        omitted_blocks: compiled.omitted_blocks.clone(),
                        fallback_notices,
                        cancelled: false,
                    });
                }
                Ok(resp) => {
                    let status = resp.status().as_u16();
                    let retry_after =
                        crate::gateway::client::error::extract_retry_after_raw(resp.headers())
                            .as_deref()
                            .and_then(|raw| parse_retry_after(Some(raw)));
                    let raw = read_bounded_error_body(resp, BLOCKING_MAX_ERROR_BODY_BYTES);
                    if !stream_options_stripped
                        && candidate.target.api_kind == ApiKind::OpenAiChatCompletions
                        && crate::agent::is_stream_options_error(status, &raw)
                        && let Some(obj) = compiled.body.as_object_mut()
                        && obj.remove("stream_options").is_some()
                    {
                        stream_options_stripped = true;
                        continue;
                    }
                    let scrubbed_raw = scrub_with_key(&raw, candidate.api_key.as_deref());
                    let excerpt: String = scrubbed_raw.chars().take(400).collect();
                    last_err = format!("Provider error HTTP {status}: {excerpt}");
                    let (reason, retryable) = classify_http_failure(status)
                        .unwrap_or((FallbackReason::ServerError, false));
                    match decide_after_failure(
                        false,
                        attempt,
                        max_retries,
                        reason,
                        retryable,
                        retry_after,
                        has_next,
                    ) {
                        RouteDecision::RetrySame { delay } => {
                            if sleep_with_cancel(delay, cancel) {
                                return Ok(empty_stream_result(
                                    candidate,
                                    compiled.connection_id.as_deref(),
                                    attempt,
                                    compiled.omitted_blocks.clone(),
                                    fallback_notices,
                                    true,
                                ));
                            }
                            attempt += 1;
                        }
                        RouteDecision::Fallback(r) => {
                            push_fallback_notice(
                                &mut fallback_notices,
                                &candidate.target,
                                "failed",
                                r,
                                &chain[target_idx + 1].target,
                            );
                            break;
                        }
                        RouteDecision::HardStop => return Err(last_err),
                    }
                }
                Err(err) => {
                    last_err = scrub_with_key(
                        &format!("Request failed: {err}"),
                        candidate.api_key.as_deref(),
                    );
                    let reason = if err.is_timeout() {
                        FallbackReason::Timeout
                    } else {
                        FallbackReason::ConnectError
                    };
                    match decide_after_failure(
                        false,
                        attempt,
                        max_retries,
                        reason,
                        err.is_connect() || err.is_timeout(),
                        None,
                        has_next,
                    ) {
                        RouteDecision::RetrySame { delay } => {
                            if sleep_with_cancel(delay, cancel) {
                                return Ok(empty_stream_result(
                                    candidate,
                                    compiled.connection_id.as_deref(),
                                    attempt,
                                    compiled.omitted_blocks.clone(),
                                    fallback_notices,
                                    true,
                                ));
                            }
                            attempt += 1;
                        }
                        RouteDecision::Fallback(r) => {
                            push_fallback_notice(
                                &mut fallback_notices,
                                &candidate.target,
                                "failed",
                                r,
                                &chain[target_idx + 1].target,
                            );
                            break;
                        }
                        RouteDecision::HardStop => return Err(last_err),
                    }
                }
            }
        }
    }

    Err(if last_err.is_empty() {
        "All configured provider targets failed.".to_owned()
    } else {
        last_err
    })
}
