//! Inline precedence tests for [`super`] stream runners.

use super::super::http::send_with_deadlines;
use super::*;
use crate::gateway::NormalizedStreamEvent;
use crate::gateway::tests::mock_http::{MockBehavior, MockServer};
use std::time::Duration;

fn build_rt() -> Result<tokio::runtime::Runtime, std::io::Error> {
    tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .enable_time()
        .build()
}

#[test]
fn i11_next_chunk_or_closed_precedence_cancelled_over_shutdown_over_sink_closed()
-> Result<(), Box<dyn std::error::Error>> {
    let mock = MockServer::start(vec![
        MockBehavior::HeadersThenStall {
            status: 200,
            initial_body: Vec::new(),
            stall_duration: Duration::from_secs(10),
        },
        MockBehavior::HeadersThenStall {
            status: 200,
            initial_body: Vec::new(),
            stall_duration: Duration::from_secs(10),
        },
    ])?;
    let rt = build_rt()?;
    let limits = GatewayLimits::default();
    let client = super::super::http::build_async_client(&limits)?;
    let cred = Credential::None;
    let deadlines = ResolvedDeadlines {
        first_byte: Duration::from_secs(5),
        idle: Duration::from_secs(5),
        overall_duration: None,
    };

    for (cancel_req, cancel_rt, expected) in [
        (true, true, Err(GatewayError::Cancelled)),
        (false, true, Err(GatewayError::Shutdown)),
    ] {
        let uncancelled = CancelToken::new();
        let mut resp = rt.block_on(send_with_deadlines(
            client.get(format!("{}/stream", mock.base_url())),
            Duration::from_secs(5),
            None,
            &uncancelled,
            &uncancelled,
            &cred,
        ))?;
        let req_cancel = CancelToken::new();
        let rt_cancel = CancelToken::new();
        if cancel_req {
            req_cancel.cancel();
        }
        if cancel_rt {
            rt_cancel.cancel();
        }
        let (tx, rx) = mpsc::channel(1);
        drop(rx);
        let ctx = TaskContext {
            http: client.clone(),
            limits: limits.clone(),
            admission: Arc::new(Admission::new(&limits)),
            aggregate_budget: ByteBudget::new(limits.aggregate_event_byte_budget),
            req_cancel,
            rt_cancel,
            dispatched: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        };
        let actual = rt.block_on(next_chunk_or_closed(
            &mut resp, &deadlines, None, &ctx, &cred, &tx,
        ));
        assert_eq!(actual, expected);
    }
    Ok(())
}

#[test]
fn i11_send_event_cancel_safe_precedence_cancelled_over_shutdown_over_sink_closed()
-> Result<(), Box<dyn std::error::Error>> {
    let rt = build_rt()?;
    let stream_budget = ByteBudget::new(1024);
    let agg_budget = ByteBudget::new(1024);
    let uncancelled = CancelToken::new();

    for (cancel_req, cancel_rt, expected) in [
        (true, true, Err(GatewayError::Cancelled)),
        (false, true, Err(GatewayError::Shutdown)),
        (false, false, Err(GatewayError::SinkClosed)),
    ] {
        let (tx, rx) = mpsc::channel(1);
        drop(rx);
        let req_tok = CancelToken::new();
        let rt_tok = CancelToken::new();
        if cancel_req {
            req_tok.cancel();
        }
        if cancel_rt {
            rt_tok.cancel();
        }
        let ticket = rt.block_on(CompositeEventTicket::acquire_with_runtime(
            &stream_budget,
            &agg_budget,
            16,
            &uncancelled,
            &uncancelled,
            None,
        ))?;
        let actual = rt.block_on(super::emit::send_event_cancel_safe(
            &tx,
            GatewayEvent::Provider(NormalizedStreamEvent::TextDelta("x".to_owned())),
            ticket,
            &req_tok,
            &rt_tok,
            Some(Instant::now()),
        ));
        assert_eq!(actual, expected);
    }
    Ok(())
}

fn spawn_capture_server(
    status: u16,
    extra_headers: &'static str,
    response_body: &'static str,
) -> Result<
    (
        String,
        std::sync::mpsc::Receiver<String>,
        std::thread::JoinHandle<()>,
    ),
    std::io::Error,
