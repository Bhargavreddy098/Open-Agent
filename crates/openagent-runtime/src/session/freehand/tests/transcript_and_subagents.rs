use super::*;

#[test]
fn malformed_update_plan_and_bash_args_emit_errors_cleanly() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let server = MockServer::start(vec![
        MockResponse::ok(sse_multi_tool_calls(
            &[
                (
                    "p1",
                    "update_plan",
                    json!({ "steps": [{ "content": "ok", "status": "bogus" }] }),
                ),
                ("b1", "bash", json!({ "not_command": 123 })),
            ],
            None,
        )),
        MockResponse::ok(json_final("handled", None)),
    ])?;
    let cfg = config(server.base_url.clone(), workspace, session);
    let exec = MockExecutor::successful();
    let events = run_events(&cfg, &exec);
    let _ = server.finish();
    assert_eq!(exec.calls(), [] as [(std::string::String, u64); 0]);
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, AgentEvent::PlanUpdate(_)))
    );
    let error_tools: Vec<String> = events
        .iter()
        .filter_map(|e| match e {
            AgentEvent::ToolUpdate { record, .. } if record.status == ToolStatus::Error => {
                Some(record.name.clone())
            }
            _ => None,
        })
        .collect();
    assert!(error_tools.contains(&"update_plan".to_owned()));
    assert!(error_tools.contains(&"bash".to_owned()));
    let (ok, err, _) = finished_outcome(&events);
    assert!(ok, "{err:?}");
    Ok(())
}

#[test]
fn multi_tool_turn_http_400_preserves_valid_transcript_without_rollback() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let transcript_path = session.join("transcript.json");
    let server = MockServer::start(vec![
        MockResponse::ok(sse_multi_tool_calls(
            &[
                ("b_call", "bash", json!({ "command": "echo hi" })),
                (
                    "p_call",
                    "update_plan",
                    json!({ "steps": [{ "content": "step 1", "status": "pending" }] }),
                ),
            ],
            None,
        )),
        MockResponse::status(400, r#"{"error":"bad transcript payload"}"#),
    ])?;
    let cfg = config(server.base_url.clone(), workspace, session);
    let events = run_events(&cfg, &MockExecutor::successful());
    let requests = server.finish();
    assert_eq!(requests.len(), 2, "must not rollback and replay");
    let (ok, err, _) = finished_outcome(&events);
    assert!(!ok, "post-tool HTTP 400 must fail without auto-rollback");
    let err_text = err.unwrap_or_default();
    assert!(err_text.contains("HTTP 400"), "{err_text}");
    assert!(err_text.contains("preserved"), "{err_text}");
    let transcript = load_transcript(&transcript_path).map_err(std::io::Error::other)?;
    assert!(validate_transcript(&transcript, None).is_ok());
    let dumped = transcript.to_string();
    assert!(dumped.contains("b_call"), "{dumped}");
    assert!(dumped.contains("p_call"), "{dumped}");
    assert!(!dumped.contains("Harness revert"), "{dumped}");
    Ok(())
}

