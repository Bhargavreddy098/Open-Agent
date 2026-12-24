//! Provider-agnostic HTTP/SSE transport, canonical message conversion,
//! retry/fallback execution, and micro-dollar billing helpers.

use crate::agent::{apply_auth, sleep_with_cancel};
use crate::billing::{self, CostBasis};
use crate::gateway::router::{
    RouteDecision, classify_http_failure, decide_after_failure, parse_retry_after,
};
use crate::gateway::sse::SseDecoder;
use crate::gateway::{
    CompileOptions, FinishReason, NormalizedStreamEvent, NormalizedUsage, ProviderAdapter,
    ProviderTarget,
};
use crate::secrets::redact_secrets;
use openagent_protocol::messages::{
    ApiKind, CanonicalMessage, CanonicalRole, ContentBlock, ContinuationState, OmittedBlock,
    OpaqueBlock, TextBlock, ToolCallBlock, ToolResultBlock,
};
use openagent_protocol::{
    AuthHeaderMode, EffortLevel, FallbackReason, FreehandConfig, GenerationParams, MessageId,
    ModelCapabilities, ModelPricingMeta, ProviderId, ToolCallId,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const STREAM_POLL_SLICE: Duration = Duration::from_millis(50);
const DEFAULT_STALL_TIMEOUT_SECS: u64 = 180;

/// Resolved fallback target including its credential (redacted in `Debug`).
#[derive(Clone)]
pub struct ProviderFallbackTarget {
    /// Target metadata (ID, API kind, base URL, auth mode, model, capabilities).
    pub target: ProviderTarget,
    /// Optional resolved API key for this target.
    pub api_key: Option<String>,
    /// Optional micro-dollar per-model pricing.
    pub pricing: Option<ModelPricingMeta>,
}

impl std::fmt::Debug for ProviderFallbackTarget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProviderFallbackTarget")
            .field("target", &self.target)
            .field("api_key", &self.api_key.as_ref().map(|_| "[REDACTED]"))
            .field("pricing", &self.pricing)
            .finish()
    }
}

/// Gateway execution options threaded from `AppSettings` into `FreehandTurnConfig`.
#[derive(Clone, Debug)]
pub struct GatewayExecutionConfig {
    /// Stable owning provider identifier recorded in `billed_usage`.
    pub provider_id: ProviderId,
    /// Wire API family used for encoding and decoding.
    pub api_kind: ApiKind,
    /// Optional preset label (e.g. `Bifrost Local`).
    pub provider_preset: Option<String>,
    /// Discovered or conservative capabilities for the primary model.
    pub capabilities: ModelCapabilities,
    /// Optional per-model micro-dollar pricing (`None` = unpriced unless user set global rates).
    pub pricing: Option<ModelPricingMeta>,
    /// Connect timeout in milliseconds (streaming liveness is enforced by
    /// `stream_stall_timeout_secs`, never by a total request timeout).
    pub timeout_ms: u64,
    /// Maximum idle gap (in seconds) between SSE chunks before aborting a stalled stream.
    pub stream_stall_timeout_secs: u64,
    /// Whether to request/forward reasoning blocks when supported.
    pub stream_reasoning: bool,
    /// Whether to pass `parallel_tool_calls` when supported.
    pub enable_parallel_tool_calls: bool,
    /// Validated default generation parameters gated by model capabilities.
    pub generation: GenerationParams,
    /// Ordered, deduplicated fallback targets tried on pre-delta failure only.
    pub fallback_targets: Vec<ProviderFallbackTarget>,
    /// Optional persisted continuation state bound to `(provider_id, api_kind)`.
    pub continuation: Option<ContinuationState>,
}

impl Default for GatewayExecutionConfig {
    fn default() -> Self {
        Self {
            provider_id: ProviderId::new(""),
            api_kind: ApiKind::OpenAiChatCompletions,
            provider_preset: None,
            capabilities: ModelCapabilities::default(),
            pricing: None,
            timeout_ms: 120_000,
            stream_stall_timeout_secs: DEFAULT_STALL_TIMEOUT_SECS,
            stream_reasoning: true,
            enable_parallel_tool_calls: true,
            generation: GenerationParams::default(),
            fallback_targets: Vec::new(),
            continuation: None,
        }
    }
}

