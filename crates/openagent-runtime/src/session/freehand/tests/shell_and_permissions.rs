use super::*;

#[test]
fn assistant_reply_without_tool_call_ends_cleanly() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let transcript_path = session.join("transcript.json");
    let server = MockServer::start(vec![MockResponse::ok(json_final(
        "All done",
        Some(json!({ "prompt_tokens": 20, "completion_tokens": 5 })),
    ))])?;
    let executor = MockExecutor::successful();
    let cfg = config(server.base_url.clone(), workspace, session);
    let events = run_events(&cfg, &executor);
    let requests = server.finish();
    let (ok, error, tokens) = finished_outcome(&events);
    assert!(ok, "unexpected error: {error:?}");
    assert_eq!(tokens, 25);
    assert_eq!(requests.len(), 1);
    assert_eq!(executor.calls(), [] as [(std::string::String, u64); 0]);
    let transcript = load_transcript(&transcript_path).map_err(std::io::Error::other)?;
    let last = transcript
        .as_array()
        .and_then(|messages| messages.last())
        .cloned()
        .unwrap_or(Value::Null);
    assert_eq!(last.get("role").and_then(Value::as_str), Some("assistant"));
    assert_eq!(
        last.get("content").and_then(Value::as_str),
        Some("All done")
    );
    Ok(())
}

#[test]
fn host_shell_runs_in_workspace_and_edits_file() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let executor = HostShellExecutor::new(
        FreehandConfig::default(),
        workspace.clone(),
        session.clone(),
    );
    let cancel = AtomicBool::new(false);
    let result = executor
        .execute(
            "printf 'edited-by-host' > note.txt && printf 'SESSION=%s\n' \"$FREEHAND_SESSION\" && printf 'CWD=%s\n' \"$(pwd)\"",
            15,
            &cancel,
        )
        .map_err(std::io::Error::other)?;
    assert_eq!(result.exit_code, Some(0), "output: {}", result.output);
    assert!(!result.timed_out);
    assert!(!result.cancelled);
    assert_eq!(
        std::fs::read_to_string(workspace.join("note.txt"))?,
        "edited-by-host"
    );
    let session_str = session.to_string_lossy().replace('\\', "/");
    let output_norm = result.output.replace('\\', "/");
    let session_name = session
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
    assert!(
        output_norm.contains(&session_str) || output_norm.contains(&session_name),
        "FREEHAND_SESSION missing from output: {}",
        result.output
    );
    let ws_name = workspace
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
    assert!(
        output_norm.contains(&ws_name),
        "workspace_root missing from pwd output: {}",
        result.output
    );
    Ok(())
}

#[test]
fn host_shell_captures_combined_stdout_stderr_and_exit_code() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let executor = HostShellExecutor::new(FreehandConfig::default(), workspace, session);
    let cancel = AtomicBool::new(false);
    let result = executor
        .execute("echo out-line; echo err-line >&2; exit 7", 15, &cancel)
        .map_err(std::io::Error::other)?;
    assert_eq!(result.exit_code, Some(7));
    assert!(
        result.output.contains("out-line"),
        "output: {}",
        result.output
    );
    assert!(
        result.output.contains("err-line"),
        "output: {}",
        result.output
    );
    assert!(!result.timed_out);
    assert!(!result.cancelled);
    Ok(())
}

#[test]
fn host_shell_timeout_kills_hanging_command() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let executor = HostShellExecutor::new(FreehandConfig::default(), workspace, session);
    let cancel = AtomicBool::new(false);
    let started = Instant::now();
    let result = executor
        .execute("sleep 10", 1, &cancel)
        .map_err(std::io::Error::other)?;
    assert!(result.timed_out, "expected timeout, got {result:?}");
    assert!(!result.cancelled);
    assert!(
        started.elapsed() < Duration::from_secs(6),
        "timeout took {:?}",
        started.elapsed()
    );
    Ok(())
}