> {
    use std::io::{Read as _, Write as _};
    let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
    let addr = listener.local_addr()?;
    let (tx, rx) = std::sync::mpsc::channel();
    let handle = std::thread::spawn(move || {
        let Ok((mut stream, _)) = listener.accept() else {
            return;
        };
        let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
        let mut raw = Vec::new();
        let mut buf = [0_u8; 4096];
        loop {
            match stream.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    raw.extend_from_slice(&buf[..n]);
                    if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                        let header_str = String::from_utf8_lossy(&raw[..pos]).into_owned();
                        let content_len = header_str
                            .lines()
                            .find_map(|line| {
                                let (k, v) = line.split_once(':')?;
                                k.trim()
                                    .eq_ignore_ascii_case("content-length")
                                    .then(|| v.trim().parse::<usize>().ok())
                                    .flatten()
                            })
                            .unwrap_or(0);
                        if raw.len() >= pos + 4 + content_len {
                            break;
                        }
                    }
                }
            }
        }
        let _ = tx.send(String::from_utf8_lossy(&raw).into_owned());
        let resp = format!(
            "HTTP/1.1 {status} OK\r\ncontent-type: application/json\r\n{extra_headers}content-length: {}\r\nconnection: close\r\n\r\n{response_body}",
            response_body.len()
        );
        let _ = stream.write_all(resp.as_bytes());
        let _ = stream.flush();
    });
    Ok((format!("http://{addr}"), rx, handle))
}

#[test]
fn crit4_wire_gate_blocks_pem_with_literal_redacted_and_short_cred_preserving_auth_header()
-> Result<(), Box<dyn std::error::Error>> {
    use crate::gateway::client::request::{DeadlineConfig, DecodeMode, GatewayRequest};
    use crate::gateway::{CompiledProviderRequest, ProviderTarget};
    use openagent_protocol::messages::ApiKind;
    use openagent_protocol::{AuthHeaderMode, ModelCapabilities, ProviderId, ProviderSourceKind};
    use serde_json::json;

    let ok_body = r#"{"id":"c1","choices":[{"index":0,"message":{"role":"assistant","content":"ok"},"finish_reason":"stop"}]}"#;
    let pem = format!(
        "{}\nMIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcw\n[REDACTED]\nAgEAAoIBAQCwirePemTailSecret9999\n{}",
        "-----BEGIN RSA PRIVATE KEY-----", "-----END RSA PRIVATE KEY-----"
    );

    let (base_pem, rx_pem, srv_pem) = spawn_capture_server(200, "", ok_body)?;
    let (base_short, rx_short, srv_short) = spawn_capture_server(200, "", ok_body)?;

    let rt = build_rt()?;
    let limits = GatewayLimits::default();
    let client = super::super::http::build_async_client(&limits)?;
    let make_ctx = || TaskContext {
        http: client.clone(),
        limits: limits.clone(),
        admission: Arc::new(Admission::new(&limits)),
        aggregate_budget: ByteBudget::new(limits.aggregate_event_byte_budget),
        req_cancel: CancelToken::new(),
        rt_cancel: CancelToken::new(),
        dispatched: Arc::new(std::sync::atomic::AtomicBool::new(false)),
    };
    let make_req = |base: &str, body: serde_json::Value, cred: Credential| GatewayRequest {
        source_kind: ProviderSourceKind::Byok,
        target: ProviderTarget {
            provider_id: ProviderId::new("test"),
            model_id: "m".to_owned(),
            api_kind: ApiKind::OpenAiChatCompletions,
            base_url: base.to_owned(),
            auth_mode: AuthHeaderMode::Bearer,
            capabilities: ModelCapabilities::default(),
            provider_preset: None,
        },
        compiled: CompiledProviderRequest {
            url: format!("{base}/chat/completions"),
            headers: Vec::new(),
            body,
            aliases: Arc::new(crate::gateway::alias::ToolAliasMap::default()),
            omitted_blocks: Vec::new(),
            tool_result_representations: Vec::new(),
            connection_id: None,
        },
        credential: cred,
        mode: DecodeMode::Complete,
        deadlines: DeadlineConfig::default(),
        retain_raw_body: false,
    };

    // Case 1: CRIT-4 PEM containing literal [REDACTED].
    let ctx1 = make_ctx();
    let q1 = ctx1.admission.try_reserve_queue()?;
    let req1 = make_req(
        &base_pem,
        json!({"model": "m", "messages": [{"role": "user", "content": pem}]}),
        Credential::None,
    );
    let _ = rt.block_on(send_inference_request(
        &ctx1,
        q1,
        &req1,
        &ResolvedDeadlines::from_limits(&limits),
        None,
    ))?;
    let wire_pem = rx_pem.recv_timeout(Duration::from_secs(3))?;
    let _ = srv_pem.join();
    assert!(
        !wire_pem.contains("BEGIN RSA PRIVATE KEY"),
        "CRIT-4: raw PEM header hit the wire: {wire_pem}"
    );
    assert!(
        !wire_pem.contains("wirePemTailSecret9999"),
        "CRIT-4: raw PEM body hit the wire: {wire_pem}"
    );

    // Case 2: Short 4-char credential inside JSON body is scrubbed, while Authorization header works.
    let ctx2 = make_ctx();
    let q2 = ctx2.admission.try_reserve_queue()?;
    let req2 = make_req(
        &base_short,
        json!({"model": "m", "messages": [{"role": "user", "content": "echo q9w7"}]}),
        Credential::Key(openagent_protocol::BearerToken::new("q9w7")),
    );
    let _ = rt.block_on(send_inference_request(
        &ctx2,
        q2,
        &req2,
        &ResolvedDeadlines::from_limits(&limits),
        None,
    ))?;
    let wire_short = rx_short.recv_timeout(Duration::from_secs(3))?;
    let _ = srv_short.join();
    let (hdrs, body) = wire_short
        .split_once("\r\n\r\n")
        .ok_or("missing header/body separator")?;
    assert!(
        hdrs.to_ascii_lowercase()
            .contains("authorization: bearer q9w7"),
        "legitimate Authorization header must remain intact: {hdrs}"
    );
    assert!(
        !body.contains("q9w7"),
        "short credential q9w7 leaked into outbound JSON body: {body}"
    );
    Ok(())
}

