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
    let cancel = CancelHandle::new();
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

pub fn anthropic_spawn_sse(call_id: &str, role: &str, task: &str) -> String {
    let args = json!({ "role": role, "task": task, "mode": "read_only" }).to_string();
    let escaped = serde_json::to_string(&args).unwrap_or_else(|_| "\"{}\"".to_owned());
    format!(
        "event: message_start\ndata: {{\"type\":\"message_start\",\"message\":{{\"usage\":{{\"input_tokens\":10,\"output_tokens\":0}}}}}}\n\n\
         event: content_block_start\ndata: {{\"type\":\"content_block_start\",\"index\":0,\"content_block\":{{\"type\":\"tool_use\",\"id\":\"{call_id}\",\"name\":\"spawn_subagent\",\"input\":{{}}}}}}\n\n\
         event: content_block_delta\ndata: {{\"type\":\"content_block_delta\",\"index\":0,\"delta\":{{\"type\":\"input_json_delta\",\"partial_json\":{escaped}}}}}\n\n\
         event: content_block_stop\ndata: {{\"type\":\"content_block_stop\",\"index\":0}}\n\n\
         event: message_delta\ndata: {{\"type\":\"message_delta\",\"delta\":{{\"stop_reason\":\"tool_use\"}},\"usage\":{{\"output_tokens\":5}}}}\n\n\
         event: message_stop\ndata: {{\"type\":\"message_stop\"}}\n\n"
    )
}

pub fn anthropic_text_sse(text: &str) -> String {
    format!(
        "event: message_start\ndata: {{\"type\":\"message_start\",\"message\":{{\"usage\":{{\"input_tokens\":12,\"output_tokens\":0}}}}}}\n\n\
         event: content_block_start\ndata: {{\"type\":\"content_block_start\",\"index\":0,\"content_block\":{{\"type\":\"text\",\"text\":\"\"}}}}\n\n\
         event: content_block_delta\ndata: {{\"type\":\"content_block_delta\",\"index\":0,\"delta\":{{\"type\":\"text_delta\",\"text\":\"{text}\"}}}}\n\n\
         event: content_block_stop\ndata: {{\"type\":\"content_block_stop\",\"index\":0}}\n\n\
         event: message_delta\ndata: {{\"type\":\"message_delta\",\"delta\":{{\"stop_reason\":\"end_turn\"}},\"usage\":{{\"output_tokens\":4}}}}\n\n\
         event: message_stop\ndata: {{\"type\":\"message_stop\"}}\n\n"
    )
}

pub fn responses_spawn_sse(call_id: &str, role: &str, task: &str) -> String {
    let args = json!({ "role": role, "task": task, "mode": "read_only" }).to_string();
    let item = json!({
        "type": "function_call",
        "id": format!("fc_{call_id}"),
        "call_id": call_id,
        "name": "spawn_subagent",
        "arguments": args
    });
    format!(
        "data: {{\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{{\"type\":\"function_call\",\"id\":\"fc_{call_id}\",\"call_id\":\"{call_id}\",\"name\":\"spawn_subagent\",\"arguments\":\"\"}}}}\n\n\
         data: {{\"type\":\"response.output_item.done\",\"output_index\":0,\"item\":{item}}}\n\n\
         data: {{\"type\":\"response.completed\",\"response\":{{\"id\":\"resp_p1\",\"status\":\"completed\",\"usage\":{{\"input_tokens\":10,\"output_tokens\":5}}}}}}\n\n"
    )
}

pub fn unified_subagent_handle_with_limits(
    limits: crate::gateway::handle::GatewayRuntimeLimits,
) -> Result<crate::gateway::handle::GatewayRuntimeHandle, String> {
    crate::gateway::handle::GatewayRuntimeHandle::start(
        crate::gateway::handle::GatewayRuntimeConfig {
            limits,
            execution_mode: crate::gateway::handle::ExecutionMode::Unified,
        },
    )
    .map_err(|e| format!("failed to start GatewayRuntimeHandle: {e}"))
}