#[test]
fn host_shell_cancel_aborts_hanging_command() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let executor = HostShellExecutor::new(FreehandConfig::default(), workspace, session);
    let cancel = std::sync::Arc::new(AtomicBool::new(false));
    let cancel_worker = std::sync::Arc::clone(&cancel);
    let trigger = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(120));
        cancel_worker.store(true, Ordering::Relaxed);
    });
    let started = Instant::now();
    let result = executor
        .execute("sleep 10", 15, &cancel)
        .map_err(std::io::Error::other)?;
    let _ = trigger.join();
    assert!(result.cancelled, "expected cancelled, got {result:?}");
    assert!(!result.timed_out);
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "cancel took {:?}",
        started.elapsed()
    );
    Ok(())
}

#[test]
fn host_shell_does_not_leak_provider_api_keys() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let executor = HostShellExecutor::new(FreehandConfig::default(), workspace, session);
    let cancel = AtomicBool::new(false);
    let result = executor
        .execute(
            "printf 'OR=%s|OA=%s|AN=%s|DS=%s|BF=%s' \"$OPENROUTER_API_KEY\" \"$OPENAI_API_KEY\" \"$ANTHROPIC_API_KEY\" \"$DEEPSEEK_API_KEY\" \"$BIFROST_VIRTUAL_KEY\"",
            15,
            &cancel,
        )
        .map_err(std::io::Error::other)?;
    assert_eq!(result.exit_code, Some(0));
    assert_eq!(result.output.trim(), "OR=|OA=|AN=|DS=|BF=");
    Ok(())
}

#[test]
fn host_shell_policy_forbidden_denies_execution() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let executor = HostShellExecutor::new(FreehandConfig::default(), workspace.clone(), session);
    let cancel = AtomicBool::new(false);
    let mut policy = host_policy_for_root(&workspace).map_err(std::io::Error::other)?;
    policy.host_execution = HostExecution::Forbidden;
    let result = executor.execute_with_policy("printf 'denied' > marker.txt", 15, &cancel, &policy);
    match result {
        Ok(outcome) => {
            return Err(std::io::Error::other(format!(
                "expected policy denial, got {outcome:?}"
            )));
        }
        Err(err) => assert!(
            err.contains("Host shell denied or unavailable"),
            "unexpected error: {err}"
        ),
    }
    assert!(!workspace.join("marker.txt").exists());
    Ok(())
}

#[test]
fn host_shell_policy_env_controls_child() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let executor = HostShellExecutor::new(
        FreehandConfig::default(),
        workspace.clone(),
        session.clone(),
    );
    let cancel = AtomicBool::new(false);
    let mut policy = host_policy_for_root(&workspace).map_err(std::io::Error::other)?;
    policy.env = EnvPolicy::empty();
    let result = executor
        .execute_with_policy(
            "printf 'PATH=%s|SESSION=%s' \"$PATH\" \"$FREEHAND_SESSION\"",
            15,
            &cancel,
            &policy,
        )
        .map_err(std::io::Error::other)?;
    assert_eq!(result.exit_code, Some(0), "output: {}", result.output);
    let payload = result
        .output
        .strip_prefix("PATH=")
        .ok_or_else(|| std::io::Error::other(format!("missing PATH prefix: {}", result.output)))?;
    let (path_value, session_value) = payload.split_once("|SESSION=").ok_or_else(|| {
        std::io::Error::other(format!("missing SESSION separator: {}", result.output))
    })?;
    let parent_path = std::env::var("PATH").unwrap_or_default();
    assert!(
        path_value.is_empty() || parent_path.is_empty() || !path_value.contains(&parent_path),
        "child PATH inherited parent PATH: {path_value}"
    );
    let session_name = session
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
    assert_ne!(session_name, "");
    let session_norm = session_value.replace('\\', "/");
    assert!(
        session_norm.contains(&session_name),
        "FREEHAND_SESSION not set from extra_env: {session_value}"
    );
    Ok(())
}