#[test]
fn context_management_skips_80_compacts_95_and_retries_overflow() -> std::io::Result<()> {
    // 1) Normal turn at 80% does NOT auto-compact.
    let (ws1, ses1) = temp_dirs()?;
    let s1 = MockServer::start(vec![
        MockResponse::ok(sse_bash_call(
            "c1",
            "echo one",
            None,
            Some(json!({ "prompt_tokens": 80_000, "completion_tokens": 100 })),
        )),
        MockResponse::ok(json_final("done", None)),
    ])?;
    let mut cfg1 = config(s1.base_url.clone(), ws1, ses1.clone());
    cfg1.context_window_limit = 100_000;
    let events1 = run_events(&cfg1, &MockExecutor::successful());
    let _ = s1.finish();
    let (ok, err, _) = finished_outcome(&events1);
    assert!(ok, "{err:?}");
    assert!(!std::fs::read_dir(&ses1)?.filter_map(Result::ok).any(|e| {
        e.file_name()
            .to_string_lossy()
            .starts_with("transcript.pre-compact.")
    }));

    // 2) Emergency >= 95% compacts with backup and 11-section summary.
    let (ws2, ses2) = temp_dirs()?;
    let mut seed = vec![
        json!({ "role": "system", "content": FREEHAND_SYSTEM_PROMPT }),
        json!({ "role": "user", "content": "Build the feature" }),
        json!({ "role": "assistant", "content": "Working on it." }),
        json!({ "role": "user", "content": "Also check edge cases" }),
        json!({ "role": "assistant", "content": "Checked edge cases." }),
        json!({ "role": "user", "content": "Continue" }),
    ];
    seed.push(json!({ "role": "assistant", "content": "Almost done." }));
    let s2 = MockServer::start(vec![
        MockResponse::ok(sse_bash_call(
            "c2",
            "echo trigger",
            None,
            Some(json!({ "prompt_tokens": 96_000, "completion_tokens": 100 })),
        )),
        MockResponse::ok(json_final("after compact", None)),
    ])?;
    let mut cfg2 = config(s2.base_url.clone(), ws2, ses2.clone());
    cfg2.context_window_limit = 100_000;
    cfg2.initial_transcript = Some(seed);
    let events2 = run_events(&cfg2, &MockExecutor::successful());
    let _ = s2.finish();
    let (ok2, err2, _) = finished_outcome(&events2);
    assert!(ok2, "{err2:?}");
    assert!(std::fs::read_dir(&ses2)?.filter_map(Result::ok).any(|e| {
        e.file_name()
            .to_string_lossy()
            .starts_with("transcript.pre-compact.")
    }));

    // 3) HTTP 400 context overflow triggers compact-and-retry once.
    let (ws3, ses3) = temp_dirs()?;
    let s3 = MockServer::start(vec![
        MockResponse::status(400, r#"{"error":"maximum context length exceeded"}"#),
        MockResponse::ok(json_final("retried ok", None)),
    ])?;
    let mut cfg3 = config(s3.base_url.clone(), ws3, ses3.clone());
    cfg3.initial_transcript = Some(vec![
        json!({ "role": "system", "content": FREEHAND_SYSTEM_PROMPT }),
        json!({ "role": "user", "content": "Turn 1" }),
        json!({ "role": "assistant", "content": "Ack 1" }),
        json!({ "role": "user", "content": "Turn 2" }),
        json!({ "role": "assistant", "content": "Ack 2" }),
        json!({ "role": "user", "content": "Turn 3" }),
        json!({ "role": "assistant", "content": "Ack 3" }),
    ]);
    let events3 = run_events(&cfg3, &MockExecutor::successful());
    let reqs3 = s3.finish();
    let (ok3, err3, _) = finished_outcome(&events3);
    assert!(ok3, "{err3:?}");
    assert_eq!(reqs3.len(), 2);

    // 4) Failed compaction leaves original transcript untouched. The seed
    // still carries a legacy system role, which format v2 stores only in
    // the instruction bundle, not in the editable transcript.
    let (ws4, ses4) = temp_dirs()?;
    let legacy_seed = vec![
        json!({ "role": "system", "content": FREEHAND_SYSTEM_PROMPT }),
        json!({ "role": "user", "content": "Tiny prompt" }),
    ];
    let expected_conversation = vec![json!({ "role": "user", "content": "Tiny prompt" })];
    let s4 = MockServer::start(vec![MockResponse::status(
        400,
        r#"{"error":"maximum context length exceeded"}"#,
    )])?;
    let mut cfg4 = config(s4.base_url.clone(), ws4, ses4.clone());
    cfg4.initial_transcript = Some(legacy_seed);
    let events4 = run_events(&cfg4, &MockExecutor::successful());
    let reqs4 = s4.finish();
    let (ok4, _, _) = finished_outcome(&events4);
    assert!(!ok4);
    let preserved =
        load_transcript(&ses4.join("transcript.json")).map_err(std::io::Error::other)?;
    assert_eq!(preserved, Value::Array(expected_conversation.clone()));
    assert!(
        preserved.as_array().is_some_and(|messages| {
            messages
                .iter()
                .all(|message| message.get("role").and_then(Value::as_str) != Some("system"))
        }),
        "transcript v2 holds conversation messages only"
    );
    let raw_preserved: Value =
        serde_json::from_slice(&std::fs::read(ses4.join("transcript.json"))?)
            .map_err(std::io::Error::other)?;
    assert!(crate::instructions::is_v2_transcript(&raw_preserved));
    assert_eq!(
        crate::instructions::transcript_messages(&raw_preserved),
        Some(expected_conversation.as_slice())
    );
    let req4_contents = request_message_contents(&reqs4);
    assert_eq!(
        req4_contents.first().map(String::as_str),
        Some(FREEHAND_SYSTEM_PROMPT),
        "trusted system prompt is injected from the bundle at request time"
    );
    Ok(())
}

#[test]
fn subagent_isolation_rollup_and_retry() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let server = MockServer::start(vec![
        MockResponse::ok(sse_tool_call(
            "sub_1",
            "spawn_subagent",
            &json!({ "role": "Inspector", "task": "check repo", "mode": "read_only" }),
            Some(json!({ "prompt_tokens": 100, "completion_tokens": 50 })),
        )),
        MockResponse::status(500, "transient"),
        MockResponse::ok(
            json!({
                "choices": [{
                    "index": 0,
                    "finish_reason": "stop",
                    "message": { "role": "assistant", "content": "Subagent summary." }
                }],
                "usage": { "prompt_tokens": 40, "completion_tokens": 10 }
            })
            .to_string(),
        ),
        MockResponse::ok(json_final(
            "Done.",
            Some(json!({ "prompt_tokens": 120, "completion_tokens": 30 })),
        )),
    ])?;
    let cfg = config(server.base_url.clone(), workspace, session.clone());
    let events = run_events(&cfg, &MockExecutor::successful());
    let _ = server.finish();
    let (ok, err, _) = finished_outcome(&events);
    assert!(ok, "{err:?}");
    let completed_sub = events.iter().find_map(|event| match event {
        AgentEvent::SubagentUpdate(rec) if rec.status == SubagentStatus::Completed => Some(rec),
        _ => None,
    });
    assert!(
        completed_sub.is_some_and(|rec| rec.output.as_deref() == Some("Subagent summary.")),
        "ER-I9: subagent must reach SubagentStatus::Completed with summary; events={events:?}"
    );
    assert!(
        !events.iter().any(|event| matches!(
            event,
            AgentEvent::SubagentUpdate(rec) if rec.status == SubagentStatus::Failed
        )),
        "ER-I9: subagent must not fail silently"
    );
    let usage = finished_run_usage(&events);
    assert_eq!(usage.subagent_input_tokens, 40);
    assert_eq!(usage.subagent_output_tokens, 10);
    assert_eq!(usage.input_tokens, 100 + 40 + 120);
    assert_eq!(usage.output_tokens, 50 + 10 + 30);
    assert!(session.join("subagents").exists());
    Ok(())
}