pub fn unified_subagent_handle() -> Result<crate::gateway::handle::GatewayRuntimeHandle, String> {
    unified_subagent_handle_with_limits(crate::gateway::handle::GatewayRuntimeLimits::default())
}

pub fn unified_subagent_cfg(
    base_url: String,
    workspace: PathBuf,
    session: PathBuf,
    handle: Option<crate::gateway::handle::GatewayRuntimeHandle>,
    api_kind: openagent_protocol::messages::ApiKind,
) -> FreehandTurnConfig {
    let mut cfg = config(base_url, workspace, session);
    cfg.execution_mode = crate::gateway::handle::ExecutionMode::Unified;
    cfg.gateway_handle = handle;
    cfg.api_key = Some("sk-unified-subagent-secret-999".to_owned());
    cfg.auth_mode = match api_kind {
        openagent_protocol::messages::ApiKind::AnthropicMessages => AuthHeaderMode::ApiKeyHeader,
        openagent_protocol::messages::ApiKind::GeminiGenerateContent => {
            AuthHeaderMode::GoogleApiKeyHeader
        }
        _ => AuthHeaderMode::Bearer,
    };
    cfg.gateway = Some(crate::gateway::transport::GatewayExecutionConfig {
        provider_id: openagent_protocol::ProviderId::new("prov-sub-unified"),
        connection_id: Some("conn-sub-1".to_owned()),
        api_kind,
        capabilities: openagent_protocol::ModelCapabilities {
            streaming: true,
            stream_usage: true,
            ..openagent_protocol::ModelCapabilities::default()
        },
        stream_reasoning: true,
        pricing: Some(openagent_protocol::ModelPricingMeta {
            input_usd_micros_per_million: 2_000_000,
            output_usd_micros_per_million: 8_000_000,
            ..openagent_protocol::ModelPricingMeta::default()
        }),
        ..Default::default()
    });
    cfg
}

#[allow(clippy::too_many_arguments)]
pub fn make_wave_ctx<'a>(
    parent: &'a FreehandTurnConfig,
    executor: &'a dyn BashExecutor,
    events: &'a std::sync::mpsc::Sender<AgentEvent>,
    cancel_handle: &'a CancelHandle,
    shared_budget: &'a Mutex<SessionUsage>,
    active_subagents: &'a Mutex<BTreeMap<SubagentId, SubagentRecord>>,
    session_dir: &'a Path,
    session_allowed: &'a BTreeSet<String>,
    policy_run_id: &'a str,
) -> SubagentExecCtx<'a> {
    SubagentExecCtx {
        parent,
        session_allowed,
        executor,
        events,
        cancel_handle,
        cancel: cancel_handle.legacy_flag_ref(),
        shared_budget,
        active_subagents,
        session_dir,
        policy_run_id,
        pinned_generation: parent
            .pinned_policy_generation
            .unwrap_or_else(PolicyGeneration::initial),
        sqlite_store: parent.sqlite_store.clone(),
        parent_has_lease: false,
        run_recovery_budget: None,
        budget_ledger: None,
    }
}

pub fn sub_inv(
    slot_idx: usize,
    call_id: &str,
    role: &str,
    task: &str,
    mode: SubagentMode,
) -> SubagentInvocation {
    SubagentInvocation {
        slot_idx,
        call_id: call_id.to_owned(),
        tool_id: ToolCallId::new(call_id),
        args_map: BTreeMap::new(),
        role: role.to_owned(),
        task: task.to_owned(),
        mode,
    }
}

pub type WaveExecOutcome = (
    Vec<SubagentRunResult>,
    Vec<AgentEvent>,
    Vec<(usize, SubagentId, bool)>,
);

pub type MultiThreadServerHandle = (
    String,
    Arc<AtomicBool>,
    Arc<Mutex<Vec<Value>>>,
    std::thread::JoinHandle<()>,
);

