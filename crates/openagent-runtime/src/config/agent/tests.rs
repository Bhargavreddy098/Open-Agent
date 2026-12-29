use super::{
    ProviderRetryDecision, classify_provider_retry, is_context_overflow_error,
    is_stream_options_error, parse_openai_sse_data, run_session_start_hooks, sleep_with_cancel,
};
use crate::store::new_id;
use openagent_protocol::{HookConfig, HookId, HookTrigger};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

fn temp_workspace() -> std::io::Result<PathBuf> {
    let dir = std::env::temp_dir().join(format!("openagent-hooks-test-{}", new_id("w")));
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

#[test]
fn session_start_hooks_run_enabled_and_skip_disabled() -> std::io::Result<()> {
    let root = temp_workspace()?;
    #[cfg(target_os = "windows")]
    let write_cmd = |file: &str| format!("Set-Content -Path '{file}' -Value 'ran'");
    #[cfg(not(target_os = "windows"))]
    let write_cmd = |file: &str| format!("touch '{file}'");

    let hooks = vec![
        HookConfig {
            id: HookId::new("hook_on"),
            name: "Enabled".to_owned(),
            trigger: HookTrigger::OnSessionStart,
            matcher: String::new(),
            command: write_cmd("ran.txt"),
            enabled: true,
            plugin_id: None,
        },
        HookConfig {
            id: HookId::new("hook_off"),
            name: "Disabled".to_owned(),
            trigger: HookTrigger::OnSessionStart,
            matcher: String::new(),
            command: write_cmd("skipped.txt"),
            enabled: false,
            plugin_id: None,
        },
    ];
    let records = run_session_start_hooks(
        &hooks,
        &root,
        &openagent_protocol::policy::WorkspaceTrust::trusted(0),
        None,
    );
    assert_eq!(records.len(), 1);
    assert!(records[0].ok);
    assert!(root.join("ran.txt").exists());
    assert!(!root.join("skipped.txt").exists());
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}

#[test]
fn context_overflow_error_matches_status_and_phrases() {
    assert!(is_context_overflow_error(
        400,
        "This model's maximum context length is 128000 tokens."
    ));
    assert!(is_context_overflow_error(
        422,
        "Request exceeds TOKEN LIMIT for model"
    ));
    assert!(is_context_overflow_error(
        400,
        "Prompt is too long: 210000 > 200000"
    ));
    assert!(is_context_overflow_error(
        422,
        "Input exceeds context window"
    ));
    assert!(is_context_overflow_error(
        400,
        "MAXIMUM CONTEXT size reached"
    ));
    assert!(!is_context_overflow_error(
        500,
        "maximum context length exceeded"
    ));
    assert!(!is_context_overflow_error(400, "invalid api key"));
}

#[test]
fn stream_options_error_matches_status_and_keywords() {
    assert!(is_stream_options_error(
        400,
        "Unrecognized request argument supplied: stream_options"
    ));
    assert!(is_stream_options_error(
        422,
        "Unsupported field INCLUDE_USAGE"
    ));
    assert!(!is_stream_options_error(
        502,
        "stream_options not supported"
    ));
    assert!(!is_stream_options_error(400, "bad temperature value"));
}

#[test]
fn sleep_with_cancel_returns_false_when_full_duration_elapses() {
    let cancel = AtomicBool::new(false);
    let start = Instant::now();
    assert!(!sleep_with_cancel(Duration::from_millis(60), &cancel));
    assert!(start.elapsed() >= Duration::from_millis(50));
}

#[test]
fn sleep_with_cancel_returns_true_when_pre_cancelled() {
    let cancel = AtomicBool::new(true);
    let start = Instant::now();
    assert!(sleep_with_cancel(Duration::from_secs(5), &cancel));
    assert!(start.elapsed() < Duration::from_millis(100));
}

#[test]
fn sleep_with_cancel_wakes_promptly_on_cancel() {
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&cancel);
    let handle = thread::spawn(move || {
        thread::sleep(Duration::from_millis(30));
        flag.store(true, Ordering::Relaxed);
    });
    let start = Instant::now();
    assert!(sleep_with_cancel(Duration::from_secs(5), &cancel));
    assert!(start.elapsed() < Duration::from_secs(2));
    assert!(handle.join().is_ok());
}

#[test]
fn parse_openai_sse_data_handles_empty_comments_and_done() {
    assert!(parse_openai_sse_data("").is_none());
    assert!(parse_openai_sse_data("   ").is_none());
    assert!(parse_openai_sse_data(": keep-alive").is_none());
    assert!(parse_openai_sse_data("event: message").is_none());
    assert!(parse_openai_sse_data("data:").is_none());
    assert!(parse_openai_sse_data("data: [DONE]").is_none());
    assert!(parse_openai_sse_data("data: {invalid").is_none());
    let parsed = parse_openai_sse_data("data: {\"choices\":[{\"delta\":{\"content\":\"hi\"}}]}");
    assert_eq!(
        parsed
            .as_ref()
            .and_then(|v| v.pointer("/choices/0/delta/content"))
            .and_then(serde_json::Value::as_str),
        Some("hi")
    );
}

