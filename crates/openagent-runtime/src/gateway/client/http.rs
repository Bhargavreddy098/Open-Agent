//! Shared async HTTP client construction, endpoint/auth validation,
//! redirect classification, bounded body reads, and deadline/cancellation
//! helpers for the isolated gateway client.

use super::cancel::CancelToken;
use super::error::{GatewayError, TimeoutStage};
use super::limits::{GatewayLimits, MAX_CONFIGURED_TIMEOUT, MAX_ERROR_BODY_TIMEOUT};
use super::request::Credential;
use crate::agent::{
    auth_header, is_loopback_endpoint, openrouter_extra_headers, parse_endpoint_url,
    validate_gateway_endpoint,
};
use crate::secrets::scrub_text_with_registry;
use openagent_protocol::{AuthHeaderMode, ProviderSourceKind};
use reqwest::StatusCode;
use reqwest::header::HeaderValue;
use std::future::{Future, poll_fn};
use std::pin::pin;
use std::task::Poll;
use std::time::Duration;
use tokio::time::Instant;

/// Classification of an HTTP response status code before reading its body.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ResponseStatusClass {
    /// HTTP 2xx success response.
    Ok,
    /// HTTP 3xx redirect (refused without contacting the target or reading body).
    Redirect(StatusCode),
    /// Any other non-2xx error status.
    Error(StatusCode),
}

/// Builds the async [`reqwest::Client`] used by the isolated gateway client.
///
/// Sets only the clamped connect timeout and deliberately omits `read_timeout`
/// and total `.timeout(...)`; first-byte, idle, and overall deadlines are
/// enforced per stage so healthy streaming responses are never cut off early.
pub(crate) fn build_async_client(limits: &GatewayLimits) -> Result<reqwest::Client, GatewayError> {
    reqwest::Client::builder()
        .connect_timeout(limits.clamped_connect_timeout())
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .build()
        .map_err(|e| GatewayError::connect(&format!("HTTP client error: {e}")))
}

/// Validates a target endpoint URL and verifies auth-mode compatibility before
/// any credential is attached or network I/O begins.
pub(crate) fn validate_request_endpoint(
    url: &str,
    source_kind: ProviderSourceKind,
    auth_mode: AuthHeaderMode,
) -> Result<(), GatewayError> {
    validate_gateway_endpoint(url, source_kind).map_err(|msg| GatewayError::endpoint(&msg))?;
    if auth_mode == AuthHeaderMode::BifrostVirtualKey {
        let secure_scheme = is_loopback_endpoint(url)
            || parse_endpoint_url(url).is_ok_and(|u| u.scheme() == "https");
        if source_kind != ProviderSourceKind::SelfHostedGateway || !secure_scheme {
            return Err(GatewayError::endpoint(
                "BifrostVirtualKey requires a SelfHostedGateway on loopback or https://",
            ));
        }
    }
    Ok(())
}

/// Validates that `compiled_url` shares the exact normalized origin (scheme,
/// host, and effective port) of `base_url` before attaching credentials or I/O.
pub(crate) fn validate_matching_origin(
    base_url: &str,
    compiled_url: &str,
) -> Result<(), GatewayError> {
    let base = parse_endpoint_url(base_url).map_err(|msg| GatewayError::endpoint(&msg))?;
    let compiled = parse_endpoint_url(compiled_url).map_err(|msg| GatewayError::endpoint(&msg))?;
    if base.origin() != compiled.origin() {
        return Err(GatewayError::endpoint(
            "compiled request URL origin does not match target base URL origin",
        ));
    }
    Ok(())
}

const CREDENTIAL_HEADER_DENYLIST: &[&str] = &[
    "authorization",
    "proxy-authorization",
    "x-bf-vk",
    "x-api-key",
    "x-goog-api-key",
    "cookie",
    "set-cookie",
];

const FRAMING_HEADER_DENYLIST: &[&str] = &[
    "host",
    "content-length",
    "transfer-encoding",
    "connection",
    "te",
    "trailer",
    "upgrade",
    "expect",
    "content-type",
];

/// Rejects malformed compiled header names and headers that carry credentials
/// or alter HTTP framing/routing before spawning or attaching authentication.
pub(crate) fn validate_compiled_headers(headers: &[(String, String)]) -> Result<(), GatewayError> {
    for (name, _) in headers {
        if reqwest::header::HeaderName::from_bytes(name.as_bytes()).is_err() {
            return Err(GatewayError::protocol("compiled header name is invalid"));
        }
        let normalized = name.trim().to_ascii_lowercase();
        if CREDENTIAL_HEADER_DENYLIST.contains(&normalized.as_str()) {
            return Err(GatewayError::credential(&format!(
                "compiled request header '{normalized}' is forbidden"
            )));
        }
        if FRAMING_HEADER_DENYLIST.contains(&normalized.as_str()) {
            return Err(GatewayError::protocol(&format!(
                "compiled request header '{normalized}' is forbidden"
            )));
        }
    }
    Ok(())
}