/// Result of one completed provider turn executed through [`execute_gateway_stream`].
#[derive(Clone, Debug)]
pub struct GatewayStreamResult {
    /// Provider target that actually served the response (may be a fallback).
    pub served_by: ProviderTarget,
    /// Pricing metadata for the target that served the response.
    pub served_pricing: Option<ModelPricingMeta>,
    /// Attempt index on the winning target (0-based).
    pub accepted_attempt: u32,
    /// Accumulated assistant text output.
    pub text: String,
    /// Accumulated plain reasoning text output.
    pub reasoning: String,
    /// Verbatim opaque provider blocks emitted during the turn.
    pub opaque_blocks: Vec<OpaqueBlock>,
    /// Assembled tool calls in index order.
    pub tool_calls: Vec<Value>,
    /// Normalized usage accounting merged across frames.
    pub usage: NormalizedUsage,
    /// Updated continuation response ID, when emitted (e.g. `OpenAI` Responses).
    pub response_id: Option<String>,
    /// Terminal finish reason.
    pub finish_reason: FinishReason,
    /// Opaque blocks omitted when switching providers.
    pub omitted_blocks: Vec<OmittedBlock>,
    /// Notices emitted if pre-delta fallback occurred.
    pub fallback_notices: Vec<String>,
    /// Whether the turn stopped due to user cancellation.
    pub cancelled: bool,
}

