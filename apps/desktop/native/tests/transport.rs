//! Transport contract tests: HTTP error mapping, payload validation, stale-token
//! retry, disconnect, and the SSE parser's frame/UTF-8/cancellation behaviour.
//!
//! These tests bind a real loopback listener in-process. They never spawn a
//! child process, so the architecture scan stays satisfied.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use openagent_native::contracts::{
    ProviderCatalogEntry, ProviderCatalogResponse, SidecarConnection, TypedError, TypedErrorCode,
};
use openagent_native::transport::sse::{SseParser, parse_error_event};
use openagent_native::transport::{
    ConnectionProvider, TransportErrorCode, fetch_provider_catalog, get_json,
    validate_provider_catalog,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// A connection provider that always returns the same connection.
struct FixedConnection {
    connection: SidecarConnection,
}

impl ConnectionProvider for FixedConnection {
    fn current_connection(&self) -> Result<SidecarConnection, TypedError> {
        Ok(self.connection.clone())
    }
}

/// A provider that hands out a new token on every call, simulating a restart.
struct RotatingConnection {
    base_url: String,
    calls: AtomicUsize,
}

impl ConnectionProvider for RotatingConnection {
    fn current_connection(&self) -> Result<SidecarConnection, TypedError> {
        let index = self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(SidecarConnection {
            base_url: self.base_url.clone(),
            token: format!("token-{index}"),
        })
    }
}

/// A provider that reports the sidecar as not running.
struct NotRunning;

impl ConnectionProvider for NotRunning {
    fn current_connection(&self) -> Result<SidecarConnection, TypedError> {
        Err(TypedError::new(
            TypedErrorCode::NotRunning,
            "Sidecar is not currently running",
        ))
    }
}

/// Starts a loopback listener that answers one request with the given response.
async fn serve_once(response: String) -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("addr").port();

    let handle = tokio::spawn(async move {
        if let Ok((mut stream, _)) = listener.accept().await {
            let mut buffer = [0_u8; 4096];
            let _ = stream.read(&mut buffer).await;
            let _ = stream.write_all(response.as_bytes()).await;
            let _ = stream.shutdown().await;
        }
    });

    (format!("http://127.0.0.1:{port}"), handle)
}

/// Builds a minimal HTTP/1.1 response with a JSON body.
fn json_response(status: u16, body: &str) -> String {
    format!(
        "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime")
}

#[test]
fn fetches_and_validates_a_provider_catalog() {
    let rt = runtime();
    let body = r#"{"providers":[{"id":"openai","displayName":"OpenAI","kind":"builtin","configured":true},{"id":"custom-1","displayName":"My Gateway","kind":"custom","configured":false}]}"#;

    rt.block_on(async {
        let (base_url, server) = serve_once(json_response(200, body)).await;
        let provider = FixedConnection {
            connection: SidecarConnection {
                base_url,
                token: "session-token".to_owned(),
            },
        };

        let providers = fetch_provider_catalog(&provider)
            .await
            .expect("catalog loads");
        assert_eq!(providers.len(), 2);
        assert_eq!(providers[0].id, "openai");
        assert_eq!(providers[0].display_name, "OpenAI");
        assert!(providers[0].configured);
        assert_eq!(providers[1].kind, "custom");
        assert!(!providers[1].configured);

        server.await.expect("server task");
    });
}

#[test]
fn rejects_an_invalid_provider_catalog_payload() {
    let cases = [
        (
            "bad id",
            r#"{"providers":[{"id":"Open AI","displayName":"OpenAI","kind":"builtin","configured":true}]}"#,
        ),
        (
            "empty display name",
            r#"{"providers":[{"id":"openai","displayName":"  ","kind":"builtin","configured":true}]}"#,
        ),
        (
            "unknown kind",
            r#"{"providers":[{"id":"openai","displayName":"OpenAI","kind":"plugin","configured":true}]}"#,
        ),
    ];

    for (label, body) in cases {
        let parsed: ProviderCatalogResponse = serde_json::from_str(body).expect("shape parses");
        let error = validate_provider_catalog(parsed).expect_err(label);
        assert_eq!(error.code, TransportErrorCode::InvalidPayload, "{label}");
    }
}