/// Rejects authenticated requests whose credential is missing, empty, or
/// contains bytes that cannot form a valid HTTP header value.
pub(crate) fn require_credential(
    credential: &Credential,
    mode: AuthHeaderMode,
) -> Result<(), GatewayError> {
    if mode == AuthHeaderMode::None {
        return Ok(());
    }
    let Some(key) = credential.expose_secret() else {
        return Err(GatewayError::credential(
            "Missing credential for authenticated provider request.",
        ));
    };
    match auth_header(mode, key) {
        Ok(Some((_name, value))) => {
            if HeaderValue::from_str(&value).is_err() {
                return Err(GatewayError::credential(
                    "Credential contains invalid HTTP header bytes.",
                ));
            }
        }
        Ok(None) => {}
        Err(err) => return Err(GatewayError::credential(&err.to_string())),
    }
    Ok(())
}

/// Applies provider attribution and sensitive authentication headers to an
/// async [`reqwest::RequestBuilder`].
///
/// Rejects invalid auth header bytes with [`GatewayError::Credential`] rather
/// than falling back to an unmarked non-sensitive header. Callers must call
/// [`validate_request_endpoint`] before attaching credentials.
pub(crate) fn try_apply_auth_async(
    req: reqwest::RequestBuilder,
    credential: &Credential,
    mode: AuthHeaderMode,
    base_url: &str,
) -> Result<reqwest::RequestBuilder, GatewayError> {
    let mut builder = req;
    for (name, value) in openrouter_extra_headers(base_url) {
        builder = builder.header(name, value);
    }
    let Some(key) = credential.expose_secret() else {
        return Ok(builder);
    };
    let Some((name, value)) =
        auth_header(mode, key).map_err(|err| GatewayError::credential(&err.to_string()))?
    else {
        return Ok(builder);
    };
    let mut header_value = HeaderValue::from_str(&value)
        .map_err(|_| GatewayError::credential("Credential contains invalid HTTP header bytes."))?;
    header_value.set_sensitive(true);
    Ok(builder.header(name, header_value))
}

/// Scrubs known secret patterns, the global redaction registry, and the exact
/// active credential value (when known) from diagnostic text.
pub(crate) fn scrub_with_credential(text: &str, credential: &Credential) -> String {
    if let Some(secret) = credential.expose_secret() {
        scrub_text_with_registry(text, &[secret.to_owned()])
    } else {
        scrub_text_with_registry(text, &[])
    }
}

/// Classifies an HTTP response status, checking redirects before other codes.
pub(crate) fn classify_response_status(status: StatusCode) -> ResponseStatusClass {
    if status.is_redirection() {
        ResponseStatusClass::Redirect(status)
    } else if status.is_success() {
        ResponseStatusClass::Ok
    } else {
        ResponseStatusClass::Error(status)
    }
}

/// Maps a [`TimeoutStage`] to its corresponding [`GatewayError`] variant.
///
/// [`TimeoutStage::Admission`] maps to [`GatewayError::Overloaded`] rather than
/// [`GatewayError::Timeout`].
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn timeout_error_for_stage(stage: TimeoutStage, limits: &GatewayLimits) -> GatewayError {
    match stage {
        TimeoutStage::Admission => GatewayError::Overloaded {
            max_concurrent: limits.max_concurrent_requests,
            max_queued: limits.max_queued_requests,
        },
        other => GatewayError::Timeout(other),
    }
}

use std::sync::atomic::{AtomicBool, Ordering};

/// Races `fut` against a stage deadline and both request and runtime cancel
/// tokens without `tokio::select!`.
///
/// Checks request cancellation, then runtime shutdown cancellation, then the
/// deadline timer, and finally `fut`.
pub(crate) async fn await_with_deadline_and_cancel<F, T>(
    fut: F,
    deadline: Instant,
    stage: TimeoutStage,
    req_cancel: &CancelToken,
    rt_cancel: &CancelToken,
) -> Result<T, GatewayError>
where
    F: Future<Output = T>,
{
    await_with_deadline_and_cancel_signal(fut, deadline, stage, req_cancel, rt_cancel, None).await
}

