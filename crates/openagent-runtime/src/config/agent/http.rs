//! OpenAI-compatible HTTP client construction, auth headers, retry policy, and stream error helpers.

use openagent_protocol::{AuthHeaderMode, ProviderSourceKind};
use reqwest::Url;
use reqwest::blocking::Client;
use reqwest::redirect::Policy as RedirectPolicy;
use reqwest::retry;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

/// Parses and validates an HTTP(S) provider endpoint URL, rejecting embedded
/// userinfo (`user:pass@host`), non-HTTP(S) schemes, and missing hosts.
pub fn parse_endpoint_url(raw: &str) -> Result<Url, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Endpoint URL cannot be empty.".to_owned());
    }
    let url = Url::parse(trimmed).map_err(|_| "Endpoint URL is invalid.".to_owned())?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err("Endpoint URL must use http:// or https://.".to_owned());
    }
    if url.host().is_none() {
        return Err("Endpoint URL must include a host.".to_owned());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("Endpoint URL must not embed credentials.".to_owned());
    }
    Ok(url)
}

/// Returns `true` only when `raw` parses as a valid HTTP(S) URL with a loopback
/// host (`127.0.0.1`, `localhost`, or `::1`) and no embedded userinfo.
pub fn is_loopback_endpoint(raw: &str) -> bool {
    let Ok(url) = parse_endpoint_url(raw) else {
        return false;
    };
    let Some(host) = url.host_str() else {
        return false;
    };
    let bare = host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(host);
    if bare.eq_ignore_ascii_case("localhost") {
        return true;
    }
    bare.parse::<std::net::IpAddr>()
        .is_ok_and(|ip| ip.is_loopback())
}

/// Returns `true` when `raw` parses as a valid HTTP(S) URL whose host matches
/// `domain` exactly or as a direct subdomain (`*.<domain>`).
pub fn host_matches_domain(raw: &str, domain: &str) -> bool {
    let Ok(url) = parse_endpoint_url(raw) else {
        return false;
    };
    let Some(host) = url.host_str() else {
        return false;
    };
    let host_lower = host.trim_end_matches('.').to_ascii_lowercase();
    let target = domain.trim().trim_end_matches('.').to_ascii_lowercase();
    host_lower == target || host_lower.ends_with(&format!(".{target}"))
}

/// Validates a provider endpoint against its connection mode.
///
/// Remote self-hosted gateways require HTTPS by default so virtual keys are
/// never sent over plaintext HTTP outside loopback.
pub fn validate_gateway_endpoint(raw: &str, source_kind: ProviderSourceKind) -> Result<(), String> {
    let url = parse_endpoint_url(raw)?;
    if source_kind == ProviderSourceKind::SelfHostedGateway
        && !is_loopback_endpoint(raw)
        && url.scheme() != "https"
    {
        return Err(
            "Remote self-hosted gateways must use https:// (plaintext http:// is allowed only on loopback)."
                .to_owned(),
        );
    }
    Ok(())
}

/// Normalizes OpenAI-compatible provider base URLs (handles `OpenRouter`, Bifrost, `DeepSeek`, `OpenAI`).
pub fn normalize_api_base(raw: &str) -> String {
    crate::gateway::url::normalize_openai_base(raw)
}

pub(crate) fn build_client(timeout_secs: u64) -> Result<Client, String> {
    Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(timeout_secs))
        .redirect(RedirectPolicy::none())
        .retry(retry::never())
        .build()
        .map_err(|e| format!("HTTP client error: {e}"))
}

/// Builds the HTTP client used for streaming provider responses.
///
/// Unlike [`build_client`], this sets only a connect timeout and deliberately
/// omits a total request timeout: a total timeout would cut off any streamed
/// response that runs longer than the budget, even while deltas keep arriving.
/// Streaming liveness is instead enforced by the harness stall watchdog in
/// `freehand.rs`, which aborts a stream when no SSE data arrives for the
/// configured stall limit.
pub(crate) fn build_stream_client() -> Result<Client, String> {
    Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .redirect(RedirectPolicy::none())
        .retry(retry::never())
        .build()
        .map_err(|e| format!("HTTP client error: {e}"))
}

pub(crate) fn retry_delay(attempt: u32) -> Duration {
    Duration::from_millis(600 * u64::from(attempt))
}

/// Outcome of classifying a provider HTTP or stream failure for automatic retry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProviderRetryDecision {
    /// Safe to retry automatically before any response content or tool call was emitted.
    Retry,
    /// Stop without replaying because partial content or reasoning was already emitted.
    StopAfterDelta,
    /// Stop without replaying because a tool call fragment or call was already emitted.
    StopAfterToolCall,
    /// Stop without retrying because the failure is non-retryable.
    StopNonRetryable,
}

/// Classifies whether a failed provider request or stream may be retried automatically.
///
/// Automatic replay is forbidden once any tool call fragment or text/reasoning delta
/// has been emitted. Before output begins, connect errors, HTTP 429, and HTTP 5xx
/// responses are eligible for retry.
#[must_use]
#[allow(clippy::fn_params_excessive_bools)]
pub fn classify_provider_retry(
    status_code: Option<u16>,
    is_connect_error: bool,
    emitted_delta: bool,
    emitted_tool_call: bool,
) -> ProviderRetryDecision {
    if emitted_tool_call {
        ProviderRetryDecision::StopAfterToolCall
    } else if emitted_delta {
        ProviderRetryDecision::StopAfterDelta
    } else if is_connect_error || matches!(status_code, Some(429 | 500..=599)) {
        ProviderRetryDecision::Retry
    } else {
        ProviderRetryDecision::StopNonRetryable
    }
}

