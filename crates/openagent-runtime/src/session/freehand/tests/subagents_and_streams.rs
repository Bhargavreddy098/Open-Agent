use super::*;

#[test]
fn spawn_subagent_blocks_recursion_and_respects_stall_guard() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let server = MockServer::start(vec![
        MockResponse::ok(sse_tool_call(
            "sub_rec",
            "spawn_subagent",
            &json!({ "role": "Researcher", "task": "recursion" }),
            None,
        )),
        MockResponse::ok(json_subagent_tool_call(
            "spawn_subagent",
            &json!({ "role": "Nested", "task": "nested" }),
            10,
        )),
        MockResponse::ok(json_subagent_final("Nested blocked.", 10)),
        MockResponse::ok(json_final("Done.", None)),
    ])?;
    let cfg = config(server.base_url.clone(), workspace.clone(), session.clone());
    let executor = MockExecutor::successful();
    let events = run_events(&cfg, &executor);
    let _ = server.finish();
    assert!(!events.iter().any(|event| matches!(
        event,
        AgentEvent::SubagentUpdate(rec) if rec.role == "Nested"
    )));
    assert!(events.iter().any(|event| matches!(
        event,
        AgentEvent::SubagentUpdate(rec) if rec.status == SubagentStatus::Completed
    )));

    let repeat = json_subagent_tool_call("bash", &json!({ "command": "ls" }), 10);
    let stall_server = MockServer::start(vec![
        MockResponse::ok(sse_tool_call(
            "sub_stall",
            "spawn_subagent",
            &json!({ "role": "Loop", "task": "repeat" }),
            None,
        )),
        MockResponse::ok(repeat.clone()),
        MockResponse::ok(repeat),
        MockResponse::ok(json_final("Recovered.", None)),
    ])?;
    let cfg2 = config(stall_server.base_url.clone(), workspace, session);
    let events2 = run_events(&cfg2, &executor);
    let _ = stall_server.finish();
    let final_sub = events2.iter().rev().find_map(|event| match event {
        AgentEvent::SubagentUpdate(rec) => Some(rec.clone()),
        _ => None,
    });
    assert!(final_sub.is_some_and(|rec| {
        rec.status == SubagentStatus::Failed
            && rec.error.unwrap_or_default().contains("stall detected")
    }));
    Ok(())
}

#[test]
fn spawn_subagent_respects_ask_mode_and_token_ceiling() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let server = MockServer::start(vec![
        MockResponse::ok(sse_tool_call(
            "sub_ask",
            "spawn_subagent",
            &json!({ "role": "Researcher", "task": "blocked bash" }),
            None,
        )),
        MockResponse::ok(json_subagent_tool_call(
            "bash",
            &json!({ "command": "rm -rf /tmp/foo" }),
            10,
        )),
        MockResponse::ok(json_subagent_final("Interactive approval required.", 10)),
        MockResponse::ok(json_final("Done.", None)),
    ])?;
    let mut cfg = config(server.base_url.clone(), workspace.clone(), session.clone());
    cfg.permission_mode = PermissionMode::Ask;
    cfg.bypass_enabled = false;
    let executor = MockExecutor::successful();
    let events = run_events(&cfg, &executor);
    let _ = server.finish();
    assert_eq!(executor.calls(), [] as [(std::string::String, u64); 0]);
    assert!(events.iter().any(|event| matches!(
        event,
        AgentEvent::SubagentUpdate(rec) if rec.status == SubagentStatus::Completed
    )));

    let tok_server = MockServer::start(vec![
        MockResponse::ok(sse_tool_call(
            "sub_tok",
            "spawn_subagent",
            &json!({ "role": "Token", "task": "budget" }),
            Some(json!({ "prompt_tokens": 5, "completion_tokens": 5, "total_tokens": 10 })),
        )),
        MockResponse::ok(json_subagent_tool_call(
            "bash",
            &json!({ "command": "echo 1" }),
            60,
        )),
        MockResponse::ok(json_subagent_tool_call(
            "bash",
            &json!({ "command": "echo 2" }),
            60,
        )),
        MockResponse::ok(json_final("Done.", None)),
    ])?;
    let mut cfg2 = config(tok_server.base_url.clone(), workspace, session);
    cfg2.freehand.max_session_tokens = 100;
    let events2 = run_events(&cfg2, &executor);
    let _ = tok_server.finish();
    let final_sub = events2.iter().rev().find_map(|event| match event {
        AgentEvent::SubagentUpdate(rec) => Some(rec.clone()),
        _ => None,
    });
    assert!(final_sub.is_some_and(|rec| {
        rec.status == SubagentStatus::Failed
            && rec.error.unwrap_or_default().contains("token budget")
    }));
    Ok(())
}

