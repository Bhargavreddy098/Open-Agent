//! Dedicated SSE line reader thread and completed tool-call shaping helpers.

use crate::gateway::ToolCallArguments;
use crate::gateway::accumulate::CompletedToolCall;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::time::Duration;

pub(super) const STREAM_POLL_SLICE: Duration = Duration::from_millis(50);
const LINE_CHANNEL_CAPACITY: usize = 64;
pub(super) const BLOCKING_MAX_SSE_LINE_BYTES: usize = 1024 * 1024;

pub(super) enum LineReadError {
    Oversized,
    Io(String),
}

/// Reads SSE lines as bounded raw bytes on a dedicated worker thread so
/// multi-byte UTF-8 characters are never split across line boundaries.
/// Allocates up to `BLOCKING_MAX_SSE_LINE_BYTES + 2` bytes per line before
/// rejecting oversized lines, and decodes invalid UTF-8 lossily (replacement char).
///
/// Limitation: a stalled blocking socket read cannot be forcibly interrupted
/// by `reader_stop` until the underlying socket times out or the peer closes.
pub(super) fn spawn_line_reader(
    resp: reqwest::blocking::Response,
) -> (Receiver<Result<String, LineReadError>>, Arc<AtomicBool>) {
    let (line_tx, line_rx) =
        std::sync::mpsc::sync_channel::<Result<String, LineReadError>>(LINE_CHANNEL_CAPACITY);
    let reader_stop = Arc::new(AtomicBool::new(false));
    let reader_stop_bg = Arc::clone(&reader_stop);
    std::thread::spawn(move || {
        let mut reader = BufReader::new(resp);
        let mut buf = Vec::new();
        loop {
            if reader_stop_bg.load(Ordering::Relaxed) {
                break;
            }
            buf.clear();
            let mut limited = reader
                .by_ref()
                .take((BLOCKING_MAX_SSE_LINE_BYTES + 2) as u64);
            match limited.read_until(b'\n', &mut buf) {
                Ok(0) => break,
                Ok(n) if n > BLOCKING_MAX_SSE_LINE_BYTES && !buf.ends_with(b"\n") => {
                    let _ = line_tx.send(Err(LineReadError::Oversized));
                    break;
                }
                Ok(_) => {
                    let owned = match String::from_utf8(std::mem::take(&mut buf)) {
                        Ok(s) => s,
                        Err(e) => {
                            let bytes = e.into_bytes();
                            let lossy = String::from_utf8_lossy(&bytes).into_owned();
                            buf = bytes;
                            buf.clear();
                            lossy
                        }
                    };
                    if line_tx.send(Ok(owned)).is_err() {
                        break;
                    }
                }
                Err(err) => {
                    let _ = line_tx.send(Err(LineReadError::Io(err.to_string())));
                    break;
                }
            }
        }
    });
    (line_rx, reader_stop)
}

/// Converts completed tool calls from [`crate::gateway::accumulate::EventAccumulator`]
/// into legacy OpenAI-shaped JSON objects while preserving `thoughtSignature`,
/// `itemId`, and verbatim `rawArguments` (never coercing `InvalidRaw` into `{}`).
pub(super) fn completed_tool_calls_to_json(calls: Vec<CompletedToolCall>) -> Vec<Value> {
    calls
        .into_iter()
        .map(|tc| {
            let mut obj = json!({
                "id": tc.id,
                "type": "function",
                "function": {
                    "name": tc.name,
                }
            });
            match tc.arguments {
                ToolCallArguments::Parsed(val) => {
                    obj["function"]["arguments"] = Value::String(
                        serde_json::to_string(&val).unwrap_or_else(|_| "{}".to_owned()),
                    );
                }
                ToolCallArguments::InvalidRaw { raw, error } => {
                    obj["rawArguments"] = Value::String(raw);
                    obj["rawArgumentsError"] = Value::String(error);
                }
            }
            if let Some(sig) = tc.thought_signature {
                obj["thoughtSignature"] = Value::String(sig);
            }
            if let Some(item_id) = tc.item_id {
                obj["itemId"] = Value::String(item_id);
            }
            obj
        })
        .collect()
}
