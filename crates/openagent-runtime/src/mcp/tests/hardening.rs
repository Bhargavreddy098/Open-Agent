//! Behavioral hardening tests for Task 4.4.3 (`C4`, `C5`, `ER-I11`, `ER-I12`,
//! `ER-M1`, `HPC-4`, `HPC-7`, `HPC-9`, `HPE-3`, `HR2-5`).

use super::super::McpConnectionPool;
use super::{fake_config, io_err, temp_dir};
use openagent_protocol::{McpServerConfig, McpTransportKind, ToolApprovalDefault};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::{Read as _, Write as _};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const COUNTER_SERVER: &str = r"
const fs = require('fs');
const countFile = process.argv[2];
let buf = '';
function send(obj) { process.stdout.write(JSON.stringify(obj) + '\n'); }
process.stdin.setEncoding('utf8');
process.stdin.on('data', (chunk) => {
  buf += chunk;
  let idx;
  while ((idx = buf.indexOf('\n')) >= 0) {
    const line = buf.slice(0, idx).trim();
    buf = buf.slice(idx + 1);
    if (!line) continue;
    const msg = JSON.parse(line);
    if (msg.method === 'initialize') {
      send({
        jsonrpc: '2.0',
        id: msg.id,
        result: { protocolVersion: '2025-03-26', capabilities: { tools: {} }, serverInfo: { name: 'counter', version: '1.0' } }
      });
    } else if (msg.method === 'tools/call') {
      fs.appendFileSync(countFile, (msg.params.name || '') + '\n');
      const name = msg.params.name;
      if (name === 'timeout') {
        // never reply
      } else if (name === 'eof') {
        process.exit(0);
      } else if (name === 'echo_pid') {
        send({ jsonrpc: '2.0', id: msg.id, result: { content: [{ type: 'text', text: String(process.pid) }] } });
      } else if (name === 'env_leak') {
        const key = (msg.params.arguments && msg.params.arguments.key) || '';
        const val = {
          leaked: process.env.LEAKED || '',
          direct: process.env[key] || '',
        };
        send({ jsonrpc: '2.0', id: msg.id, result: { content: [{ type: 'text', text: JSON.stringify(val) }] } });
      } else if (name === 'big_cl') {
        process.stdout.write('CONTENT-LENGTH: 1000000000\r\n\r\n{}');
      } else if (name === 'die_then_write') {
        send({ jsonrpc: '2.0', id: msg.id, result: { content: [{ type: 'text', text: 'ok' }] } });
        process.exit(0);
      }
    }
  }
});
";

#[test]
fn mcp_stdio_partial_write_timeout_and_eof_map_to_outcome_unknown_without_retry()
-> std::io::Result<()> {
    let dir = temp_dir()?;
    let script = dir.join("counter.js");
    let count_file = dir.join("calls.log");
    std::fs::write(&script, COUNTER_SERVER)?;

    let cfg = fake_config("retry-check", &script, &count_file, 250);
    let pool = McpConnectionPool::new();

    // 1. Timeout: must deliver exactly 1 tools/call and return non-retryable OutcomeUnknown.
    let timeout_res = pool.call_tool_typed(
        &cfg,
        "timeout",
        json!({}),
        &BTreeMap::new(),
        openagent_protocol::policy::WorkspaceTrust::trusted(1),
        openagent_protocol::policy::PolicyGeneration::initial(),
        None,
        None,
        || Ok(()),
    );
    match timeout_res {
        Err(err) => {
            assert!(
                err.is_outcome_unknown() && !err.is_retryable_pre_write(),
                "timeout must be non-retryable OutcomeUnknown, got {err:?}"
            );
        }
        Ok(_) => return Err(io_err("timeout must return Err".to_owned())),
    }
    let log = std::fs::read_to_string(&count_file).unwrap_or_default();
    assert_eq!(
        log.lines().filter(|l| *l == "timeout").count(),
        1,
        "timeout must NOT retry; calls log: {log:?}"
    );

    // 2. Immediate EOF after dispatch: must deliver exactly 1 tools/call and return OutcomeUnknown.
    let eof_res = pool.call_tool_typed(
        &cfg,
        "eof",
        json!({}),
        &BTreeMap::new(),
        openagent_protocol::policy::WorkspaceTrust::trusted(1),
        openagent_protocol::policy::PolicyGeneration::initial(),
        None,
        None,
        || Ok(()),
    );
    match eof_res {
        Err(err) => {
            assert!(
                err.is_outcome_unknown() && !err.is_retryable_pre_write(),
                "eof must be non-retryable OutcomeUnknown, got {err:?}"
            );
        }
        Ok(_) => return Err(io_err("eof must return Err".to_owned())),
    }
    let log = std::fs::read_to_string(&count_file).unwrap_or_default();
    assert_eq!(
        log.lines().filter(|l| *l == "eof").count(),
        1,
        "eof must NOT retry; calls log: {log:?}"
    );

    // 3. Dead child pipe on next call (mid-write / broken pipe): must NOT auto-respawn and retry!
    let _ = pool
        .call_tool(&cfg, "die_then_write", json!({}))
        .map_err(io_err)?;
    thread::sleep(Duration::from_millis(80));
    let after_die = pool.call_tool_typed(
        &cfg,
        "eof",
        json!({}),
        &BTreeMap::new(),
        openagent_protocol::policy::WorkspaceTrust::trusted(1),
        openagent_protocol::policy::PolicyGeneration::initial(),
        None,
        None,
        || Ok(()),
    );
    match after_die {
        Err(err) => {
            assert!(
                err.is_outcome_unknown() && !err.is_retryable_pre_write(),
                "eof after die_then_write must be non-retryable OutcomeUnknown, got {err:?}"
            );
        }
        Ok(_) => {
            return Err(io_err(
                "eof after die_then_write must return Err".to_owned(),
            ));
        }
    }
    let log = std::fs::read_to_string(&count_file).unwrap_or_default();
    let eof_count = log.lines().filter(|l| *l == "eof").count();
    assert!(
        eof_count == 1 || eof_count == 2,
        "post-write/broken-pipe error must NOT auto-retry (expected 1 on mid-exit broken pipe or 2 on clean respawn); calls log: {log:?}"
    );

    pool.shutdown_all();
    let _ = std::fs::remove_dir_all(dir);
    Ok(())
}

