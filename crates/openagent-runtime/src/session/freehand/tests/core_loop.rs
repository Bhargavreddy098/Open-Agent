use super::*;

#[test]
fn system_prompt_and_only_three_builtin_tools() {
    let word_count = FREEHAND_SYSTEM_PROMPT.split_whitespace().count();
    assert!(
        (180..=300).contains(&word_count),
        "prompt word count was {word_count}"
    );
    for required in [
        "bash(command, timeout_s?)",
        "bash -lc",
        "update_plan(steps)",
        "spawn_subagent(role, task)",
        "optional",
        "project working directory",
        "permission policy",
        "$FREEHAND_SESSION/transcript.json",
        "image_url",
        "input_image",
        "Replying without a tool call ends the task.",
        "[harness]",
        "Nothing else is decided for you. How you approach the task, how you use your context, and so on are all yours to manage.",
    ] {
        assert!(
            FREEHAND_SYSTEM_PROMPT.contains(required),
            "prompt missing `{required}`"
        );
    }
    assert!(!FREEHAND_SYSTEM_PROMPT.contains("/freehand/transcript.json"));
    let lower = FREEHAND_SYSTEM_PROMPT.to_lowercase();
    assert!(!lower.contains("skill"));
    assert!(!lower.contains("you should"));
    let tools = freehand_tool_definitions();
    let names: Vec<&str> = tools
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| item.pointer("/function/name").and_then(Value::as_str))
        .collect();
    assert_eq!(
        names,
        vec!["bash", "update_plan", "spawn_subagent", "read_artifact"]
    );
}

#[test]
fn bash_timeout_defaults_and_clamps() {
    assert_eq!(resolve_bash_timeout(None, 120), 120);
    assert_eq!(resolve_bash_timeout(Some(&json!(0)), 120), 1);
    assert_eq!(resolve_bash_timeout(Some(&json!(-5)), 120), 1);
    assert_eq!(resolve_bash_timeout(Some(&json!(999_999)), 120), 86_400);
    assert_eq!(resolve_bash_timeout(Some(&json!(45)), 120), 45);
}

#[test]
fn bash_receives_default_and_clamped_timeouts() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let server = MockServer::start(vec![
        MockResponse::ok(sse_bash_call("call_1", "echo one", None, None)),
        MockResponse::ok(sse_bash_call("call_2", "echo two", Some(999_999), None)),
        MockResponse::ok(json_final("done", None)),
    ])?;
    let executor = MockExecutor::successful();
    let cfg = config(server.base_url.clone(), workspace, session);
    let events = run_events(&cfg, &executor);
    let requests = server.finish();
    let (ok, error, _) = finished_outcome(&events);
    assert!(ok, "unexpected error: {error:?}");
    assert_eq!(requests.len(), 3);
    assert_eq!(
        executor.calls(),
        vec![
            ("echo one".to_owned(), 120),
            ("echo two".to_owned(), 86_400)
        ]
    );
    Ok(())
}

#[test]
fn cancel_flag_aborts_bash_promptly() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let server = MockServer::start(vec![MockResponse::ok(sse_bash_call(
        "call_1", "sleep", None, None,
    ))])?;
    let cancel = CancelHandle::new();
    let cancel_exec = cancel.clone();
    let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel::<()>(1);
    let (tx, rx) = std::sync::mpsc::channel();
    let executor = MockExecutor::new(move |_, _, flag| {
        let _ = ready_tx.try_send(());
        let started = Instant::now();
        while !flag.load(Ordering::Relaxed) && started.elapsed() < Duration::from_secs(2) {
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(BashExecResult {
            output: String::new(),
            exit_code: None,
            timed_out: false,
            cancelled: flag.load(Ordering::Relaxed),
            truncated: false,
        })
    });
    let cfg = config(server.base_url.clone(), workspace, session);
    let handle = std::thread::spawn(move || {
        let (_perm_tx, perm_rx) = std::sync::mpsc::channel();
        run_freehand_turn(&cfg, &executor, &tx, &perm_rx, &cancel_exec);
    });
    ready_rx
        .recv_timeout(Duration::from_secs(5))
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::TimedOut, e))?;
    let started = Instant::now();
    cancel.cancel();
    let _ = handle.join();
    assert!(started.elapsed() < Duration::from_secs(1));
    let events: Vec<AgentEvent> = rx.try_iter().collect();
    let (ok, error, _) = finished_outcome(&events);
    assert!(!ok);
    assert!(
        error
            .as_deref()
            .unwrap_or_default()
            .contains("stopped by user")
    );
    let _ = server.finish();
    Ok(())
}