#[test]
fn spawn_subagent_respects_max_turns() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let mut responses = vec![MockResponse::ok(sse_tool_call(
        "sub_max",
        "spawn_subagent",
        &json!({ "role": "Bounded", "task": "loop" }),
        None,
    ))];
    for idx in 0..SUBAGENT_MAX_TURNS {
        responses.push(MockResponse::ok(json_subagent_tool_call(
            "bash",
            &json!({ "command": format!("echo step-{idx}") }),
            1,
        )));
    }
    responses.push(MockResponse::ok(json_final("Done.", None)));
    let server = MockServer::start(responses)?;
    let cfg = config(server.base_url.clone(), workspace, session);
    let executor = MockExecutor::successful();
    let events = run_events(&cfg, &executor);
    let _ = server.finish();
    let final_sub = events.iter().rev().find_map(|event| match event {
        AgentEvent::SubagentUpdate(rec) => Some(rec.clone()),
        _ => None,
    });
    assert!(final_sub.is_some_and(|rec| {
        rec.status == SubagentStatus::Failed && rec.error.unwrap_or_default().contains("max steps")
    }));
    Ok(())
}

#[test]
fn memory_injection_dedupes_updates_and_omits_when_empty() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let transcript_path = session.join("transcript.json");
    let bundle_path = session.join(INSTRUCTION_BUNDLE_FILE);

    // Run 1: memory is injected from the instruction bundle, never stored in
    // the editable transcript.
    let s1 = MockServer::start(vec![MockResponse::ok(json_final("ok1", None))])?;
    let mut cfg1 = config(s1.base_url.clone(), workspace.clone(), session.clone());
    let session_id = cfg1.session_id.clone();
    cfg1.memory_context = Some("Project uses Rust edition 2024.".to_owned());
    let exec = MockExecutor::successful();
    let (ok, err, _) = finished_outcome(&run_events(&cfg1, &exec));
    let reqs1 = s1.finish();
    assert!(ok, "{err:?}");
    let t1 = load_transcript(&transcript_path).map_err(std::io::Error::other)?;
    let msgs1 = t1.as_array().cloned().unwrap_or_default();
    assert!(
        msgs1
            .iter()
            .all(|m| m.get("role").and_then(Value::as_str) != Some("system")),
        "transcript v2 must contain conversation messages only"
    );
    assert!(
        !serde_json::to_string(&t1)
            .unwrap_or_default()
            .contains("Project uses Rust edition 2024.")
    );
    let contents1 = request_message_contents(&reqs1);
    assert_eq!(
        contents1.first().map(String::as_str),
        Some(FREEHAND_SYSTEM_PROMPT)
    );
    assert_eq!(
        contents1
            .iter()
            .filter(|content| content.contains("Project uses Rust edition 2024."))
            .count(),
        1,
        "memory is injected once from the bundle system messages"
    );
    let bundle1: InstructionBundle = serde_json::from_str(&std::fs::read_to_string(&bundle_path)?)
        .map_err(std::io::Error::other)?;
    assert_eq!(bundle1.version(), 1);
    assert_eq!(bundle1.global_memory(), "Project uses Rust edition 2024.");

    // Run 2: identical memory keeps the bundle version stable (deduplicated)
    // and is still injected exactly once per request.
    let s2 = MockServer::start(vec![MockResponse::ok(json_final("ok2", None))])?;
    let mut cfg2 = config(s2.base_url.clone(), workspace.clone(), session.clone());
    cfg2.session_id = session_id.clone();
    cfg2.memory_context = Some("Project uses Rust edition 2024.".to_owned());
    let (ok, err, _) = finished_outcome(&run_events(&cfg2, &exec));
    let reqs2 = s2.finish();
    assert!(ok, "{err:?}");
    let t2 = load_transcript(&transcript_path).map_err(std::io::Error::other)?;
    let msgs2 = t2.as_array().cloned().unwrap_or_default();
    assert!(
        msgs2
            .iter()
            .all(|m| m.get("role").and_then(Value::as_str) != Some("system"))
    );
    assert!(
        !serde_json::to_string(&t2)
            .unwrap_or_default()
            .contains("Project uses Rust edition 2024.")
    );
    assert_eq!(
        request_message_contents(&reqs2)
            .iter()
            .filter(|content| content.contains("Project uses Rust edition 2024."))
            .count(),
        1
    );
    let bundle2: InstructionBundle = serde_json::from_str(&std::fs::read_to_string(&bundle_path)?)
        .map_err(std::io::Error::other)?;
    assert_eq!(
        bundle2, bundle1,
        "identical memory must not bump the bundle"
    );

    // Run 3: changed memory creates a new bundle version without rewriting
    // the transcript, and requests carry only the updated memory.
    let s3 = MockServer::start(vec![MockResponse::ok(json_final("ok3", None))])?;
    let mut cfg3 = config(s3.base_url.clone(), workspace.clone(), session.clone());
    cfg3.session_id = session_id.clone();
    cfg3.memory_context = Some("Updated memory note.".to_owned());
    let (ok, err, _) = finished_outcome(&run_events(&cfg3, &exec));
    let reqs3 = s3.finish();
    assert!(ok, "{err:?}");
    let t3 = load_transcript(&transcript_path).map_err(std::io::Error::other)?;
    let msgs3 = t3.as_array().cloned().unwrap_or_default();
    assert!(
        msgs3
            .iter()
            .all(|m| m.get("role").and_then(Value::as_str) != Some("system"))
    );
    assert!(
        !serde_json::to_string(&t3)
            .unwrap_or_default()
            .contains("Updated memory note.")
    );
    let contents3 = request_message_contents(&reqs3);
    assert_eq!(
        contents3
            .iter()
            .filter(|content| content.contains("Updated memory note."))
            .count(),
        1
    );
    assert!(
        !contents3
            .iter()
            .any(|content| content.contains("Project uses Rust edition 2024.")),
        "stale memory must not remain in requests"
    );
    let bundle3: InstructionBundle = serde_json::from_str(&std::fs::read_to_string(&bundle_path)?)
        .map_err(std::io::Error::other)?;
    assert_eq!(bundle3.version(), bundle1.version() + 1);
    assert_eq!(bundle3.global_memory(), "Updated memory note.");

    // Run 4: whitespace-only memory clears the injected block without
    // writing anything into the editable transcript.
    let s4 = MockServer::start(vec![MockResponse::ok(json_final("ok4", None))])?;
    let mut cfg4 = config(s4.base_url.clone(), workspace, session);
    cfg4.session_id = session_id;
    cfg4.memory_context = Some("   ".to_owned());
    let (ok, err, _) = finished_outcome(&run_events(&cfg4, &exec));
    let reqs4 = s4.finish();
    assert!(ok, "{err:?}");
    let t4 = load_transcript(&transcript_path).map_err(std::io::Error::other)?;
    let msgs4 = t4.as_array().cloned().unwrap_or_default();
    assert!(
        msgs4
            .iter()
            .all(|m| m.get("role").and_then(Value::as_str) != Some("system"))
    );
    assert!(
        !serde_json::to_string(&t4)
            .unwrap_or_default()
            .contains("Updated memory note.")
    );
    let contents4 = request_message_contents(&reqs4);
    assert!(
        !contents4
            .iter()
            .any(|content| content.contains("Updated memory note.")),
        "empty memory must be omitted from requests"
    );
    let bundle4: InstructionBundle = serde_json::from_str(&std::fs::read_to_string(&bundle_path)?)
        .map_err(std::io::Error::other)?;
    assert_eq!(bundle4.version(), bundle3.version() + 1);
    assert_eq!(bundle4.global_memory().trim(), "");
    Ok(())
}

