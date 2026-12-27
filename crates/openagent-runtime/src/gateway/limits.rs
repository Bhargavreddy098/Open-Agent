//! Shared decoder resource budgets and transport-independent decode errors.
//!
//! This module deliberately has **zero** dependencies on `crate::gateway::client`
//! so both the blocking transport (`gateway::transport`) and the async
//! `GatewayClient` share the same limits and error contracts without cycles.
//!
//! ## Accounting Distinction
//!
//! Limits here distinguish three separate quantities:
//! - **Wire / frame bytes:** raw UTF-8 SSE line or HTTP body bytes bounded before
//!   JSON parsing (`max_temp_json_bytes` alongside transport frame/body caps).
//! - **Decoded payload bytes:** logical string and serialized JSON bytes
//!   retained across text, reasoning, refusal, tool arguments, opaque blocks,
//!   signatures, and merged usage metadata (`max_total_decoded_bytes`).
//! - **Estimated heap allocation:** conservative container/node estimates kept
//!   separately in `gateway::client::admission` solely for channel backpressure.

use std::error::Error;
use std::fmt;

/// Error returned by stateful stream decoders, non-streaming completion decoders,
/// and the bounded event accumulator.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum DecodeError {
    /// Wire protocol violation (malformed recognized JSON, invalid state transition,
    /// duplicate tool ID, contradictory event kind, or missing required field).
    Protocol(String),
    /// Transport/stream framing error (unexpected EOF before terminal event,
    /// unclosed active content block, or missing terminator).
    Stream(String),
    /// Provider emitted an inline error frame inside a 2xx response or stream.
    /// Reserved contract variant for callers mapping `InlineError` events to `Result::Err`.
    #[allow(dead_code)]
    Inline {
        /// Provider error message (raw; redacted when converted to `GatewayError`).
        message: String,
        /// Optional provider error code (e.g. `MALFORMED_FUNCTION_CALL`, `RESOURCE_EXHAUSTED`).
        code: Option<String>,
        /// Optional provider error kind/type/status (e.g. `overloaded_error`, `UNAVAILABLE`).
        kind: Option<String>,
        /// Whether this inline error is safe to retry before any output is emitted.
        retryable_hint: bool,
    },
    /// Decoder or accumulator exceeded a configured [`DecoderLimits`] ceiling.
    LimitExceeded {
        /// Name of the exceeded limit field.
        limit: &'static str,
        /// Configured maximum value for that limit.
        max: usize,
    },
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Protocol(msg) => write!(f, "protocol error: {msg}"),
            Self::Stream(msg) => write!(f, "stream error: {msg}"),
            Self::Inline {
                message,
                code,
                kind,
                ..
            } => match (kind.as_deref(), code.as_deref()) {
                (Some(k), Some(c)) => write!(f, "provider error ({k}/{c}): {message}"),
                (Some(k), None) => write!(f, "provider error ({k}): {message}"),
                (None, Some(c)) => write!(f, "provider error ({c}): {message}"),
                (None, None) => write!(f, "provider error: {message}"),
            },
            Self::LimitExceeded { limit, max } => {
                write!(f, "decoder limit exceeded: {limit} (max={max})")
            }
        }
    }
}

impl Error for DecodeError {}

