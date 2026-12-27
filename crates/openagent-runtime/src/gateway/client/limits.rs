//! Resource budgets and timeout defaults for the managed gateway client.

use super::error::GatewayError;
use crate::gateway::limits::DecoderLimits;
use std::time::Duration;

/// Minimum connect timeout enforced by [`GatewayLimits::clamped_connect_timeout`].
const MIN_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

/// Maximum connect timeout enforced by [`GatewayLimits::clamped_connect_timeout`].
const MAX_CONNECT_TIMEOUT: Duration = Duration::from_secs(30);

/// Default maximum number of `data:` lines permitted within a single SSE frame.
pub(crate) const DEFAULT_MAX_SSE_DATA_LINES: usize = 4_096;

/// Upper bound on any configured timeout so deadline arithmetic stays finite.
pub(crate) const MAX_CONFIGURED_TIMEOUT: Duration = Duration::from_secs(24 * 60 * 60);

/// Maximum Unicode scalar values retained in a redacted HTTP status error excerpt.
pub(crate) const MAX_ERROR_EXCERPT_CHARS: usize = 400;

/// Maximum total wait when draining a non-2xx HTTP error body so a stalled
/// or slow-drip error response cannot occupy an admission slot for the full
/// `idle_timeout`.
pub(crate) const MAX_ERROR_BODY_TIMEOUT: Duration = Duration::from_secs(5);

/// Concurrency, buffer, byte-size, and timeout limits for [`super`] requests.
///
/// Note on memory accounting: `event_byte_budget` and
/// `aggregate_event_byte_budget` bound the conservative estimated in-flight
/// footprint of decoded [`super::GatewayEvent`] values queued in event
/// channels. They do **not** establish an exact process-wide RSS cap because
/// OS allocator metadata/fragmentation, `hyper`/`rustls` internal buffers, and
/// caller-retained transcripts or collections live outside these budgets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GatewayLimits {
    /// Maximum number of in-flight gateway HTTP requests.
    pub(crate) max_concurrent_requests: usize,
    /// Maximum number of requests waiting for an admission permit.
    pub(crate) max_queued_requests: usize,
    /// Maximum time a request may wait for an admission permit.
    pub(crate) admission_timeout: Duration,
    /// Capacity of the bounded event channel between worker and caller.
    pub(crate) event_channel_capacity: usize,
    /// Conservative per-stream byte budget for decoded stream events queued in
    /// the stream's event channel. Excludes allocator, TLS, HTTP, and caller memory.
    pub(crate) event_byte_budget: usize,
    /// Conservative client-wide aggregate byte budget shared across all active
    /// streams on one [`super::GatewayClient`]. Excludes allocator, TLS, HTTP,
    /// and caller memory.
    pub(crate) aggregate_event_byte_budget: usize,
    /// Maximum byte length allowed for a single SSE line.
    pub(crate) max_sse_line_bytes: usize,
    /// Maximum byte length allowed for a single assembled SSE frame payload.
    pub(crate) max_sse_frame_bytes: usize,
    /// Maximum number of `data:` lines allowed in a single SSE frame.
    pub(crate) max_sse_data_lines: usize,
    /// Maximum byte length allowed for a non-streaming completion body.
    pub(crate) max_complete_body_bytes: usize,
    /// Maximum byte length read from a non-2xx HTTP error response body.
    pub(crate) max_error_body_bytes: usize,
    /// TCP/TLS connect timeout (clamped to `5s..=30s` via [`Self::clamped_connect_timeout`]).
    pub(crate) connect_timeout: Duration,
    /// Maximum wait from request dispatch until the first response byte arrives.
    pub(crate) first_byte_timeout: Duration,
    /// Maximum silence between consecutive response chunks while streaming.
    pub(crate) idle_timeout: Duration,
    /// Optional end-to-end deadline covering the entire request attempt.
    pub(crate) overall_deadline: Option<Duration>,
    /// Grace period granted for active requests to drain during shutdown.
    pub(crate) shutdown_timeout: Duration,
    /// Per-request stateful decoder and accumulator resource limits.
    pub(crate) decoder: DecoderLimits,
}

impl Default for GatewayLimits {
    fn default() -> Self {
        Self {
            max_concurrent_requests: 8,
            max_queued_requests: 32,
            admission_timeout: Duration::from_secs(30),
            event_channel_capacity: 256,
            event_byte_budget: 8 * 1024 * 1024,
            aggregate_event_byte_budget: 32 * 1024 * 1024,
            max_sse_line_bytes: 1024 * 1024,
            max_sse_frame_bytes: 4 * 1024 * 1024,
            max_sse_data_lines: DEFAULT_MAX_SSE_DATA_LINES,
            max_complete_body_bytes: 8 * 1024 * 1024,
            max_error_body_bytes: 64 * 1024,
            connect_timeout: Duration::from_secs(10),
            first_byte_timeout: Duration::from_secs(60),
            idle_timeout: Duration::from_secs(180),
            overall_deadline: None,
            shutdown_timeout: Duration::from_secs(5),
            decoder: DecoderLimits::default(),
        }
    }
}

impl GatewayLimits {
    /// Returns [`Self::connect_timeout`] clamped to the safe range `5s..=30s`.
    pub(crate) fn clamped_connect_timeout(&self) -> Duration {
        self.connect_timeout
            .clamp(MIN_CONNECT_TIMEOUT, MAX_CONNECT_TIMEOUT)
    }

    /// Validates all numeric limits and timeout bounds before any channel,
    /// semaphore, or HTTP client is used.
    pub(crate) fn validate(&self) -> Result<(), GatewayError> {
        let nonzero = [
            ("max_concurrent_requests", self.max_concurrent_requests),
            ("max_queued_requests", self.max_queued_requests),
            ("event_channel_capacity", self.event_channel_capacity),
            ("event_byte_budget", self.event_byte_budget),
            ("max_sse_line_bytes", self.max_sse_line_bytes),
            ("max_sse_frame_bytes", self.max_sse_frame_bytes),
            ("max_sse_data_lines", self.max_sse_data_lines),
            ("max_complete_body_bytes", self.max_complete_body_bytes),
            ("max_error_body_bytes", self.max_error_body_bytes),
        ];
        for (name, value) in nonzero {
            if value < 1 {
                return Err(GatewayError::protocol(&format!(
                    "invalid gateway limit: {name} must be >= 1"
                )));
            }
        }
        if self.aggregate_event_byte_budget < self.event_byte_budget {
            return Err(GatewayError::protocol(
                "invalid gateway limit: aggregate_event_byte_budget must be >= event_byte_budget",
            ));
        }

        validate_timeout("admission_timeout", self.admission_timeout)?;
        validate_timeout("connect_timeout", self.connect_timeout)?;
        validate_timeout("first_byte_timeout", self.first_byte_timeout)?;
        validate_timeout("idle_timeout", self.idle_timeout)?;
        validate_timeout("shutdown_timeout", self.shutdown_timeout)?;
        if let Some(overall) = self.overall_deadline {
            validate_timeout("overall_deadline", overall)?;
        }
        self.decoder.validate().map_err(GatewayError::from)?;
        Ok(())
    }
}

pub(crate) fn validate_timeout(name: &str, timeout: Duration) -> Result<(), GatewayError> {
    if timeout.is_zero() || timeout > MAX_CONFIGURED_TIMEOUT {
        return Err(GatewayError::protocol(&format!(
            "invalid gateway limit: {name} must be in (0, {}s]",
            MAX_CONFIGURED_TIMEOUT.as_secs()
        )));
    }
    Ok(())
}