#[test]
fn maps_a_401_into_a_typed_http_error_without_leaking_the_token() {
    let rt = runtime();
    let body = r#"{"error":{"code":"UNAUTHORIZED","message":"Missing or invalid session token"}}"#;

    rt.block_on(async {
        let (base_url, server) = serve_once(json_response(401, body)).await;
        let provider = FixedConnection {
            connection: SidecarConnection {
                base_url,
                token: "session-token-abcdef".to_owned(),
            },
        };

        let error = fetch_provider_catalog(&provider)
            .await
            .expect_err("401 is an error");
        assert_eq!(error.code, TransportErrorCode::Http);
        assert_eq!(error.status, Some(401));
        assert!(error.message.contains("UNAUTHORIZED"));
        assert!(!error.message.contains("session-token-abcdef"));

        server.await.expect("server task");
    });
}

#[test]
fn retries_once_against_a_fresh_connection_after_a_stale_401() {
    let rt = runtime();
    let body = r#"{"providers":[{"id":"openai","displayName":"OpenAI","kind":"builtin","configured":true}]}"#;

    rt.block_on(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let port = listener.local_addr().expect("addr").port();

        let server = tokio::spawn(async move {
            // First request answers 401; the retry answers 200.
            for index in 0..2 {
                let (mut stream, _) = listener.accept().await.expect("accept");
                let mut buffer = [0_u8; 4096];
                let read = stream.read(&mut buffer).await.expect("read");
                let request = String::from_utf8_lossy(&buffer[..read]).to_string();

                let response = if index == 0 {
                    assert!(request.contains("Bearer token-0"));
                    json_response(
                        401,
                        r#"{"error":{"code":"UNAUTHORIZED","message":"stale"}}"#,
                    )
                } else {
                    assert!(request.contains("Bearer token-1"));
                    json_response(200, body)
                };
                let _ = stream.write_all(response.as_bytes()).await;
                let _ = stream.shutdown().await;
            }
        });

        let provider = RotatingConnection {
            base_url: format!("http://127.0.0.1:{port}"),
            calls: AtomicUsize::new(0),
        };

        let providers = fetch_provider_catalog(&provider)
            .await
            .expect("the retry succeeds");
        assert_eq!(providers.len(), 1);
        assert_eq!(provider.calls.load(Ordering::SeqCst), 2);

        server.await.expect("server task");
    });
}

#[test]
fn reports_not_running_when_no_connection_is_available() {
    let rt = runtime();
    rt.block_on(async {
        let error = fetch_provider_catalog(&NotRunning)
            .await
            .expect_err("no connection");
        assert_eq!(error.code, TransportErrorCode::NotRunning);
    });
}

#[test]
fn reports_a_network_failure_when_the_sidecar_is_gone() {
    let rt = runtime();
    rt.block_on(async {
        // Bind then drop, so the port is closed before the request.
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let port = listener.local_addr().expect("addr").port();
        drop(listener);

        let provider = FixedConnection {
            connection: SidecarConnection {
                base_url: format!("http://127.0.0.1:{port}"),
                token: "session-token".to_owned(),
            },
        };

        let error = fetch_provider_catalog(&provider)
            .await
            .expect_err("connection refused");
        assert_eq!(error.code, TransportErrorCode::Network);
    });
}

#[test]
fn reports_an_invalid_payload_when_the_body_is_not_json() {
    let rt = runtime();
    rt.block_on(async {
        let (base_url, server) = serve_once(json_response(200, "not-json")).await;
        let provider = FixedConnection {
            connection: SidecarConnection {
                base_url,
                token: "session-token".to_owned(),
            },
        };

        let error: Result<ProviderCatalogResponse, _> =
            get_json(&provider, "/v1/providers/catalog").await;
        let error = error.expect_err("non-JSON body");
        assert_eq!(error.code, TransportErrorCode::InvalidPayload);

        server.await.expect("server task");
    });
}

