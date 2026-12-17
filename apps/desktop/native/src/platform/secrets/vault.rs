//! Authenticated loopback bridge between the Bun sidecar and the OS keychain.
//!
//! The sidecar receives `OPENAGENT_VAULT_URL`/`OPENAGENT_VAULT_TOKEN` on spawn
//! and performs `GET`/`PUT`/`DELETE` on `/secrets/{providerId}`. The bridge never
//! exposes a route that returns the vault token itself.

use std::net::SocketAddr;
use std::sync::Arc;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Mutex, RwLock, oneshot};

use crate::contracts::{TypedError, TypedErrorCode};
use crate::platform::secrets::keychain::{SecretStore, VaultSecretPayload};
use crate::platform::secrets::token::generate_session_token;

const MAX_REQUEST_BYTES: usize = 256 * 1024;
const LOOPBACK_ADDR: SocketAddr =
    SocketAddr::new(std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST), 0);

/// Loopback credential bridge owned by the native host thread.
pub struct VaultServer {
    port: u16,
    token: Arc<RwLock<String>>,
    shutdown_tx: Mutex<Option<oneshot::Sender<()>>>,
    listener_task: Mutex<Option<tokio::task::JoinHandle<()>>>,
}

impl VaultServer {
    /// Binds an ephemeral loopback port.
    pub async fn start(store: Arc<dyn SecretStore>) -> Result<Self, TypedError> {
        Self::start_bound(store, LOOPBACK_ADDR).await
    }

    /// Binds an explicit address. Production always uses [`Self::start`]; the
    /// explicit form lets the host report a bind failure deterministically.
    pub async fn start_bound(
        store: Arc<dyn SecretStore>,
        bind_addr: SocketAddr,
    ) -> Result<Self, TypedError> {
        let initial_token = generate_session_token()?;
        let token = Arc::new(RwLock::new(initial_token));
        let listener = TcpListener::bind(bind_addr).await.map_err(|error| {
            TypedError::new(
                TypedErrorCode::VaultStartupFailed,
                format!("Failed to bind {bind_addr} vault listener: {error}"),
            )
        })?;

        let port = listener
            .local_addr()
            .map_err(|error| {
                TypedError::new(
                    TypedErrorCode::VaultStartupFailed,
                    format!("Failed to read bound vault port: {error}"),
                )
            })?
            .port();

        let (shutdown_tx, mut shutdown_rx) = oneshot::channel::<()>();
        let loop_token = token.clone();

        let listener_task = tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut shutdown_rx => break,
                    accept_result = listener.accept() => {
                        match accept_result {
                            Ok((stream, _addr)) => {
                                let connection_token = loop_token.clone();
                                let connection_store = store.clone();
                                tokio::spawn(async move {
                                    handle_connection(stream, connection_token, connection_store).await;
                                });
                            }
                            Err(_) => break,
                        }
                    }
                }
            }
        });

        Ok(Self {
            port,
            token,
            shutdown_tx: Mutex::new(Some(shutdown_tx)),
            listener_task: Mutex::new(Some(listener_task)),
        })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    pub async fn current_token(&self) -> String {
        self.token.read().await.clone()
    }

    /// Replaces the bearer secret. Called before every child spawn so a crashed
    /// and restarted sidecar never reuses the previous credential.
    pub async fn rotate_token(&self) -> Result<String, TypedError> {
        let next = generate_session_token()?;
        let mut guard = self.token.write().await;
        *guard = next.clone();
        Ok(next)
    }

    /// Stops accepting connections and waits for the listener to close.
    ///
    /// Awaiting the accept task guarantees the socket is gone when this returns,
    /// so a test or a quit path never races a still-open loopback port.
    pub async fn shutdown(&self) {
        let sender = {
            let mut guard = self.shutdown_tx.lock().await;
            guard.take()
        };
        if let Some(sender) = sender {
            let _ = sender.send(());
        }

        let task = {
            let mut guard = self.listener_task.lock().await;
            guard.take()
        };
        if let Some(task) = task {
            let _ = task.await;
        }
    }
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() || left.is_empty() {
        return false;
    }
    let mut diff: u8 = 0;
    for (left_byte, right_byte) in left.iter().zip(right.iter()) {
        diff |= left_byte ^ right_byte;
    }
    diff == 0
}

fn is_valid_provider_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    if bytes.is_empty() || bytes.len() > 64 {
        return false;
    }
    let first = match bytes.first() {
        Some(byte) => *byte,
        None => return false,
    };
    if !(first.is_ascii_lowercase() || first.is_ascii_digit()) {
        return false;
    }
    bytes.iter().all(|byte| {
        byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'.' | b'_' | b'-')
    })
}

async fn write_json_response(stream: &mut TcpStream, status: u16, reason: &str, body: &str) {
    let payload = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(payload.as_bytes()).await;
    let _ = stream.shutdown().await;
}