pub fn run_wave_with_exec(
    cfg: &FreehandTurnConfig,
    exec: &dyn BashExecutor,
    cancel: &CancelHandle,
    invs: &[SubagentInvocation],
    ses: &Path,
    run_id: &str,
) -> Result<WaveExecOutcome, String> {
    let (ev_tx, ev_rx) = std::sync::mpsc::channel();
    let shared_budget = Mutex::new(SessionUsage::default());
    let active_subs = Mutex::new(BTreeMap::new());
    let allowed = BTreeSet::new();
    let ctx = make_wave_ctx(
        cfg,
        exec,
        &ev_tx,
        cancel,
        &shared_budget,
        &active_subs,
        ses,
        &allowed,
        run_id,
    );
    let done_calls = Mutex::new(Vec::new());
    let results = execute_subagent_wave(&ctx, invs, &|idx, res| {
        if let Ok(mut g) = done_calls.lock() {
            g.push((idx, res.sub_id.clone(), res.ok));
        }
    });
    drop(ev_tx);
    let events: Vec<AgentEvent> = ev_rx.try_iter().collect();
    let recorded = done_calls.into_inner().map_err(|e| e.to_string())?;
    Ok((results, events, recorded))
}

pub fn open_mem_db() -> Result<SqliteWriterHandle, String> {
    SqliteWriterHandle::from_store(SqliteStore::open_in_memory().map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())
}

pub fn run_events_with_cancel(
    cfg: &FreehandTurnConfig,
    exec: &dyn BashExecutor,
    cancel: &CancelHandle,
) -> Vec<AgentEvent> {
    let (ev_tx, ev_rx) = std::sync::mpsc::channel();
    let (_ptx, prx) = std::sync::mpsc::channel();
    run_freehand_turn(cfg, exec, &ev_tx, &prx, cancel);
    drop(ev_tx);
    ev_rx.try_iter().collect()
}

pub fn spawn_wave_mock_server(
    roles: &'static [&'static str],
    parent_tokens: u64,
    child_bash_tokens: u64,
    child_final_tokens: u64,
) -> Result<MultiThreadServerHandle, String> {
    multi_thread_server(move |body, _| {
        let is_stream = body.get("stream").and_then(Value::as_bool).unwrap_or(false);
        let has_tool_result = request_has_tool_result(&body);
        if is_stream {
            if has_tool_result {
                MockResponse::ok(json_final(
                    "Wave complete.",
                    Some(json!({ "prompt_tokens": parent_tokens, "completion_tokens": 10 })),
                ))
            } else {
                let ids = ["w0", "w1", "w2", "w3", "w4", "w5", "w6", "w7"];
                let calls: Vec<(&str, &str, Value)> = roles
                    .iter()
                    .enumerate()
                    .map(|(i, r)| {
                        (
                            ids[i],
                            "spawn_subagent",
                            json!({ "role": *r, "task": format!("t{i}"), "mode": "read_only" }),
                        )
                    })
                    .collect();
                MockResponse::ok(sse_multi_tool_calls(
                    &calls,
                    Some(json!({ "prompt_tokens": parent_tokens, "completion_tokens": 5 })),
                ))
            }
        } else if has_tool_result {
            MockResponse::ok(json_subagent_final("Child done.", child_final_tokens))
        } else {
            MockResponse::ok(json_subagent_tool_call(
                "bash",
                &json!({ "command": "echo hi" }),
                child_bash_tokens,
            ))
        }
    })
    .map_err(|e| e.to_string())
}

