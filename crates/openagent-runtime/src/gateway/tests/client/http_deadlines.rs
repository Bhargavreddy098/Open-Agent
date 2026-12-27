//! Deadline, timeout-stage classification, truncation-boundary, invalid-header,
//! builder-error, stalled error-body, and Content-Length pre-check tests.

use crate::gateway::client::http::{
    build_async_client, next_chunk_with_deadlines, read_bounded_body, read_truncated_error_body,
    require_credential, send_with_deadlines, timeout_error_for_stage, try_apply_auth_async,
};
use crate::gateway::client::{CancelToken, Credential, GatewayError, GatewayLimits, TimeoutStage};
use crate::gateway::tests::mock_http::{MockBehavior, MockServer};
use openagent_protocol::{AuthHeaderMode, BearerToken};
use std::time::Duration;

fn build_rt() -> Result<tokio::runtime::Runtime, std::io::Error> {
    tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .enable_time()
        .build()
}

#[test]
fn first_byte_deadline_fires_before_headers() -> Result<(), Box<dyn std::error::Error>> {
    let mock = MockServer::start(vec![MockBehavior::AcceptAndHang])?;
    let rt = build_rt()?;
    let client = build_async_client(&GatewayLimits::default())?;
    let cancel = CancelToken::new();
    let rt_cancel = CancelToken::new();
    let cred = Credential::None;

    let res = rt.block_on(send_with_deadlines(
        client.get(format!("{}/chat/completions", mock.base_url())),
        Duration::from_millis(200),
        None,
        &cancel,
        &rt_cancel,
        &cred,
    ));
    assert!(
        matches!(res, Err(GatewayError::Timeout(TimeoutStage::FirstByte))),
        "expected Timeout(FirstByte), got {res:?}"
    );
    Ok(())
}

#[test]
fn idle_deadline_fires_between_chunks() -> Result<(), Box<dyn std::error::Error>> {
    let mock = MockServer::start(vec![MockBehavior::HeadersThenStall {
        status: 200,
        initial_body: b"data: first\n\n".to_vec(),
        stall_duration: Duration::from_secs(2),
    }])?;
    let rt = build_rt()?;
    let client = build_async_client(&GatewayLimits::default())?;
    let cancel = CancelToken::new();
    let rt_cancel = CancelToken::new();
    let cred = Credential::None;

    let mut resp = rt.block_on(send_with_deadlines(
        client.get(format!("{}/chat/completions", mock.base_url())),
        Duration::from_secs(2),
        None,
        &cancel,
        &rt_cancel,
        &cred,
    ))?;

    let first = rt.block_on(next_chunk_with_deadlines(
        &mut resp,
        Duration::from_millis(200),
        None,
        &cancel,
        &rt_cancel,
        &cred,
    ))?;
    assert!(first.is_some(), "expected initial chunk before stall");

    let second = rt.block_on(next_chunk_with_deadlines(
        &mut resp,
        Duration::from_millis(200),
        None,
        &cancel,
        &rt_cancel,
        &cred,
    ));
    assert_eq!(second, Err(GatewayError::Timeout(TimeoutStage::Idle)));
    Ok(())
}

#[test]
fn keepalive_comment_resets_the_idle_deadline() -> Result<(), Box<dyn std::error::Error>> {
    let mock = MockServer::start(vec![MockBehavior::KeepaliveStream {
        count: 5,
        interval: Duration::from_millis(100),
        final_frame: Some(b"data: [DONE]\n\n".to_vec()),
    }])?;
    let rt = build_rt()?;
    let client = build_async_client(&GatewayLimits::default())?;
    let cancel = CancelToken::new();
    let rt_cancel = CancelToken::new();
    let cred = Credential::None;

    let mut resp = rt.block_on(send_with_deadlines(
        client.get(format!("{}/chat/completions", mock.base_url())),
        Duration::from_secs(2),
        None,
        &cancel,
        &rt_cancel,
        &cred,
    ))?;

    let mut all = Vec::new();
    while let Some(chunk) = rt.block_on(next_chunk_with_deadlines(
        &mut resp,
        Duration::from_millis(250),
        None,
        &cancel,
        &rt_cancel,
        &cred,
    ))? {
        all.extend_from_slice(&chunk);
    }
    let text = String::from_utf8(all)?;
    assert!(text.contains(": keepalive"), "expected keepalives: {text}");
    assert!(
        text.contains("data: [DONE]"),
        "expected final frame: {text}"
    );
    Ok(())
}

