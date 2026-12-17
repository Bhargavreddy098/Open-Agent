//! Streaming SSE transport for chat and agent runs.
//!
//! The chat and agent endpoints answer with `text/event-stream` and no
//! `Content-Length`, so Bun frames them with `Transfer-Encoding: chunked`. This
//! module owns the incremental pieces: parsing the response head, decoding
//! chunked bodies, and driving one authenticated stream read to completion.

use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::contracts::{ConnectionProvider, SidecarConnection};
use crate::transport::TransportError;
use crate::transport::TransportErrorCode;
use crate::transport::sse::{SseEvent, SseParser};

/// Ceiling for the buffered response head.
const MAX_HEAD_BYTES: usize = 64 * 1024;
/// Ceiling for establishing the loopback TCP connection and sending the request.
const STREAM_CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

/// Head of a streamed HTTP response.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamHead {
    pub status: u16,
    pub chunked: bool,
}

/// Parses the response head, returning it with the body offset once complete.
///
/// The head is not necessarily complete on the first read, so the caller keeps
/// buffering until this returns `Some`.
pub fn parse_stream_head(buffer: &[u8]) -> Option<(StreamHead, usize)> {
    let split = buffer.windows(4).position(|window| window == b"\r\n\r\n")?;
    let head = std::str::from_utf8(&buffer[..split]).ok()?;
    let mut lines = head.lines();
    let status_line = lines.next()?;
    let status = status_line.split_whitespace().nth(1)?.parse::<u16>().ok()?;
    let chunked = lines.any(|line| {
        let lower = line.to_ascii_lowercase();
        lower.starts_with("transfer-encoding:") && lower.contains("chunked")
    });
    Some((StreamHead { status, chunked }, split + 4))
}

/// Incremental decoder for `Transfer-Encoding: chunked` bodies.
///
/// The decoder is pure: it accepts arbitrary byte slices and yields only the
/// decoded payload, keeping a partial size line or chunk buffered.
#[derive(Debug, Default)]
pub struct ChunkedDecoder {
    buffer: Vec<u8>,
    remaining: usize,
    finished: bool,
}

impl ChunkedDecoder {
    /// True once the zero-length terminating chunk was seen.
    pub fn is_finished(&self) -> bool {
        self.finished
    }

    /// Feeds raw bytes and returns whatever payload is now complete.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<u8> {
        if self.finished {
            return Vec::new();
        }
        self.buffer.extend_from_slice(bytes);
        let mut out = Vec::new();

        loop {
            if self.remaining == 0 {
                let Some(line_end) = find_crlf(&self.buffer) else {
                    break;
                };
                let line = String::from_utf8_lossy(&self.buffer[..line_end]).to_string();
                self.buffer.drain(..line_end + 2);
                let size_text = line.split(';').next().unwrap_or("").trim().to_owned();
                let size = usize::from_str_radix(&size_text, 16).unwrap_or(0);
                if size == 0 {
                    self.finished = true;
                    break;
                }
                self.remaining = size;
            }

            if self.buffer.is_empty() {
                break;
            }
            let take = self.remaining.min(self.buffer.len());
            out.extend(self.buffer.drain(..take));
            self.remaining -= take;
            if self.remaining == 0 && self.buffer.starts_with(b"\r\n") {
                self.buffer.drain(..2);
            }
        }
        out
    }
}

fn find_crlf(buffer: &[u8]) -> Option<usize> {
    buffer.windows(2).position(|window| window == b"\r\n")
}

/// Opens an authenticated SSE request and delivers each parsed event.
///
/// The future resolves when the stream ends, the sidecar closes, or `cancel`
/// fires. Cancellation is the caller's: this function only stops reading, so an
/// agent run must also be cancelled server-side.
pub async fn stream_sse<F>(
    provider: &dyn ConnectionProvider,
    method: &str,
    path: &str,
    body: Option<&str>,
    mut cancel: tokio::sync::oneshot::Receiver<()>,
    mut on_event: F,
) -> Result<(), TransportError>
where
    F: FnMut(SseEvent),
{
    let connection = provider
        .current_connection()
        .map_err(|error| TransportError::new(TransportErrorCode::NotRunning, error.message))?;

    let mut active_connection = connection.clone();
    let mut retried_auth = false;

    loop {
        match stream_once(
            &active_connection,
            method,
            path,
            body,
            &mut cancel,
            &mut on_event,
        )
        .await
        {
            Ok(()) => return Ok(()),
            Err(error)
                if !retried_auth
                    && error.code == TransportErrorCode::Http
                    && error.status == Some(401) =>
            {
                retried_auth = true;
                let refreshed = provider.current_connection().map_err(|err| {
                    TransportError::new(TransportErrorCode::NotRunning, err.message)
                })?;
                if refreshed.token == active_connection.token
                    && refreshed.base_url == active_connection.base_url
                {
                    return Err(error);
                }
                active_connection = refreshed;
            }
            Err(error) => return Err(error),
        }
    }
}