#[test]
fn times_out_when_the_sidecar_never_answers() {
    let rt = runtime();
    rt.block_on(async {
        // Accept the connection but never write a response.
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let server = tokio::spawn(async move {
            let (_stream, _) = listener.accept().await.expect("accept");
            tokio::time::sleep(Duration::from_secs(30)).await;
        });

        let provider = FixedConnection {
            connection: SidecarConnection {
                base_url: format!("http://127.0.0.1:{port}"),
                token: "session-token".to_owned(),
            },
        };

        let error = fetch_provider_catalog(&provider)
            .await
            .expect_err("the request times out");
        assert_eq!(error.code, TransportErrorCode::Timeout);

        server.abort();
    });
}

#[test]
fn parses_split_sse_frames_across_chunk_boundaries() {
    let mut parser = SseParser::new();

    let first = parser.feed(b"event: text-delta\ndata: {\"text\":\"hel");
    assert!(first.is_empty(), "an incomplete frame emits nothing");

    let second = parser.feed(b"lo\"}\n\n");
    assert_eq!(second.len(), 1);
    assert_eq!(second[0].event, "text-delta");
    assert_eq!(second[0].data, r#"{"text":"hello"}"#);
}

#[test]
fn decodes_a_multibyte_character_split_across_chunks() {
    let mut parser = SseParser::new();

    // "é" is 0xC3 0xA9; split the two bytes across two chunks.
    let bytes = "data: héllo\n\n".as_bytes();
    let split = 8;
    assert!(parser.feed(&bytes[..split]).is_empty());
    let events = parser.feed(&bytes[split..]);

    assert_eq!(events.len(), 1);
    assert_eq!(events[0].data, "héllo");
}

#[test]
fn ignores_malformed_frames_and_keeps_parsing() {
    let mut parser = SseParser::new();

    let events = parser.feed(b"event: ping\n\ndata: {\"ok\":true}\n\n");
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].data, r#"{"ok":true}"#);
}

#[test]
fn stops_emitting_after_a_terminal_frame() {
    let mut parser = SseParser::new();

    let events = parser.feed(b"data: {\"type\":\"finish\"}\n\ndata: [DONE]\n\n");
    assert_eq!(events.len(), 2);
    assert!(parser.is_finished());

    // A late event after the terminal frame must not reach the UI.
    let late = parser.feed(b"data: {\"type\":\"text-delta\"}\n\n");
    assert!(late.is_empty());
}

#[test]
fn flushes_a_trailing_frame_without_a_final_separator() {
    let mut parser = SseParser::new();

    assert!(parser.feed(b"data: {\"type\":\"finish\"}").is_empty());
    let trailing = parser.finish().expect("trailing frame is flushed");
    assert_eq!(trailing.data, r#"{"type":"finish"}"#);
}

#[test]
fn parses_an_error_frame_into_the_typed_contract() {
    let mut parser = SseParser::new();
    let events = parser.feed(
        b"event: error\ndata: {\"kind\":\"provider\",\"message\":\"Upstream failed\",\"isRetryable\":true,\"status\":502}\n\n",
    );
    assert_eq!(events.len(), 1);

    let parsed = parse_error_event(&events[0]).expect("error frame parses");
    assert_eq!(parsed.kind, "provider");
    assert_eq!(parsed.message, "Upstream failed");
    assert!(parsed.is_retryable);
    assert_eq!(parsed.status, Some(502));
}

#[test]
fn a_malformed_error_frame_still_yields_an_error() {
    let mut parser = SseParser::new();
    let events = parser.feed(b"event: error\ndata: not-json\n\n");
    let parsed = parse_error_event(&events[0]).expect("malformed error still reports");
    assert_eq!(parsed.kind, "unknown");
    assert!(!parsed.is_retryable);
}

#[test]
fn a_provider_entry_round_trips_through_the_contract() {
    let entry = ProviderCatalogEntry {
        id: "openai".to_owned(),
        display_name: "OpenAI".to_owned(),
        kind: "builtin".to_owned(),
        configured: true,
    };
    let json = serde_json::to_string(&entry).expect("serialize");
    assert!(json.contains("\"displayName\":\"OpenAI\""));
    let parsed: ProviderCatalogEntry = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(parsed, entry);
}