#[test]
fn read_only_subagents_execute_concurrently() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let barrier = Arc::new(std::sync::Barrier::new(2));
    let barrier_exec = Arc::clone(&barrier);
    let executor = MockExecutor::new(move |_, _, _| {
        barrier_exec.wait();
        Ok(BashExecResult {
            output: "parallel ok".to_owned(),
            exit_code: Some(0),
            ..BashExecResult::default()
        })
    });
    let (base_url, stop, _reqs, handle) = multi_thread_server(|body, _seq| {
        let is_stream = body.get("stream").and_then(Value::as_bool).unwrap_or(false);
        let has_tool_result = request_has_tool_result(&body);
        if is_stream {
            if has_tool_result {
                MockResponse::ok(json_final("all done", None))
            } else {
                MockResponse::ok(sse_multi_tool_calls(
                    &[
                        (
                            "s1",
                            "spawn_subagent",
                            json!({ "role": "A", "task": "t1", "mode": "read_only" }),
                        ),
                        (
                            "s2",
                            "spawn_subagent",
                            json!({ "role": "B", "task": "t2", "mode": "read_only" }),
                        ),
                    ],
                    None,
                ))
            }
        } else if has_tool_result {
            MockResponse::ok(json_subagent_final("finished", 5))
        } else {
            MockResponse::ok(json_subagent_tool_call(
                "bash",
                &json!({ "command": "ls" }),
                5,
            ))
        }
    })?;
    let cfg = config(base_url, workspace, session);
    let events = run_events(&cfg, &executor);
    stop.store(true, Ordering::Relaxed);
    let _ = handle.join();
    let (ok, err, _) = finished_outcome(&events);
    assert!(ok, "{err:?}");
    assert_eq!(executor.calls().len(), 2);
    Ok(())
}