async fn await_with_deadline_and_cancel_signal<F, T>(
    fut: F,
    deadline: Instant,
    stage: TimeoutStage,
    req_cancel: &CancelToken,
    rt_cancel: &CancelToken,
    dispatched: Option<&AtomicBool>,
) -> Result<T, GatewayError>
where
    F: Future<Output = T>,
{
    let mut fut = pin!(fut);
    let mut req_cancelled = pin!(req_cancel.cancelled());
    let mut rt_cancelled = pin!(rt_cancel.cancelled());
    let mut sleep = pin!(tokio::time::sleep_until(deadline));
    poll_fn(|cx| {
        if req_cancelled.as_mut().poll(cx).is_ready() {
            return Poll::Ready(Err(GatewayError::Cancelled));
        }
        if rt_cancelled.as_mut().poll(cx).is_ready() {
            return Poll::Ready(Err(GatewayError::Shutdown));
        }
        if sleep.as_mut().poll(cx).is_ready() {
            return Poll::Ready(Err(GatewayError::Timeout(stage)));
        }
        if let Some(flag) = dispatched {
            flag.store(true, Ordering::Release);
        }
        match fut.as_mut().poll(cx) {
            Poll::Ready(value) => Poll::Ready(Ok(value)),
            Poll::Pending => Poll::Pending,
        }
    })
    .await
}

fn earliest_deadline(
    stage_timeout: Duration,
    stage: TimeoutStage,
    overall_deadline: Option<Instant>,
) -> (Instant, TimeoutStage) {
    let capped = stage_timeout.min(MAX_CONFIGURED_TIMEOUT);
    let stage_at = Instant::now()
        .checked_add(capped)
        .unwrap_or_else(Instant::now);
    match overall_deadline {
        Some(ov) if ov <= stage_at => (ov, TimeoutStage::Overall),
        _ => (stage_at, stage),
    }
}

/// Dispatches `req` under the earlier of `first_byte_timeout` and
/// `overall_deadline`, racing against request and runtime cancellation tokens.
pub(crate) async fn send_with_deadlines(
    req: reqwest::RequestBuilder,
    first_byte_timeout: Duration,
    overall_deadline: Option<Instant>,
    req_cancel: &CancelToken,
    rt_cancel: &CancelToken,
    credential: &Credential,
) -> Result<reqwest::Response, GatewayError> {
    send_with_deadlines_signal(
        req,
        first_byte_timeout,
        overall_deadline,
        req_cancel,
        rt_cancel,
        credential,
        None,
    )
    .await
}

/// Variant of [`send_with_deadlines`] that flips `dispatched` strictly before
/// the first poll of `req.send()` (after cancellation and deadline checks pass).
pub(crate) async fn send_with_deadlines_signal(
    req: reqwest::RequestBuilder,
    first_byte_timeout: Duration,
    overall_deadline: Option<Instant>,
    req_cancel: &CancelToken,
    rt_cancel: &CancelToken,
    credential: &Credential,
    dispatched: Option<&AtomicBool>,
) -> Result<reqwest::Response, GatewayError> {
    let (deadline, stage) = earliest_deadline(
        first_byte_timeout,
        TimeoutStage::FirstByte,
        overall_deadline,
    );
    let result = await_with_deadline_and_cancel_signal(
        req.send(),
        deadline,
        stage,
        req_cancel,
        rt_cancel,
        dispatched,
    )
    .await?;
    result.map_err(|err| {
        if err.is_timeout() {
            if err.is_connect() {
                GatewayError::Timeout(TimeoutStage::Connect)
            } else {
                GatewayError::Timeout(TimeoutStage::FirstByte)
            }
        } else if err.is_builder() || (err.is_request() && !err.is_connect()) {
            GatewayError::protocol_with_credential(&err.to_string(), credential.expose_secret())
        } else {
            GatewayError::connect_with_credential(&err.to_string(), credential.expose_secret())
        }
    })
}

/// Reads the next non-empty response body chunk, re-arming `idle_timeout` once
/// per non-empty chunk and bounding total wait by `overall_deadline`.
///
/// Zero-length chunks are skipped without re-arming `idle_timeout` so an empty
/// frame cannot keep a stalled connection alive indefinitely. Returns `Vec<u8>`
/// rather than `bytes::Bytes` because `bytes` is not a direct workspace
/// dependency of `openagent-runtime`.
pub(crate) async fn next_chunk_with_deadlines(
    resp: &mut reqwest::Response,
    idle_timeout: Duration,
    overall_deadline: Option<Instant>,
    req_cancel: &CancelToken,
    rt_cancel: &CancelToken,
    credential: &Credential,
) -> Result<Option<Vec<u8>>, GatewayError> {
    let (deadline, stage) = earliest_deadline(idle_timeout, TimeoutStage::Idle, overall_deadline);
    loop {
        let result =
            await_with_deadline_and_cancel(resp.chunk(), deadline, stage, req_cancel, rt_cancel)
                .await?;
        match result {
            Ok(Some(chunk)) if chunk.is_empty() => {}
            Ok(Some(chunk)) => return Ok(Some(chunk.to_vec())),
            Ok(None) => return Ok(None),
            Err(err) => {
                if err.is_timeout() {
                    return Err(GatewayError::Timeout(TimeoutStage::Idle));
                }
                return Err(GatewayError::stream_with_credential(
                    &err.to_string(),
                    credential.expose_secret(),
                ));
            }
        }
    }
}

