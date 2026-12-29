//! Direct TCP/HTTP probes (Tier `c`) against `GatewayRuntimeHandle` and unified `run_freehand_turn`.

use super::support::{
    TempDirGuard, finished_outcome, ok_executor, run_events, run_with_hooks, unified_config,
    unified_handle,
};
use openagent_protocol::messages::ApiKind;
use openagent_protocol::{AuthHeaderMode, BearerToken, ProviderId, ProviderSourceKind};
use openagent_runtime::AgentEvent;
use openagent_runtime::gateway::handle::{
    DiscoverModelsRequest, GatewayPublicError, LivenessRequest, ProbeStatus, ReadinessRequest,
    validate_compiled_headers,
};
use std::io::{Read as _, Write as _};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

struct RawTcpServer {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl RawTcpServer {
    fn base_url(&self) -> String {
        format!("http://{}/v1", self.addr)
    }

    fn start(
        serve_conn: impl Fn(TcpStream, Arc<AtomicBool>) + Send + Sync + 'static,
    ) -> Result<Self, String> {
        let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| format!("bind tcp: {e}"))?;
        listener
            .set_nonblocking(true)
            .map_err(|e| format!("nonblocking tcp: {e}"))?;
        let addr = listener.local_addr().map_err(|e| format!("addr: {e}"))?;
        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = Arc::clone(&stop);
        let serve = Arc::new(serve_conn);

        let handle = thread::spawn(move || {
            let mut workers = Vec::new();
            while !stop_bg.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        if stop_bg.load(Ordering::Acquire) {
                            break;
                        }
                        let stop_conn = Arc::clone(&stop_bg);
                        let serve_conn = Arc::clone(&serve);
                        workers.push(thread::spawn(move || {
                            let _ = stream.set_nonblocking(false);
                            let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                            serve_conn(stream, stop_conn);
                        }));
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(2));
                    }
                    Err(_) => break,
                }
            }
            for w in workers {
                let _ = w.join();
            }
        });

        Ok(Self {
            addr,
            stop,
            handle: Some(handle),
        })
    }
}

impl Drop for RawTcpServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let _ = TcpStream::connect(self.addr);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn read_http_request_raw(stream: &mut TcpStream) -> Option<String> {
    let mut raw = Vec::new();
    let mut buf = [0u8; 4096];
    let header_end;
    loop {
        let n = stream.read(&mut buf).ok()?;
        if n == 0 {
            return None;
        }
        raw.extend_from_slice(&buf[..n]);
        if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            header_end = pos + 4;
            break;
        }
    }
    let headers = String::from_utf8_lossy(&raw[..header_end]).to_ascii_lowercase();
    let content_len = headers
        .lines()
        .find_map(|line| {
            line.strip_prefix("content-length:")
                .and_then(|v| v.trim().parse::<usize>().ok())
        })
        .unwrap_or(0);
    while raw.len() < header_end + content_len {
        let n = stream.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        raw.extend_from_slice(&buf[..n]);
    }
    Some(String::from_utf8_lossy(&raw).into_owned())
}

#[test]
fn tier_c_slow_drip_429_error_body_times_out_under_6s() -> Result<(), String> {
    let srv = RawTcpServer::start(|mut stream, stop| {
        if read_http_request_raw(&mut stream).is_none() {
            return;
        }
        let head = concat!(
            "HTTP/1.1 429 Too Many Requests\r\n",
            "Content-Type: application/json\r\n",
            "Transfer-Encoding: chunked\r\n",
            "Connection: close\r\n\r\n"
        );
        if stream.write_all(head.as_bytes()).is_err() {
            return;
        }
        let _ = stream.flush();
        for i in 0..30 {
            if stop.load(Ordering::Acquire) {
                return;
            }
            let chunk = if i == 25 {
                "19\r\nsk-or-v1-slowdripsecret429\r\n"
            } else {
                "1\r\nx\r\n"
            };
            if stream.write_all(chunk.as_bytes()).is_err() || stream.flush().is_err() {
                return;
            }
            for _ in 0..8 {
                if stop.load(Ordering::Acquire) {
                    return;
                }
                thread::sleep(Duration::from_millis(50));
            }
        }
    })?;

    let handle = unified_handle()?;
    let start = Instant::now();
    let res = handle.discover_models(
        DiscoverModelsRequest {
            provider_id: ProviderId::new("prov-429-drip"),
            provider_name: "SlowDrip429".to_owned(),
            source_kind: ProviderSourceKind::Byok,
            api_kind: ApiKind::OpenAiChatCompletions,
            base_url: srv.base_url(),
            auth_mode: AuthHeaderMode::Bearer,
            api_key: Some(BearerToken::new("sk-drip-auth-token")),
        },
        &handle.new_cancel_handle(),
    );
    let elapsed = start.elapsed();

    let message = match res {
        Err(GatewayPublicError::Upstream {
            status: Some(429),
            message,
            ..
        }) => message,
        other => {
            return Err(format!(
                "expected Upstream 429 error on slow-drip error body, got {other:?}"
            ));
        }
    };
    assert!(
        !message.contains("slowdripsecret429"),
        "secret leaked in error: {message}"
    );
    assert!(
        !message.contains("sk-drip-auth-token"),
        "credential leaked in error: {message}"
    );
    assert!(
        elapsed < Duration::from_secs(6),
        "slow-drip 429 exceeded 6s ceiling (took {elapsed:?})"
    );
    assert!(handle.shutdown(Duration::from_secs(5)));
    Ok(())
}