async fn stream_once<F>(
    connection: &SidecarConnection,
    method: &str,
    path: &str,
    body: Option<&str>,
    cancel: &mut tokio::sync::oneshot::Receiver<()>,
    on_event: &mut F,
) -> Result<(), TransportError>
where
    F: FnMut(SseEvent),
{
    let address = connection
        .base_url
        .strip_prefix("http://")
        .ok_or_else(|| {
            TransportError::new(
                TransportErrorCode::Network,
                "Sidecar base URL must use http:// on loopback",
            )
        })?
        .to_owned();

    let mut request = format!(
        "{method} {path} HTTP/1.1\r\nHost: {address}\r\nAuthorization: Bearer {}\r\nAccept: text/event-stream\r\nConnection: close\r\n",
        connection.token
    );
    if let Some(payload) = body {
        request.push_str("Content-Type: application/json\r\n");
        request.push_str(&format!("Content-Length: {}\r\n", payload.len()));
    }
    request.push_str("\r\n");
    if let Some(payload) = body {
        request.push_str(payload);
    }

    let mut stream = tokio::time::timeout(STREAM_CONNECT_TIMEOUT, async {
        let mut socket = TcpStream::connect(&address).await.map_err(|error| {
            TransportError::new(
                TransportErrorCode::Network,
                format!("Failed to connect to the sidecar at {address}: {error}"),
            )
        })?;
        socket
            .write_all(request.as_bytes())
            .await
            .map_err(|error| {
                TransportError::new(
                    TransportErrorCode::Network,
                    format!("Failed to send the sidecar request: {error}"),
                )
            })?;
        Ok::<TcpStream, TransportError>(socket)
    })
    .await
    .map_err(|_| {
        TransportError::new(
            TransportErrorCode::Timeout,
            "Timed out connecting to the sidecar",
        )
    })??;

    let mut head_buffer: Vec<u8> = Vec::with_capacity(1024);
    let mut head: Option<StreamHead> = None;
    let mut decoder = ChunkedDecoder::default();
    let mut parser = SseParser::new();
    let mut read_buffer = [0_u8; 8192];

    loop {
        let read = tokio::select! {
            _ = &mut *cancel => return Ok(()),
            result = stream.read(&mut read_buffer) => result,
        };

        let read = match read {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) => {
                return Err(TransportError::new(
                    TransportErrorCode::Network,
                    format!("Failed to read the sidecar response: {error}"),
                ));
            }
        };

        let chunk = &read_buffer[..read];
        let payload: Vec<u8> = match head {
            None => {
                head_buffer.extend_from_slice(chunk);
                if head_buffer.len() > MAX_HEAD_BYTES {
                    return Err(TransportError::new(
                        TransportErrorCode::InvalidPayload,
                        "Sidecar response head exceeded the maximum accepted size",
                    ));
                }
                match parse_stream_head(&head_buffer) {
                    Some((parsed, offset)) => {
                        if !(200..300).contains(&parsed.status) {
                            let body = String::from_utf8_lossy(&head_buffer[offset..]).to_string();
                            return Err(TransportError::http(
                                parsed.status,
                                if body.trim().is_empty() {
                                    format!("Sidecar responded with HTTP {}", parsed.status)
                                } else {
                                    body
                                },
                            ));
                        }
                        let rest = head_buffer[offset..].to_vec();
                        head = Some(parsed);
                        if parsed.chunked {
                            decoder.feed(&rest)
                        } else {
                            rest
                        }
                    }
                    None => continue,
                }
            }
            Some(parsed) if parsed.chunked => decoder.feed(chunk),
            Some(_) => chunk.to_vec(),
        };

        for event in parser.feed(&payload) {
            on_event(event);
        }
        if parser.is_finished() {
            break;
        }
    }

    if let Some(event) = parser.finish() {
        on_event(event);
    }
    Ok(())
}