#[test]
fn mcp_stdio_rejects_oversized_and_mixed_case_content_length_without_oom() -> std::io::Result<()> {
    let dir = temp_dir()?;
    let script = dir.join("big_cl.js");
    let count_file = dir.join("calls.log");
    std::fs::write(&script, COUNTER_SERVER)?;

    let cfg = fake_config("big-cl", &script, &count_file, 1_500);
    let pool = McpConnectionPool::new();
    let start = Instant::now();
    let res = pool.call_tool(&cfg, "big_cl", json!({}));
    let elapsed = start.elapsed();

    let err = res.err().unwrap_or_default();
    assert!(!err.is_empty(), "oversized CONTENT-LENGTH must fail");
    let lower = err.to_ascii_lowercase();
    assert!(
        lower.contains("limit") || lower.contains("exceed") || lower.contains("max_mcp"),
        "expected limit error for oversized CONTENT-LENGTH, got: {err}"
    );
    assert!(
        elapsed < Duration::from_millis(1_000),
        "must reject oversized CONTENT-LENGTH promptly without waiting for timeout, took {elapsed:?}"
    );

    pool.shutdown_all();
    let _ = std::fs::remove_dir_all(dir);
    Ok(())
}

fn read_http_request(stream: &mut std::net::TcpStream) -> Option<(String, String)> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    let header_end = loop {
        let n = stream.read(&mut tmp).ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
    };
    let headers = String::from_utf8_lossy(&buf[..header_end]).into_owned();
    let content_length = headers
        .lines()
        .find_map(|line| {
            let (k, v) = line.split_once(':')?;
            k.trim()
                .eq_ignore_ascii_case("content-length")
                .then(|| v.trim().parse::<usize>().ok())
                .flatten()
        })
        .unwrap_or(0);
    while buf.len() < header_end + content_length {
        let n = stream.read(&mut tmp).ok()?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
    }
    let body = String::from_utf8_lossy(&buf[header_end..]).into_owned();
    Some((headers, body))
}

fn http_cfg(id: &str, url: String) -> McpServerConfig {
    McpServerConfig {
        id: id.to_owned(),
        name: "HTTP Hardening".to_owned(),
        transport: McpTransportKind::Http,
        command: String::new(),
        args: Vec::new(),
        env: BTreeMap::new(),
        headers: BTreeMap::new(),
        secret_env_refs: Vec::new(),
        url,
        enabled: true,
        timeout_ms: 2_000,
        plugin_id: None,
        default_policy: ToolApprovalDefault::Ask,
        cached_tools: Vec::new(),
    }
}