#[test]
fn imp28_gateway_error_debug_redacts_invalid_retry_after_raw() {
    use reqwest::StatusCode;
    let secret = "ra-secret-token-999";
    let bad = GatewayError::status_with_credential_and_retry_after(
        StatusCode::TOO_MANY_REQUESTS,
        "too many",
        None,
        Some(secret.to_owned()),
    );
    let dbg = format!("{bad:?}");
    assert!(
        !dbg.contains(secret),
        "GatewayError Debug leaked retry_after_raw: {dbg}"
    );
    assert!(
        dbg.contains("<redacted>"),
        "GatewayError Debug should mark invalid retry_after_raw as <redacted>: {dbg}"
    );

    let digits = GatewayError::status_with_credential_and_retry_after(
        StatusCode::TOO_MANY_REQUESTS,
        "too many",
        None,
        Some("42".to_owned()),
    );
    assert!(format!("{digits:?}").contains("42"));

    let http_date = GatewayError::status_with_credential_and_retry_after(
        StatusCode::TOO_MANY_REQUESTS,
        "too many",
        None,
        Some("Wed, 21 Oct 2015 07:28:00 GMT".to_owned()),
    );
    assert!(format!("{http_date:?}").contains("Wed, 21 Oct 2015 07:28:00 GMT"));
}

#[test]
fn imp28_discover_run_probe_rejects_conflicting_retry_after_headers()
-> Result<(), Box<dyn std::error::Error>> {
    let (base, _rx, srv) = spawn_capture_server(
        429,
        "Retry-After: 7\r\nRetry-After: 9\r\n",
        r#"{"error":"rate limited"}"#,
    )?;
    let rt = build_rt()?;
    let limits = GatewayLimits::default();
    let client = super::super::http::build_async_client(&limits)?;
    let ctx = TaskContext {
        http: client,
        limits: limits.clone(),
        admission: Arc::new(Admission::new(&limits)),
        aggregate_budget: ByteBudget::new(limits.aggregate_event_byte_budget),
        req_cancel: CancelToken::new(),
        rt_cancel: CancelToken::new(),
        dispatched: Arc::new(std::sync::atomic::AtomicBool::new(false)),
    };
    let q = ctx.admission.try_reserve_queue()?;
    let res = rt.block_on(run_probe(ctx, q, format!("{base}/health")));
    let _ = srv.join();
    match res {
        Err(GatewayError::Status {
            code,
            retry_after_raw,
            ..
        }) => {
            assert_eq!(code.as_u16(), 429);
            assert_eq!(
                retry_after_raw, None,
                "conflicting Retry-After headers must be rejected in run_probe"
            );
        }
        other => return Err(format!("expected Status 429, got {other:?}").into()),
    }
    Ok(())
}

#[test]
fn imp27_redacted_message_and_sanitize_origin_scrub_global_registry() {
    let secret = "imp27unprefixed16";
    crate::telemetry::register_redaction_value(secret);
    let msg = super::super::error::RedactedMessage::new(&format!("boom {secret}"));
    assert!(!msg.contains(secret), "RedactedMessage::new leaked: {msg}");
    let msg_cred =
        super::super::error::RedactedMessage::with_credential(&format!("boom {secret}"), None);
    assert!(
        !msg_cred.contains(secret),
        "RedactedMessage::with_credential leaked: {msg_cred}"
    );
    let msg_cap = super::super::error::RedactedMessage::with_credential_capped(
        &format!("boom {secret}"),
        None,
        64,
    );
    assert!(
        !msg_cap.contains(secret),
        "RedactedMessage::with_credential_capped leaked: {msg_cap}"
    );
    let origin = sanitize_origin_label(&format!("http://127.0.0.1:8080/{secret}"));
    assert!(
        !origin.contains(secret),
        "sanitize_origin_label leaked global registry secret: {origin}"
    );
}