/// Converts OpenAI-shaped transcript v2 JSON messages into [`CanonicalMessage`] values.
///
/// Strips `system`/`developer` roles (enforcing the untrusted transcript boundary)
/// and preserves tool call IDs, arguments, and tool results losslessly.
pub fn openai_messages_to_canonical(messages: &[Value]) -> Vec<CanonicalMessage> {
    let mut out = Vec::with_capacity(messages.len());
    for (idx, msg) in messages.iter().enumerate() {
        let role_str = msg.get("role").and_then(Value::as_str).unwrap_or("");
        let id = MessageId::new(format!("t-{idx}"));
        match role_str {
            "user" => {
                let mut blocks = Vec::new();
                if let Some(text) = msg.get("content").and_then(Value::as_str) {
                    blocks.push(ContentBlock::Text(TextBlock::new(text)));
                } else if let Some(arr) = msg.get("content").and_then(Value::as_array) {
                    for part in arr {
                        if let Some(t) = part.get("text").and_then(Value::as_str) {
                            blocks.push(ContentBlock::Text(TextBlock::new(t)));
                        }
                    }
                }
                if !blocks.is_empty() {
                    out.push(CanonicalMessage {
                        id,
                        role: CanonicalRole::User,
                        blocks,
                        extra: BTreeMap::new(),
                    });
                }
            }
            "assistant" => {
                let mut blocks = Vec::new();
                if let Some(raw_opaque) = msg.get("opaque_blocks").and_then(Value::as_array) {
                    for ob_val in raw_opaque {
                        if let Ok(ob) = serde_json::from_value::<OpaqueBlock>(ob_val.clone()) {
                            blocks.push(ContentBlock::Opaque(ob));
                        }
                    }
                }
                if let Some(text) = msg.get("content").and_then(Value::as_str)
                    && !text.is_empty()
                {
                    blocks.push(ContentBlock::Text(TextBlock::new(text)));
                }
                if let Some(tcs) = msg.get("tool_calls").and_then(Value::as_array) {
                    for tc in tcs {
                        let tc_id = tc
                            .get("id")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_owned();
                        let name = tc
                            .pointer("/function/name")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_owned();
                        let args = tc.pointer("/function/arguments").map_or_else(
                            || json!({}),
                            |v| {
                                if let Some(s) = v.as_str() {
                                    serde_json::from_str(s).unwrap_or_else(|_| json!({}))
                                } else {
                                    v.clone()
                                }
                            },
                        );
                        if !tc_id.is_empty() && !name.is_empty() {
                            blocks.push(ContentBlock::ToolCall(ToolCallBlock {
                                id: ToolCallId::new(tc_id),
                                name,
                                arguments: args,
                                cache_control: None,
                                extra: BTreeMap::new(),
                            }));
                        }
                    }
                }
                if !blocks.is_empty() {
                    out.push(CanonicalMessage {
                        id,
                        role: CanonicalRole::Assistant,
                        blocks,
                        extra: BTreeMap::new(),
                    });
                }
            }
            "tool" => {
                let tc_id = msg
                    .get("tool_call_id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                let content = msg
                    .get("content")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                if !tc_id.is_empty() {
                    out.push(CanonicalMessage {
                        id,
                        role: CanonicalRole::Tool,
                        blocks: vec![ContentBlock::ToolResult(ToolResultBlock {
                            tool_call_id: ToolCallId::new(tc_id),
                            content,
                            is_error: msg
                                .get("is_error")
                                .and_then(Value::as_bool)
                                .unwrap_or(false),
                            cache_control: None,
                            extra: BTreeMap::new(),
                        })],
                        extra: BTreeMap::new(),
                    });
                }
            }
            // System/developer roles in stored transcripts are dropped per Phase 1/5 contract.
            _ => {}
        }
    }
    out
}

/// Computes integer micro-dollar request cost and explicit [`CostBasis`].
///
/// Prefers discovered/override per-model pricing (`ModelPricingMeta`), then
/// user-configured global `FreehandConfig` rates, otherwise returns explicit
/// `CostBasis::MissingPricingExplicitZero` instead of silently hiding missing rates.
pub fn compute_cost_micros(
    usage: &NormalizedUsage,
    model_pricing: Option<ModelPricingMeta>,
    freehand: &FreehandConfig,
) -> (i64, CostBasis) {
    let prompt = i64::try_from(usage.input_tokens).unwrap_or(i64::MAX);
    let completion = i64::try_from(usage.output_tokens).unwrap_or(i64::MAX);
    if let Some(meta) = model_pricing
        && meta.is_valid()
    {
        let pricing = billing::ModelPricing::new(
            meta.input_usd_micros_per_million,
            meta.output_usd_micros_per_million,
        );
        if let Ok(priced) = billing::priced_cost(Some(&pricing), prompt, completion) {
            return (priced.cost_usd_micros, priced.basis);
        }
    }
    let has_global = freehand.input_usd_per_mtok > 0.0 || freehand.output_usd_per_mtok > 0.0;
    if has_global {
        #[allow(clippy::cast_possible_truncation)]
        let in_micros = (freehand.input_usd_per_mtok * 1_000_000.0).round() as i64;
        #[allow(clippy::cast_possible_truncation)]
        let out_micros = (freehand.output_usd_per_mtok * 1_000_000.0).round() as i64;
        let pricing = billing::ModelPricing::new(in_micros.max(0), out_micros.max(0));
        if let Ok(priced) = billing::priced_cost(Some(&pricing), prompt, completion) {
            return (priced.cost_usd_micros, priced.basis);
        }
    }
    (0, CostBasis::MissingPricingExplicitZero)
}

/// Builds a streaming HTTP client using only a connect timeout.
///
/// Total request timeouts are deliberately omitted so long-running SSE streams
/// keep flowing as long as chunks arrive; liveness is enforced by the reader
/// stall watchdog in [`execute_gateway_stream`].
pub fn build_gateway_client(timeout_ms: u64) -> Result<reqwest::blocking::Client, String> {
    let connect_timeout = Duration::from_millis(timeout_ms.clamp(5_000, 30_000));
    reqwest::blocking::Client::builder()
        .connect_timeout(connect_timeout)
        .build()
        .map_err(|e| format!("Failed to initialize gateway HTTP client: {e}"))
}

/// Executes a streaming provider request across `primary` + `fallbacks`,
/// honoring retries, `Retry-After`, capability gating, UTF-8-safe SSE line
/// decoding, stall detection, cancellation, and strict pre-delta fallback
/// (never retrying or falling back once any output delta was emitted).
#[allow(clippy::too_many_arguments)]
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
    let mut chain: Vec<ProviderFallbackTarget> = Vec::with_capacity(1 + fallbacks.len());
    chain.push(primary);
    chain.extend(fallbacks.iter().cloned());

    let mut fallback_notices = Vec::new();
    let mut last_err = String::new();

    for (target_idx, candidate) in chain.iter().enumerate() {
        let has_next = target_idx + 1 < chain.len();
        let adapter = ProviderAdapter::for_api_kind(candidate.target.api_kind);
        let continuation = gw_cfg.continuation.as_ref().filter(|c| {
            c.provider_id == candidate.target.provider_id && c.api_kind == candidate.target.api_kind
        });
        let compile_opts = CompileOptions {
            system_prompt: system_prompt.to_owned(),
            tools: tools.to_vec(),
            stream: true,
            stream_reasoning: gw_cfg.stream_reasoning,
            enable_parallel_tool_calls: gw_cfg.enable_parallel_tool_calls,
            generation: gw_cfg.generation.clone(),
            reasoning_effort,
            continuation: continuation.cloned(),
        };
        let mut compiled = adapter.compile(&candidate.target, stored_messages, &compile_opts)?;
        let mut stream_options_stripped = false;

        if candidate.api_key.is_none()
            && candidate.target.auth_mode != AuthHeaderMode::None
            && has_next
        {
            let next_t = &chain[target_idx + 1].target;
            fallback_notices.push(format!(
                "Fallback: {} ({}) skipped ({}) -> switching to {} ({}).",
                candidate.target.provider_id,
                candidate.target.model_id,
                FallbackReason::AuthOrMissingKey.label(),
                next_t.provider_id,
                next_t.model_id
            ));
            continue;
        }

        let mut attempt = 0u32;
        while attempt <= max_retries {
            if cancel.load(Ordering::Relaxed) {
                return Ok(GatewayStreamResult {
                    served_by: candidate.target.clone(),
                    served_pricing: candidate.pricing,
                    accepted_attempt: attempt,
                    text: String::new(),
                    reasoning: String::new(),
                    opaque_blocks: Vec::new(),
                    tool_calls: Vec::new(),
                    usage: NormalizedUsage::default(),
                    response_id: None,
                    finish_reason: FinishReason::Stop,
                    omitted_blocks: compiled.omitted_blocks.clone(),
                    fallback_notices,
                    cancelled: true,
                });
            }

            let mut req = apply_auth(
                client.post(&compiled.url).json(&compiled.body),
                candidate.api_key.as_deref(),
                candidate.target.auth_mode,
                &candidate.target.base_url,
            );
            for (k, v) in &compiled.headers {
                req = req.header(k, v);
            }

            match req.send() {
                Ok(resp) if resp.status().is_success() => {
                    let mut decoder = SseDecoder::new();
                    let mut emitted_any = false;
                    let mut result = GatewayStreamResult {
                        served_by: candidate.target.clone(),
                        served_pricing: candidate.pricing,
                        accepted_attempt: attempt,
                        text: String::new(),
                        reasoning: String::new(),
                        opaque_blocks: Vec::new(),
                        tool_calls: Vec::new(),
                        usage: NormalizedUsage::default(),
                        response_id: None,
                        finish_reason: FinishReason::Stop,
                        omitted_blocks: compiled.omitted_blocks.clone(),
                        fallback_notices: fallback_notices.clone(),
                        cancelled: false,
                    };
                    let mut tc_acc: BTreeMap<usize, (String, String, String)> = BTreeMap::new();
                    let mut inline_err: Option<String> = None;
                    let mut stream_read_err: Option<String> = None;
                    let mut stream_stalled = false;

                    // Read SSE lines on a dedicated worker thread so multi-byte UTF-8
                    // characters are never split across buffer boundaries and the loop
                    // stays responsive to cancel signals and stall timeouts.
                    let (line_tx, line_rx) = std::sync::mpsc::channel::<Result<String, String>>();
                    let reader_stop = Arc::new(AtomicBool::new(false));
                    let reader_stop_bg = Arc::clone(&reader_stop);
                    std::thread::spawn(move || {
                        let mut reader = BufReader::new(resp);
                        let mut line = String::new();
                        loop {
                            if reader_stop_bg.load(Ordering::Relaxed) {
                                break;
                            }
                            line.clear();
                            match reader.read_line(&mut line) {
                                Ok(0) => break,
                                Ok(_) => {
                                    if line_tx.send(Ok(line.clone())).is_err() {
                                        break;
                                    }
                                }
                                Err(err) => {
                                    let _ = line_tx.send(Err(err.to_string()));
                                    break;
                                }
                            }
                        }
                    });
                    let mut last_chunk = Instant::now();

                    loop {
                        if cancel.load(Ordering::Relaxed) {
                            result.cancelled = true;
                            reader_stop.store(true, Ordering::Relaxed);
                            break;
                        }
                        match line_rx.recv_timeout(STREAM_POLL_SLICE) {
                            Ok(Ok(line)) => {
                                last_chunk = Instant::now();
                                for frame in decoder.push_chunk(&line) {
                                    process_events(
                                        adapter.decode_sse_frame(
                                            &candidate.target,
                                            frame.event.as_deref(),
                                            &frame.data,
                                        ),
                                        &mut result,
                                        &mut tc_acc,
                                        &mut emitted_any,
                                        &mut inline_err,
                                        &mut on_delta,
                                    );
                                }
                                if inline_err.is_some() {
                                    reader_stop.store(true, Ordering::Relaxed);
                                    break;
                                }
                            }
                            Ok(Err(err)) => {
                                stream_read_err =
                                    Some(redact_secrets(&format!("Stream read error: {err}")));
                                break;
                            }
                            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                                if last_chunk.elapsed() >= stall_limit {
                                    stream_stalled = true;
                                    reader_stop.store(true, Ordering::Relaxed);
                                    break;
                                }
                            }
                            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                                for frame in decoder.finish() {
                                    process_events(
                                        adapter.decode_sse_frame(
                                            &candidate.target,
                                            frame.event.as_deref(),
                                            &frame.data,
                                        ),
                                        &mut result,
                                        &mut tc_acc,
                                        &mut emitted_any,
                                        &mut inline_err,
                                        &mut on_delta,
                                    );
                                }
                                break;
                            }
                        }
                    }

                    reader_stop.store(true, Ordering::Relaxed);
                    if result.cancelled {
                        return Ok(result);
                    }

                    if stream_stalled {
                        let stall_secs = gw_cfg.stream_stall_timeout_secs.max(1);
                        if emitted_any {
                            return Err(format!(
                                "Provider stream stalled after partial output (no SSE data for {stall_secs}s); automatic replay suppressed."
                            ));
                        }
                        last_err = format!(
                            "Provider stream stalled: no SSE data received for {stall_secs}s."
                        );
                        match decide_after_failure(
                            false,
                            attempt,
                            max_retries,
                            FallbackReason::Timeout,
                            true,
                            None,
                            has_next,
                        ) {
                            RouteDecision::RetrySame { delay } => {
                                if sleep_with_cancel(delay, cancel) {
                                    result.cancelled = true;
                                    return Ok(result);
                                }
                                attempt += 1;
                                continue;
                            }
                            RouteDecision::Fallback(reason) => {
                                let next_t = &chain[target_idx + 1].target;
                                fallback_notices.push(format!(
                                    "Fallback: {} ({}) failed ({}) -> switching to {} ({}).",
                                    candidate.target.provider_id,
                                    candidate.target.model_id,
                                    reason.label(),
                                    next_t.provider_id,
                                    next_t.model_id
                                ));
                                break;
                            }
                            RouteDecision::HardStop => return Err(last_err),
                        }
                    }

                    if let Some(read_err) = stream_read_err {
                        if emitted_any {
                            return Err(format!(
                                "{read_err} (stream interrupted after partial output; automatic replay suppressed)"
                            ));
                        }
                        last_err = read_err;
                        match decide_after_failure(
                            false,
                            attempt,
                            max_retries,
                            FallbackReason::ConnectError,
                            true,
                            None,
                            has_next,
                        ) {
                            RouteDecision::RetrySame { delay } => {
                                if sleep_with_cancel(delay, cancel) {
                                    result.cancelled = true;
                                    return Ok(result);
                                }
                                attempt += 1;
                                continue;
                            }
                            RouteDecision::Fallback(reason) => {
                                let next_t = &chain[target_idx + 1].target;
                                fallback_notices.push(format!(
                                    "Fallback: {} ({}) failed ({}) -> switching to {} ({}).",
                                    candidate.target.provider_id,
                                    candidate.target.model_id,
                                    reason.label(),
                                    next_t.provider_id,
                                    next_t.model_id
                                ));
                                break;
                            }
                            RouteDecision::HardStop => return Err(last_err),
                        }
                    }

                    if let Some(err_msg) = inline_err {
                        if emitted_any {
                            return Err(redact_secrets(&err_msg));
                        }
                        last_err = redact_secrets(&err_msg);
                        match decide_after_failure(
                            false,
                            attempt,
                            max_retries,
                            FallbackReason::ServerError,
                            false,
                            None,
                            has_next,
                        ) {
                            RouteDecision::Fallback(reason) => {
                                let next_t = &chain[target_idx + 1].target;
                                fallback_notices.push(format!(
                                    "Fallback: {} ({}) failed ({}) -> switching to {} ({}).",
                                    candidate.target.provider_id,
                                    candidate.target.model_id,
                                    reason.label(),
                                    next_t.provider_id,
                                    next_t.model_id
                                ));
                                break;
                            }
                            RouteDecision::RetrySame { delay } => {
                                if sleep_with_cancel(delay, cancel) {
                                    result.cancelled = true;
                                    return Ok(result);
                                }
                                attempt += 1;
                                continue;
                            }
                            RouteDecision::HardStop => return Err(last_err),
                        }
                    }

                    for (_idx, (id, name, args_str)) in tc_acc {
                        let resolved_id = if id.is_empty() {
                            format!("call_{}", result.tool_calls.len())
                        } else {
                            id
                        };
                        result.tool_calls.push(json!({
                            "id": resolved_id,
                            "type": "function",
                            "function": {
                                "name": name,
                                "arguments": args_str,
                            }
                        }));
                    }
                    return Ok(result);
                }
                Ok(resp) => {
                    let status = resp.status().as_u16();
                    let retry_after = parse_retry_after(
                        resp.headers()
                            .get("retry-after")
                            .and_then(|v| v.to_str().ok()),
                    );
                    let raw = resp.text().unwrap_or_default();
                    if !stream_options_stripped
                        && candidate.target.api_kind == ApiKind::OpenAiChatCompletions
                        && crate::agent::is_stream_options_error(status, &raw)
                        && let Some(obj) = compiled.body.as_object_mut()
                        && obj.remove("stream_options").is_some()
                    {
                        stream_options_stripped = true;
                        continue;
                    }
                    last_err = redact_secrets(&format!(
                        "Provider error HTTP {status}: {}",
                        raw.chars().take(400).collect::<String>()
                    ));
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
                                return Err("Generation stopped by user.".to_owned());
                            }
                            attempt += 1;
                        }
                        RouteDecision::Fallback(r) => {
                            let next_t = &chain[target_idx + 1].target;
                            fallback_notices.push(format!(
                                "Fallback: {} ({}) failed ({}) -> switching to {} ({}).",
                                candidate.target.provider_id,
                                candidate.target.model_id,
                                r.label(),
                                next_t.provider_id,
                                next_t.model_id
                            ));
                            break;
                        }
                        RouteDecision::HardStop => return Err(last_err),
                    }
                }
                Err(err) => {
                    last_err = redact_secrets(&format!("Request failed: {err}"));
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
                                return Err("Generation stopped by user.".to_owned());
                            }
                            attempt += 1;
                        }
                        RouteDecision::Fallback(r) => {
                            let next_t = &chain[target_idx + 1].target;
                            fallback_notices.push(format!(
                                "Fallback: {} ({}) failed ({}) -> switching to {} ({}).",
                                candidate.target.provider_id,
                                candidate.target.model_id,
                                r.label(),
                                next_t.provider_id,
                                next_t.model_id
                            ));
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

fn process_events<F>(
    events: Vec<NormalizedStreamEvent>,
    result: &mut GatewayStreamResult,
    tc_acc: &mut BTreeMap<usize, (String, String, String)>,
    emitted_any: &mut bool,
    inline_err: &mut Option<String>,
    on_delta: &mut F,
) where
    F: FnMut(&NormalizedStreamEvent),
{
    for ev in events {
        match &ev {
            NormalizedStreamEvent::TextDelta(t) => {
                *emitted_any = true;
                result.text.push_str(t);
                on_delta(&ev);
            }
            NormalizedStreamEvent::ReasoningDelta(r) => {
                *emitted_any = true;
                result.reasoning.push_str(r);
                on_delta(&ev);
            }
            NormalizedStreamEvent::OpaqueBlockComplete(ob) => {
                *emitted_any = true;
                result.opaque_blocks.push(ob.clone());
                on_delta(&ev);
            }
            NormalizedStreamEvent::ToolCallDelta {
                index,
                id,
                name,
                arguments_delta,
            } => {
                *emitted_any = true;
                let entry = tc_acc.entry(*index).or_default();
                if let Some(new_id) = id
                    && !new_id.is_empty()
                {
                    entry.0.clone_from(new_id);
                }
                if let Some(new_name) = name
                    && !new_name.is_empty()
                {
                    entry.1.clone_from(new_name);
                }
                entry.2.push_str(arguments_delta);
                on_delta(&ev);
            }
            NormalizedStreamEvent::ToolCallComplete {
                index,
                id,
                name,
                arguments,
            } => {
                *emitted_any = true;
                let args_str = serde_json::to_string(arguments).unwrap_or_else(|_| "{}".to_owned());
                tc_acc.insert(*index, (id.clone(), name.clone(), args_str));
                on_delta(&ev);
            }
            NormalizedStreamEvent::Usage(u) => {
                result.usage.merge_from(u);
                on_delta(&ev);
            }
            NormalizedStreamEvent::ContinuationUpdate { response_id } => {
                result.response_id = Some(response_id.clone());
                on_delta(&ev);
            }
            NormalizedStreamEvent::Finish(reason) => {
                result.finish_reason = *reason;
                on_delta(&ev);
            }
            NormalizedStreamEvent::Error(msg) => {
                *inline_err = Some(msg.clone());
            }
        }
    }
}