#[test]
fn mcp_http_rejects_redirect_mismatched_id_null_id_and_oversized_body() -> std::io::Result<()> {
    // Sub-case (a): Monotonic IDs starting at 2.
    {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let addr = listener.local_addr()?;
        let seen_ids = Arc::new(Mutex::new(Vec::<u64>::new()));
        let seen_clone = Arc::clone(&seen_ids);
        let server = thread::spawn(move || {
            for stream in listener.incoming().flatten().take(4) {
                let mut stream = stream;
                let Some((_, body)) = read_http_request(&mut stream) else {
                    break;
                };
                let msg: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
                let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
                let id = msg.get("id").and_then(Value::as_u64);
                if method == "initialize" {
                    let resp = json!({
                        "jsonrpc": "2.0",
                        "id": id.unwrap_or(1),
                        "result": { "protocolVersion": "2025-03-26", "capabilities": { "tools": {} } }
                    })
                    .to_string();
                    let _ = write!(
                        stream,
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nMcp-Session-Id: s1\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp}",
                        resp.len()
                    );
                } else if method == "notifications/initialized" {
                    let _ = write!(
                        stream,
                        "HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    );
                } else if method == "tools/call" {
                    if let Some(call_id) = id {
                        seen_clone
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .push(call_id);
                    }
                    let resp = json!({
                        "jsonrpc": "2.0",
                        "id": id.unwrap_or(0),
                        "result": { "content": [{ "type": "text", "text": "ok" }] }
                    })
                    .to_string();
                    let _ = write!(
                        stream,
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp}",
                        resp.len()
                    );
                }
            }
        });
        let pool = McpConnectionPool::new();
        let cfg = http_cfg("mono", format!("http://{addr}/mcp"));
        let _ = pool.call_tool(&cfg, "ping", json!({})).map_err(io_err)?;
        let _ = pool.call_tool(&cfg, "ping", json!({})).map_err(io_err)?;
        let _ = server.join();
        let ids = seen_ids
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        assert_eq!(ids, vec![2, 3], "HTTP IDs must be monotonic starting at 2");
    }

    // Sub-case (b) & (c): Mismatched ID and null ID rejected on both JSON and SSE.
    for (label, use_sse, resp_id) in [
        ("json-mismatch", false, json!(999)),
        ("json-null", false, Value::Null),
        ("sse-mismatch", true, json!(999)),
        ("sse-null", true, Value::Null),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let addr = listener.local_addr()?;
        let server = thread::spawn(move || {
            for stream in listener.incoming().flatten().take(3) {
                let mut stream = stream;
                let Some((_, body)) = read_http_request(&mut stream) else {
                    break;
                };
                let msg: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
                let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
                if method == "initialize" {
                    let resp = json!({
                        "jsonrpc": "2.0",
                        "id": 1,
                        "result": { "protocolVersion": "2025-03-26", "capabilities": { "tools": {} } }
                    })
                    .to_string();
                    let _ = write!(
                        stream,
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nMcp-Session-Id: s1\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp}",
                        resp.len()
                    );
                } else if method == "notifications/initialized" {
                    let _ = write!(
                        stream,
                        "HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    );
                } else if method == "tools/call" {
                    let payload = json!({
                        "jsonrpc": "2.0",
                        "id": resp_id,
                        "result": { "content": [{ "type": "text", "text": "wrong" }] }
                    })
                    .to_string();
                    if use_sse {
                        let sse = format!("event: message\ndata: {payload}\n\n");
                        let _ = write!(
                            stream,
                            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{sse}",
                            sse.len()
                        );
                    } else {
                        let _ = write!(
                            stream,
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                            payload.len()
                        );
                    }
                }
            }
        });
        let pool = McpConnectionPool::new();
        let cfg = http_cfg(label, format!("http://{addr}/mcp"));
        let res = pool.call_tool(&cfg, "ping", json!({}));
        let _ = server.join();
        assert!(res.is_err(), "{label} must reject invalid response id");
    }

    // Sub-case (d): Redirect must NOT be followed.
    {
        let target = TcpListener::bind("127.0.0.1:0")?;
        let target_addr = target.local_addr()?;
        let _ = target.set_nonblocking(true);
        let redir_listener = TcpListener::bind("127.0.0.1:0")?;
        let redir_addr = redir_listener.local_addr()?;
        let target_hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let hits_clone = Arc::clone(&target_hits);
        let target_srv = thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_millis(600);
            while Instant::now() < deadline {
                if let Ok((mut s, _)) = target.accept() {
                    hits_clone.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    let resp = json!({
                        "jsonrpc": "2.0",
                        "id": 1,
                        "result": { "protocolVersion": "2025-03-26", "capabilities": {} }
                    })
                    .to_string();
                    let _ = write!(
                        s,
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp}",
                        resp.len()
                    );
                } else {
                    thread::sleep(Duration::from_millis(10));
                }
            }
        });
        let redir_srv = thread::spawn(move || {
            if let Some(mut stream) = redir_listener.incoming().flatten().next() {
                let _ = read_http_request(&mut stream);
                let _ = write!(
                    stream,
                    "HTTP/1.1 307 Temporary Redirect\r\nLocation: http://{target_addr}/mcp\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
            }
        });
        let pool = McpConnectionPool::new();
        let cfg = http_cfg("redir", format!("http://{redir_addr}/mcp"));
        let res = pool.call_tool(&cfg, "ping", json!({}));
        let _ = redir_srv.join();
        let _ = target_srv.join();
        assert!(res.is_err(), "redirect must be rejected");
        assert_eq!(
            target_hits.load(std::sync::atomic::Ordering::SeqCst),
            0,
            "redirect target must never be contacted"
        );
    }

    // Sub-case (e): Oversized body (> 4 MiB) rejected.
    {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let addr = listener.local_addr()?;
        let server = thread::spawn(move || {
            for stream in listener.incoming().flatten().take(3) {
                let mut stream = stream;
                let Some((_, body)) = read_http_request(&mut stream) else {
                    break;
                };
                let msg: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
                let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
                if method == "initialize" {
                    let resp = json!({
                        "jsonrpc": "2.0",
                        "id": 1,
                        "result": { "protocolVersion": "2025-03-26", "capabilities": { "tools": {} } }
                    })
                    .to_string();
                    let _ = write!(
                        stream,
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nMcp-Session-Id: s1\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp}",
                        resp.len()
                    );
                } else if method == "notifications/initialized" {
                    let _ = write!(
                        stream,
                        "HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    );
                } else if method == "tools/call" {
                    let big = "a".repeat(4 * 1024 * 1024 + 65_536);
                    let payload = format!(
                        "{{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{{\"content\":[{{\"type\":\"text\",\"text\":\"{big}\"}}]}}}}"
                    );
                    let _ = write!(
                        stream,
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                        payload.len()
                    );
                }
            }
        });
        let pool = McpConnectionPool::new();
        let cfg = http_cfg("oversized", format!("http://{addr}/mcp"));
        let res = pool.call_tool(&cfg, "ping", json!({}));
        let _ = server.join();
        let err = res.err().unwrap_or_default();
        let lower = err.to_ascii_lowercase();
        assert!(
            lower.contains("limit") || lower.contains("exceed") || lower.contains("max_mcp"),
            "oversized HTTP body must fail with limit error, got: {err}"
        );
    }

    Ok(())
}

