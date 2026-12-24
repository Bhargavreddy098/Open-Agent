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