#[test]
fn tier_c_stalled_sse_cancel_exits_promptly_no_leak() -> Result<(), String> {
    let srv = RawTcpServer::start(|mut stream, stop| {
        if read_http_request_raw(&mut stream).is_none() {
            return;
        }
        let head = concat!(
            "HTTP/1.1 200 OK\r\n",
            "Content-Type: text/event-stream\r\n",
            "Connection: close\r\n\r\n",
            "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"hi\"}}]}\n\n"
        );
        if stream.write_all(head.as_bytes()).is_err() {
            return;
        }
        let _ = stream.flush();
        let deadline = Instant::now() + Duration::from_secs(15);
        while !stop.load(Ordering::Acquire) && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(25));
        }
    })?;

    let dir = TempDirGuard::new("tierc-stalled-sse")?;
    let (ws, ses) = dir.workspace_and_session()?;
    let handle = unified_handle()?;
    let cfg = unified_config(
        srv.base_url(),
        ws,
        ses,
        Some(handle.clone()),
        ApiKind::OpenAiChatCompletions,
        true,
    );
    let cancel = handle.new_cancel_handle();
    let cancel_on_token = cancel.clone();
    let cancel_at = Arc::new(Mutex::new(None::<Instant>));
    let cancel_at_cb = Arc::clone(&cancel_at);

    let events = run_with_hooks(&cfg, &ok_executor(), &cancel, move |ev, _| {
        if matches!(ev, AgentEvent::Token { .. }) && !cancel_on_token.is_cancelled() {
            if let Ok(mut slot) = cancel_at_cb.lock() {
                *slot = Some(Instant::now());
            }
            cancel_on_token.cancel();
        }
    });
    let cancelled_at = cancel_at
        .lock()
        .map_err(|_| "poisoned cancel_at".to_owned())?
        .ok_or_else(|| "expected Token event before stalled SSE cancel".to_owned())?;
    let exit_elapsed = cancelled_at.elapsed();
    assert!(
        exit_elapsed < Duration::from_secs(2),
        "stalled SSE cancel took too long: {exit_elapsed:?}"
    );
    let (ok, _, _) = finished_outcome(&events)?;
    assert!(!ok, "cancelled stalled SSE must not report ok=true");
    assert!(
        handle.shutdown(Duration::from_secs(5)),
        "Tokio GatewayRuntimeHandle must join cleanly with no leaked task"
    );
    Ok(())
}