#[test]
fn mcp_cancel_kills_hung_stdio_tree_without_blocking_other_servers() -> std::io::Result<()> {
    let dir = temp_dir()?;
    let script = dir.join("counter.js");
    let count_a = dir.join("a.log");
    let count_b = dir.join("b.log");
    std::fs::write(&script, COUNTER_SERVER)?;

    let cfg_a = fake_config("hung-a", &script, &count_a, 10_000);
    let cfg_b = fake_config("fast-b", &script, &count_b, 5_000);
    let pool = Arc::new(McpConnectionPool::new());

    // Warm both sessions so we measure cancel/kill latency, not node startup.
    let _ = pool
        .call_tool(&cfg_a, "echo_pid", json!({}))
        .map_err(io_err)?;
    let _ = pool
        .call_tool(&cfg_b, "echo_pid", json!({}))
        .map_err(io_err)?;

    let pool_a = Arc::clone(&pool);
    let cfg_a_thread = cfg_a.clone();
    let call_a = thread::spawn(move || pool_a.call_tool(&cfg_a_thread, "timeout", json!({})));

    // Wait briefly until A writes its tools/call log line.
    let wait_start = Instant::now();
    while wait_start.elapsed() < Duration::from_secs(2) {
        if std::fs::read_to_string(&count_a)
            .unwrap_or_default()
            .contains("timeout")
        {
            break;
        }
        thread::sleep(Duration::from_millis(15));
    }

    let cancel_start = Instant::now();
    // Must kill A's Job Object tree immediately without blocking on A's slot mutex!
    pool.shutdown_server(&cfg_a.id);
    let shutdown_elapsed = cancel_start.elapsed();
    assert!(
        shutdown_elapsed < Duration::from_secs(1),
        "shutdown_server blocked on busy slot for {shutdown_elapsed:?}"
    );

    // Server B must complete immediately.
    let b_start = Instant::now();
    let (b_out, _) = pool
        .call_tool(&cfg_b, "echo_pid", json!({}))
        .map_err(io_err)?;
    assert_ne!(b_out, "");
    assert!(
        b_start.elapsed() < Duration::from_secs(1),
        "server B blocked during server A shutdown"
    );

    let a_res = call_a
        .join()
        .map_err(|_| io_err("join A failed".to_owned()))?;
    assert!(
        a_res.is_err(),
        "hung server A must fail after shutdown/kill"
    );
    assert!(
        cancel_start.elapsed() < Duration::from_secs(2),
        "hung server A did not terminate promptly: {:?}",
        cancel_start.elapsed()
    );

    pool.shutdown_all();
    let _ = std::fs::remove_dir_all(dir);
    Ok(())
}

