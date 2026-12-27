//! Scripted loopback HTTP test server for `gateway::client` integration tests.
//!
//! Uses `std::net::TcpListener` on `127.0.0.1:0` with non-blocking sockets so
//! every behavior (hangs, stalls, keepalives, redirects, abrupt disconnects)
//! honors cooperative shutdown and never hangs on [`Drop`].

use std::collections::VecDeque;
use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const POLL_SLICE: Duration = Duration::from_millis(5);
const MAX_REQUEST_BYTES: usize = 64 * 1024;

/// Observable lifecycle milestone emitted by [`MockServer`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum MockMilestone {
    /// A client completed a TCP handshake with the listener.
    ListenerConnected,
    /// Raw HTTP request headers were read from the socket.
    RequestReceived(String),
    /// HTTP response headers were flushed to the socket.
    HeadersSent,
    /// Cumulative number of SSE or keepalive frames flushed so far.
    FramesSent(usize),
    /// The connection was closed by the peer or server.
    ConnectionClosed,
}

/// Scripted per-connection response behavior consumed in FIFO order.
#[derive(Clone, Debug)]
pub(crate) enum MockBehavior {
    /// Send a single HTTP response with explicit status, headers, and body.
    Response {
        status: u16,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
    },
    /// Stream SSE byte frames separated by `frame_delay`.
    SseFrames {
        frames: Vec<Vec<u8>>,
        frame_delay: Duration,
        close_after: bool,
    },
    /// Send an HTTP redirect pointing at `location`.
    Redirect { status: u16, location: String },
    /// Accept the TCP connection and hold it open without reading or replying.
    AcceptAndHang,
    /// Read the HTTP request headers, emit `RequestReceived`, and hold open without replying.
    ReadThenHang,
    /// Send headers and optional initial body bytes, then stall.
    HeadersThenStall {
        status: u16,
        initial_body: Vec<u8>,
        stall_duration: Duration,
    },
    /// Stream `count` SSE `: keepalive\n\n` comments separated by `interval`.
    KeepaliveStream {
        count: usize,
        interval: Duration,
        final_frame: Option<Vec<u8>>,
    },
    /// Stream SSE byte frames encoded with HTTP chunked transfer encoding,
    /// splitting bytes across `chunk_size` boundaries to exercise carryover.
    ChunkedSseFrames {
        frames: Vec<Vec<u8>>,
        chunk_size: usize,
        frame_delay: Duration,
    },
    /// Send incomplete chunked headers and immediately drop the socket.
    AbruptDisconnect,
}

/// Scripted loopback HTTP server running on a background thread.
pub(crate) struct MockServer {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    connections: Arc<AtomicUsize>,
    rx: Mutex<mpsc::Receiver<MockMilestone>>,
    accept_thread: Option<JoinHandle<()>>,
}

impl MockServer {
    /// Starts a loopback server executing `behaviors` sequentially per connection.
    pub(crate) fn start(behaviors: Vec<MockBehavior>) -> std::io::Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let addr = listener.local_addr()?;
        listener.set_nonblocking(true)?;

        let stop = Arc::new(AtomicBool::new(false));
        let connections = Arc::new(AtomicUsize::new(0));
        let (tx, rx) = mpsc::channel();
        let queue = Arc::new(Mutex::new(VecDeque::from(behaviors)));

        let stop_bg = Arc::clone(&stop);
        let conn_bg = Arc::clone(&connections);
        let accept_thread = thread::spawn(move || {
            let mut workers: Vec<JoinHandle<()>> = Vec::new();
            while !stop_bg.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        conn_bg.fetch_add(1, Ordering::AcqRel);
                        let _ = tx.send(MockMilestone::ListenerConnected);
                        let behavior = queue
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner)
                            .pop_front();
                        let tx_w = tx.clone();
                        let stop_w = Arc::clone(&stop_bg);
                        workers.push(thread::spawn(move || {
                            handle_connection(stream, behavior, &tx_w, &stop_w);
                        }));
                    }
                    Err(err) if err.kind() == ErrorKind::WouldBlock => {
                        thread::sleep(POLL_SLICE);
                    }
                    Err(_) => break,
                }
            }
            for worker in workers {
                let _ = worker.join();
            }
        });

        Ok(Self {
            addr,
            stop,
            connections,
            rx: Mutex::new(rx),
            accept_thread: Some(accept_thread),
        })
    }

    /// Returns the bound loopback socket address.
    pub(crate) fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// Returns an OpenAI-compatible base URL (`http://<addr>/v1`).
    pub(crate) fn base_url(&self) -> String {
        format!("http://{}/v1", self.addr)
    }

    /// Waits up to `timeout` for a milestone matching `pred`.
    pub(crate) fn wait_for<F>(&self, timeout: Duration, mut pred: F) -> Option<MockMilestone>
    where
        F: FnMut(&MockMilestone) -> bool,
    {
        let deadline = Instant::now() + timeout;
        let rx = self.rx.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return None;
            }
            let milestone = rx.recv_timeout(remaining).ok()?;
            if pred(&milestone) {
                return Some(milestone);
            }
        }
    }

    /// Returns the total number of TCP connections accepted so far.
    pub(crate) fn connection_count(&self) -> usize {
        self.connections.load(Ordering::Acquire)
    }
}

