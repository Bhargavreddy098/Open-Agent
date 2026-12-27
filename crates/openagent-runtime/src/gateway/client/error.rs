//! Redacted error types and retryability classification for the gateway client.

use super::limits::MAX_ERROR_EXCERPT_CHARS;
use crate::gateway::limits::DecodeError;
use crate::gateway::router::classify_http_failure;
use crate::secrets::{redact_secrets, redact_with_values};
use reqwest::StatusCode;
use std::error::Error;
use std::fmt;
use std::ops::Deref;

/// Diagnostic message guaranteed to have passed through secret redaction.
///
/// The inner `String` is private to this module so no caller can construct a
/// [`GatewayError`] carrying an unredacted raw string.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RedactedMessage(String);

impl RedactedMessage {
    /// Redacts recognizable secret patterns from `raw`.
    pub(crate) fn new(raw: &str) -> Self {
        Self(redact_secrets(raw))
    }

    /// Redacts `secret` (longest-first exact match) and recognizable secret patterns from `raw`.
    pub(crate) fn with_credential(raw: &str, secret: Option<&str>) -> Self {
        let scrubbed = match secret {
            Some(s) if !s.is_empty() => redact_with_values(raw, &[s]),
            _ => redact_secrets(raw),
        };
        Self(scrubbed)
    }

    /// Redacts `secret` and recognizable secret patterns from `raw`, then caps at `max_chars`.
    pub(crate) fn with_credential_capped(
        raw: &str,
        secret: Option<&str>,
        max_chars: usize,
    ) -> Self {
        let scrubbed = match secret {
            Some(s) if !s.is_empty() => redact_with_values(raw, &[s]),
            _ => redact_secrets(raw),
        };
        Self(scrubbed.chars().take(max_chars).collect())
    }
}

impl Deref for RedactedMessage {
    type Target = str;

    fn deref(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for RedactedMessage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Request lifecycle stage at which a timeout expired.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TimeoutStage {
    /// TCP or TLS connection establishment timed out.
    Connect,
    /// Waiting for the first response byte timed out.
    FirstByte,
    /// No bytes arrived within the streaming idle window.
    Idle,
    /// Waiting for a concurrency admission slot timed out.
    Admission,
    /// The overall request deadline elapsed.
    Overall,
}

impl fmt::Display for TimeoutStage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Connect => f.write_str("connect"),
            Self::FirstByte => f.write_str("first_byte"),
            Self::Idle => f.write_str("idle"),
            Self::Admission => f.write_str("admission"),
            Self::Overall => f.write_str("overall"),
        }
    }
}

/// Typed error returned by the isolated gateway client.
///
/// Every message field is wrapped in [`RedactedMessage`] so neither `Display`
/// nor `Debug` can carry unredacted raw strings or active credentials.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum GatewayError {
    /// Endpoint validation failed before connecting.
    Endpoint(RedactedMessage),
    /// Credential or auth-header construction failed.
    Credential(RedactedMessage),
    /// Transport connection or TLS setup failed.
    Connect(RedactedMessage),
    /// Request exceeded a stage timeout.
    Timeout(TimeoutStage),
    /// Server returned a redirect status (redirects are refused).
    Redirect(StatusCode),
    /// Server returned a non-2xx HTTP status with a redacted, bounded excerpt.
    Status {
        /// HTTP status code returned by the provider.
        code: StatusCode,
        /// Redacted response body excerpt capped at [`MAX_ERROR_EXCERPT_CHARS`] chars.
        excerpt: RedactedMessage,
    },
    /// Transport stream failed while reading response bytes.
    Stream(RedactedMessage),
    /// Provider emitted an inline error frame inside a 2xx stream or body.
    Inline {
        /// Redacted error message.
        message: RedactedMessage,
        /// Optional redacted provider error code.
        code: Option<RedactedMessage>,
        /// Optional redacted provider error kind/type/status.
        kind: Option<RedactedMessage>,
        /// Whether this inline error is safe to retry before any output is emitted.
        retryable_hint: bool,
    },
    /// Wire protocol violation (for example oversized SSE frame or invalid JSON).
    Protocol(RedactedMessage),
    /// Consumer dropped the event sink before completion.
    SinkClosed,
    /// Admission queue rejected the request because concurrency limits were saturated.
    Overloaded {
        /// Configured maximum in-flight requests.
        max_concurrent: usize,
        /// Configured maximum queued requests.
        max_queued: usize,
    },
    /// Caller cancelled the request.
    Cancelled,
    /// Client runtime is shutting down.
    Shutdown,
    /// Caller attempted a reentrant call on the gateway runtime thread.
    ReentrantCall,
}