#[test]
fn mcp_config_blocks_unscoped_parent_env_secret_expansion() -> std::io::Result<()> {
    let candidate_keys = [
        "COMPUTERNAME",
        "USERNAME",
        "USERDOMAIN",
        "PROCESSOR_IDENTIFIER",
        "NUMBER_OF_PROCESSORS",
    ];
    let Some((key, parent_val)) = candidate_keys.iter().find_map(|k| {
        std::env::var(k)
            .ok()
            .filter(|v| !v.trim().is_empty())
            .map(|v| (*k, v))
    }) else {
        return Err(io_err(
            "expected at least one non-allowlisted parent env var to exist".to_owned(),
        ));
    };

    let dir = temp_dir()?;
    let script = dir.join("env.js");
    let count_file = dir.join("env.log");
    std::fs::write(&script, COUNTER_SERVER)?;

    let mut cfg = fake_config("env-leak-test", &script, &count_file, 5_000);
    cfg.env.insert("LEAKED".to_owned(), format!("${{{key}}}"));
    cfg.secret_env_refs = vec![key.to_owned()];

    let pool = McpConnectionPool::new();
    let (out, _) = pool
        .call_tool(&cfg, "env_leak", json!({ "key": key }))
        .map_err(io_err)?;
    let parsed: Value =
        serde_json::from_str(&out).map_err(|e| io_err(format!("invalid env_leak json: {e}")))?;
    assert_ne!(
        parsed.get("leaked").and_then(Value::as_str),
        Some(parent_val.as_str()),
        "unscoped parent env var `${{{key}}}` leaked via template expansion!"
    );
    assert_ne!(
        parsed.get("direct").and_then(Value::as_str),
        Some(parent_val.as_str()),
        "unscoped parent env var `{key}` leaked via secret_env_refs!"
    );

    pool.shutdown_all();
    let _ = std::fs::remove_dir_all(dir);
    Ok(())
}