#[test]
fn editable_transcript_edit_is_used_by_next_request() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let transcript_path = session.join("transcript.json");
    let edit_path = transcript_path.clone();
    let executor = MockExecutor::new(move |_, _, _| {
        let transcript = load_transcript(&edit_path)?;
        let messages = transcript.as_array().cloned().unwrap_or_default();
        let assistant_call = messages
            .iter()
            .rev()
            .find(|message| message.get("tool_calls").is_some())
            .cloned()
            .unwrap_or(Value::Null);
        let edited = json!([
            { "role": "system", "content": "compacted system note" },
            { "role": "user", "content": "summary of prior work" },
            assistant_call,
        ]);
        atomic_write_json(&edit_path, &edited)?;
        Ok(BashExecResult {
            output: "edited".to_owned(),
            exit_code: Some(0),
            ..BashExecResult::default()
        })
    });
    let server = MockServer::start(vec![
        MockResponse::ok(sse_bash_call("call_1", "edit transcript", None, None)),
        MockResponse::ok(json_final("done", None)),
    ])?;
    let cfg = config(server.base_url.clone(), workspace, session);
    let events = run_events(&cfg, &executor);
    let requests = server.finish();
    let (ok, error, _) = finished_outcome(&events);
    assert!(ok, "unexpected error: {error:?}");
    assert_eq!(requests.len(), 2);
    let messages = requests[1]
        .get("messages")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    assert!(
        messages
            .iter()
            .any(|m| m.get("content").and_then(Value::as_str) == Some("summary of prior work"))
    );
    assert!(
        !messages
            .iter()
            .any(|m| m.get("content").and_then(Value::as_str) == Some("solve the task"))
    );
    let transcript = load_transcript(&transcript_path).map_err(std::io::Error::other)?;
    assert!(last_tool_content(&transcript).contains("[harness] turn 1"));
    Ok(())
}

#[test]
fn malformed_transcript_edit_reverts_and_reports_feedback() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let transcript_path = session.join("transcript.json");
    let backup_path = session.join("transcript.json.bak");
    let edit_path = transcript_path.clone();
    let executor = MockExecutor::new(move |_, _, _| {
        std::fs::write(&edit_path, "{ this is not json")
            .map_err(|e| format!("write failed: {e}"))?;
        Ok(BashExecResult {
            output: "wrote malformed".to_owned(),
            exit_code: Some(0),
            ..BashExecResult::default()
        })
    });
    let server = MockServer::start(vec![
        MockResponse::ok(sse_bash_call("call_1", "break transcript", None, None)),
        MockResponse::ok(json_final("recovered", None)),
    ])?;
    let cfg = config(server.base_url.clone(), workspace, session);
    let events = run_events(&cfg, &executor);
    let requests = server.finish();
    let (ok, error, _) = finished_outcome(&events);
    assert!(ok, "unexpected error: {error:?}");
    assert_eq!(requests.len(), 2);
    let messages = requests[1]
        .get("messages")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    assert!(
        messages
            .iter()
            .any(|m| m.get("content").and_then(Value::as_str) == Some("solve the task"))
    );
    let transcript = load_transcript(&transcript_path).map_err(std::io::Error::other)?;
    let tool_content = last_tool_content(&transcript);
    assert!(tool_content.contains("Harness revert"));
    assert!(tool_content.contains("Invalid transcript JSON"));
    assert!(backup_path.exists());
    Ok(())
}

