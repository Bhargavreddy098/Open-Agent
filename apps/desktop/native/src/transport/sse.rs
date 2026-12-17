//! Incremental Server-Sent Events parser.
//!
//! The sidecar streams `event:`/`data:` frames over the authenticated loopback
//! connection. Bytes arrive in arbitrary chunks, so a frame can be split across
//! reads and a multi-byte UTF-8 character can straddle a chunk boundary. This
//! parser buffers bytes, decodes only complete UTF-8 sequences, and emits one
//! typed event per complete frame.
//!
//! It is deliberately pure: no I/O, no clock, no global state. The caller owns
//! cancellation and decides when a stream is finished.

use crate::contracts::SidecarSseError;

/// A parsed server-sent event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SseEvent {
    /// The `event:` name, defaulting to `message` when the frame omits it.
    pub event: String,
    /// The joined `data:` payload.
    pub data: String,
}

/// Terminal marker the sidecar writes to end a stream.
const DONE_MARKER: &str = "[DONE]";

/// Incremental SSE parser that tolerates arbitrary chunk boundaries.
#[derive(Debug, Default)]
pub struct SseParser {
    /// Bytes received but not yet decoded into text.
    pending_bytes: Vec<u8>,
    /// Decoded text not yet terminated by a frame separator.
    buffer: String,
    /// True once a terminal frame has been observed.
    finished: bool,
}

impl SseParser {
    pub fn new() -> Self {
        Self::default()
    }

    /// True once a terminal frame (`[DONE]` or an explicit terminal event) arrived.
    pub fn is_finished(&self) -> bool {
        self.finished
    }

    /// Feeds one chunk of bytes and returns every frame it completed.
    ///
    /// A chunk may end mid-character or mid-frame; the remainder is retained
    /// until the next call. After a terminal frame, later bytes are ignored so
    /// a late event can never reach the UI.
    pub fn feed(&mut self, chunk: &[u8]) -> Vec<SseEvent> {
        if self.finished {
            return Vec::new();
        }

        self.pending_bytes.extend_from_slice(chunk);
        self.decode_available();

        let mut events = Vec::new();
        while let Some(index) = find_frame_separator(&self.buffer) {
            let frame = self.buffer[..index].to_owned();
            let separator_len = separator_length(&self.buffer, index);
            self.buffer.drain(..index + separator_len);

            if let Some(event) = parse_frame(&frame) {
                let terminal = is_terminal(&event);
                events.push(event);
                if terminal {
                    self.finished = true;
                    break;
                }
            }
        }
        events
    }

    /// Flushes a trailing frame that arrived without a final blank line.
    ///
    /// Called once when the stream ends, so a last frame is not lost when the
    /// server closes without the terminating separator.
    pub fn finish(&mut self) -> Option<SseEvent> {
        if self.finished {
            return None;
        }
        self.decode_available();

        let trailing = self.buffer.trim().to_owned();
        self.buffer.clear();
        if trailing.is_empty() {
            return None;
        }

        let event = parse_frame(&trailing)?;
        if is_terminal(&event) {
            self.finished = true;
        }
        Some(event)
    }

    /// Decodes only the complete UTF-8 prefix, keeping a partial tail buffered.
    fn decode_available(&mut self) {
        match std::str::from_utf8(&self.pending_bytes) {
            Ok(text) => {
                self.buffer.push_str(text);
                self.pending_bytes.clear();
            }
            Err(error) => {
                let valid_up_to = error.valid_up_to();
                if valid_up_to > 0 {
                    // The prefix is known-valid UTF-8 by construction.
                    if let Ok(text) = std::str::from_utf8(&self.pending_bytes[..valid_up_to]) {
                        self.buffer.push_str(text);
                    }
                    self.pending_bytes.drain(..valid_up_to);
                }
                // An invalid sequence that can never become valid is dropped so
                // the parser cannot stall on malformed bytes.
                if error.error_len().is_some() {
                    let drop_len = error.error_len().unwrap_or(1);
                    self.pending_bytes
                        .drain(..drop_len.min(self.pending_bytes.len()));
                }
            }
        }
    }
}

/// Finds the byte index of the next frame separator (`\n\n` or `\r\n\r\n`).
fn find_frame_separator(buffer: &str) -> Option<usize> {
    let lf = buffer.find("\n\n");
    let crlf = buffer.find("\r\n\r\n");
    match (lf, crlf) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    }
}

/// Length of the separator starting at `index`.
fn separator_length(buffer: &str, index: usize) -> usize {
    if buffer[index..].starts_with("\r\n\r\n") {
        4
    } else {
        2
    }
}

/// Parses one frame into an event, or `None` when it carries no data.
fn parse_frame(frame: &str) -> Option<SseEvent> {
    let mut event_name: Option<String> = None;
    let mut data_lines: Vec<&str> = Vec::new();

    for line in frame.lines() {
        let line = line.trim_end_matches('\r');
        if let Some(rest) = line.strip_prefix("event:") {
            event_name = Some(rest.trim().to_owned());
        } else if let Some(rest) = line.strip_prefix("data:") {
            data_lines.push(rest.trim());
        }
    }

    if data_lines.is_empty() {
        return None;
    }

    Some(SseEvent {
        event: event_name.unwrap_or_else(|| "message".to_owned()),
        data: data_lines.join("\n"),
    })
}

/// True when the frame ends the stream.
fn is_terminal(event: &SseEvent) -> bool {
    event.data.trim() == DONE_MARKER || matches!(event.event.as_str(), "done" | "end" | "close")
}

/// Parses an SSE error frame into the typed error contract.
///
/// The sidecar writes `event: error` with a `SidecarSseError` payload; a
/// malformed payload still yields an error so the UI never silently drops it.
pub fn parse_error_event(event: &SseEvent) -> Option<SidecarSseError> {
    if event.event != "error" {
        return None;
    }

    match serde_json::from_str::<SidecarSseError>(&event.data) {
        Ok(parsed) => Some(parsed),
        Err(_) => Some(SidecarSseError {
            kind: "unknown".to_owned(),
            message: "The sidecar reported an error that could not be read".to_owned(),
            is_retryable: false,
            status: None,
            code: None,
        }),
    }
}
