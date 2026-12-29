//! MCP RPC error taxonomy, hard framing/body/depth caps, and shared response
//! byte budget (`C4`, `C5`, `ER-I11`, `ER-I12`, `HR2-5`, `HR2-8`).

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Maximum single MCP message size in bytes (line, `Content-Length`, or HTTP body).
pub const MAX_MCP_MESSAGE_BYTES: usize = 4 * 1024 * 1024;

/// Maximum number of headers allowed on a single `Content-Length`-framed stdio message.
pub const MAX_MCP_HEADERS: usize = 32;

/// Maximum length in bytes of a single stdio header line.
pub const MAX_MCP_HEADER_LINE_BYTES: usize = 8 * 1024;

/// Maximum JSON nesting depth permitted before `serde_json` deserialization.
pub const MAX_MCP_JSON_DEPTH: usize = 64;

/// Aggregate in-flight response byte budget shared across concurrent MCP calls.
pub const MAX_MCP_AGGREGATE_BYTES: usize = 16 * 1024 * 1024;

/// 9-variant MCP RPC error strictly distinguishing proven pre-write failures
/// from partial/flush/post-write errors whose side-effect outcome is unknown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum McpRpcError {
    /// Failed before any request bytes were written (connection/spawn failure).
    PreWriteConnect {
        /// Human-readable error detail.
        msg: String,
    },
    /// Failed serializing the outbound JSON-RPC request before any write.
    PreWriteSerialize {
        /// Human-readable error detail.
        msg: String,
    },
    /// Pipe/socket write or flush failed; partial bytes may have been delivered.
    WritePartialOrFlush {
        /// Human-readable error detail.
        msg: String,
    },
    /// Timed out waiting for a reply after request dispatch.
    PostWriteTimeout {
        /// Human-readable error detail.
        msg: String,
    },
    /// Transport closed/EOF/body-read failure after request dispatch.
    PostWriteTransportClosed {
        /// Human-readable error detail.
        msg: String,
    },
    /// Wire framing, redirect, status, JSON, or response-ID violation after dispatch.
    PostWriteProtocolError {
        /// Human-readable error detail.
        msg: String,
    },
    /// Server processed the request and returned a JSON-RPC `error` object.
    RemoteError {
        /// Optional JSON-RPC numeric error code.
        code: Option<i64>,
        /// Human-readable server error message.
        msg: String,
    },
    /// Request was cancelled before completion.
    Cancelled,
    /// A framing, header, nesting-depth, message-size, or aggregate byte cap was exceeded.
    ResourceLimitExceeded {
        /// Name of the enforced cap.
        limit: &'static str,
        /// Configured ceiling for `limit`.
        max: usize,
        /// `true` when the cap tripped after request bytes were already dispatched.
        post_write: bool,
    },
}

impl McpRpcError {
    /// Returns `true` strictly for proven pre-write connect/serialize failures.
    ///
    /// Always returns `false` for partial/flush, timeout, EOF, protocol,
    /// remote, cancelled, and resource-limit errors.
    #[must_use]
    pub fn is_retryable_pre_write(&self) -> bool {
        matches!(
            self,
            Self::PreWriteConnect { .. } | Self::PreWriteSerialize { .. }
        )
    }

    /// Returns `true` when the failure occurred after bytes may have been sent
    /// and the server-side effect cannot be proven unexecuted.
    #[must_use]
    pub fn is_outcome_unknown(&self) -> bool {
        matches!(
            self,
            Self::WritePartialOrFlush { .. }
                | Self::PostWriteTimeout { .. }
                | Self::PostWriteTransportClosed { .. }
                | Self::PostWriteProtocolError { .. }
                | Self::Cancelled
                | Self::ResourceLimitExceeded {
                    post_write: true,
                    ..
                }
        )
    }

    /// Returns `true` if the pooled transport session should be evicted after this error.
    #[must_use]
    pub fn should_evict_session(&self) -> bool {
        matches!(
            self,
            Self::PreWriteConnect { .. }
                | Self::WritePartialOrFlush { .. }
                | Self::PostWriteTimeout { .. }
                | Self::PostWriteTransportClosed { .. }
                | Self::PostWriteProtocolError { .. }
                | Self::Cancelled
                | Self::ResourceLimitExceeded {
                    post_write: true,
                    ..
                }
        )
    }

    /// Consumes the error and returns its formatted diagnostic string.
    #[must_use]
    pub fn message(self) -> String {
        self.to_string()
    }
}

impl fmt::Display for McpRpcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PreWriteConnect { msg }
            | Self::PreWriteSerialize { msg }
            | Self::WritePartialOrFlush { msg }
            | Self::PostWriteTimeout { msg }
            | Self::PostWriteTransportClosed { msg }
            | Self::PostWriteProtocolError { msg } => f.write_str(msg),
            Self::RemoteError {
                code: Some(code),
                msg,
            } => {
                write!(f, "MCP error ({code}): {msg}")
            }
            Self::RemoteError { code: None, msg } => write!(f, "MCP error: {msg}"),
            Self::Cancelled => f.write_str("MCP request cancelled."),
            Self::ResourceLimitExceeded { limit, max, .. } => {
                write!(f, "MCP resource limit exceeded: {limit} (max {max})")
            }
        }
    }
}

impl std::error::Error for McpRpcError {}