#[test]
fn http_400_transcript_rejection_preserves_history_and_redacts_error() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let transcript_path = session.join("transcript.json");
    let edit_path = transcript_path.clone();
    let executor = MockExecutor::new(move |_, _, _| {
        let mut transcript = load_transcript(&edit_path)?;
        if let Some(messages) = transcript.as_array_mut() {
            messages.insert(
                1,
                json!({ "role": "user", "content": "EDIT_MARKER_BEFORE_400" }),
            );
        }
        atomic_write_json(&edit_path, &transcript)?;
        Ok(BashExecResult {
            output: "edited".to_owned(),
            exit_code: Some(0),
            ..BashExecResult::default()
        })
    });
    let secret = format!("{}{}", "sk-or-v1-", "test1234567890");
    let server = MockServer::start(vec![
        MockResponse::ok(sse_bash_call("call_1", "edit transcript", None, None)),
        MockResponse::status(
            400,
            json!({ "error": { "message": format!("invalid image schema {secret}") } }).to_string(),
        ),
    ])?;
    let cfg = config(server.base_url.clone(), workspace, session);
    let events = run_events(&cfg, &executor);
    let requests = server.finish();
    let (ok, error, _) = finished_outcome(&events);
    assert!(
        !ok,
        "post-tool HTTP 400 must fail instead of auto-rolling back"
    );
    assert_eq!(requests.len(), 2);
    let second_request = requests[1].to_string();
    assert!(second_request.contains("EDIT_MARKER_BEFORE_400"));
    let err_text = error.unwrap_or_default();
    assert!(
        err_text.contains("HTTP 400"),
        "unexpected error: {err_text}"
    );
    assert!(
        err_text.contains("preserved"),
        "expected preserved notice in error: {err_text}"
    );
    assert!(
        err_text.contains("[REDACTED]"),
        "expected redaction marker in error: {err_text}"
    );
    assert!(!err_text.contains(&secret), "secret leaked: {err_text}");
    let persisted = load_transcript(&transcript_path)
        .map_err(std::io::Error::other)?
        .to_string();
    assert!(persisted.contains("EDIT_MARKER_BEFORE_400"));
    assert!(!persisted.contains("Harness revert"));
    Ok(())
}

#[test]
fn vision_base64_block_passes_through_unchanged() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let transcript_path = session.join("transcript.json");
    let edit_path = transcript_path.clone();
    let image_url = "data:image/png;base64,QUJDREVGR0g=".to_owned();
    let expected = image_url.clone();
    let executor = MockExecutor::new(move |_, _, _| {
        let mut transcript = load_transcript(&edit_path)?;
        if let Some(messages) = transcript.as_array_mut()
            && let Some(user) = messages
                .iter_mut()
                .find(|m| m.get("role").and_then(Value::as_str) == Some("user"))
        {
            *user = json!({
                "role": "user",
                "content": [
                    { "type": "text", "text": "inspect image" },
                    { "type": "image_url", "image_url": { "url": image_url.clone() } }
                ]
            });
        }
        atomic_write_json(&edit_path, &transcript)?;
        Ok(BashExecResult {
            output: "vision ok".to_owned(),
            exit_code: Some(0),
            ..BashExecResult::default()
        })
    });
    let server = MockServer::start(vec![
        MockResponse::ok(sse_bash_call("call_1", "attach image", None, None)),
        MockResponse::ok(json_final("saw image", None)),
    ])?;
    let cfg = config(server.base_url.clone(), workspace, session);
    let events = run_events(&cfg, &executor);
    let requests = server.finish();
    let (ok, error, _) = finished_outcome(&events);
    assert!(ok, "unexpected error: {error:?}");
    assert_eq!(requests.len(), 2);
    let messages = requests[1]
        .get("messages")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let found = messages.iter().any(|message| {
        message
            .get("content")
            .and_then(Value::as_array)
            .is_some_and(|blocks| {
                blocks.iter().any(|block| {
                    block.get("type").and_then(Value::as_str) == Some("image_url")
                        && block
                            .get("image_url")
                            .and_then(|img| img.get("url"))
                            .and_then(Value::as_str)
                            == Some(expected.as_str())
                })
            })
    });
    assert!(found, "vision block was not preserved in next request");
    Ok(())
}

#[test]
fn status_footer_matches_exact_format_and_cost() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let transcript_path = session.join("transcript.json");
    let server = MockServer::start(vec![
        MockResponse::ok(sse_bash_call(
            "call_1",
            "echo hi",
            None,
            Some(json!({
                "prompt_tokens": 1000,
                "completion_tokens": 500,
                "prompt_tokens_details": { "cached_tokens": 200 }
            })),
        )),
        MockResponse::ok(json_final("done", None)),
    ])?;
    let executor = MockExecutor::successful();
    let mut cfg = config(server.base_url.clone(), workspace, session);
    cfg.freehand.input_usd_per_mtok = 1.0;
    cfg.freehand.cached_input_usd_per_mtok = 0.5;
    cfg.freehand.output_usd_per_mtok = 2.0;
    let events = run_events(&cfg, &executor);
    let requests = server.finish();
    let (ok, error, _) = finished_outcome(&events);
    assert!(ok, "unexpected error: {error:?}");
    assert_eq!(requests.len(), 2);
    let transcript = load_transcript(&transcript_path).map_err(std::io::Error::other)?;
    let content = last_tool_content(&transcript);
    assert!(
        content.contains(
            "[harness] turn 1 | context 1000/128000 tokens | total in 1000 (cached 200) out 500 | $0.0019 | 0 min elapsed"
        ),
        "footer missing in {content}"
    );
    assert_eq!(
        format_harness_footer(3, 1234, 5000, 100, 700, 0.0124, 7),
        "[harness] turn 3 | context 1234 tokens | total in 5000 (cached 100) out 700 | $0.0124 | 7 min elapsed"
    );
    Ok(())
}