async fn handle_connection(
    mut stream: TcpStream,
    token_lock: Arc<RwLock<String>>,
    store: Arc<dyn SecretStore>,
) {
    let mut buffer = Vec::with_capacity(2048);
    let mut chunk = [0_u8; 2048];

    let header_end = loop {
        match stream.read(&mut chunk).await {
            Ok(0) => return,
            Ok(read) => {
                if buffer.len().saturating_add(read) > MAX_REQUEST_BYTES {
                    write_json_response(
                        &mut stream,
                        400,
                        "Bad Request",
                        r#"{"error":{"code":"PAYLOAD_TOO_LARGE","message":"Request exceeds size limit"}}"#,
                    )
                    .await;
                    return;
                }
                buffer.extend_from_slice(chunk.get(..read).unwrap_or(&[]));
                if let Some(position) = find_subsequence(&buffer, b"\r\n\r\n") {
                    break position;
                }
            }
            Err(_) => return,
        }
    };

    let head_bytes = buffer.get(..header_end).unwrap_or(&[]);
    let head = match std::str::from_utf8(head_bytes) {
        Ok(text) => text,
        Err(_) => {
            write_json_response(
                &mut stream,
                400,
                "Bad Request",
                r#"{"error":{"code":"INVALID_REQUEST","message":"Malformed UTF-8 headers"}}"#,
            )
            .await;
            return;
        }
    };

    let mut lines = head.lines();
    let request_line = match lines.next() {
        Some(line) => line,
        None => return,
    };

    let mut request_parts = request_line.split_whitespace();
    let method = match request_parts.next() {
        Some(part) => part.to_string(),
        None => return,
    };
    let path = match request_parts.next() {
        Some(part) => part.to_string(),
        None => return,
    };

    let mut auth_header: Option<String> = None;
    let mut content_length: usize = 0;
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            let trimmed_name = name.trim();
            if trimmed_name.eq_ignore_ascii_case("authorization") {
                auth_header = Some(value.trim().to_string());
            } else if trimmed_name.eq_ignore_ascii_case("content-length") {
                content_length = value.trim().parse::<usize>().unwrap_or(0);
            }
        }
    }

    if content_length > MAX_REQUEST_BYTES {
        write_json_response(
            &mut stream,
            400,
            "Bad Request",
            r#"{"error":{"code":"PAYLOAD_TOO_LARGE","message":"Request body too large"}}"#,
        )
        .await;
        return;
    }

    let body_start = header_end + 4;
    while buffer.len().saturating_sub(body_start) < content_length {
        match stream.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            Ok(read) => {
                buffer.extend_from_slice(chunk.get(..read).unwrap_or(&[]));
                if buffer.len().saturating_sub(body_start) >= content_length {
                    break;
                }
            }
        }
    }

    let expected_token = token_lock.read().await.clone();
    let provided = auth_header
        .as_deref()
        .and_then(|value| value.strip_prefix("Bearer "))
        .unwrap_or("");
    if !constant_time_eq(provided.as_bytes(), expected_token.as_bytes()) {
        write_json_response(
            &mut stream,
            401,
            "Unauthorized",
            r#"{"error":{"code":"UNAUTHORIZED","message":"Missing or invalid vault token"}}"#,
        )
        .await;
        return;
    }

    let provider_id = match path.strip_prefix("/secrets/") {
        Some(id) if is_valid_provider_id(id) => id,
        _ => {
            let status_code = if path.starts_with("/secrets/") {
                400
            } else {
                404
            };
            let reason = if status_code == 400 {
                "Bad Request"
            } else {
                "Not Found"
            };
            let code = if status_code == 400 {
                "INVALID_PROVIDER_ID"
            } else {
                "NOT_FOUND"
            };
            write_json_response(
                &mut stream,
                status_code,
                reason,
                &format!(
                    r#"{{"error":{{"code":"{code}","message":"Invalid vault route or providerId"}}}}"#
                ),
            )
            .await;
            return;
        }
    };

    match method.as_str() {
        "GET" => match store.get(provider_id) {
            Ok(secret) => {
                let json = serde_json::json!({ "secret": secret }).to_string();
                write_json_response(&mut stream, 200, "OK", &json).await;
            }
            Err(error) => {
                let json = serde_json::json!({ "error": error }).to_string();
                write_json_response(&mut stream, 500, "Internal Server Error", &json).await;
            }
        },
        "PUT" => {
            let body_slice = buffer
                .get(body_start..body_start.saturating_add(content_length))
                .unwrap_or(&[]);
            let payload: VaultSecretPayload = match serde_json::from_slice(body_slice) {
                Ok(parsed) => parsed,
                Err(error) => {
                    let json = serde_json::json!({
                        "error": {
                            "code": "INVALID_JSON",
                            "message": format!("Invalid secret JSON payload: {error}")
                        }
                    })
                    .to_string();
                    write_json_response(&mut stream, 400, "Bad Request", &json).await;
                    return;
                }
            };
            match store.set(provider_id, &payload) {
                Ok(()) => write_json_response(&mut stream, 200, "OK", r#"{"stored":true}"#).await,
                Err(error) => {
                    let json = serde_json::json!({ "error": error }).to_string();
                    write_json_response(&mut stream, 500, "Internal Server Error", &json).await;
                }
            }
        }
        "DELETE" => match store.delete(provider_id) {
            Ok(()) => write_json_response(&mut stream, 200, "OK", r#"{"deleted":true}"#).await,
            Err(error) => {
                let json = serde_json::json!({ "error": error }).to_string();
                write_json_response(&mut stream, 500, "Internal Server Error", &json).await;
            }
        },
        _ => {
            write_json_response(
                &mut stream,
                405,
                "Method Not Allowed",
                r#"{"error":{"code":"METHOD_NOT_ALLOWED","message":"Method not allowed"}}"#,
            )
            .await;
        }
    }
}

fn find_subsequence(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}