/// Shared atomic byte budget capping aggregate concurrent MCP response memory.
#[derive(Clone, Debug)]
pub struct McpResponseBudget {
    used: Arc<AtomicUsize>,
    max_bytes: usize,
}

impl Default for McpResponseBudget {
    fn default() -> Self {
        Self::new(MAX_MCP_AGGREGATE_BYTES)
    }
}

impl McpResponseBudget {
    /// Creates a budget capped at `max_bytes`.
    #[must_use]
    pub fn new(max_bytes: usize) -> Self {
        Self {
            used: Arc::new(AtomicUsize::new(0)),
            max_bytes,
        }
    }

    /// Attempts to reserve `bytes` from the shared budget without exceeding `max_bytes`.
    pub fn try_reserve(
        &self,
        bytes: usize,
        post_write: bool,
    ) -> Result<McpResponseReservation, McpRpcError> {
        let mut reservation = McpResponseReservation {
            used: Arc::clone(&self.used),
            max_bytes: self.max_bytes,
            reserved: 0,
        };
        reservation.try_grow(bytes, post_write)?;
        Ok(reservation)
    }

    /// Returns the number of bytes currently reserved across all live leases.
    #[cfg(test)]
    #[must_use]
    pub fn used_bytes(&self) -> usize {
        self.used.load(Ordering::Acquire)
    }
}

/// RAII reservation returning its bytes to [`McpResponseBudget`] on drop.
#[derive(Debug)]
pub struct McpResponseReservation {
    used: Arc<AtomicUsize>,
    max_bytes: usize,
    reserved: usize,
}

impl McpResponseReservation {
    /// Attempts to reserve `extra` additional bytes under this lease.
    pub fn try_grow(&mut self, extra: usize, post_write: bool) -> Result<(), McpRpcError> {
        if extra == 0 {
            return Ok(());
        }
        let mut current = self.used.load(Ordering::Acquire);
        loop {
            let Some(next) = current.checked_add(extra) else {
                return Err(McpRpcError::ResourceLimitExceeded {
                    limit: "max_mcp_aggregate_bytes",
                    max: self.max_bytes,
                    post_write,
                });
            };
            if next > self.max_bytes {
                return Err(McpRpcError::ResourceLimitExceeded {
                    limit: "max_mcp_aggregate_bytes",
                    max: self.max_bytes,
                    post_write,
                });
            }
            match self.used.compare_exchange_weak(
                current,
                next,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => {
                    self.reserved = self.reserved.saturating_add(extra);
                    return Ok(());
                }
                Err(actual) => current = actual,
            }
        }
    }
}

impl Drop for McpResponseReservation {
    fn drop(&mut self) {
        if self.reserved > 0 {
            self.used.fetch_sub(self.reserved, Ordering::Release);
        }
    }
}

/// Validates JSON container nesting depth (`{` / `[`) without allocating an AST.
///
/// Respects JSON string literals and backslash escapes so brackets inside
/// strings never count toward nesting depth.
pub fn check_json_depth(bytes: &[u8], max_depth: usize) -> Result<(), McpRpcError> {
    let mut depth: usize = 0;
    let mut in_string = false;
    let mut escaped = false;
    for &byte in bytes {
        if in_string {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                in_string = false;
            }
            continue;
        }
        match byte {
            b'"' => in_string = true,
            b'{' | b'[' => {
                depth = depth.saturating_add(1);
                if depth > max_depth {
                    return Err(McpRpcError::ResourceLimitExceeded {
                        limit: "max_mcp_json_depth",
                        max: max_depth,
                        post_write: true,
                    });
                }
            }
            b'}' | b']' => {
                depth = depth.saturating_sub(1);
            }
            _ => {}
        }
    }
    Ok(())
}

/// Splits an HTTP/stdio header line (`Name: Value`) validating that `name` is
/// a non-empty ASCII token.
pub(super) fn parse_header_name_value(line: &str) -> Option<(&str, &str)> {
    let (raw_name, raw_value) = line.split_once(':')?;
    let name = raw_name.trim();
    if name.is_empty()
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return None;
    }
    Some((name, raw_value.trim()))
}

/// Parses an ASCII case-insensitive `Content-Length` header value strictly,
/// rejecting negative, non-digit, overflowing, or oversized values without
/// allocating.
///
/// Returns `Ok(None)` when `line` is not a `Content-Length` header.
pub fn parse_content_length_header(
    line: &str,
    max_bytes: usize,
) -> Result<Option<usize>, McpRpcError> {
    let Some((name, value)) = parse_header_name_value(line) else {
        return Ok(None);
    };
    if !name.eq_ignore_ascii_case("content-length") {
        return Ok(None);
    }
    if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
        return Err(McpRpcError::PostWriteProtocolError {
            msg: format!("Invalid Content-Length header value: {value}"),
        });
    }
    let len = value
        .parse::<usize>()
        .map_err(|_| McpRpcError::ResourceLimitExceeded {
            limit: "max_mcp_message_bytes",
            max: max_bytes,
            post_write: true,
        })?;
    if len > max_bytes {
        return Err(McpRpcError::ResourceLimitExceeded {
            limit: "max_mcp_message_bytes",
            max: max_bytes,
            post_write: true,
        });
    }
    Ok(Some(len))
}
