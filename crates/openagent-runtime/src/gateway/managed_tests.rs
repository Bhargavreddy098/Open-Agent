use super::*;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::thread;

fn spawn_mock(responses: Vec<(u16, String)>) -> Result<(String, thread::JoinHandle<()>), String> {
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| format!("bind mock: {e}"))?;
    let addr = listener
        .local_addr()
        .map_err(|e| format!("mock addr: {e}"))?;
    let handle = thread::spawn(move || {
        for (status, body) in responses {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            let mut buf = [0_u8; 8192];
            let _ = stream.read(&mut buf);
            let response = format!(
                "HTTP/1.1 {status} OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(response.as_bytes());
            let _ = stream.flush();
        }
    });
    Ok((format!("http://{addr}"), handle))
}

#[test]
fn sync_with_enrollment_enrolls_then_discovers_models() -> Result<(), String> {
    let (base, handle) = spawn_mock(vec![
        (200, r#"{"token":"oa_dev_test_token"}"#.to_owned()),
        (
            200,
            r#"{"data":[{"id":"openai/gpt-4o-mini","name":"GPT-4o mini","context_length":128000}]}"#
                .to_owned(),
        ),
    ])?;
    let client = ManagedGatewayClient::new(&base);
    let (sync, token) = client
        .sync_with_enrollment("device-1", None)
        .map_err(|e| format!("managed sync: {}", e.message))?;
    handle
        .join()
        .map_err(|_| "mock server panicked".to_owned())?;
    assert_eq!(token, "oa_dev_test_token");
    assert!(sync.gateway_available);
    assert_eq!(sync.models.len(), 1);
    assert_eq!(sync.models[0].id, "openai/gpt-4o-mini");
    assert_eq!(sync.models[0].provider_id.as_str(), MANAGED_PROVIDER_ID);
    assert_eq!(sync.models[0].provider, MANAGED_PROVIDER_NAME);
    Ok(())
}

#[test]
fn unauthorized_token_re_enrolls_and_reports_unavailable() -> Result<(), String> {
    let (base, handle) = spawn_mock(vec![
        (401, r#"{"error":{"message":"expired"}}"#.to_owned()),
        (200, r#"{"token":"oa_dev_fresh"}"#.to_owned()),
        (
            200,
            r#"{"data":[{"id":"anthropic/claude-sonnet-4"}]}"#.to_owned(),
        ),
    ])?;
    let client = ManagedGatewayClient::new(&base);
    let (sync, token) = client
        .sync_with_enrollment("device-2", Some("stale-token"))
        .map_err(|e| format!("re-enrolled sync: {}", e.message))?;
    handle
        .join()
        .map_err(|_| "mock server panicked".to_owned())?;
    assert_eq!(token, "oa_dev_fresh");
    assert_eq!(sync.models.len(), 1);
    assert_eq!(sync.models[0].id, "anthropic/claude-sonnet-4");

    let dead = ManagedGatewayClient::new("http://127.0.0.1:1");
    let Err(err) = dead.sync_with_enrollment("device-3", None) else {
        return Err("expected unreachable backend error".to_owned());
    };
    assert_eq!(err.kind, ManagedGatewayErrorKind::Unavailable);
    assert!(!err.message.contains("sk-bf"));
    Ok(())
}

#[test]
fn normalizes_managed_base_url() {
    assert_eq!(
        normalize_managed_base_url("http://127.0.0.1:8787"),
        "http://127.0.0.1:8787/v1"
    );
    assert_eq!(
        normalize_managed_base_url("http://127.0.0.1:8787/v1/"),
        "http://127.0.0.1:8787/v1"
    );
}

#[test]
fn configured_managed_url_is_opt_in_only() {
    assert_eq!(normalize_configured_managed_url(None), None);
    assert_eq!(normalize_configured_managed_url(Some("")), None);
    assert_eq!(normalize_configured_managed_url(Some("   ")), None);
    assert_eq!(
        normalize_configured_managed_url(Some("http://127.0.0.1:8787")),
        Some("http://127.0.0.1:8787/v1".to_owned())
    );
}

#[test]
fn managed_enroll_and_health_reject_response_over_64kib() -> Result<(), String> {
    let oversized_token = "t".repeat(70 * 1024);
    let enroll_body = format!(r#"{{"token":"{oversized_token}"}}"#);
    let oversized_msg = "m".repeat(70 * 1024);
    let health_body =
        format!(r#"{{"status":"ok","gateway":{{"available":true,"message":"{oversized_msg}"}}}}"#);
    let (base, handle) = spawn_mock(vec![(200, enroll_body), (200, health_body)])?;
    let client = ManagedGatewayClient::new(&base);

    let enroll_err = client
        .enroll_device("dev-oversized")
        .err()
        .ok_or_else(|| "enroll_device must reject >64 KiB response".to_owned())?;
    assert_eq!(enroll_err.kind, ManagedGatewayErrorKind::InvalidResponse);

    let health_err = client
        .health("oa_dev_token")
        .err()
        .ok_or_else(|| "health must reject >64 KiB response".to_owned())?;
    assert_eq!(health_err.kind, ManagedGatewayErrorKind::InvalidResponse);

    handle
        .join()
        .map_err(|_| "mock server panicked".to_owned())?;
    Ok(())
}

#[test]
fn min18_sync_catalog_rejects_redirect() -> Result<(), String> {
    let (base, handle) = spawn_mock(vec![(302, String::new())])?;
    let client = ManagedGatewayClient::new(&base);
    let err = client
        .sync_catalog("oa_dev_token")
        .err()
        .ok_or_else(|| "sync_catalog must reject 3xx redirect".to_owned())?;
    handle
        .join()
        .map_err(|_| "mock server panicked".to_owned())?;
    assert_eq!(err.kind, ManagedGatewayErrorKind::InvalidResponse);
    assert!(
        err.message.to_ascii_lowercase().contains("redirect"),
        "expected redirect error message, got: {}",
        err.message
    );
    Ok(())
}

#[test]
fn imp32e_cancelled_managed_sync_aborts_promptly_against_tarpit() -> Result<(), String> {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Instant;

    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| format!("bind tarpit: {e}"))?;
    let addr = listener
        .local_addr()
        .map_err(|e| format!("tarpit addr: {e}"))?;
    let accepted = Arc::new(AtomicBool::new(false));
    let stop_server = Arc::new(AtomicBool::new(false));
    let accepted_bg = Arc::clone(&accepted);
    let stop_bg = Arc::clone(&stop_server);
    let server = thread::spawn(move || {
        let Ok((mut stream, _)) = listener.accept() else {
            return;
        };
        accepted_bg.store(true, Ordering::Release);
        let _ = stream.set_read_timeout(Some(Duration::from_millis(50)));
        let mut buf = [0_u8; 1024];
        let _ = stream.read(&mut buf);
        let deadline = Instant::now() + Duration::from_secs(30);
        while !stop_bg.load(Ordering::Acquire) && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(25));
        }
    });

    let cancel = CancelHandle::new();
    let cancel_trigger = cancel.clone();
    let accepted_wait = Arc::clone(&accepted);
    let canceller = thread::spawn(move || {
        let wait_deadline = Instant::now() + Duration::from_secs(3);
        while !accepted_wait.load(Ordering::Acquire) && Instant::now() < wait_deadline {
            thread::sleep(Duration::from_millis(10));
        }
        thread::sleep(Duration::from_millis(30));
        cancel_trigger.cancel_no_unwind();
    });

    let start = Instant::now();
    let client = ManagedGatewayClient::new(format!("http://{addr}"));
    let err = client
        .sync_with_enrollment_cancellable("dev-tarpit", None, &cancel)
        .err()
        .ok_or_else(|| "expected cancelled managed sync error".to_owned())?;
    let elapsed = start.elapsed();

    stop_server.store(true, Ordering::Release);
    let _ = canceller.join();
    let _ = server.join();

    assert!(
        err.message.to_ascii_lowercase().contains("cancel"),
        "expected cancelled message, got: {}",
        err.message
    );
    assert!(
        elapsed < Duration::from_secs(2),
        "cancelled managed sync hung against tarpit for {elapsed:?}"
    );
    Ok(())
}