impl Drop for MockServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(handle) = self.accept_thread.take() {
            let _ = handle.join();
        }
    }
}

fn handle_connection(
    mut stream: TcpStream,
    behavior: Option<MockBehavior>,
    tx: &mpsc::Sender<MockMilestone>,
    stop: &AtomicBool,
) {
    let _ = stream.set_nonblocking(true);
    let Some(behavior) = behavior else {
        let _ = tx.send(MockMilestone::ConnectionClosed);
        return;
    };

    if matches!(behavior, MockBehavior::AcceptAndHang) {
        wait_for_peer_close(&mut stream, None, stop);
        let _ = tx.send(MockMilestone::ConnectionClosed);
        return;
    }

    let Some(req) = read_request_headers(&mut stream, stop) else {
        let _ = tx.send(MockMilestone::ConnectionClosed);
        return;
    };
    let _ = tx.send(MockMilestone::RequestReceived(req));

    match behavior {
        MockBehavior::Response {
            status,
            headers,
            body,
        } => {
            let mut head = format!(
                "HTTP/1.1 {status} {}\r\ncontent-length: {}\r\nconnection: close\r\n",
                reason_phrase(status),
                body.len()
            );
            for (name, value) in headers {
                head.push_str(&name);
                head.push_str(": ");
                head.push_str(&value);
                head.push_str("\r\n");
            }
            head.push_str("\r\n");
            if write_all_nb(&mut stream, head.as_bytes(), stop) {
                let _ = tx.send(MockMilestone::HeadersSent);
                let _ = write_all_nb(&mut stream, &body, stop);
            }
            let _ = stream.flush();
            drop(stream);
            let _ = tx.send(MockMilestone::ConnectionClosed);
        }
        MockBehavior::Redirect { status, location } => {
            let resp = format!(
                "HTTP/1.1 {status} {}\r\nLocation: {location}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
                reason_phrase(status)
            );
            if write_all_nb(&mut stream, resp.as_bytes(), stop) {
                let _ = tx.send(MockMilestone::HeadersSent);
            }
            let _ = stream.flush();
            drop(stream);
            let _ = tx.send(MockMilestone::ConnectionClosed);
        }
        MockBehavior::SseFrames {
            frames,
            frame_delay,
            close_after,
        } => {
            let head = b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncache-control: no-cache\r\nconnection: close\r\n\r\n";
            if write_all_nb(&mut stream, head, stop) {
                let _ = tx.send(MockMilestone::HeadersSent);
                for (idx, frame) in frames.iter().enumerate() {
                    if !write_all_nb(&mut stream, frame, stop) {
                        break;
                    }
                    let _ = tx.send(MockMilestone::FramesSent(idx + 1));
                    if idx + 1 < frames.len()
                        && !frame_delay.is_zero()
                        && wait_for_peer_close(&mut stream, Some(frame_delay), stop)
                    {
                        break;
                    }
                }
            }
            if !close_after {
                wait_for_peer_close(&mut stream, None, stop);
            }
            drop(stream);
            let _ = tx.send(MockMilestone::ConnectionClosed);
        }
        MockBehavior::HeadersThenStall {
            status,
            initial_body,
            stall_duration,
        } => {
            let head = format!(
                "HTTP/1.1 {status} {}\r\ncontent-type: text/event-stream\r\ncache-control: no-cache\r\nconnection: close\r\n\r\n",
                reason_phrase(status)
            );
            if write_all_nb(&mut stream, head.as_bytes(), stop) {
                let _ = tx.send(MockMilestone::HeadersSent);
                if !initial_body.is_empty() {
                    let _ = write_all_nb(&mut stream, &initial_body, stop);
                }
                wait_for_peer_close(&mut stream, Some(stall_duration), stop);
            }
            drop(stream);
            let _ = tx.send(MockMilestone::ConnectionClosed);
        }
        MockBehavior::KeepaliveStream {
            count,
            interval,
            final_frame,
        } => {
            let head = b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncache-control: no-cache\r\nconnection: close\r\n\r\n";
            let mut aborted = !write_all_nb(&mut stream, head, stop);
            if !aborted {
                let _ = tx.send(MockMilestone::HeadersSent);
                for idx in 0..count {
                    if !write_all_nb(&mut stream, b": keepalive\n\n", stop) {
                        aborted = true;
                        break;
                    }
                    let _ = tx.send(MockMilestone::FramesSent(idx + 1));
                    if !interval.is_zero() && wait_for_peer_close(&mut stream, Some(interval), stop)
                    {
                        aborted = true;
                        break;
                    }
                }
                if !aborted
                    && let Some(frame) = final_frame
                    && write_all_nb(&mut stream, &frame, stop)
                {
                    let _ = tx.send(MockMilestone::FramesSent(count + 1));
                }
            }
            drop(stream);
            let _ = tx.send(MockMilestone::ConnectionClosed);
        }
        MockBehavior::ChunkedSseFrames {
            frames,
            chunk_size,
            frame_delay,
        } => {
            let head = b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ntransfer-encoding: chunked\r\ncache-control: no-cache\r\nconnection: close\r\n\r\n";
            let part_len = chunk_size.max(1);
            let mut aborted = !write_all_nb(&mut stream, head, stop);
            if !aborted {
                let _ = tx.send(MockMilestone::HeadersSent);
                for (idx, frame) in frames.iter().enumerate() {
                    for part in frame.chunks(part_len) {
                        let mut chunk = format!("{:x}\r\n", part.len()).into_bytes();
                        chunk.extend_from_slice(part);
                        chunk.extend_from_slice(b"\r\n");
                        if !write_all_nb(&mut stream, &chunk, stop) {
                            aborted = true;
                            break;
                        }
                    }
                    if aborted {
                        break;
                    }
                    let _ = tx.send(MockMilestone::FramesSent(idx + 1));
                    if idx + 1 < frames.len()
                        && !frame_delay.is_zero()
                        && wait_for_peer_close(&mut stream, Some(frame_delay), stop)
                    {
                        aborted = true;
                        break;
                    }
                }
                if !aborted {
                    let _ = write_all_nb(&mut stream, b"0\r\n\r\n", stop);
                }
            }
            drop(stream);
            let _ = tx.send(MockMilestone::ConnectionClosed);
        }
        MockBehavior::AbruptDisconnect => {
            let head =
                b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ntransfer-encoding: chunked\r\n\r\n";
            if write_all_nb(&mut stream, head, stop) {
                let _ = tx.send(MockMilestone::HeadersSent);
            }
            drop(stream);
            let _ = tx.send(MockMilestone::ConnectionClosed);
        }
        MockBehavior::AcceptAndHang | MockBehavior::ReadThenHang => {
            wait_for_peer_close(&mut stream, None, stop);
            drop(stream);
            let _ = tx.send(MockMilestone::ConnectionClosed);
        }
    }
}