#[test]
fn tier_c_redirect_302_rejected() -> Result<(), String> {
    let evil_hits = Arc::new(AtomicUsize::new(0));
    let evil_hits_bg = Arc::clone(&evil_hits);
    let evil_srv = RawTcpServer::start(move |mut stream, _stop| {
        evil_hits_bg.fetch_add(1, Ordering::SeqCst);
        let _ = read_http_request_raw(&mut stream);
        let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}");
    })?;

    let redirect_target = format!("http://{}/v1/chat/completions", evil_srv.addr);
    let srv = RawTcpServer::start(move |mut stream, _stop| {
        if read_http_request_raw(&mut stream).is_none() {
            return;
        }
        let resp = format!(
            "HTTP/1.1 302 Found\r\nLocation: {redirect_target}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        );
        let _ = stream.write_all(resp.as_bytes());
        let _ = stream.flush();
    })?;

    let dir = TempDirGuard::new("tierc-redirect-302")?;
    let (ws, ses) = dir.workspace_and_session()?;
    let handle = unified_handle()?;

    let disc = handle.discover_models(
        DiscoverModelsRequest {
            provider_id: ProviderId::new("prov-302"),
            provider_name: "Redirect302".to_owned(),
            source_kind: ProviderSourceKind::Byok,
            api_kind: ApiKind::OpenAiChatCompletions,
            base_url: srv.base_url(),
            auth_mode: AuthHeaderMode::Bearer,
            api_key: Some(BearerToken::new("sk-redirect-secret")),
        },
        &handle.new_cancel_handle(),
    );
    assert!(
        matches!(disc, Err(GatewayPublicError::Protocol { ref message }) if message.contains("302")),
        "discover_models must reject 302 redirect, got {disc:?}"
    );

    let mut cfg = unified_config(
        srv.base_url(),
        ws,
        ses,
        Some(handle.clone()),
        ApiKind::OpenAiChatCompletions,
        true,
    );
    cfg.max_retries = 0;
    let events = run_events(&cfg, &ok_executor());
    let (ok, err, _) = finished_outcome(&events)?;
    assert!(!ok, "302 redirect must fail unified turn");
    assert!(
        err.as_deref().is_some_and(|m| m.contains("302")),
        "expected 302 redirect error, got {err:?}"
    );
    assert_eq!(
        evil_hits.load(Ordering::Acquire),
        0,
        "redirect target must never be contacted"
    );
    assert!(handle.shutdown(Duration::from_secs(5)));
    Ok(())
}

#[test]
fn tier_c_forbidden_header_denylist_enforced() -> Result<(), String> {
    let secret_val = "sk-forbidden-hdr-value-987654";
    for cred_hdr in [
        "authorization",
        "Authorization",
        "Proxy-Authorization",
        "x-bf-vk",
        "X-API-KEY",
        "x-goog-api-key",
        "cookie",
        "set-cookie",
    ] {
        let res = validate_compiled_headers(&[(cred_hdr.to_owned(), secret_val.to_owned())]);
        assert!(
            matches!(res, Err(GatewayPublicError::Unauthorized { ref message }) if !message.contains(secret_val)),
            "credential header {cred_hdr:?} must fail as Unauthorized without leaking value, got {res:?}"
        );
    }

    for framing_hdr in [
        "host",
        "Host",
        "content-length",
        "transfer-encoding",
        "connection",
        "te",
        "trailer",
        "upgrade",
        "expect",
        "content-type",
        " proxy-authorization ",
        "bad header",
        "bad\r\ninjected",
        "",
    ] {
        let res = validate_compiled_headers(&[(framing_hdr.to_owned(), secret_val.to_owned())]);
        assert!(
            matches!(res, Err(GatewayPublicError::Protocol { ref message }) if !message.contains(secret_val)),
            "framing/invalid header {framing_hdr:?} must fail as Protocol without leaking value, got {res:?}"
        );
    }

    validate_compiled_headers(&[
        ("anthropic-version".to_owned(), "2023-06-01".to_owned()),
        (
            "anthropic-beta".to_owned(),
            "interleaved-thinking-2025-05-14".to_owned(),
        ),
        ("x-request-id".to_owned(), "req-safe-1".to_owned()),
    ])
    .map_err(|e| format!("safe headers rejected: {e}"))?;

    // Also verify wire headers emitted by unified Anthropic turn do not duplicate auth/content-type.
    let wire_reqs = Arc::new(Mutex::new(Vec::<String>::new()));
    let wire_reqs_bg = Arc::clone(&wire_reqs);
    let srv = RawTcpServer::start(move |mut stream, _stop| {
        if let Some(raw) = read_http_request_raw(&mut stream) {
            if let Ok(mut list) = wire_reqs_bg.lock() {
                list.push(raw);
            }
            let sse = concat!(
                "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_h\",\"usage\":{\"input_tokens\":4,\"output_tokens\":0}}}\n\n",
                "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
                "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"ok\"}}\n\n",
                "event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
                "event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":2}}\n\n",
                "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n"
            );
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{sse}",
                sse.len()
            );
            let _ = stream.write_all(resp.as_bytes());
        }
    })?;

    let dir = TempDirGuard::new("tierc-anth-headers")?;
    let (ws, ses) = dir.workspace_and_session()?;
    let handle = unified_handle()?;
    let mut cfg = unified_config(
        srv.base_url(),
        ws,
        ses,
        Some(handle.clone()),
        ApiKind::AnthropicMessages,
        true,
    );
    cfg.api_key = Some("sk-ant-wire-header-check".to_owned());
    let events = run_events(&cfg, &ok_executor());
    let (ok, err, _) = finished_outcome(&events)?;
    assert!(ok, "anthropic header probe failed: {err:?}");
    let captured = wire_reqs
        .lock()
        .map_err(|_| "poisoned wire_reqs".to_owned())?;
    assert_eq!(captured.len(), 1);
    let headers_lower = captured[0].to_ascii_lowercase();
    assert_eq!(headers_lower.matches("x-api-key:").count(), 1);
    assert_eq!(headers_lower.matches("content-type:").count(), 1);
    assert!(headers_lower.contains("anthropic-version:"));
    assert!(handle.shutdown(Duration::from_secs(5)));
    Ok(())
}