#[test]
fn repair_dangling_tool_calls_preserves_history() {
    let mut transcript = json!([
        { "role": "system", "content": "sys" },
        { "role": "user", "content": "hi" },
        {
            "role": "assistant",
            "content": Value::Null,
            "tool_calls": [
                { "id": "tc_1", "type": "function", "function": { "name": "bash", "arguments": "{\"command\":\"ls\"}" } },
                { "id": "tc_2", "type": "function", "function": { "name": "bash", "arguments": "{\"command\":\"pwd\"}" } }
            ]
        },
        { "role": "tool", "tool_call_id": "tc_1", "content": "ok" },
        { "role": "user", "content": "next" },
        {
            "role": "assistant",
            "content": Value::Null,
            "tool_calls": [
                { "id": "tc_3", "type": "function", "function": { "name": "bash", "arguments": "{\"command\":\"whoami\"}" } }
            ]
        }
    ]);
    let repaired = repair_dangling_tool_calls(&mut transcript);
    assert_eq!(repaired, 2);
    assert!(validate_transcript(&transcript, None).is_ok());
    let msgs = transcript.as_array().cloned().unwrap_or_default();
    assert_eq!(
        msgs[4].get("tool_call_id").and_then(Value::as_str),
        Some("tc_2")
    );
    assert_eq!(
        msgs[4].get("content").and_then(Value::as_str),
        Some(INTERRUPTED_TOOL_RESULT)
    );
    assert_eq!(
        msgs[7].get("tool_call_id").and_then(Value::as_str),
        Some("tc_3")
    );
    assert_eq!(
        msgs[7].get("content").and_then(Value::as_str),
        Some(INTERRUPTED_TOOL_RESULT)
    );
}