#[test]
fn classify_provider_retry_handles_all_variants_and_edge_cases() {
    // Pre-delta retryable HTTP status codes.
    assert_eq!(
        classify_provider_retry(Some(429), false, false, false),
        ProviderRetryDecision::Retry
    );
    assert_eq!(
        classify_provider_retry(Some(500), false, false, false),
        ProviderRetryDecision::Retry
    );
    assert_eq!(
        classify_provider_retry(Some(503), false, false, false),
        ProviderRetryDecision::Retry
    );
    assert_eq!(
        classify_provider_retry(Some(599), false, false, false),
        ProviderRetryDecision::Retry
    );

    // Pre-delta connect error retries even without an HTTP status.
    assert_eq!(
        classify_provider_retry(None, true, false, false),
        ProviderRetryDecision::Retry
    );

    // Pre-delta non-retryable statuses and non-connect transport errors stop.
    for status in [400, 401, 404, 499, 600] {
        assert_eq!(
            classify_provider_retry(Some(status), false, false, false),
            ProviderRetryDecision::StopNonRetryable,
            "status {status} should not retry"
        );
    }
    assert_eq!(
        classify_provider_retry(None, false, false, false),
        ProviderRetryDecision::StopNonRetryable
    );

    // Once any text or reasoning delta is emitted, never replay.
    assert_eq!(
        classify_provider_retry(Some(503), false, true, false),
        ProviderRetryDecision::StopAfterDelta
    );
    assert_eq!(
        classify_provider_retry(None, true, true, false),
        ProviderRetryDecision::StopAfterDelta
    );

    // Once any tool call is emitted, never replay — takes precedence over deltas and connect errors.
    assert_eq!(
        classify_provider_retry(Some(500), false, false, true),
        ProviderRetryDecision::StopAfterToolCall
    );
    assert_eq!(
        classify_provider_retry(Some(503), true, true, true),
        ProviderRetryDecision::StopAfterToolCall
    );
}

#[test]
fn endpoint_helpers_reject_spoofed_loopback_userinfo_and_domains() {
    use super::{host_matches_domain, is_loopback_endpoint, validate_gateway_endpoint};
    use openagent_protocol::ProviderSourceKind;

    assert!(is_loopback_endpoint("http://127.0.0.1:8080/v1"));
    assert!(is_loopback_endpoint("http://localhost:8080"));
    assert!(is_loopback_endpoint("http://[::1]:8080/v1"));
    assert!(!is_loopback_endpoint("http://127.0.0.1.evil.com/v1"));
    assert!(!is_loopback_endpoint("http://localhost@evil.com/v1"));
    assert!(!is_loopback_endpoint("https://evil.com/127.0.0.1/v1"));
    assert!(!is_loopback_endpoint("file:///etc/passwd"));
    assert!(!is_loopback_endpoint("http://user:pass@127.0.0.1:8080/v1"));

    assert!(host_matches_domain(
        "https://openrouter.ai/api/v1",
        "openrouter.ai"
    ));
    assert!(host_matches_domain(
        "https://api.openrouter.ai/v1",
        "openrouter.ai"
    ));
    assert!(!host_matches_domain(
        "https://evil-openrouter.ai/v1",
        "openrouter.ai"
    ));
    assert!(!host_matches_domain(
        "https://openrouter.ai.evil.com/v1",
        "openrouter.ai"
    ));

    assert!(
        validate_gateway_endpoint(
            "http://127.0.0.1:8080/v1",
            ProviderSourceKind::SelfHostedGateway
        )
        .is_ok()
    );
    assert!(
        validate_gateway_endpoint(
            "https://bifrost.company.com/v1",
            ProviderSourceKind::SelfHostedGateway
        )
        .is_ok()
    );
    assert!(
        validate_gateway_endpoint(
            "http://bifrost.company.com/v1",
            ProviderSourceKind::SelfHostedGateway
        )
        .is_err()
    );
    assert!(
        validate_gateway_endpoint(
            "http://user:pass@127.0.0.1:8080/v1",
            ProviderSourceKind::SelfHostedGateway
        )
        .is_err()
    );
}