impl GatewayError {
    /// Builds a redacted [`Self::Endpoint`] error.
    pub(crate) fn endpoint(message: &str) -> Self {
        Self::Endpoint(RedactedMessage::new(message))
    }

    /// Builds a redacted [`Self::Credential`] error.
    pub(crate) fn credential(message: &str) -> Self {
        Self::Credential(RedactedMessage::new(message))
    }

    /// Builds a redacted [`Self::Connect`] error.
    pub(crate) fn connect(message: &str) -> Self {
        Self::Connect(RedactedMessage::new(message))
    }

    /// Builds a [`Self::Connect`] error scrubbing `secret` and known patterns.
    pub(crate) fn connect_with_credential(message: &str, secret: Option<&str>) -> Self {
        Self::Connect(RedactedMessage::with_credential(message, secret))
    }

    /// Builds a redacted, length-bounded [`Self::Status`] error.
    ///
    /// Redaction runs before truncation so secrets spanning the truncation
    /// boundary are replaced in full before capping at [`MAX_ERROR_EXCERPT_CHARS`].
    pub(crate) fn status(code: StatusCode, body: &str) -> Self {
        Self::status_with_credential(code, body, None)
    }

    /// Builds a length-bounded [`Self::Status`] error scrubbing `secret` and
    /// known patterns before capping at [`MAX_ERROR_EXCERPT_CHARS`].
    pub(crate) fn status_with_credential(
        code: StatusCode,
        body: &str,
        secret: Option<&str>,
    ) -> Self {
        let excerpt =
            RedactedMessage::with_credential_capped(body, secret, MAX_ERROR_EXCERPT_CHARS);
        Self::Status { code, excerpt }
    }

    /// Builds a redacted [`Self::Stream`] error.
    pub(crate) fn stream(message: &str) -> Self {
        Self::Stream(RedactedMessage::new(message))
    }

    /// Builds a [`Self::Stream`] error scrubbing `secret` and known patterns.
    pub(crate) fn stream_with_credential(message: &str, secret: Option<&str>) -> Self {
        Self::Stream(RedactedMessage::with_credential(message, secret))
    }

    /// Builds a redacted [`Self::Inline`] error (non-retryable by default).
    pub(crate) fn inline(message: &str) -> Self {
        Self::inline_with_credential(message, None)
    }

    /// Builds a [`Self::Inline`] error scrubbing `secret` and known patterns
    /// (non-retryable by default).
    pub(crate) fn inline_with_credential(message: &str, secret: Option<&str>) -> Self {
        Self::inline_detailed(message, None, None, false, secret)
    }

    /// Builds a structured [`Self::Inline`] error honoring `retryable_hint`,
    /// scrubbing `secret` and known patterns, and bounding `message`, `code`,
    /// and `kind` lengths.
    pub(crate) fn inline_detailed(
        message: &str,
        code: Option<&str>,
        kind: Option<&str>,
        retryable_hint: bool,
        secret: Option<&str>,
    ) -> Self {
        const MAX_INLINE_META_CHARS: usize = 128;
        Self::Inline {
            message: RedactedMessage::with_credential_capped(
                message,
                secret,
                MAX_ERROR_EXCERPT_CHARS,
            ),
            code: code
                .map(|c| RedactedMessage::with_credential_capped(c, secret, MAX_INLINE_META_CHARS)),
            kind: kind
                .map(|k| RedactedMessage::with_credential_capped(k, secret, MAX_INLINE_META_CHARS)),
            retryable_hint,
        }
    }

    /// Converts a transport-independent [`DecodeError`] into a redacted
    /// [`GatewayError`], scrubbing `secret` and known secret patterns.
    pub(crate) fn from_decode_error(err: DecodeError, secret: Option<&str>) -> Self {
        match err {
            DecodeError::Protocol(msg) => Self::protocol_with_credential(&msg, secret),
            DecodeError::Stream(msg) => Self::stream_with_credential(&msg, secret),
            DecodeError::Inline {
                message,
                code,
                kind,
                retryable_hint,
            } => Self::inline_detailed(
                &message,
                code.as_deref(),
                kind.as_deref(),
                retryable_hint,
                secret,
            ),
            DecodeError::LimitExceeded { limit, max } => Self::protocol_with_credential(
                &format!("decoder limit exceeded: {limit} (max={max})"),
                secret,
            ),
        }
    }