#[test]
fn tier_c_d7_healthz_no_auth_vs_v1_health_readiness() -> Result<(), String> {
    let observed = Arc::new(Mutex::new(Vec::<String>::new()));
    let observed_bg = Arc::clone(&observed);
    let srv = RawTcpServer::start(move |mut stream, _stop| {
        if let Some(raw) = read_http_request_raw(&mut stream) {
            let first_line = raw.lines().next().unwrap_or_default().to_owned();
            if let Ok(mut list) = observed_bg.lock() {
                list.push(raw);
            }
            let body = if first_line.starts_with("GET /v1/health ") {
                r#"{"status":"ok","gateway":{"available":true,"message":"ready"}}"#
            } else {
                r#"{"ok":true}"#
            };
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(resp.as_bytes());
        }
    })?;

    let handle = unified_handle()?;
    let cancel = handle.new_cancel_handle();

    let self_hosted_live = handle
        .probe_provider_liveness(
            LivenessRequest {
                source_kind: ProviderSourceKind::SelfHostedGateway,
                base_url: srv.base_url(),
            },
            &cancel,
        )
        .map_err(|e| format!("self-hosted liveness: {e}"))?;
    assert_eq!(
        self_hosted_live,
        ProbeStatus {
            available: true,
            status_code: Some(200),
            message: None,
        }
    );

    let managed_live = handle
        .probe_provider_liveness(
            LivenessRequest {
                source_kind: ProviderSourceKind::ManagedBackend,
                base_url: srv.base_url(),
            },
            &cancel,
        )
        .map_err(|e| format!("managed liveness: {e}"))?;
    assert_eq!(
        managed_live,
        ProbeStatus {
            available: true,
            status_code: Some(200),
            message: None,
        }
    );

    let rejected_readiness = handle.probe_provider_readiness(
        ReadinessRequest {
            source_kind: ProviderSourceKind::SelfHostedGateway,
            base_url: srv.base_url(),
            auth_mode: AuthHeaderMode::BifrostVirtualKey,
            api_key: Some(BearerToken::new("bf-must-not-leave-client")),
        },
        &cancel,
    );
    assert!(
        matches!(
            rejected_readiness,
            Err(GatewayPublicError::InvalidConfig { .. })
        ),
        "SelfHostedGateway readiness must fail closed before I/O: {rejected_readiness:?}"
    );

    let managed_ready = handle
        .probe_provider_readiness(
            ReadinessRequest {
                source_kind: ProviderSourceKind::ManagedBackend,
                base_url: srv.base_url(),
                auth_mode: AuthHeaderMode::Bearer,
                api_key: Some(BearerToken::new("oa_tierc_ready_token")),
            },
            &cancel,
        )
        .map_err(|e| format!("managed readiness: {e}"))?;
    assert_eq!(
        managed_ready,
        ProbeStatus {
            available: true,
            status_code: Some(200),
            message: Some("ready".to_owned()),
        }
    );

    let reqs = observed
        .lock()
        .map_err(|_| "poisoned observed".to_owned())?;
    assert_eq!(reqs.len(), 3, "SelfHosted readiness must make 0 HTTP calls");
    let sh_live = reqs[0].to_ascii_lowercase();
    assert!(sh_live.starts_with("get /health "));
    assert!(!sh_live.contains("authorization") && !sh_live.contains("x-bf-vk"));

    let mg_live = reqs[1].to_ascii_lowercase();
    assert!(mg_live.starts_with("get /healthz "));
    assert!(!mg_live.contains("authorization") && !mg_live.contains("x-bf-vk"));

    let mg_ready = reqs[2].to_ascii_lowercase();
    assert!(mg_ready.starts_with("get /v1/health "));
    assert!(mg_ready.contains("authorization: bearer oa_tierc_ready_token"));

    assert!(handle.shutdown(Duration::from_secs(5)));
    Ok(())
}