#[test]
fn write_subagents_detect_worktree_conflict_and_serialize_non_git() -> std::io::Result<()> {
    // 1) Non-git workspace strictly serializes write subagents.
    let (non_git_ws, non_git_ses) = temp_dirs()?;
    let active_count = Arc::new(AtomicU64::new(0));
    let max_seen = Arc::new(AtomicU64::new(0));
    let active_exec = Arc::clone(&active_count);
    let max_exec = Arc::clone(&max_seen);
    let exec_serial = MockExecutor::new(move |_, _, _| {
        let now_active = active_exec.fetch_add(1, Ordering::SeqCst) + 1;
        max_exec.fetch_max(now_active, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(60));
        active_exec.fetch_sub(1, Ordering::SeqCst);
        Ok(BashExecResult {
            output: "serial".to_owned(),
            exit_code: Some(0),
            ..BashExecResult::default()
        })
    });
    let (url1, stop1, _, h1) = multi_thread_server(|body, _| {
        let is_stream = body.get("stream").and_then(Value::as_bool).unwrap_or(false);
        let has_tool_result = request_has_tool_result(&body);
        if is_stream {
            if has_tool_result {
                MockResponse::ok(json_final("done", None))
            } else {
                MockResponse::ok(sse_multi_tool_calls(
                    &[
                        (
                            "w1",
                            "spawn_subagent",
                            json!({ "role": "W1", "task": "edit1", "mode": "write" }),
                        ),
                        (
                            "w2",
                            "spawn_subagent",
                            json!({ "role": "W2", "task": "edit2", "mode": "write" }),
                        ),
                    ],
                    None,
                ))
            }
        } else if has_tool_result {
            MockResponse::ok(json_subagent_final("wrote", 5))
        } else {
            MockResponse::ok(json_subagent_tool_call(
                "bash",
                &json!({ "command": "echo hi > a.txt" }),
                5,
            ))
        }
    })?;
    let events1 = run_events(&config(url1, non_git_ws, non_git_ses), &exec_serial);
    stop1.store(true, Ordering::Relaxed);
    let _ = h1.join();
    assert!(finished_outcome(&events1).0);
    assert_eq!(max_seen.load(Ordering::SeqCst), 1);

    // 2) Git workspace isolates write subagents in distinct worktrees and detects same-file conflicts.
    let (git_ws, git_ses) = temp_dirs()?;
    init_temp_git_repo(&git_ws)?;
    let data_dir = git_ses.join("data");
    let (url2, stop2, _, h2) = multi_thread_server(|body, _| {
        let is_stream = body.get("stream").and_then(Value::as_bool).unwrap_or(false);
        let has_tool_result = request_has_tool_result(&body);
        if is_stream {
            if has_tool_result {
                MockResponse::ok(json_final("done", None))
            } else {
                MockResponse::ok(sse_multi_tool_calls(
                    &[
                        (
                            "gw1",
                            "spawn_subagent",
                            json!({ "role": "GW1", "task": "write-a", "mode": "write" }),
                        ),
                        (
                            "gw2",
                            "spawn_subagent",
                            json!({ "role": "GW2", "task": "write-b", "mode": "write" }),
                        ),
                    ],
                    None,
                ))
            }
        } else if has_tool_result {
            MockResponse::ok(json_subagent_final("edited", 5))
        } else {
            let user_text = body["messages"][1]["content"].as_str().unwrap_or("");
            let cmd = if user_text.contains("write-a") {
                "printf 'from-a\\n' > shared.txt"
            } else {
                "printf 'from-b\\n' > shared.txt"
            };
            MockResponse::ok(json_subagent_tool_call(
                "bash",
                &json!({ "command": cmd }),
                5,
            ))
        }
    })?;
    let mut cfg2 = config(url2, git_ws.clone(), git_ses.clone());
    cfg2.data_dir = Some(data_dir);
    let host_exec = HostShellExecutor::new(FreehandConfig::default(), git_ws.clone(), git_ses);
    let events2 = run_events(&cfg2, &host_exec);
    stop2.store(true, Ordering::Relaxed);
    let _ = h2.join();
    assert!(finished_outcome(&events2).0);
    // Original workspace file must be untouched.
    assert_eq!(
        std::fs::read_to_string(git_ws.join("shared.txt"))?,
        "initial\n"
    );
    let conflict_seen = events2.iter().any(|e| match e {
        AgentEvent::ToolUpdate { record, .. } => record
            .result
            .as_deref()
            .unwrap_or("")
            .contains("[worktree conflict]"),
        _ => false,
    });
    assert!(
        conflict_seen,
        "expected worktree conflict report in tool result"
    );
    Ok(())
}