    /// Builds a redacted [`Self::Protocol`] error.
    pub(crate) fn protocol(message: &str) -> Self {
        Self::Protocol(RedactedMessage::new(message))
    }

    /// Builds a [`Self::Protocol`] error scrubbing `secret` and known patterns.
    pub(crate) fn protocol_with_credential(message: &str, secret: Option<&str>) -> Self {
        Self::Protocol(RedactedMessage::with_credential(message, secret))
    }

    /// Returns whether this error is safe to retry when output emission is unknown.
    ///
    /// [`Self::Stream`] and [`Self::Inline`] conservatively return `false` here;
    /// callers that track output emission should use [`Self::is_retryable_with_output`].
    pub(crate) fn is_retryable(&self) -> bool {
        match self {
            Self::Connect(_) => true,
            Self::Timeout(stage) => *stage != TimeoutStage::Admission,
            Self::Status { code, .. } => {
                classify_http_failure(code.as_u16()).is_some_and(|(_, retryable)| retryable)
            }
            Self::Stream(_)
            | Self::Inline { .. }
            | Self::Endpoint(_)
            | Self::Credential(_)
            | Self::Redirect(_)
            | Self::Protocol(_)
            | Self::SinkClosed
            | Self::Overloaded { .. }
            | Self::Cancelled
            | Self::Shutdown
            | Self::ReentrantCall => false,
        }
    }

    /// Returns whether this error is safe to retry given whether any output
    /// has already been emitted to the caller.
    ///
    /// Once `emitted_any_output` is `true`, this unconditionally returns `false`.
    /// Before any output is emitted, [`Self::Stream`] is retryable,
    /// [`Self::Inline`] honors its `retryable_hint` (default `false`), and all
    /// other variants delegate to [`Self::is_retryable`].
    pub(crate) fn is_retryable_with_output(&self, emitted_any_output: bool) -> bool {
        if emitted_any_output {
            return false;
        }
        match self {
            Self::Stream(_) => true,
            Self::Inline { retryable_hint, .. } => *retryable_hint,
            _ => self.is_retryable(),
        }
    }
}

impl From<DecodeError> for GatewayError {
    fn from(err: DecodeError) -> Self {
        Self::from_decode_error(err, None)
    }
}

impl fmt::Display for GatewayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Endpoint(msg) => write!(f, "invalid gateway endpoint: {msg}"),
            Self::Credential(msg) => write!(f, "gateway credential error: {msg}"),
            Self::Connect(msg) => write!(f, "gateway connect error: {msg}"),
            Self::Timeout(stage) => write!(f, "gateway timeout at stage {stage}"),
            Self::Redirect(code) => write!(f, "gateway refused HTTP redirect ({code})"),
            Self::Status { code, excerpt } => {
                if excerpt.is_empty() {
                    write!(f, "gateway HTTP {code}")
                } else {
                    write!(f, "gateway HTTP {code}: {excerpt}")
                }
            }
            Self::Stream(msg) => write!(f, "gateway stream error: {msg}"),
            Self::Inline {
                message,
                code,
                kind,
                ..
            } => match (kind.as_deref(), code.as_deref()) {
                (Some(k), Some(c)) => write!(f, "gateway inline error ({k}/{c}): {message}"),
                (Some(k), None) => write!(f, "gateway inline error ({k}): {message}"),
                (None, Some(c)) => write!(f, "gateway inline error ({c}): {message}"),
                (None, None) => write!(f, "gateway inline error: {message}"),
            },
            Self::Protocol(msg) => write!(f, "gateway protocol error: {msg}"),
            Self::SinkClosed => f.write_str("gateway event sink closed"),
            Self::Overloaded {
                max_concurrent,
                max_queued,
            } => write!(
                f,
                "gateway overloaded (max_concurrent={max_concurrent}, max_queued={max_queued})"
            ),
            Self::Cancelled => f.write_str("gateway request cancelled"),
            Self::Shutdown => f.write_str("gateway client shutting down"),
            Self::ReentrantCall => f.write_str("reentrant call on gateway runtime thread"),
        }
    }
}

impl Error for GatewayError {}
