//! Incremental UTF-8 carryover, bounded SSE framing, and bounded body reads.
//!
//! Wraps the unmodified [`crate::gateway::sse::SseDecoder`] with strict line
//! and frame byte limits and handles multi-byte UTF-8 sequences split across
//! arbitrary transport chunk boundaries.

use super::error::GatewayError;
use super::limits::DEFAULT_MAX_SSE_DATA_LINES;
use crate::gateway::sse::{SseDecoder, SseFrame};

/// Maximum raw byte slice passed to [`Utf8Carryover::push`] per incremental
/// SSE decode step to bound transient UTF-8 output buffer expansion.
pub(crate) const SSE_UTF8_SLICE_BYTES: usize = 16 * 1024;

/// High-water mark at which [`BoundedSse`] replaces its inner [`SseDecoder`]
/// after flushing a frame to release retained `Vec<String>` capacity.
const DATA_LINES_RESET_THRESHOLD: usize = 256;

/// Error returned by [`BoundedSse::push_chunk_with`].
#[derive(Debug, PartialEq, Eq)]
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) enum DecodeLoopError<E> {
    /// SSE framing or limit violation returned by the decoder.
    Decode(GatewayError),
    /// Early-exit error returned by the frame consumer callback.
    Consumer(E),
}

/// Incremental UTF-8 decoder that carries incomplete trailing multi-byte
/// sequences across chunk boundaries without heap allocation for carryover.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Utf8Carryover {
    buf: [u8; 4],
    len: usize,
}

impl Utf8Carryover {
    /// Creates an empty carryover buffer.
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Decodes `bytes` following any previously carried incomplete sequence.
    ///
    /// Valid UTF-8 is appended directly to the returned string. Ill-formed
    /// byte sequences emit U+FFFD (`'\u{FFFD}'`) and decoding continues. Any
    /// incomplete trailing sequence (1..=3 bytes) is saved for the next call.
    pub(crate) fn push(&mut self, bytes: &[u8]) -> String {
        if bytes.is_empty() {
            return String::new();
        }
        let mut out = String::with_capacity(self.len.saturating_add(bytes.len()));
        let mut rest = bytes;
        if self.len > 0 {
            rest = self.drain_carry(rest, &mut out);
        }
        self.decode_fresh(rest, &mut out);
        out
    }

    /// Flushes any incomplete trailing bytes at EOF as U+FFFD.
    pub(crate) fn finish(&mut self) -> String {
        if self.len > 0 {
            self.len = 0;
            "\u{FFFD}".to_owned()
        } else {
            String::new()
        }
    }

    /// Resolves carried bytes against the start of `rest`, returning the
    /// undecoded suffix of `rest` (empty if all bytes were saved back).
    fn drain_carry<'a>(&mut self, rest: &'a [u8], out: &mut String) -> &'a [u8] {
        while self.len > 0 && !rest.is_empty() {
            let prefix_len = self.len;
            let take = (4 - prefix_len).min(rest.len());
            let mut scratch = [0_u8; 4];
            scratch[..prefix_len].copy_from_slice(&self.buf[..prefix_len]);
            scratch[prefix_len..prefix_len + take].copy_from_slice(&rest[..take]);
            let combined = &scratch[..prefix_len + take];

            match std::str::from_utf8(combined) {
                Ok(valid) => {
                    out.push_str(valid);
                    self.len = 0;
                    return &rest[take..];
                }
                Err(err) => {
                    let valid_up_to = err.valid_up_to();
                    push_valid_prefix(&combined[..valid_up_to], out);
                    if let Some(bad_len) = err.error_len() {
                        out.push('\u{FFFD}');
                        let consumed = valid_up_to + bad_len;
                        if consumed >= prefix_len {
                            self.len = 0;
                            return &rest[consumed - prefix_len..];
                        }
                        self.buf.copy_within(consumed..prefix_len, 0);
                        self.len = prefix_len - consumed;
                    } else {
                        if valid_up_to >= prefix_len {
                            self.len = 0;
                            return &rest[valid_up_to - prefix_len..];
                        }
                        if take == rest.len() {
                            self.store_tail(&combined[valid_up_to..]);
                            return &[];
                        }
                        // Defensive fallback: a 4-byte combined slice starting with
                        // an incomplete prefix cannot legitimately report `None`.
                        out.push('\u{FFFD}');
                        let consumed = valid_up_to.saturating_add(1).min(prefix_len);
                        self.buf.copy_within(consumed..prefix_len, 0);
                        self.len = prefix_len - consumed;
                    }
                }
            }
        }
        rest
    }

    fn decode_fresh(&mut self, mut rest: &[u8], out: &mut String) {
        while !rest.is_empty() {
            match std::str::from_utf8(rest) {
                Ok(valid) => {
                    out.push_str(valid);
                    break;
                }
                Err(err) => {
                    let valid_up_to = err.valid_up_to();
                    push_valid_prefix(&rest[..valid_up_to], out);
                    if let Some(bad_len) = err.error_len() {
                        out.push('\u{FFFD}');
                        rest = &rest[valid_up_to + bad_len..];
                    } else {
                        self.store_tail(&rest[valid_up_to..]);
                        break;
                    }
                }
            }
        }
    }

    fn store_tail(&mut self, tail: &[u8]) {
        let len = tail.len().min(self.buf.len());
        self.buf[..len].copy_from_slice(&tail[..len]);
        self.len = len;
    }
}