#[test]
fn host_shell_context_policy_adds_worktree_and_session_roots() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let (worktree, worktree_session) = temp_dirs()?;
    let executor = HostShellExecutor::new(FreehandConfig::default(), workspace.clone(), session);
    let cancel = AtomicBool::new(false);
    let policy = host_policy_for_root(&workspace).map_err(std::io::Error::other)?;
    let result = executor
        .execute_in_context_with_policy(
            "printf 'CWD=%s' \"$(pwd)\"",
            15,
            &cancel,
            &worktree,
            &worktree_session,
            &policy,
        )
        .map_err(std::io::Error::other)?;
    assert_eq!(result.exit_code, Some(0), "output: {}", result.output);
    let worktree_base = worktree
        .parent()
        .and_then(Path::file_name)
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
    assert_ne!(worktree_base, "");
    let output_norm = result.output.replace('\\', "/");
    assert!(
        output_norm.contains(&worktree_base),
        "worktree directory missing from pwd output: {}",
        result.output
    );
    Ok(())
}

#[test]
fn trusted_config_runs_host_command_through_policy_executor() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let server = MockServer::start(vec![
        MockResponse::ok(sse_bash_call(
            "call_policy",
            "printf 'through-policy' > marker.txt && echo ran",
            None,
            None,
        )),
        MockResponse::ok(json_final("Done.", None)),
    ])?;
    let mut cfg = config(server.base_url.clone(), workspace.clone(), session.clone());
    cfg.workspace_trust = WorkspaceTrust::trusted(0);
    let executor = HostShellExecutor::new(FreehandConfig::default(), workspace.clone(), session);
    let events = run_events(&cfg, &executor);
    let requests = server.finish();
    let (ok, error, _) = finished_outcome(&events);
    assert!(ok, "unexpected error: {error:?}");
    assert_eq!(requests.len(), 2);
    assert_eq!(
        std::fs::read_to_string(workspace.join("marker.txt"))?,
        "through-policy"
    );
    Ok(())
}

#[test]
fn ask_mode_requests_approval_and_deny_blocks_execution() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let server = MockServer::start(vec![
        MockResponse::ok(sse_bash_call("call_1", "echo should-not-run", None, None)),
        MockResponse::ok(json_final("Understood, denied.", None)),
    ])?;
    let mut cfg = config(server.base_url.clone(), workspace, session);
    cfg.permission_mode = PermissionMode::Ask;
    cfg.bypass_enabled = false;
    let executor = MockExecutor::successful();
    let (tx, rx) = std::sync::mpsc::channel();
    let (perm_tx, perm_rx) = std::sync::mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let responder = std::thread::spawn(move || {
        let _ = perm_tx.send(PermissionResponse::new(PermissionDecision::Deny, None));
    });
    run_freehand_turn(&cfg, &executor, &tx, &perm_rx, &cancel);
    let _ = responder.join();
    drop(tx);
    let events: Vec<AgentEvent> = rx.try_iter().collect();
    let _ = server.finish();
    assert!(
        events
            .iter()
            .any(|event| matches!(event, AgentEvent::PermissionNeeded { request } if request.tool_name == "bash"))
    );
    assert_eq!(executor.calls(), [] as [(std::string::String, u64); 0]);
    let (ok, error, _) = finished_outcome(&events);
    assert!(ok, "unexpected error: {error:?}");
    Ok(())
}

