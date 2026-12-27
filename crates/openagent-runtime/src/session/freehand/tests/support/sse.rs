//! SSE payload builders and threaded mock server helpers.

use super::*;
use std::fmt::Write as _;

pub fn sse_tool_call(call_id: &str, name: &str, args: &Value, usage: Option<Value>) -> String {
    let chunk = json!({
        "choices": [{
            "index": 0,
            "delta": {
                "tool_calls": [{
                    "index": 0,
                    "id": call_id,
                    "function": { "name": name, "arguments": args.to_string() }
                }]
            },
            "finish_reason": "tool_calls"
        }]
    });
    let mut out = format!("data: {chunk}\n\n");
    if let Some(usage) = usage {
        let usage_chunk = json!({ "choices": [], "usage": usage });
        let _ = write!(out, "data: {usage_chunk}\n\n");
    }
    out.push_str("data: [DONE]\n\n");
    out
}

pub fn json_subagent_tool_call(name: &str, args: &Value, total_tokens: u64) -> String {
    json!({
        "choices": [{
            "finish_reason": "tool_calls",
            "message": {
                "role": "assistant",
                "content": Value::Null,
                "tool_calls": [{
                    "id": new_id("subtc"),
                    "type": "function",
                    "function": {
                        "name": name,
                        "arguments": args.to_string(),
                    }
                }]
            }
        }],
        "usage": { "total_tokens": total_tokens }
    })
    .to_string()
}

pub fn json_subagent_final(content: &str, total_tokens: u64) -> String {
    json!({
        "choices": [{
            "index": 0,
            "finish_reason": "stop",
            "message": {
                "role": "assistant",
                "content": content,
            }
        }],
        "usage": { "total_tokens": total_tokens }
    })
    .to_string()
}

pub fn sse_bash_call(
    call_id: &str,
    command: &str,
    timeout_s: Option<u64>,
    usage: Option<Value>,
) -> String {
    let args = match timeout_s {
        Some(timeout) => json!({ "command": command, "timeout_s": timeout }),
        None => json!({ "command": command }),
    };
    sse_tool_call(call_id, "bash", &args, usage)
}

pub fn json_final(content: &str, usage: Option<Value>) -> String {
    let chunk = json!({
        "choices": [{
            "index": 0,
            "delta": { "content": content },
            "finish_reason": "stop"
        }]
    });
    let mut out = format!(
        "data: {chunk}

"
    );
    if let Some(usage) = usage
        && !usage.is_null()
    {
        let usage_chunk = json!({ "choices": [], "usage": usage });
        let _ = write!(out, "data: {usage_chunk}\n\n");
    }
    out.push_str(
        "data: [DONE]

",
    );
    out
}

pub fn finished_outcome(events: &[AgentEvent]) -> (bool, Option<String>, u64) {
    let finished = events.iter().rev().find_map(|event| match event {
        AgentEvent::Finished {
            ok,
            error,
            run_usage,
            ..
        } => Some((*ok, error.clone(), run_usage.total_tokens())),
        _ => None,
    });
    assert!(finished.is_some(), "missing Finished event");
    finished.unwrap_or((false, None, 0))
}

pub fn finished_run_usage(events: &[AgentEvent]) -> RunUsage {
    events
        .iter()
        .rev()
        .find_map(|event| match event {
            AgentEvent::Finished { run_usage, .. } => Some(run_usage.clone()),
            _ => None,
        })
        .unwrap_or_default()
}

pub fn run_events(config: &FreehandTurnConfig, executor: &dyn BashExecutor) -> Vec<AgentEvent> {
    let (tx, rx) = std::sync::mpsc::channel();
    let (_perm_tx, perm_rx) = std::sync::mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    run_freehand_turn(config, executor, &tx, &perm_rx, &cancel);
    drop(tx);
    rx.try_iter().collect()
}

pub fn last_tool_content(transcript: &Value) -> String {
    transcript
        .as_array()
        .and_then(|messages| {
            messages
                .iter()
                .rev()
                .find(|message| message.get("role").and_then(Value::as_str) == Some("tool"))
        })
        .and_then(|message| message.get("content").and_then(Value::as_str))
        .unwrap_or_default()
        .to_owned()
}