fn read_request_headers(stream: &mut TcpStream, stop: &AtomicBool) -> Option<String> {
    let mut buf = Vec::new();
    let mut chunk = [0_u8; 1024];
    let deadline = Instant::now() + Duration::from_secs(5);
    while !stop.load(Ordering::Acquire) && Instant::now() < deadline {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                let remaining = MAX_REQUEST_BYTES.saturating_sub(buf.len());
                buf.extend_from_slice(&chunk[..n.min(remaining)]);
                if buf.windows(4).any(|w| w == b"\r\n\r\n") || buf.len() >= MAX_REQUEST_BYTES {
                    return Some(String::from_utf8_lossy(&buf).into_owned());
                }
            }
            Err(err) if err.kind() == ErrorKind::WouldBlock => {
                thread::sleep(POLL_SLICE);
            }
            Err(_) => return None,
        }
    }
    (!buf.is_empty()).then(|| String::from_utf8_lossy(&buf).into_owned())
}

fn write_all_nb(stream: &mut TcpStream, data: &[u8], stop: &AtomicBool) -> bool {
    let mut offset = 0_usize;
    let deadline = Instant::now() + Duration::from_secs(5);
    while offset < data.len() && !stop.load(Ordering::Acquire) && Instant::now() < deadline {
        match stream.write(&data[offset..]) {
            Ok(0) => return false,
            Ok(n) => offset += n,
            Err(err) if err.kind() == ErrorKind::WouldBlock => {
                thread::sleep(POLL_SLICE);
            }
            Err(_) => return false,
        }
    }
    if offset < data.len() {
        return false;
    }
    let _ = stream.flush();
    true
}

/// Returns `true` if `stop` fired or the peer closed/reset the connection
/// before `timeout` elapsed.
fn wait_for_peer_close(
    stream: &mut TcpStream,
    timeout: Option<Duration>,
    stop: &AtomicBool,
) -> bool {
    let deadline = timeout.map(|d| Instant::now() + d);
    let mut probe = [0_u8; 1];
    while !stop.load(Ordering::Acquire) {
        if let Some(dl) = deadline
            && Instant::now() >= dl
        {
            return false;
        }
        match stream.read(&mut probe) {
            Ok(0) => return true,
            Ok(_) => {}
            Err(err) if err.kind() == ErrorKind::WouldBlock => {
                let sleep_for = deadline.map_or(POLL_SLICE, |dl| {
                    POLL_SLICE.min(dl.saturating_duration_since(Instant::now()))
                });
                if !sleep_for.is_zero() {
                    thread::sleep(sleep_for);
                }
            }
            Err(_) => return true,
        }
    }
    true
}

const fn reason_phrase(status: u16) -> &'static str {
    match status {
        200 => "OK",
        204 => "No Content",
        301 => "Moved Permanently",
        302 => "Found",
        303 => "See Other",
        307 => "Temporary Redirect",
        308 => "Permanent Redirect",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        422 => "Unprocessable Entity",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        _ => "Status",
    }
}