#[test]
fn repeated_identical_bash_calls_are_not_stall_aborted() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let server = MockServer::start(vec![
        MockResponse::ok(sse_bash_call("call_1", "echo same", None, None)),
        MockResponse::ok(sse_bash_call("call_2", "echo same", None, None)),
        MockResponse::ok(json_final("finished", None)),
    ])?;
    let executor = MockExecutor::successful();
    let cfg = config(server.base_url.clone(), workspace, session);
    let events = run_events(&cfg, &executor);
    let requests = server.finish();
    let (ok, error, _) = finished_outcome(&events);
    assert!(ok, "unexpected error: {error:?}");
    assert_eq!(requests.len(), 3);
    assert_eq!(
        executor.calls(),
        vec![("echo same".to_owned(), 120), ("echo same".to_owned(), 120)]
    );
    Ok(())
}

#[test]
fn host_token_and_cost_budgets_stop_the_loop() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let server = MockServer::start(vec![MockResponse::ok(sse_bash_call(
        "call_1",
        "echo",
        None,
        Some(json!({ "prompt_tokens": 600, "completion_tokens": 500 })),
    ))])?;
    let executor = MockExecutor::successful();
    let mut cfg = config(server.base_url.clone(), workspace, session);
    cfg.freehand.max_session_tokens = 1_000;
    let events = run_events(&cfg, &executor);
    let requests = server.finish();
    let (ok, error, _) = finished_outcome(&events);
    assert!(!ok);
    assert!(
        error
            .as_deref()
            .unwrap_or_default()
            .contains("token budget")
    );
    assert_eq!(requests.len(), 1);
    assert_eq!(executor.calls(), [] as [(std::string::String, u64); 0]);

    let (workspace2, session2) = temp_dirs()?;
    let server2 = MockServer::start(vec![MockResponse::ok(sse_bash_call(
        "call_1",
        "echo",
        None,
        Some(json!({ "prompt_tokens": 1_000_000, "completion_tokens": 0 })),
    ))])?;
    let executor2 = MockExecutor::successful();
    let mut cfg2 = config(server2.base_url.clone(), workspace2, session2);
    cfg2.freehand.max_session_tokens = 10_000_000;
    cfg2.freehand.input_usd_per_mtok = 1.0;
    cfg2.freehand.max_cost_usd = Some(0.5);
    let events2 = run_events(&cfg2, &executor2);
    let requests2 = server2.finish();
    let (ok2, error2, _) = finished_outcome(&events2);
    assert!(!ok2);
    assert!(
        error2
            .as_deref()
            .unwrap_or_default()
            .contains("cost budget")
    );
    assert_eq!(requests2.len(), 1);
    assert_eq!(executor2.calls(), [] as [(std::string::String, u64); 0]);
    Ok(())
}

#[test]
fn tool_execution_key_distinguishes_parallel_subagent_scopes() {
    use std::collections::HashSet;

    let main_key = ToolExecutionKey {
        run_id: "run_1".to_owned(),
        agent_scope: "main".to_owned(),
        logical_turn_id: 1,
        tool_call_id: "call_1".to_owned(),
    };
    let sub_a = ToolExecutionKey {
        run_id: "run_1".to_owned(),
        agent_scope: "sub_a".to_owned(),
        logical_turn_id: 1,
        tool_call_id: "call_1".to_owned(),
    };
    let sub_b = ToolExecutionKey {
        run_id: "run_1".to_owned(),
        agent_scope: "sub_b".to_owned(),
        logical_turn_id: 1,
        tool_call_id: "call_1".to_owned(),
    };
    let next_turn = ToolExecutionKey {
        run_id: "run_1".to_owned(),
        agent_scope: "sub_a".to_owned(),
        logical_turn_id: 2,
        tool_call_id: "call_1".to_owned(),
    };

    let mut seen = HashSet::new();
    assert!(seen.insert(main_key));
    assert!(seen.insert(sub_a));
    assert!(seen.insert(sub_b));
    assert!(seen.insert(next_turn));
    assert_eq!(seen.len(), 4);
}