#[cfg(test)]
pub(crate) fn is_context_overflow_error(status: u16, body: &str) -> bool {
    crate::session::freehand::recovery::is_context_overflow_error(status, body)
}

pub(crate) fn is_stream_options_error(status: u16, body: &str) -> bool {
    if !matches!(status, 400 | 422) {
        return false;
    }
    let lower = body.to_lowercase();
    lower.contains("stream_options") || lower.contains("include_usage")
}

pub(crate) fn sleep_with_cancel(duration: Duration, cancel: &AtomicBool) -> bool {
    const SLICE: Duration = Duration::from_millis(50);
    let mut remaining = duration;
    while !remaining.is_zero() {
        if cancel.load(Ordering::Relaxed) {
            return true;
        }
        let step = remaining.min(SLICE);
        thread::sleep(step);
        remaining = remaining.saturating_sub(step);
    }
    cancel.load(Ordering::Relaxed)
}

/// Error returned when an authentication header mode is unsupported.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct UnsupportedAuthMode {
    /// Debug or wire representation of the rejected authentication mode.
    pub(crate) mode: String,
}

impl std::fmt::Display for UnsupportedAuthMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "unsupported authentication header mode: {}", self.mode)
    }
}

impl std::error::Error for UnsupportedAuthMode {}

/// Returns the authentication header name and value for `mode` and `key`,
/// `Ok(None)` when `mode` is [`AuthHeaderMode::None`], or
/// `Err(UnsupportedAuthMode)` for unknown `#[non_exhaustive]` variants.
///
/// Never silently downgrades unknown modes to `Authorization: Bearer`.
pub(crate) fn auth_header(
    mode: AuthHeaderMode,
    key: &str,
) -> Result<Option<(&'static str, String)>, UnsupportedAuthMode> {
    match mode {
        AuthHeaderMode::Bearer => Ok(Some(("authorization", format!("Bearer {key}")))),
        AuthHeaderMode::BifrostVirtualKey => Ok(Some(("x-bf-vk", key.to_owned()))),
        AuthHeaderMode::ApiKeyHeader => Ok(Some(("x-api-key", key.to_owned()))),
        AuthHeaderMode::GoogleApiKeyHeader => Ok(Some(("x-goog-api-key", key.to_owned()))),
        AuthHeaderMode::None => Ok(None),
        unknown => Err(UnsupportedAuthMode {
            mode: format!("{unknown:?}"),
        }),
    }
}

/// Parses a wire authentication mode string and computes the header fail-closed.
pub(crate) fn auth_header_for_mode_str(
    raw_mode: &str,
    key: &str,
) -> Result<Option<(&'static str, String)>, UnsupportedAuthMode> {
    let mode: AuthHeaderMode =
        serde_json::from_value(serde_json::Value::String(raw_mode.to_owned())).map_err(|_| {
            UnsupportedAuthMode {
                mode: raw_mode.to_owned(),
            }
        })?;
    auth_header(mode, key)
}

/// Returns extra attribution headers required for HTTPS `openrouter.ai` endpoints.
pub(crate) fn openrouter_extra_headers(base_url: &str) -> Vec<(&'static str, &'static str)> {
    if host_matches_domain(base_url, "openrouter.ai")
        && parse_endpoint_url(base_url).is_ok_and(|u| u.scheme() == "https")
    {
        vec![
            ("HTTP-Referer", "https://github.com/openagent/desktop"),
            ("X-Title", "openagent"),
        ]
    } else {
        Vec::new()
    }
}

/// Applies provider attribution and authentication headers to a blocking
/// [`reqwest::blocking::RequestBuilder`], failing closed on unknown auth modes.
pub(crate) fn try_apply_auth(
    req: reqwest::blocking::RequestBuilder,
    api_key: Option<&str>,
    auth_mode: AuthHeaderMode,
    base_url: &str,
) -> Result<reqwest::blocking::RequestBuilder, UnsupportedAuthMode> {
    let mut builder = req;
    for (name, value) in openrouter_extra_headers(base_url) {
        builder = builder.header(name, value);
    }
    let Some(key) = api_key.map(str::trim).filter(|k| !k.is_empty()) else {
        return Ok(builder);
    };
    let Some((name, value)) = auth_header(auth_mode, key)? else {
        return Ok(builder);
    };
    let mut header_value =
        reqwest::header::HeaderValue::from_str(&value).map_err(|_| UnsupportedAuthMode {
            mode: format!("{auth_mode:?} (invalid header value)"),
        })?;
    header_value.set_sensitive(true);
    Ok(builder.header(name, header_value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn min18_try_apply_auth_fails_closed_on_invalid_header_value() {
        let client = Client::new();
        let req = client.get("http://127.0.0.1:1/v1/models");
        let res = try_apply_auth(
            req,
            Some("bad\r\nheader-value"),
            AuthHeaderMode::Bearer,
            "http://127.0.0.1:1/v1",
        );
        assert!(
            res.is_err(),
            "try_apply_auth must fail closed instead of attaching a non-sensitive fallback header"
        );
    }
}
