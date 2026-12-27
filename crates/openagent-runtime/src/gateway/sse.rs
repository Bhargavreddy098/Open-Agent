//! Multi-line Server-Sent Events (SSE) frame decoder.
//!
//! Properly handles CRLF/LF line endings, comment lines (`:keepalive`),
//! `event:` names, multi-line `data:` concatenation, and trailing flush.

/// A single decoded SSE frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SseFrame {
    /// Optional `event:` field value.
    pub event: Option<String>,
    /// Joined `data:` field lines (`\n`-separated).
    pub data: String,
}

/// Incremental SSE parser fed line-by-line or byte-chunk-by-byte-chunk.
#[derive(Clone, Debug, Default)]
pub struct SseDecoder {
    pending_line: String,
    current_event: Option<String>,
    data_lines: Vec<String>,
}

impl SseDecoder {
    /// Creates a fresh SSE decoder.
    pub fn new() -> Self {
        Self::default()
    }

    /// Feeds raw UTF-8 chunk bytes (arbitrary chunk boundaries supported) and
    /// returns any complete frames decoded from this chunk.
    pub fn push_chunk(&mut self, chunk: &str) -> Vec<SseFrame> {
        let mut frames = Vec::new();
        self.pending_line.push_str(chunk);

        while let Some(pos) = self.pending_line.find('\n') {
            let mut line = self.pending_line.drain(..=pos).collect::<String>();
            if line.ends_with('\n') {
                line.pop();
            }
            if line.ends_with('\r') {
                line.pop();
            }
            if let Some(frame) = self.push_line(&line) {
                frames.push(frame);
            }
        }
        frames
    }

    /// Feeds a single line without trailing `\r`/`\n`.
    pub fn push_line(&mut self, line: &str) -> Option<SseFrame> {
        if line.is_empty() {
            return self.flush_frame();
        }
        if line.starts_with(':') {
            return None;
        }
        if let Some(rest) = line.strip_prefix("event:") {
            let name = rest.strip_prefix(' ').unwrap_or(rest).trim();
            self.current_event = (!name.is_empty()).then(|| name.to_owned());
            return None;
        }
        if let Some(rest) = line.strip_prefix("data:") {
            let data = rest.strip_prefix(' ').unwrap_or(rest);
            self.data_lines.push(data.to_owned());
        }
        None
    }

    /// Flushes any trailing buffered frame at EOF.
    pub fn finish(&mut self) -> Vec<SseFrame> {
        let mut frames = Vec::new();
        if !self.pending_line.is_empty() {
            let mut line = std::mem::take(&mut self.pending_line);
            if line.ends_with('\r') {
                line.pop();
            }
            if let Some(frame) = self.push_line(&line) {
                frames.push(frame);
            }
        }
        if let Some(frame) = self.flush_frame() {
            frames.push(frame);
        }
        frames
    }

    fn flush_frame(&mut self) -> Option<SseFrame> {
        if self.data_lines.is_empty() {
            self.current_event = None;
            return None;
        }
        let event = self.current_event.take();
        let data = self.data_lines.join("\n");
        self.data_lines.clear();
        Some(SseFrame { event, data })
    }
}

const RESET_DATA_LINES_THRESHOLD: usize = 256;

/// Bounded multi-line SSE decoder enforcing line length, assembled frame bytes,
/// and per-frame `data:` line count without depending on `gateway::client`.
#[derive(Clone, Debug)]
pub(crate) struct BoundedSseDecoder {
    inner: SseDecoder,
    pending_line: String,
    max_line_bytes: usize,
    max_frame_bytes: usize,
    max_data_lines: usize,
    frame_bytes: usize,
    data_line_count: usize,
    has_data_line: bool,
    failed: bool,
}