fn push_valid_prefix(bytes: &[u8], out: &mut String) {
    if !bytes.is_empty()
        && let Ok(valid) = std::str::from_utf8(bytes)
    {
        out.push_str(valid);
    }
}

/// Byte-bounded and data-line-bounded incremental SSE decoder wrapping
/// [`SseDecoder`].
///
/// Enforces `max_line_bytes` (excluding trailing `\r`/`\n`) before appending to
/// the internal pending line buffer, `max_frame_bytes` across the joined
/// `data:` payload of each frame (including `\n` separators between lines), and
/// `max_data_lines` on the number of `data:` lines in a single frame to bound
/// `Vec<String>` header amplification from empty `data:\n` lines. Once a limit
/// is exceeded, the decoder enters a failed state, releases buffered capacity,
/// and returns [`GatewayError::Protocol`] for subsequent calls.
#[derive(Clone, Debug)]
pub(crate) struct BoundedSse {
    utf8: Utf8Carryover,
    decoder: SseDecoder,
    pending_line: String,
    max_line_bytes: usize,
    max_frame_bytes: usize,
    max_data_lines: usize,
    frame_bytes: usize,
    data_line_count: usize,
    has_data_line: bool,
    failed: bool,
}

impl BoundedSse {
    /// Creates a bounded SSE decoder with the given line and frame byte caps
    /// and [`DEFAULT_MAX_SSE_DATA_LINES`].
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn new(max_line_bytes: usize, max_frame_bytes: usize) -> Self {
        Self::with_data_line_limit(max_line_bytes, max_frame_bytes, DEFAULT_MAX_SSE_DATA_LINES)
    }

    /// Creates a bounded SSE decoder with explicit line, frame, and `data:`
    /// line-count caps.
    pub(crate) fn with_data_line_limit(
        max_line_bytes: usize,
        max_frame_bytes: usize,
        max_data_lines: usize,
    ) -> Self {
        Self {
            utf8: Utf8Carryover::new(),
            decoder: SseDecoder::new(),
            pending_line: String::new(),
            max_line_bytes,
            max_frame_bytes,
            max_data_lines,
            frame_bytes: 0,
            data_line_count: 0,
            has_data_line: false,
            failed: false,
        }
    }

    /// Decodes a bounded raw transport slice through the carryover UTF-8
    /// decoder without accepting further input after failure.
    pub(crate) fn decode_utf8_slice(&mut self, slice: &[u8]) -> Result<String, GatewayError> {
        if self.failed {
            return Err(GatewayError::protocol("SSE decoder already failed"));
        }
        Ok(self.utf8.push(slice))
    }

    /// Advances `remaining` until either the next complete [`SseFrame`] is
    /// produced or all text in `remaining` has been consumed.
    pub(crate) fn push_text_next(
        &mut self,
        remaining: &mut &str,
    ) -> Result<Option<SseFrame>, GatewayError> {
        if self.failed {
            return Err(GatewayError::protocol("SSE decoder already failed"));
        }
        while let Some(newline_pos) = remaining.find('\n') {
            let seg = &remaining[..newline_pos];
            *remaining = &remaining[newline_pos + 1..];
            self.append_segment(seg)?;
            let mut line = std::mem::take(&mut self.pending_line);
            if line.ends_with('\r') {
                line.pop();
            }
            if let Some(frame) = self.consume_line(&line)? {
                return Ok(Some(frame));
            }
        }
        if !remaining.is_empty() {
            self.append_segment(remaining)?;
            *remaining = "";
        }
        Ok(None)
    }