// The backup writer always emits lowercase `.json` suffixes, so the
// case-sensitive suffix check below is intentional.
#[allow(clippy::case_sensitive_file_extension_comparisons)]
#[test]
fn corrupt_transcript_is_backed_up_with_timestamp() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    std::fs::write(session.join("transcript.json"), "{ not valid json")?;
    let server = MockServer::start(vec![MockResponse::ok(json_final("fresh", None))])?;
    let cfg = config(server.base_url.clone(), workspace, session.clone());
    let events = run_events(&cfg, &MockExecutor::successful());
    let _ = server.finish();
    let (ok, err, _) = finished_outcome(&events);
    assert!(ok, "{err:?}");
    let backups: Vec<_> = std::fs::read_dir(&session)?
        .filter_map(Result::ok)
        .filter(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            name.starts_with("transcript.corrupt.") && name.ends_with(".json")
        })
        .collect();
    assert_eq!(backups.len(), 1);
    assert_eq!(
        std::fs::read_to_string(backups[0].path())?,
        "{ not valid json"
    );
    Ok(())
}

#[test]
fn stream_options_sent_and_omitted_usage_estimates_and_triggers_budget() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let server = MockServer::start(vec![MockResponse::ok(json_final(
        "estimated response text here",
        None,
    ))])?;
    let mut cfg = config(server.base_url.clone(), workspace, session);
    cfg.freehand.max_session_tokens = 10;
    let events = run_events(&cfg, &MockExecutor::successful());
    let requests = server.finish();
    assert_eq!(
        requests[0].pointer("/stream_options/include_usage"),
        Some(&json!(true))
    );
    let usage = finished_run_usage(&events);
    assert!(usage.estimated);
    assert!(usage.total_tokens() > 10);
    let (ok, err, _) = finished_outcome(&events);
    assert!(!ok);
    assert!(err.unwrap_or_default().contains("token budget"));
    Ok(())
}

#[test]
fn mid_stream_sse_error_and_retry_cancel_exit_cleanly() -> std::io::Result<()> {
    // Mid-stream SSE read error returns ok = false.
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let addr = listener.local_addr()?;
    let srv = std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut buf = [0u8; 2048];
            let _ = stream.read(&mut buf);
            // Advertise larger Content-Length than bytes sent, then drop socket abruptly.
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: 4096\r\n\r\ndata: {{\"choices\":[{{\"delta\":{{\"content\":\"partial\"}}}}]}}\n\n"
            );
            let _ = stream.flush();
        }
    });
    let (workspace, session) = temp_dirs()?;
    let cfg = config(
        format!("http://{addr}/v1"),
        workspace.clone(),
        session.clone(),
    );
    let events = run_events(&cfg, &MockExecutor::successful());
    let _ = srv.join();
    let (ok, err, _) = finished_outcome(&events);
    assert!(!ok, "expected failure on truncated SSE stream");
    assert!(err.is_some());

    // Cancel during retry backoff exits promptly.
    let server2 = MockServer::start(vec![MockResponse::status(503, "busy")])?;
    let mut cfg2 = config(server2.base_url.clone(), workspace, session);
    cfg2.max_retries = 3;
    let cancel = Arc::new(AtomicBool::new(false));
    let cancel_bg = Arc::clone(&cancel);
    let (tx, rx) = std::sync::mpsc::channel();
    let handle = std::thread::spawn(move || {
        let (_ptx, prx) = std::sync::mpsc::channel();
        run_freehand_turn(&cfg2, &MockExecutor::successful(), &tx, &prx, &cancel_bg);
    });
    std::thread::sleep(Duration::from_millis(120));
    let t0 = Instant::now();
    cancel.store(true, Ordering::Relaxed);
    let _ = handle.join();
    let _ = server2.finish();
    assert!(t0.elapsed() < Duration::from_millis(500));
    let events2: Vec<AgentEvent> = rx.try_iter().collect();
    let (ok2, err2, _) = finished_outcome(&events2);
    assert!(!ok2);
    assert!(err2.unwrap_or_default().contains("stopped by user"));
    Ok(())
}