/// Per-request resource budgets enforced by stateful provider decoders and
/// bounded event accumulators.
#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(clippy::struct_field_names)] // Spec-locked `max_*` field names distinguish each cap explicitly.
pub(crate) struct DecoderLimits {
    /// Maximum aggregate decoded payload bytes across text, reasoning, refusal,
    /// tool arguments, opaque blocks, signatures, and merged usage metadata.
    pub(crate) max_total_decoded_bytes: usize,
    /// Maximum number of distinct tool call slots tracked per response.
    pub(crate) max_tool_call_slots: usize,
    /// Maximum argument bytes accumulated for any single tool call.
    pub(crate) max_tool_args_bytes_per_call: usize,
    /// Maximum aggregate argument bytes accumulated across all tool calls.
    pub(crate) max_tool_args_bytes_total: usize,
    /// Maximum bytes buffered for active reasoning/thinking traces.
    pub(crate) max_reasoning_buffer_bytes: usize,
    /// Maximum bytes retained for signatures, encrypted content, `thoughtSignature`,
    /// `reasoning_details`, and merged `NormalizedUsage::raw_json`.
    pub(crate) max_metadata_bytes: usize,
    /// Maximum number of opaque provider blocks retained per response.
    pub(crate) max_opaque_blocks: usize,
    /// Maximum number of active/completed content blocks tracked per response.
    pub(crate) max_content_blocks: usize,
    /// Maximum number of unknown `ExtensionEvent` frames tolerated per stream.
    pub(crate) max_extension_events: usize,
    /// Maximum wire JSON bytes parsed in a single temporary `serde_json::Value` DOM.
    pub(crate) max_temp_json_bytes: usize,
    /// Maximum number of normalized events produced from a single SSE frame.
    pub(crate) max_event_vec_len: usize,
}

impl Default for DecoderLimits {
    fn default() -> Self {
        Self {
            max_total_decoded_bytes: 8 * 1024 * 1024,
            max_tool_call_slots: 128,
            max_tool_args_bytes_per_call: 2 * 1024 * 1024,
            max_tool_args_bytes_total: 8 * 1024 * 1024,
            max_reasoning_buffer_bytes: 2 * 1024 * 1024,
            max_metadata_bytes: 4 * 1024 * 1024,
            max_opaque_blocks: 128,
            max_content_blocks: 256,
            max_extension_events: 1_024,
            max_temp_json_bytes: 8 * 1024 * 1024,
            max_event_vec_len: 1_024,
        }
    }
}

impl DecoderLimits {
    /// Validates that every configured decoder limit is positive and mutually consistent.
    pub(crate) fn validate(&self) -> Result<(), DecodeError> {
        let nonzero = [
            ("max_total_decoded_bytes", self.max_total_decoded_bytes),
            ("max_tool_call_slots", self.max_tool_call_slots),
            (
                "max_tool_args_bytes_per_call",
                self.max_tool_args_bytes_per_call,
            ),
            ("max_tool_args_bytes_total", self.max_tool_args_bytes_total),
            (
                "max_reasoning_buffer_bytes",
                self.max_reasoning_buffer_bytes,
            ),
            ("max_metadata_bytes", self.max_metadata_bytes),
            ("max_opaque_blocks", self.max_opaque_blocks),
            ("max_content_blocks", self.max_content_blocks),
            ("max_extension_events", self.max_extension_events),
            ("max_temp_json_bytes", self.max_temp_json_bytes),
            ("max_event_vec_len", self.max_event_vec_len),
        ];
        for (name, value) in nonzero {
            if value < 1 {
                return Err(DecodeError::Protocol(format!(
                    "invalid decoder limit: {name} must be >= 1"
                )));
            }
        }
        if self.max_tool_args_bytes_total < self.max_tool_args_bytes_per_call {
            return Err(DecodeError::Protocol(
                "invalid decoder limit: max_tool_args_bytes_total must be >= max_tool_args_bytes_per_call"
                    .to_owned(),
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decoder_limits_default_valid_and_rejects_zero_or_inconsistent_caps() {
        assert!(DecoderLimits::default().validate().is_ok());

        let zero_limit = DecoderLimits {
            max_extension_events: 0,
            ..DecoderLimits::default()
        };
        assert!(matches!(
            zero_limit.validate(),
            Err(DecodeError::Protocol(_))
        ));

        let bad_args = DecoderLimits {
            max_tool_args_bytes_per_call: 4096,
            max_tool_args_bytes_total: 2048,
            ..DecoderLimits::default()
        };
        assert!(matches!(bad_args.validate(), Err(DecodeError::Protocol(_))));
    }
}