impl BoundedSseDecoder {
    /// Creates a bounded SSE decoder with explicit line, frame, and `data:` line limits.
    pub(crate) fn new(
        max_line_bytes: usize,
        max_frame_bytes: usize,
        max_data_lines: usize,
    ) -> Self {
        Self {
            inner: SseDecoder::new(),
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

    /// Feeds UTF-8 chunk text into the bounded decoder and returns completed frames.
    pub(crate) fn push_chunk(&mut self, chunk: &str) -> Result<Vec<SseFrame>, String> {
        if self.failed {
            return Err("SSE decoder already failed".to_owned());
        }
        let mut frames = Vec::new();
        let mut remaining = chunk;
        while let Some(pos) = remaining.find('\n') {
            let seg = &remaining[..pos];
            remaining = &remaining[pos + 1..];
            self.append_segment(seg)?;
            let mut line = std::mem::take(&mut self.pending_line);
            if line.ends_with('\r') {
                line.pop();
            }
            if let Some(frame) = self.consume_line(&line)? {
                frames.push(frame);
            }
        }
        if !remaining.is_empty() {
            self.append_segment(remaining)?;
        }
        Ok(frames)
    }

    /// Flushes any trailing buffered line/frame at EOF.
    pub(crate) fn finish(&mut self) -> Result<Vec<SseFrame>, String> {
        if self.failed {
            return Err("SSE decoder already failed".to_owned());
        }
        let mut frames = Vec::new();
        if !self.pending_line.is_empty() {
            let mut line = std::mem::take(&mut self.pending_line);
            if line.ends_with('\r') {
                line.pop();
            }
            if let Some(frame) = self.consume_line(&line)? {
                frames.push(frame);
            }
        }
        let reset = self.data_line_count > RESET_DATA_LINES_THRESHOLD;
        self.reset_frame_counters();
        frames.extend(self.inner.finish());
        if reset {
            self.inner = SseDecoder::new();
        }
        Ok(frames)
    }

    fn append_segment(&mut self, seg: &str) -> Result<(), String> {
        if seg.is_empty() {
            return Ok(());
        }
        let Some(next_len) = self.pending_line.len().checked_add(seg.len()) else {
            return Err(self.fail(format!(
                "SSE line exceeded limit of {} bytes",
                self.max_line_bytes
            )));
        };
        let effective = if seg.ends_with('\r') {
            next_len.saturating_sub(1)
        } else {
            next_len
        };
        if effective > self.max_line_bytes {
            return Err(self.fail(format!(
                "SSE line exceeded limit of {} bytes",
                self.max_line_bytes
            )));
        }
        self.pending_line.push_str(seg);
        Ok(())
    }

    fn consume_line(&mut self, line: &str) -> Result<Option<SseFrame>, String> {
        if line.len() > self.max_line_bytes {
            return Err(self.fail(format!(
                "SSE line exceeded limit of {} bytes",
                self.max_line_bytes
            )));
        }
        if line.is_empty() {
            let reset = self.data_line_count > RESET_DATA_LINES_THRESHOLD;
            self.reset_frame_counters();
            let frame = self.inner.push_line("");
            if reset {
                self.inner = SseDecoder::new();
            }
            return Ok(frame);
        }
        if let Some(rest) = line.strip_prefix("data:") {
            let data = rest.strip_prefix(' ').unwrap_or(rest);
            let next_lines = self.data_line_count.checked_add(1);
            if !matches!(next_lines, Some(c) if c <= self.max_data_lines) {
                return Err(self.fail(format!(
                    "SSE frame exceeded maximum data line count of {}",
                    self.max_data_lines
                )));
            }
            self.data_line_count = next_lines.unwrap_or(self.max_data_lines);
            let sep = usize::from(self.has_data_line);
            let next_bytes = self
                .frame_bytes
                .checked_add(sep)
                .and_then(|n| n.checked_add(data.len()));
            if !matches!(next_bytes, Some(total) if total <= self.max_frame_bytes) {
                return Err(self.fail(format!(
                    "SSE frame exceeded limit of {} bytes",
                    self.max_frame_bytes
                )));
            }
            self.frame_bytes = next_bytes.unwrap_or(self.max_frame_bytes);
            self.has_data_line = true;
        }
        Ok(self.inner.push_line(line))
    }

    fn reset_frame_counters(&mut self) {
        self.frame_bytes = 0;
        self.data_line_count = 0;
        self.has_data_line = false;
    }

    fn fail(&mut self, msg: String) -> String {
        self.failed = true;
        self.pending_line = String::new();
        self.inner = SseDecoder::new();
        self.reset_frame_counters();
        msg
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_multiline_crlf_and_comments_across_chunk_boundaries() {
        let mut dec = SseDecoder::new();
        let mut out = dec.push_chunk(": keepalive\r\nevent: content_blo");
        assert_eq!(out, Vec::<SseFrame>::new());
        out.extend(dec.push_chunk("ck_delta\r\ndata: {\"a\":1}\r\ndata: {\"b\":2}\r\n\r\n"));
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].event.as_deref(), Some("content_block_delta"));
        assert_eq!(out[0].data, "{\"a\":1}\n{\"b\":2}");

        out.extend(dec.push_chunk("data: [DONE]"));
        let tail = dec.finish();
        assert_eq!(tail.len(), 1);
        assert_eq!(tail[0].data, "[DONE]");
    }
}