    /// Incrementally decodes `chunk` in bounded UTF-8 slices, invoking
    /// `on_frame` for each completed frame as soon as it is ready. Stops
    /// immediately without decoding remaining bytes if `on_frame` returns `Err`.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn push_chunk_with<F, E>(
        &mut self,
        chunk: &[u8],
        mut on_frame: F,
    ) -> Result<(), DecodeLoopError<E>>
    where
        F: FnMut(SseFrame) -> Result<(), E>,
    {
        if self.failed {
            return Err(DecodeLoopError::Decode(GatewayError::protocol(
                "SSE decoder already failed",
            )));
        }
        for slice in chunk.chunks(SSE_UTF8_SLICE_BYTES) {
            let text = self.utf8.push(slice);
            let mut remaining = text.as_str();
            while let Some(frame) = self
                .push_text_next(&mut remaining)
                .map_err(DecodeLoopError::Decode)?
            {
                on_frame(frame).map_err(DecodeLoopError::Consumer)?;
            }
        }
        Ok(())
    }

    /// Feeds raw transport bytes into the decoder and returns completed frames.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn push_chunk(&mut self, chunk: &[u8]) -> Result<Vec<SseFrame>, GatewayError> {
        let mut frames = Vec::new();
        match self.push_chunk_with::<_, std::convert::Infallible>(chunk, |frame| {
            frames.push(frame);
            Ok(())
        }) {
            Ok(()) => Ok(frames),
            Err(DecodeLoopError::Decode(err)) => Err(err),
        }
    }

    /// Flushes any trailing UTF-8 carryover bytes, pending line, and frame at EOF.
    pub(crate) fn finish(&mut self) -> Result<Vec<SseFrame>, GatewayError> {
        if self.failed {
            return Err(GatewayError::protocol("SSE decoder already failed"));
        }
        let tail = self.utf8.finish();
        let mut frames = Vec::new();
        if !tail.is_empty() {
            let mut remaining = tail.as_str();
            while let Some(frame) = self.push_text_next(&mut remaining)? {
                frames.push(frame);
            }
        }
        if !self.pending_line.is_empty() {
            let mut line = std::mem::take(&mut self.pending_line);
            if line.ends_with('\r') {
                line.pop();
            }
            if let Some(frame) = self.consume_line(&line)? {
                frames.push(frame);
            }
        }
        let had_many_lines = self.data_line_count > DATA_LINES_RESET_THRESHOLD;
        self.frame_bytes = 0;
        self.data_line_count = 0;
        self.has_data_line = false;
        frames.extend(self.decoder.finish());
        if had_many_lines {
            self.decoder = SseDecoder::new();
        }
        Ok(frames)
    }

    fn append_segment(&mut self, seg: &str) -> Result<(), GatewayError> {
        if seg.is_empty() {
            return Ok(());
        }
        let Some(next_len) = self.pending_line.len().checked_add(seg.len()) else {
            return Err(self.fail_line_too_long());
        };
        // Permit exactly one extra byte when it is a single trailing '\r'
        // that may be paired with an upcoming '\n'. If another non-'\n' byte
        // follows, the '\r' is counted toward the line length and fails here.
        let effective_len = if seg.ends_with('\r') {
            next_len.saturating_sub(1)
        } else {
            next_len
        };
        if effective_len > self.max_line_bytes {
            return Err(self.fail_line_too_long());
        }
        self.pending_line.push_str(seg);
        Ok(())
    }

    fn consume_line(&mut self, line: &str) -> Result<Option<SseFrame>, GatewayError> {
        if line.len() > self.max_line_bytes {
            return Err(self.fail_line_too_long());
        }
        if line.is_empty() {
            let had_many_lines = self.data_line_count > DATA_LINES_RESET_THRESHOLD;
            self.frame_bytes = 0;
            self.data_line_count = 0;
            self.has_data_line = false;
            let frame = self.decoder.push_line("");
            if had_many_lines {
                self.decoder = SseDecoder::new();
            }
            return Ok(frame);
        }
        if let Some(rest) = line.strip_prefix("data:") {
            let data = rest.strip_prefix(' ').unwrap_or(rest);
            let next_lines = self.data_line_count.checked_add(1);
            match next_lines {
                Some(count) if count <= self.max_data_lines => {
                    self.data_line_count = count;
                }
                _ => {
                    return Err(self.fail(GatewayError::protocol(
                        "SSE frame exceeded maximum data line count",
                    )));
                }
            }
            let sep = usize::from(self.has_data_line);
            let next_frame_bytes = self
                .frame_bytes
                .checked_add(sep)
                .and_then(|n| n.checked_add(data.len()));
            match next_frame_bytes {
                Some(total) if total <= self.max_frame_bytes => {
                    self.frame_bytes = total;
                    self.has_data_line = true;
                }
                _ => return Err(self.fail_frame_too_large()),
            }
        }
        Ok(self.decoder.push_line(line))
    }

    fn fail_line_too_long(&mut self) -> GatewayError {
        self.fail(GatewayError::protocol(&format!(
            "SSE line exceeds limit of {} bytes",
            self.max_line_bytes
        )))
    }

    fn fail_frame_too_large(&mut self) -> GatewayError {
        self.fail(GatewayError::protocol(&format!(
            "SSE frame exceeds limit of {} bytes",
            self.max_frame_bytes
        )))
    }

    fn fail(&mut self, err: GatewayError) -> GatewayError {
        self.failed = true;
        self.pending_line = String::new();
        self.utf8 = Utf8Carryover::new();
        self.decoder = SseDecoder::new();
        self.frame_bytes = 0;
        self.data_line_count = 0;
        self.has_data_line = false;
        err
    }
}

/// Copies `body` into an owned buffer when its byte length does not exceed `cap`.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn bounded_body(body: &[u8], cap: usize) -> Result<Vec<u8>, GatewayError> {
    if body.len() > cap {
        return Err(GatewayError::protocol(&format!(
            "response body length {} exceeds limit of {cap} bytes",
            body.len()
        )));
    }
    Ok(body.to_vec())
}