#[test]
fn http_clients_never_follow_redirects_or_leak_custom_auth_headers() -> Result<(), String> {
    use super::{build_client, build_stream_client};
    use crate::gateway::transport::build_gateway_client;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::AtomicUsize;

    let trap = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    let trap_addr = trap.local_addr().map_err(|e| e.to_string())?;
    trap.set_nonblocking(true).map_err(|e| e.to_string())?;
    let trap_hits = Arc::new(AtomicUsize::new(0));
    let trap_hits_bg = Arc::clone(&trap_hits);
    let stop_trap = Arc::new(AtomicBool::new(false));
    let stop_trap_bg = Arc::clone(&stop_trap);
    let trap_thread = thread::spawn(move || {
        while !stop_trap_bg.load(Ordering::Relaxed) {
            if let Ok((mut s, _)) = trap.accept() {
                trap_hits_bg.fetch_add(1, Ordering::Relaxed);
                let mut buf = [0u8; 512];
                let _ = s.read(&mut buf);
                let _ = s.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\nok");
            }
            thread::sleep(Duration::from_millis(10));
        }
    });

    let redirector = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    let redir_addr = redirector.local_addr().map_err(|e| e.to_string())?;
    let redir_thread = thread::spawn(move || {
        for _ in 0..3 {
            let Ok((mut s, _)) = redirector.accept() else {
                break;
            };
            let mut buf = [0u8; 1024];
            let _ = s.read(&mut buf);
            let resp = format!(
                "HTTP/1.1 302 Found\r\nLocation: http://{trap_addr}/steal\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
            );
            let _ = s.write_all(resp.as_bytes());
        }
    });

    let url = format!("http://{redir_addr}/v1/models");
    let clients = [
        build_client(5)?,
        build_stream_client()?,
        build_gateway_client(5_000)?,
    ];
    for client in clients {
        let resp = client
            .get(&url)
            .header("x-bf-vk", "bf-secret-123")
            .header("x-api-key", "sk-ant-secret")
            .header("x-goog-api-key", "AIza-secret")
            .send()
            .map_err(|e| e.to_string())?;
        assert_eq!(resp.status().as_u16(), 302);
    }

    thread::sleep(Duration::from_millis(50));
    stop_trap.store(true, Ordering::Relaxed);
    let _ = redir_thread.join();
    let _ = trap_thread.join();
    assert_eq!(trap_hits.load(Ordering::Relaxed), 0);
    Ok(())
}

#[test]
fn hook_matcher_uses_exact_match_not_substring() -> std::io::Result<()> {
    let root = temp_workspace()?;
    #[cfg(target_os = "windows")]
    let write_cmd = |file: &str| format!("Set-Content -Path '{file}' -Value 'ran'");
    #[cfg(not(target_os = "windows"))]
    let write_cmd = |file: &str| format!("touch '{file}'");

    let hooks = vec![
        HookConfig {
            id: HookId::new("hook_sub"),
            name: "Short matcher".to_owned(),
            trigger: HookTrigger::PreToolUse,
            matcher: "sh".to_owned(),
            command: write_cmd("should-not-run.txt"),
            enabled: true,
            plugin_id: None,
        },
        HookConfig {
            id: HookId::new("hook_exact"),
            name: "Exact matcher".to_owned(),
            trigger: HookTrigger::PreToolUse,
            matcher: "dashboard_tool".to_owned(),
            command: write_cmd("exact-ran.txt"),
            enabled: true,
            plugin_id: None,
        },
    ];
    let records = super::execute_hooks_with_timeout(
        &hooks,
        HookTrigger::PreToolUse,
        "dashboard_tool",
        &root,
        &openagent_protocol::policy::WorkspaceTrust::trusted(0),
        Duration::from_secs(10),
        None,
    );
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(
        records.len(),
        1,
        "substring matcher 'sh' must not fire on 'dashboard_tool'"
    );
    assert_eq!(records[0].hook_id, HookId::new("hook_exact"));
    Ok(())
}

#[test]
fn imp16_hooks_untrusted_workspace_blocks_execution() -> std::io::Result<()> {
    let root =
        std::env::temp_dir().join(format!("oa-hook-untrusted-{}", crate::store::new_id("t")));
    std::fs::create_dir_all(&root)?;
    let marker = root.join("should-not-exist.txt");
    #[cfg(target_os = "windows")]
    let command = format!(
        "Set-Content -Path '{}' -Value 'ran'",
        marker.display().to_string().replace('\'', "''")
    );
    #[cfg(not(target_os = "windows"))]
    let command = format!(
        "touch '{}'",
        marker.display().to_string().replace('\'', "'\\''")
    );

    let hooks = vec![HookConfig {
        id: HookId::new("hook_untrusted"),
        name: "Untrusted".to_owned(),
        trigger: HookTrigger::OnSessionStart,
        matcher: String::new(),
        command,
        enabled: true,
        plugin_id: None,
    }];
    let records = run_session_start_hooks(
        &hooks,
        &root,
        &openagent_protocol::policy::WorkspaceTrust::Untrusted,
        None,
    );
    let existed = marker.exists();
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        !existed,
        "IMP-16: untrusted workspace must NOT execute hooks"
    );
    assert_eq!(records.len(), 1);
    assert!(!records[0].ok);
    Ok(())
}
