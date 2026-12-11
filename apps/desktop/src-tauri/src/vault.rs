use std::sync::Arc;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{oneshot, Mutex, RwLock};

use crate::error::{TypedError, TypedErrorCode};
use crate::keychain::{SecretStore, VaultSecretPayload};
use crate::token::generate_session_token;

const MAX_REQUEST_BYTES: usize = 256 * 1024;

pub struct VaultServer {
    port: u16,
    token: Arc<RwLock<String>>,
    shutdown_tx: Mutex<Option<oneshot::Sender<()>>>,
}

impl VaultServer {
    pub async fn start(store: Arc<dyn SecretStore>) -> Result<Self, TypedError> {
        let initial_token = generate_session_token()?;
        let token = Arc::new(RwLock::new(initial_token));
        let listener = TcpListener::bind("127.0.0.1:0").await.map_err(|err| {
            TypedError::new(
                TypedErrorCode::VaultStartupFailed,
                format!("Failed to bind 127.0.0.1 vault listener: {err}"),
            )
        })?;

        let port = listener
            .local_addr()
            .map_err(|err| {
                TypedError::new(
                    TypedErrorCode::VaultStartupFailed,
                    format!("Failed to read bound vault port: {err}"),
                )
            })?
            .port();

        let (shutdown_tx, mut shutdown_rx) = oneshot::channel::<()>();
        let loop_token = token.clone();
        let loop_store = store;

        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut shutdown_rx => {
                        break;
                    }
                    accept_res = listener.accept() => {
                        match accept_res {
                            Ok((stream, _addr)) => {
                                let conn_token = loop_token.clone();
                                let conn_store = loop_store.clone();
                                tokio::spawn(async move {
                                    handle_connection(stream, conn_token, conn_store).await;
                                });
                            }
                            Err(_) => {
                                break;
                            }
                        }
                    }
                }
            }
        });

        Ok(Self {
            port,
            token,
            shutdown_tx: Mutex::new(Some(shutdown_tx)),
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

    pub async fn rotate_token(&self) -> Result<String, TypedError> {
        let next = generate_session_token()?;
        let mut guard = self.token.write().await;
        *guard = next.clone();
        Ok(next)
    }

    pub async fn shutdown(&self) {
        let tx = {
            let mut guard = self.shutdown_tx.lock().await;
            guard.take()
        };
        if let Some(sender) = tx {
            let _ = sender.send(());
        }
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() || a.is_empty() {
        return false;
    }
    let mut diff: u8 = 0;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn is_valid_provider_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    if bytes.is_empty() || bytes.len() > 64 {
        return false;
    }
    let first = match bytes.first() {
        Some(b) => *b,
        None => return false,
    };
    if !(first.is_ascii_lowercase() || first.is_ascii_digit()) {
        return false;
    }
    bytes
        .iter()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-'))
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
    let mut buf = Vec::with_capacity(2048);
    let mut temp = [0_u8; 2048];

    let header_end = loop {
        match stream.read(&mut temp).await {
            Ok(0) => return,
            Ok(n) => {
                if buf.len().saturating_add(n) > MAX_REQUEST_BYTES {
                    write_json_response(
                        &mut stream,
                        400,
                        "Bad Request",
                        r#"{"error":{"code":"PAYLOAD_TOO_LARGE","message":"Request exceeds size limit"}}"#,
                    )
                    .await;
                    return;
                }
                buf.extend_from_slice(temp.get(..n).unwrap_or(&[]));
                if let Some(pos) = find_subsequence(&buf, b"\r\n\r\n") {
                    break pos;
                }
            }
            Err(_) => return,
        }
    };

    let head_bytes = buf.get(..header_end).unwrap_or(&[]);
    let head_str = match std::str::from_utf8(head_bytes) {
        Ok(s) => s,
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

    let mut lines = head_str.lines();
    let request_line = match lines.next() {
        Some(l) => l,
        None => return,
    };

    let mut req_parts = request_line.split_whitespace();
    let method = match req_parts.next() {
        Some(m) => m.to_string(),
        None => return,
    };
    let path = match req_parts.next() {
        Some(p) => p.to_string(),
        None => return,
    };

    let mut auth_header: Option<String> = None;
    let mut content_length: usize = 0;
    for line in lines {
        if let Some((name, val)) = line.split_once(':') {
            let trimmed_name = name.trim();
            if trimmed_name.eq_ignore_ascii_case("authorization") {
                auth_header = Some(val.trim().to_string());
            } else if trimmed_name.eq_ignore_ascii_case("content-length") {
                content_length = val.trim().parse::<usize>().unwrap_or(0);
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
    while buf.len().saturating_sub(body_start) < content_length {
        match stream.read(&mut temp).await {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                buf.extend_from_slice(temp.get(..n).unwrap_or(&[]));
                if buf.len().saturating_sub(body_start) >= content_length {
                    break;
                }
            }
        }
    }

    let expected_token = token_lock.read().await.clone();
    let provided = auth_header
        .as_deref()
        .and_then(|v| v.strip_prefix("Bearer "))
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
                &format!(r#"{{"error":{{"code":"{code}","message":"Invalid vault route or providerId"}}}}"#),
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
            Err(err) => {
                let json = serde_json::json!({ "error": err }).to_string();
                write_json_response(&mut stream, 500, "Internal Server Error", &json).await;
            }
        },
        "PUT" => {
            let body_slice = buf
                .get(body_start..body_start.saturating_add(content_length))
                .unwrap_or(&[]);
            let payload: VaultSecretPayload = match serde_json::from_slice(body_slice) {
                Ok(p) => p,
                Err(err) => {
                    let json = serde_json::json!({
                        "error": {
                            "code": "INVALID_JSON",
                            "message": format!("Invalid secret JSON payload: {err}")
                        }
                    })
                    .to_string();
                    write_json_response(&mut stream, 400, "Bad Request", &json).await;
                    return;
                }
            };
            match store.set(provider_id, &payload) {
                Ok(()) => write_json_response(&mut stream, 200, "OK", r#"{"stored":true}"#).await,
                Err(err) => {
                    let json = serde_json::json!({ "error": err }).to_string();
                    write_json_response(&mut stream, 500, "Internal Server Error", &json).await;
                }
            }
        }
        "DELETE" => match store.delete(provider_id) {
            Ok(()) => write_json_response(&mut stream, 200, "OK", r#"{"deleted":true}"#).await,
            Err(err) => {
                let json = serde_json::json!({ "error": err }).to_string();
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
    haystack.windows(needle.len()).position(|w| w == needle)
}