#[allow(clippy::type_complexity)]
pub fn multi_thread_server(
    handler: impl Fn(Value, usize) -> MockResponse + Send + Sync + 'static,
) -> std::io::Result<(
    String,
    Arc<AtomicBool>,
    Arc<Mutex<Vec<Value>>>,
    std::thread::JoinHandle<()>,
)> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let addr = listener.local_addr()?;
    listener.set_nonblocking(true)?;
    let stop = Arc::new(AtomicBool::new(false));
    let stop_thread = Arc::clone(&stop);
    let requests = Arc::new(Mutex::new(Vec::new()));
    let requests_thread = Arc::clone(&requests);
    let handler = Arc::new(handler);
    let counter = Arc::new(AtomicU64::new(0));
    let handle = std::thread::spawn(move || {
        let mut workers = Vec::new();
        while !stop_thread.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let reqs = Arc::clone(&requests_thread);
                    let handler = Arc::clone(&handler);
                    let seq = usize::try_from(counter.fetch_add(1, Ordering::Relaxed)).unwrap_or(0);
                    workers.push(std::thread::spawn(move || {
                        let _ = stream.set_nonblocking(false);
                        let Ok(cloned) = stream.try_clone() else {
                            return;
                        };
                        let mut reader = BufReader::new(cloned);
                        let mut content_length = 0usize;
                        let mut line = String::new();
                        loop {
                            line.clear();
                            let Ok(n) = reader.read_line(&mut line) else {
                                return;
                            };
                            if n == 0 || line == "\r\n" || line == "\n" {
                                break;
                            }
                            if let Some(val) =
                                line.to_ascii_lowercase().strip_prefix("content-length:")
                            {
                                content_length = val.trim().parse().unwrap_or(0);
                            }
                        }
                        let mut body_bytes = vec![0u8; content_length];
                        if content_length > 0 {
                            let _ = reader.read_exact(&mut body_bytes);
                        }
                        let parsed = serde_json::from_slice::<Value>(&body_bytes)
                            .unwrap_or(Value::Null);
                        if let Ok(mut guard) = reqs.lock() {
                            guard.push(parsed.clone());
                        }
                        let response = handler(parsed, seq);
                        let content_type = if response.body.trim_start().starts_with('{') {
                            "application/json"
                        } else {
                            "text/event-stream"
                        };
                        let reason = if response.status == 200 {
                            "OK"
                        } else {
                            "Error"
                        };
                        let _ = write!(
                            stream,
                            "HTTP/1.1 {} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            response.status,
                            response.body.len(),
                            response.body
                        );
                        let _ = stream.flush();
                    }));
                }
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(_) => break,
            }
        }
        for worker in workers {
            let _ = worker.join();
        }
    });
    Ok((format!("http://{addr}/v1"), stop, requests, handle))
}

pub fn request_has_tool_result(body: &Value) -> bool {
    body.get("messages")
        .and_then(Value::as_array)
        .is_some_and(|messages| {
            messages
                .iter()
                .any(|message| message.get("role").and_then(Value::as_str) == Some("tool"))
        })
}

pub fn request_message_contents(requests: &[Value]) -> Vec<String> {
    requests
        .iter()
        .flat_map(|request| {
            request
                .get("messages")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|message| message.get("content").and_then(Value::as_str))
                .map(str::to_owned)
        })
        .collect()
}

pub fn sse_multi_tool_calls(calls: &[(&str, &str, Value)], usage: Option<Value>) -> String {
    let mut out = String::new();
    for (idx, (call_id, name, args)) in calls.iter().enumerate() {
        let mut choice = json!({
            "index": 0,
            "delta": {
                "tool_calls": [{
                    "index": idx,
                    "id": call_id,
                    "function": { "name": name, "arguments": args.to_string() }
                }]
            }
        });
        if idx + 1 == calls.len() {
            choice["finish_reason"] = json!("tool_calls");
        }
        let chunk = json!({ "choices": [choice] });
        let _ = write!(out, "data: {chunk}\n\n");
    }
    if let Some(usage) = usage {
        let usage_chunk = json!({ "choices": [], "usage": usage });
        let _ = write!(out, "data: {usage_chunk}\n\n");
    }
    out.push_str("data: [DONE]\n\n");
    out
}

pub fn init_temp_git_repo(root: &Path) -> std::io::Result<()> {
    let status = Command::new("git")
        .args(["init"])
        .current_dir(root)
        .output()?;
    assert!(status.status.success(), "git init failed");
    for args in [
        vec!["config", "user.email", "test@example.com"],
        vec!["config", "user.name", "Test User"],
    ] {
        let out = Command::new("git").args(args).current_dir(root).output()?;
        assert!(out.status.success());
    }
    std::fs::write(root.join("shared.txt"), "initial\n")?;
    let add = Command::new("git")
        .args(["add", "-A"])
        .current_dir(root)
        .output()?;
    assert!(add.status.success());
    let commit = Command::new("git")
        .args(["commit", "-m", "init"])
        .current_dir(root)
        .output()?;
    assert!(commit.status.success());
    Ok(())
}