/// Reads a response body up to `cap` bytes without ever allocating past `cap`.
///
/// Rejects responses whose declared `Content-Length` exceeds `cap` before
/// awaiting the first body chunk.
pub(crate) async fn read_bounded_body(
    resp: &mut reqwest::Response,
    cap: usize,
    idle_timeout: Duration,
    overall_deadline: Option<Instant>,
    req_cancel: &CancelToken,
    rt_cancel: &CancelToken,
    credential: &Credential,
) -> Result<Vec<u8>, GatewayError> {
    if resp.content_length().is_some_and(|len| len > cap as u64) {
        return Err(GatewayError::protocol(&format!(
            "response body exceeds limit of {cap} bytes"
        )));
    }
    let mut out = Vec::new();
    while let Some(chunk) = next_chunk_with_deadlines(
        resp,
        idle_timeout,
        overall_deadline,
        req_cancel,
        rt_cancel,
        credential,
    )
    .await?
    {
        if out
            .len()
            .checked_add(chunk.len())
            .is_none_or(|next| next > cap)
        {
            return Err(GatewayError::protocol(&format!(
                "response body exceeds limit of {cap} bytes"
            )));
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

const TRUNCATED_OMITTED: &str = "[error body truncated; omitted]";
const TRUNCATED_SHORT: &str = "[truncated]";

fn truncated_omission_marker(cap: usize) -> String {
    if cap >= TRUNCATED_OMITTED.len() {
        TRUNCATED_OMITTED.to_owned()
    } else if cap >= TRUNCATED_SHORT.len() {
        TRUNCATED_SHORT.to_owned()
    } else {
        String::new()
    }
}

/// Reads up to `cap` bytes of a non-2xx error body under a single finite
/// total deadline without allocating past `cap`, decodes lossy UTF-8, and
/// scrubs secrets and the active credential.
///
/// Propagates [`GatewayError::Cancelled`], [`GatewayError::Shutdown`], and
/// [`GatewayError::Timeout`]`(`[`TimeoutStage::Overall`]`)` so higher-level
/// precedence and turn-deadline semantics are never swallowed into a status
/// excerpt. If the body exceeds `cap`, hits the shorter error-body total
/// deadline, or fails mid-read after partial bytes, conservatively returns an
/// omission marker bounded to `cap` so no partial secret spanning the cut
/// boundary can leak.
pub(crate) async fn read_truncated_error_body(
    resp: &mut reqwest::Response,
    cap: usize,
    idle_timeout: Duration,
    overall_deadline: Option<Instant>,
    req_cancel: &CancelToken,
    rt_cancel: &CancelToken,
    credential: &Credential,
) -> Result<String, GatewayError> {
    let error_timeout = idle_timeout.min(MAX_ERROR_BODY_TIMEOUT);
    let (total_error_deadline, stage) =
        earliest_deadline(error_timeout, TimeoutStage::Idle, overall_deadline);
    let mut out = Vec::new();
    let mut truncated = false;
    loop {
        let chunk_res = match await_with_deadline_and_cancel(
            resp.chunk(),
            total_error_deadline,
            stage,
            req_cancel,
            rt_cancel,
        )
        .await
        {
            Ok(inner) => inner.map_err(|err| {
                if err.is_timeout() {
                    GatewayError::Timeout(TimeoutStage::Idle)
                } else {
                    GatewayError::stream_with_credential(
                        &err.to_string(),
                        credential.expose_secret(),
                    )
                }
            }),
            Err(err) => Err(err),
        };
        match chunk_res {
            Ok(Some(chunk)) => {
                if chunk.is_empty() {
                    continue;
                }
                let remaining = cap.saturating_sub(out.len());
                if chunk.len() > remaining {
                    truncated = true;
                    break;
                }
                out.extend_from_slice(&chunk);
            }
            Ok(None) => break,
            Err(
                err @ (GatewayError::Cancelled
                | GatewayError::Shutdown
                | GatewayError::Timeout(TimeoutStage::Overall)),
            ) => return Err(err),
            Err(err) => {
                if out.is_empty() {
                    let note = match err {
                        GatewayError::Timeout(_) => "[error body unreadable: timed out]",
                        GatewayError::Stream(_) => "[error body unreadable: stream error]",
                        _ => "[error body unreadable]",
                    };
                    return Ok(note.to_owned());
                }
                truncated = true;
                break;
            }
        }
    }
    if truncated {
        return Ok(truncated_omission_marker(cap));
    }
    Ok(scrub_with_credential(
        &String::from_utf8_lossy(&out),
        credential,
    ))
}