#[test]
fn overall_deadline_bounds_a_keepalive_stream() -> Result<(), Box<dyn std::error::Error>> {
    let mock = MockServer::start(vec![MockBehavior::KeepaliveStream {
        count: 20,
        interval: Duration::from_millis(80),
        final_frame: Some(b"data: [DONE]\n\n".to_vec()),
    }])?;
    let rt = build_rt()?;
    let client = build_async_client(&GatewayLimits::default())?;
    let cancel = CancelToken::new();
    let rt_cancel = CancelToken::new();
    let cred = Credential::None;

    let result = rt.block_on(async {
        let overall = tokio::time::Instant::now() + Duration::from_millis(300);
        let mut resp = send_with_deadlines(
            client.get(format!("{}/chat/completions", mock.base_url())),
            Duration::from_secs(2),
            Some(overall),
            &cancel,
            &rt_cancel,
            &cred,
        )
        .await?;
        loop {
            match next_chunk_with_deadlines(
                &mut resp,
                Duration::from_secs(2),
                Some(overall),
                &cancel,
                &rt_cancel,
                &cred,
            )
            .await
            {
                Ok(Some(_)) => {}
                Ok(None) => return Ok(()),
                Err(err) => return Err(err),
            }
        }
    });

    assert_eq!(result, Err(GatewayError::Timeout(TimeoutStage::Overall)));
    Ok(())
}

#[test]
fn timeout_stages_map_to_the_right_error_variant() {
    let limits = GatewayLimits::default();
    assert_eq!(
        timeout_error_for_stage(TimeoutStage::Connect, &limits),
        GatewayError::Timeout(TimeoutStage::Connect)
    );
    assert_eq!(
        timeout_error_for_stage(TimeoutStage::FirstByte, &limits),
        GatewayError::Timeout(TimeoutStage::FirstByte)
    );
    assert_eq!(
        timeout_error_for_stage(TimeoutStage::Idle, &limits),
        GatewayError::Timeout(TimeoutStage::Idle)
    );
    assert_eq!(
        timeout_error_for_stage(TimeoutStage::Overall, &limits),
        GatewayError::Timeout(TimeoutStage::Overall)
    );
    assert_eq!(
        timeout_error_for_stage(TimeoutStage::Admission, &limits),
        GatewayError::Overloaded {
            max_concurrent: limits.max_concurrent_requests,
            max_queued: limits.max_queued_requests,
        }
    );
}

#[test]
fn error_body_truncation_boundary_never_leaks_secret_prefix()
-> Result<(), Box<dyn std::error::Error>> {
    let cap = 64_usize;
    let pattern_secret = "sk-bf-BOUNDARYSECRET999888";
    let opaque_secret = "opaque-boundary-cred-776655";

    let mut pattern_body = "a".repeat(cap - 6);
    pattern_body.push_str(pattern_secret);
    pattern_body.push_str(&"z".repeat(128));

    let mut opaque_body = "b".repeat(cap - 6);
    opaque_body.push_str(opaque_secret);
    opaque_body.push_str(&"y".repeat(128));

    let mock = MockServer::start(vec![
        MockBehavior::Response {
            status: 500,
            headers: vec![("content-type".to_owned(), "text/plain".to_owned())],
            body: pattern_body.into_bytes(),
        },
        MockBehavior::Response {
            status: 500,
            headers: vec![("content-type".to_owned(), "text/plain".to_owned())],
            body: opaque_body.into_bytes(),
        },
    ])?;

    let rt = build_rt()?;
    let client = build_async_client(&GatewayLimits::default())?;
    let cancel = CancelToken::new();
    let rt_cancel = CancelToken::new();

    // Pattern token spanning `cap`.
    let no_cred = Credential::None;
    let mut resp1 = rt.block_on(send_with_deadlines(
        client.get(format!("{}/chat/completions", mock.base_url())),
        Duration::from_secs(5),
        None,
        &cancel,
        &rt_cancel,
        &no_cred,
    ))?;
    let scrubbed1 = rt.block_on(read_truncated_error_body(
        &mut resp1,
        cap,
        Duration::from_secs(5),
        None,
        &cancel,
        &rt_cancel,
        &no_cred,
    ))?;
    assert!(
        !scrubbed1.contains("sk-bf"),
        "pattern secret prefix leaked across truncation boundary: {scrubbed1:?}"
    );
    assert!(
        !scrubbed1.contains("BOUNDARYSECRET"),
        "pattern secret body leaked: {scrubbed1:?}"
    );

    // Opaque active credential spanning `cap`.
    let cred = Credential::Key(BearerToken::new(opaque_secret));
    let mut resp2 = rt.block_on(send_with_deadlines(
        client.get(format!("{}/chat/completions", mock.base_url())),
        Duration::from_secs(5),
        None,
        &cancel,
        &rt_cancel,
        &cred,
    ))?;
    let scrubbed2 = rt.block_on(read_truncated_error_body(
        &mut resp2,
        cap,
        Duration::from_secs(5),
        None,
        &cancel,
        &rt_cancel,
        &cred,
    ))?;
    assert!(
        !scrubbed2.contains("opaque"),
        "opaque credential prefix leaked across truncation boundary: {scrubbed2:?}"
    );
    assert!(
        !scrubbed2.contains("776655"),
        "opaque credential suffix leaked: {scrubbed2:?}"
    );

    Ok(())
}