#[test]
fn allow_always_records_permanent_rule_and_runs_command() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let server = MockServer::start(vec![
        MockResponse::ok(sse_bash_call("call_1", "cargo check", None, None)),
        MockResponse::ok(json_final("Checked.", None)),
    ])?;
    let mut cfg = config(server.base_url.clone(), workspace, session);
    cfg.permission_mode = PermissionMode::Ask;
    cfg.bypass_enabled = false;
    let executor = MockExecutor::successful();
    let (tx, rx) = std::sync::mpsc::channel();
    let (perm_tx, perm_rx) = std::sync::mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let _ = perm_tx.send(PermissionResponse::user_confirmed(
        PermissionDecision::AllowAlways,
        None,
    ));
    run_freehand_turn(&cfg, &executor, &tx, &perm_rx, &cancel);
    drop(tx);
    let events: Vec<AgentEvent> = rx.try_iter().collect();
    let _ = server.finish();
    assert_eq!(executor.calls().len(), 1);
    let rules = events.iter().rev().find_map(|event| match event {
        AgentEvent::Finished {
            new_permanent_rules,
            ..
        } => Some(new_permanent_rules.clone()),
        _ => None,
    });
    assert_eq!(rules, Some(vec!["bash:cargo*".to_owned()]));
    Ok(())
}

#[test]
fn update_plan_emits_plan_update_and_preserves_transcript() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let server = MockServer::start(vec![
        MockResponse::ok(sse_tool_call(
            "plan_1",
            "update_plan",
            &json!({
                "steps": [
                    { "content": "Inspect workspace", "status": "completed" },
                    { "content": "Verify build", "status": "in_progress" }
                ]
            }),
            None,
        )),
        MockResponse::ok(json_final("Plan updated.", None)),
    ])?;
    let cfg = config(server.base_url.clone(), workspace, session.clone());
    let executor = MockExecutor::successful();
    let events = run_events(&cfg, &executor);
    let _ = server.finish();
    let (ok, error, _) = finished_outcome(&events);
    assert!(ok, "unexpected error: {error:?}");
    assert_eq!(executor.calls(), [] as [(std::string::String, u64); 0]);
    let plan = events.iter().find_map(|event| match event {
        AgentEvent::PlanUpdate(steps) => Some(steps.clone()),
        _ => None,
    });
    assert_eq!(plan.as_ref().map_or(0, Vec::len), 2);
    let transcript =
        load_transcript(&session.join("transcript.json")).map_err(std::io::Error::other)?;
    assert!(last_tool_content(&transcript).contains("Updated plan with 2 step(s)."));
    Ok(())
}

#[test]
fn spawn_subagent_runs_bounded_bash_loop() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let server = MockServer::start(vec![
        MockResponse::ok(sse_tool_call(
            "sub_1",
            "spawn_subagent",
            &json!({ "role": "Researcher", "task": "inspect note" }),
            None,
        )),
        MockResponse::ok(json_subagent_tool_call(
            "bash",
            &json!({ "command": "cat note.txt" }),
            10,
        )),
        MockResponse::ok(json_subagent_final("Summary: ok output.", 10)),
        MockResponse::ok(json_final("Parent complete.", None)),
    ])?;
    let cfg = config(server.base_url.clone(), workspace, session);
    let executor = MockExecutor::successful();
    let events = run_events(&cfg, &executor);
    let requests = server.finish();
    let (ok, error, _) = finished_outcome(&events);
    assert!(ok, "parent turn should complete: {error:?}");
    assert_eq!(executor.calls().len(), 1);
    let sub_req_tools = requests[1]
        .get("tools")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|item| item.pointer("/function/name").and_then(Value::as_str))
        .collect::<Vec<_>>();
    assert_eq!(sub_req_tools, vec!["bash"]);
    let final_sub = events.iter().rev().find_map(|event| match event {
        AgentEvent::SubagentUpdate(rec) => Some(rec.clone()),
        _ => None,
    });
    let Some(sub) = final_sub else {
        return Err(std::io::Error::other("missing subagent update"));
    };
    assert_eq!(sub.status, SubagentStatus::Completed);
    assert_eq!(sub.tool_calls_count, 1);
    assert!(
        sub.output
            .as_deref()
            .unwrap_or_default()
            .contains("Summary: ok output.")
    );
    Ok(())
}