pub fn v6_apikind_cases() -> [(
    openagent_protocol::messages::ApiKind,
    String,
    String,
    String,
    String,
); 4] {
    use openagent_protocol::messages::ApiKind;
    [
        (
            ApiKind::OpenAiChatCompletions,
            sse_tool_call(
                "sub_chat",
                "spawn_subagent",
                &json!({ "role": "Auditor", "task": "inspect chat", "mode": "read_only" }),
                Some(json!({ "prompt_tokens": 10, "completion_tokens": 5 })),
            ),
            json_subagent_tool_call("bash", &json!({ "command": "echo chat-sub" }), 12),
            json_subagent_final("Chat subagent summary.", 8),
            json_final(
                "Chat parent done.",
                Some(json!({ "prompt_tokens": 20, "completion_tokens": 4 })),
            ),
        ),
        (
            ApiKind::OpenAiResponses,
            responses_spawn_sse("sub_resp", "Auditor", "inspect responses"),
            json!({
                "id": "resp_sub_1",
                "status": "completed",
                "output": [{
                    "type": "function_call",
                    "id": "fc_sub_bash",
                    "call_id": "sub_bash_1",
                    "name": "bash",
                    "arguments": "{\"command\":\"echo resp-sub\"}"
                }],
                "usage": { "input_tokens": 8, "output_tokens": 4 }
            })
            .to_string(),
            json!({
                "id": "resp_sub_2",
                "status": "completed",
                "output": [{
                    "type": "message",
                    "role": "assistant",
                    "content": [{ "type": "output_text", "text": "Responses subagent summary." }]
                }],
                "usage": { "input_tokens": 10, "output_tokens": 3 }
            })
            .to_string(),
            concat!(
                "data: {\"type\":\"response.output_text.delta\",\"delta\":\"Responses parent done.\"}\n\n",
                "data: {\"type\":\"response.completed\",\"response\":{\"id\":\"resp_p2\",\"status\":\"completed\",\"usage\":{\"input_tokens\":16,\"output_tokens\":4}}}\n\n"
            )
            .to_owned(),
        ),
        (
            ApiKind::AnthropicMessages,
            anthropic_spawn_sse("sub_anth", "Auditor", "inspect anthropic"),
            json!({
                "id": "msg_sub_1",
                "type": "message",
                "role": "assistant",
                "stop_reason": "tool_use",
                "content": [{
                    "type": "tool_use",
                    "id": "sub_anth_bash",
                    "name": "bash",
                    "input": { "command": "echo anth-sub" }
                }],
                "usage": { "input_tokens": 8, "output_tokens": 4 }
            })
            .to_string(),
            json!({
                "id": "msg_sub_2",
                "type": "message",
                "role": "assistant",
                "stop_reason": "end_turn",
                "content": [{ "type": "text", "text": "Anthropic subagent summary." }],
                "usage": { "input_tokens": 10, "output_tokens": 3 }
            })
            .to_string(),
            anthropic_text_sse("Anthropic parent done."),
        ),
        (
            ApiKind::GeminiGenerateContent,
            "data: {\"candidates\":[{\"content\":{\"parts\":[{\"functionCall\":{\"id\":\"sub_gem\",\"name\":\"spawn_subagent\",\"args\":{\"role\":\"Auditor\",\"task\":\"inspect gemini\",\"mode\":\"read_only\"}}}]},\"finishReason\":\"STOP\"}]}\n\n".to_owned(),
            json!({
                "candidates": [{
                    "content": { "parts": [{ "functionCall": { "id": "sub_gem_bash", "name": "bash", "args": { "command": "echo gem-sub" } } }] },
                    "finishReason": "STOP"
                }],
                "usageMetadata": { "promptTokenCount": 8, "candidatesTokenCount": 4 }
            })
            .to_string(),
            json!({
                "candidates": [{
                    "content": { "parts": [{ "text": "Gemini subagent summary." }] },
                    "finishReason": "STOP"
                }],
                "usageMetadata": { "promptTokenCount": 10, "candidatesTokenCount": 3 }
            })
            .to_string(),
            "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"Gemini parent done.\"}]},\"finishReason\":\"STOP\"}]}\n\n".to_owned(),
        ),
    ]
}