#[test]
fn invalid_auth_header_bytes_rejected_without_leaking_secret()
-> Result<(), Box<dyn std::error::Error>> {
    let bad_secret = "sk-bad\r\nX-Injected: leak-me-999";
    let cred = Credential::Key(BearerToken::new(bad_secret));
    let req_res = require_credential(&cred, AuthHeaderMode::Bearer);
    match req_res {
        Err(err @ GatewayError::Credential(_)) => {
            let disp = format!("{err}");
            assert!(!disp.contains("sk-bad"), "secret leaked: {disp}");
            assert!(!disp.contains("leak-me-999"), "secret leaked: {disp}");
            assert!(!err.is_retryable());
        }
        other => return Err(format!("expected Err(Credential), got {other:?}").into()),
    }

    let client = reqwest::Client::new();
    let applied = try_apply_auth_async(
        client.get("https://api.example.com/v1/models"),
        &cred,
        AuthHeaderMode::Bearer,
        "https://api.example.com/v1",
    );
    match applied {
        Err(err @ GatewayError::Credential(_)) => {
            let disp = format!("{err}");
            assert!(!disp.contains("sk-bad"), "secret leaked: {disp}");
            assert!(!disp.contains("leak-me-999"), "secret leaked: {disp}");
        }
        other => {
            return Err(format!(
                "expected Err(Credential) from try_apply_auth_async, got {}",
                match other {
                    Ok(_) => "Ok(RequestBuilder)".to_owned(),
                    Err(e) => format!("Err({e:?})"),
                }
            )
            .into());
        }
    }
    Ok(())
}

#[test]
fn send_with_deadlines_classifies_builder_error_as_protocol()
-> Result<(), Box<dyn std::error::Error>> {
    let rt = build_rt()?;
    let client = build_async_client(&GatewayLimits::default())?;
    let cancel = CancelToken::new();
    let rt_cancel = CancelToken::new();
    let cred = Credential::None;

    // Invalid header value forces a reqwest builder error before any network I/O.
    let bad_req = client
        .get("http://127.0.0.1:1/never")
        .header("x-test", "bad\r\nvalue");
    let res = rt.block_on(send_with_deadlines(
        bad_req,
        Duration::from_secs(2),
        None,
        &cancel,
        &rt_cancel,
        &cred,
    ));
    match res {
        Err(err @ GatewayError::Protocol(_)) => {
            assert!(!err.is_retryable(), "builder error must not be retryable");
        }
        other => return Err(format!("expected Err(Protocol), got {other:?}").into()),
    }
    Ok(())
}

#[test]
fn stalled_error_body_times_out_promptly_with_static_note() -> Result<(), Box<dyn std::error::Error>>
{
    let mock = MockServer::start(vec![MockBehavior::HeadersThenStall {
        status: 500,
        initial_body: Vec::new(),
        stall_duration: Duration::from_secs(15),
    }])?;
    let rt = build_rt()?;
    let client = build_async_client(&GatewayLimits::default())?;
    let cancel = CancelToken::new();
    let rt_cancel = CancelToken::new();
    let cred = Credential::None;

    let mut resp = rt.block_on(send_with_deadlines(
        client.get(format!("{}/chat/completions", mock.base_url())),
        Duration::from_secs(5),
        None,
        &cancel,
        &rt_cancel,
        &cred,
    ))?;
    let started = std::time::Instant::now();
    // Pass a long idle_timeout (30s); MAX_ERROR_BODY_TIMEOUT (5s) must cap it.
    let excerpt = rt.block_on(read_truncated_error_body(
        &mut resp,
        512,
        Duration::from_secs(30),
        None,
        &cancel,
        &rt_cancel,
        &cred,
    ))?;
    let elapsed = started.elapsed();
    assert!(
        elapsed < Duration::from_secs(8),
        "stalled error body waited {elapsed:?} instead of <= 5s cap"
    );
    assert_eq!(excerpt, "[error body unreadable: timed out]");
    Ok(())
}