#[test]
fn mcp_limits_error_variants_depth_budget_and_image_placeholder() -> std::io::Result<()> {
    use super::super::limits::{
        MAX_MCP_JSON_DEPTH, MAX_MCP_MESSAGE_BYTES, McpResponseBudget, McpRpcError,
        check_json_depth, parse_content_length_header,
    };
    use super::super::pool::UNSUPPORTED_IMAGE_PLACEHOLDER;

    // 9-variant McpRpcError retryability contract.
    assert!(
        McpRpcError::PreWriteConnect {
            msg: "conn".to_owned()
        }
        .is_retryable_pre_write()
    );
    assert!(
        McpRpcError::PreWriteSerialize {
            msg: "ser".to_owned()
        }
        .is_retryable_pre_write()
    );
    for err in [
        McpRpcError::WritePartialOrFlush {
            msg: "w".to_owned(),
        },
        McpRpcError::PostWriteTimeout {
            msg: "t".to_owned(),
        },
        McpRpcError::PostWriteTransportClosed {
            msg: "c".to_owned(),
        },
        McpRpcError::PostWriteProtocolError {
            msg: "p".to_owned(),
        },
        McpRpcError::RemoteError {
            code: Some(-32000),
            msg: "r".to_owned(),
        },
        McpRpcError::Cancelled,
        McpRpcError::ResourceLimitExceeded {
            limit: "max_mcp_message_bytes",
            max: MAX_MCP_MESSAGE_BYTES,
            post_write: true,
        },
        McpRpcError::ResourceLimitExceeded {
            limit: "max_mcp_message_bytes",
            max: MAX_MCP_MESSAGE_BYTES,
            post_write: false,
        },
    ] {
        assert!(
            !err.is_retryable_pre_write(),
            "error must NOT be retryable pre-write: {err:?}"
        );
    }

    // Content-Length parsing (arbitrary ASCII case, reject negative/malformed/oversized).
    assert_eq!(
        parse_content_length_header("CoNtEnT-lEnGtH: 42", MAX_MCP_MESSAGE_BYTES).ok(),
        Some(Some(42))
    );
    assert_eq!(
        parse_content_length_header("X-Other: 1", MAX_MCP_MESSAGE_BYTES).ok(),
        Some(None)
    );
    assert!(parse_content_length_header("Content-Length: -5", MAX_MCP_MESSAGE_BYTES).is_err());
    assert!(parse_content_length_header("Content-Length: 12abc", MAX_MCP_MESSAGE_BYTES).is_err());
    assert!(matches!(
        parse_content_length_header("CONTENT-LENGTH: 1000000000", MAX_MCP_MESSAGE_BYTES),
        Err(McpRpcError::ResourceLimitExceeded {
            limit: "max_mcp_message_bytes",
            ..
        })
    ));

    // JSON nesting depth check respects strings and rejects > MAX_MCP_JSON_DEPTH.
    let mut nested = "[".repeat(MAX_MCP_JSON_DEPTH);
    nested.push_str(&"]".repeat(MAX_MCP_JSON_DEPTH));
    assert!(check_json_depth(nested.as_bytes(), MAX_MCP_JSON_DEPTH).is_ok());
    let mut too_deep = "[".repeat(MAX_MCP_JSON_DEPTH + 1);
    too_deep.push_str(&"]".repeat(MAX_MCP_JSON_DEPTH + 1));
    assert!(matches!(
        check_json_depth(too_deep.as_bytes(), MAX_MCP_JSON_DEPTH),
        Err(McpRpcError::ResourceLimitExceeded {
            limit: "max_mcp_json_depth",
            ..
        })
    ));
    let brackets_in_string = format!("\"{}\"", "[".repeat(MAX_MCP_JSON_DEPTH + 20));
    assert!(check_json_depth(brackets_in_string.as_bytes(), MAX_MCP_JSON_DEPTH).is_ok());

    // RAII aggregate byte budget returns bytes on drop.
    let budget = McpResponseBudget::new(100);
    {
        let _r1 = budget
            .try_reserve(60, true)
            .map_err(|e| io_err(e.message()))?;
        assert!(budget.try_reserve(50, true).is_err());
        assert_eq!(budget.used_bytes(), 60);
    }
    assert_eq!(budget.used_bytes(), 0);
    assert!(budget.try_reserve(100, true).is_ok());

    // Unsupported image block produces explicit placeholder instead of silent drop.
    let dir = temp_dir()?;
    let script = dir.join("img.js");
    let count_file = dir.join("img.log");
    let js = r"
let buf = '';
process.stdin.setEncoding('utf8');
process.stdin.on('data', (chunk) => {
  buf += chunk;
  let idx;
  while ((idx = buf.indexOf('\n')) >= 0) {
    const line = buf.slice(0, idx).trim();
    buf = buf.slice(idx + 1);
    if (!line) continue;
    const msg = JSON.parse(line);
    if (msg.method === 'initialize') {
      process.stdout.write(JSON.stringify({ jsonrpc: '2.0', id: msg.id, result: { protocolVersion: '2025-03-26', capabilities: { tools: {} } } }) + '\n');
    } else if (msg.method === 'tools/call') {
      process.stdout.write(JSON.stringify({ jsonrpc: '2.0', id: msg.id, result: { content: [
        { type: 'text', text: 'caption' },
        { type: 'image', mimeType: 'image/png', data: 'AAAA' }
      ] } }) + '\n');
    }
  }
});
";
    std::fs::write(&script, js)?;
    let cfg = fake_config("img-placeholder", &script, &count_file, 5_000);
    let pool = McpConnectionPool::new();
    let (out, _) = pool.call_tool(&cfg, "img", json!({})).map_err(io_err)?;
    assert!(out.contains("caption"), "text part missing: {out}");
    assert!(
        out.contains(UNSUPPORTED_IMAGE_PLACEHOLDER),
        "image placeholder missing: {out}"
    );
    pool.shutdown_all();
    let _ = std::fs::remove_dir_all(dir);
    Ok(())
}