#[test]
fn read_bounded_body_prechecks_content_length() -> Result<(), Box<dyn std::error::Error>> {
    // Send Content-Length: 100 but stall forever before sending body bytes;
    // pre-check must reject immediately before waiting on the chunk read.
    let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
    let addr = listener.local_addr()?;
    let server = std::thread::spawn(move || {
        use std::io::{Read, Write};
        if let Ok((mut s, _)) = listener.accept() {
            let mut buf = [0_u8; 1024];
            let _ = s.read(&mut buf);
            let _ =
                s.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 100\r\nconnection: close\r\n\r\n");
            let _ = s.flush();
            std::thread::sleep(Duration::from_secs(5));
        }
    });

    let rt = build_rt()?;
    let client = build_async_client(&GatewayLimits::default())?;
    let cancel = CancelToken::new();
    let rt_cancel = CancelToken::new();
    let cred = Credential::None;

    let mut resp = rt.block_on(send_with_deadlines(
        client.get(format!("http://{addr}/big")),
        Duration::from_secs(5),
        None,
        &cancel,
        &rt_cancel,
        &cred,
    ))?;
    let started = std::time::Instant::now();
    let res = rt.block_on(read_bounded_body(
        &mut resp,
        64,
        Duration::from_secs(5),
        None,
        &cancel,
        &rt_cancel,
        &cred,
    ));
    let elapsed = started.elapsed();
    assert!(
        matches!(res, Err(GatewayError::Protocol(_))),
        "expected Protocol error from Content-Length pre-check, got {res:?}"
    );
    assert!(
        elapsed < Duration::from_secs(1),
        "expected immediate Content-Length rejection, waited {elapsed:?}"
    );
    drop(resp);
    let _ = server.join();
    Ok(())
}

#[test]
fn slow_drip_error_body_terminates_at_total_deadline_with_omission_marker()
-> Result<(), Box<dyn std::error::Error>> {
    let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
    let addr = listener.local_addr()?;
    let server = std::thread::spawn(move || {
        use std::io::{Read, Write};
        if let Ok((mut s, _)) = listener.accept() {
            let mut buf = [0_u8; 1024];
            let _ = s.read(&mut buf);
            let _ = s.write_all(
                b"HTTP/1.1 500 Internal Server Error\r\ncontent-type: text/plain\r\nconnection: close\r\n\r\n",
            );
            let _ = s.flush();
            for _ in 0..10 {
                if s.write_all(b"x").is_err() || s.flush().is_err() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(45));
            }
        }
    });

    let rt = build_rt()?;
    let client = build_async_client(&GatewayLimits::default())?;
    let cancel = CancelToken::new();
    let rt_cancel = CancelToken::new();
    let cred = Credential::None;

    let mut resp = rt.block_on(send_with_deadlines(
        client.get(format!("http://{addr}/drip")),
        Duration::from_secs(2),
        None,
        &cancel,
        &rt_cancel,
        &cred,
    ))?;
    let started = std::time::Instant::now();
    // 10 chunks * 45ms = 450ms; finite total deadline of 120ms must cut it off well before 350ms.
    let excerpt = rt.block_on(read_truncated_error_body(
        &mut resp,
        512,
        Duration::from_millis(120),
        None,
        &cancel,
        &rt_cancel,
        &cred,
    ))?;
    let elapsed = started.elapsed();
    assert!(
        elapsed < Duration::from_millis(320),
        "slow-drip error body extended total wait to {elapsed:?} instead of finite 120ms deadline"
    );
    assert_eq!(excerpt, "[error body truncated; omitted]");
    drop(resp);
    let _ = server.join();
    Ok(())
}

#[test]
fn error_body_overall_deadline_and_cancel_precedence() -> Result<(), Box<dyn std::error::Error>> {
    let mock = MockServer::start(vec![
        MockBehavior::HeadersThenStall {
            status: 500,
            initial_body: Vec::new(),
            stall_duration: Duration::from_secs(5),
        },
        MockBehavior::HeadersThenStall {
            status: 500,
            initial_body: Vec::new(),
            stall_duration: Duration::from_secs(5),
        },
        MockBehavior::HeadersThenStall {
            status: 500,
            initial_body: Vec::new(),
            stall_duration: Duration::from_secs(5),
        },
    ])?;
    let rt = build_rt()?;
    let client = build_async_client(&GatewayLimits::default())?;
    let cred = Credential::None;

    for (cancel_req, cancel_rt, expected) in [
        (true, true, Err(GatewayError::Cancelled)),
        (false, true, Err(GatewayError::Shutdown)),
        (
            false,
            false,
            Err(GatewayError::Timeout(TimeoutStage::Overall)),
        ),
    ] {
        let uncancelled = CancelToken::new();
        let mut resp = rt.block_on(send_with_deadlines(
            client.get(format!("{}/err", mock.base_url())),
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
        let overall = tokio::time::Instant::now() + Duration::from_millis(80);
        let actual = rt.block_on(read_truncated_error_body(
            &mut resp,
            512,
            Duration::from_secs(5),
            Some(overall),
            &req_cancel,
            &rt_cancel,
            &cred,
        ));
        assert_eq!(actual, expected);
    }
    Ok(())
}
