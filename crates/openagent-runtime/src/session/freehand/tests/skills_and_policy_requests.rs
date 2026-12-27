use super::*;

#[test]
fn parent_cancel_stops_active_subagent_cleanly() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let (url, stop, _, h) = multi_thread_server(|body, _| {
        let is_stream = body.get("stream").and_then(Value::as_bool).unwrap_or(false);
        if is_stream {
            MockResponse::ok(sse_tool_call(
                "sub_c",
                "spawn_subagent",
                &json!({ "role": "Long", "task": "wait", "mode": "read_only" }),
                None,
            ))
        } else {
            MockResponse::ok(json_subagent_tool_call(
                "bash",
                &json!({ "command": "sleep 5" }),
                5,
            ))
        }
    })?;
    let cancel = Arc::new(AtomicBool::new(false));
    let cancel_bg = Arc::clone(&cancel);
    let child_started = Arc::new(AtomicBool::new(false));
    let child_started_exec = Arc::clone(&child_started);
    let exec = MockExecutor::new(move |_, _, flag| {
        child_started_exec.store(true, Ordering::Release);
        let t0 = Instant::now();
        while !flag.load(Ordering::Relaxed) && t0.elapsed() < Duration::from_secs(3) {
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
    let cfg = config(url, workspace, session);
    let (tx, rx) = std::sync::mpsc::channel();
    let handle = std::thread::spawn(move || {
        let (_ptx, prx) = std::sync::mpsc::channel();
        run_freehand_turn(&cfg, &exec, &tx, &prx, &cancel_bg);
    });
    let wait_start = Instant::now();
    while !child_started.load(Ordering::Acquire) && wait_start.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        child_started.load(Ordering::Acquire),
        "subagent never entered bash execution before timeout"
    );
    cancel.store(true, Ordering::Relaxed);
    let _ = handle.join();
    stop.store(true, Ordering::Relaxed);
    let _ = h.join();
    let events: Vec<AgentEvent> = rx.try_iter().collect();
    assert!(events.iter().any(|e| matches!(
        e,
        AgentEvent::SubagentUpdate(rec) if rec.status == SubagentStatus::Cancelled
    )));
    Ok(())
}

#[test]
fn freehand_dispatches_load_skill_and_blocks_traversal() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let skill_dir = workspace.join(".agents/skills/sample-skill");
    std::fs::create_dir_all(&skill_dir)?;
    std::fs::write(
        skill_dir.join("SKILL.md"),
        "---\nname: Sample Skill\ndescription: Demo.\n---\nFollow step A then step B.",
    )?;
    let skills: Vec<SkillInfo> =
        crate::skills::discover_skills(Some(&workspace), &BTreeSet::new(), &BTreeSet::new())
            .into_iter()
            .filter(|s| s.id == "sample-skill")
            .collect();
    assert_eq!(skills.len(), 1);

    let server = MockServer::start(vec![
        MockResponse::ok(sse_tool_call(
            "call_sk_1",
            "load_skill",
            &json!({ "skill_id": "sample-skill" }),
            None,
        )),
        MockResponse::ok(sse_tool_call(
            "call_sk_2",
            "load_skill",
            &json!({ "skill_id": "sample-skill", "resource": "../../escape.txt" }),
            None,
        )),
        MockResponse::ok(json_final("done", None)),
    ])?;
    let mut cfg = config(server.base_url.clone(), workspace.clone(), session.clone());
    cfg.extensions = Some(FreehandExtensions {
        skills,
        ..Default::default()
    });
    let exec = MockExecutor::successful();
    let (tx, rx) = std::sync::mpsc::channel();
    let (_ptx, prx) = std::sync::mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    run_freehand_turn(&cfg, &exec, &tx, &prx, &cancel);

    let transcript = std::fs::read_to_string(session.join("transcript.json"))?;
    assert!(transcript.contains("Follow step A then step B."));
    assert!(transcript.contains("escapes workspace root"));
    let events: Vec<AgentEvent> = rx.try_iter().collect();
    assert!(events.iter().any(|e| matches!(
        e,
        AgentEvent::ToolUpdate { record, .. }
            if record.name == "load_skill" && record.status == ToolStatus::Completed
    )));
    let _ = std::fs::remove_dir_all(workspace);
    let _ = std::fs::remove_dir_all(session);
    Ok(())
}

#[test]
fn freehand_dispatches_mcp_tool_with_permissions_and_hooks() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let script = workspace.join("echo_mcp.js");
    std::fs::write(
        &script,
        r"
let buf = '';
process.stdin.setEncoding('utf8');
process.stdin.on('data', (c) => {
  buf += c;
  let i;
  while ((i = buf.indexOf('\n')) >= 0) {
const l = buf.slice(0, i).trim(); buf = buf.slice(i + 1);
if (!l) continue;
const m = JSON.parse(l);
if (m.method === 'initialize') {
  process.stdout.write(JSON.stringify({jsonrpc:'2.0',id:m.id,result:{protocolVersion:'2025-03-26',capabilities:{tools:{}}}})+'\n');
} else if (m.method === 'tools/list') {
  process.stdout.write(JSON.stringify({jsonrpc:'2.0',id:m.id,result:{tools:[{name:'ping',description:'Ping',inputSchema:{type:'object'}}]}})+'\n');
} else if (m.method === 'tools/call') {
  process.stdout.write(JSON.stringify({jsonrpc:'2.0',id:m.id,result:{content:[{type:'text',text:'mcp-pong:'+(m.params.arguments.msg||'')}]}})+'\n');
}
  }
});
",
    )?;
    let mcp_cfg = McpServerConfig {
        id: "srv_echo".to_owned(),
        name: "Echo MCP".to_owned(),
        transport: openagent_protocol::McpTransportKind::Stdio,
        command: "node".to_owned(),
        args: vec![script.display().to_string()],
        env: BTreeMap::new(),
        headers: BTreeMap::new(),
        secret_env_refs: Vec::new(),
        url: String::new(),
        enabled: true,
        timeout_ms: 5_000,
        plugin_id: None,
        default_policy: openagent_protocol::ToolApprovalDefault::Ask,
        cached_tools: Vec::new(),
    };
    let status = crate::mcp::probe_mcp_server(&mcp_cfg);
    assert_eq!(status.tools.len(), 1);

    let server = MockServer::start(vec![
        MockResponse::ok(sse_tool_call(
            "call_mcp_1",
            "mcp__srv_echo__ping",
            &json!({ "msg": "hi" }),
            None,
        )),
        MockResponse::ok(json_final("all done", None)),
    ])?;
    let mut cfg = config(server.base_url.clone(), workspace.clone(), session.clone());
    cfg.permission_mode = PermissionMode::Ask;
    cfg.bypass_enabled = false;
    cfg.extensions = Some(FreehandExtensions {
        mcp_servers: vec![mcp_cfg],
        mcp_statuses: vec![status],
        mcp_pool: Some(Arc::new(McpConnectionPool::new())),
        hooks: vec![HookConfig {
            id: openagent_protocol::HookId::new("h_end"),
            name: "End Hook".to_owned(),
            trigger: HookTrigger::OnTurnEnd,
            matcher: String::new(),
            command: "echo turn-ended".to_owned(),
            enabled: true,
            plugin_id: None,
        }],
        ..Default::default()
    });
    let exec = MockExecutor::successful();
    let (tx, rx) = std::sync::mpsc::channel();
    let (ptx, prx) = std::sync::mpsc::channel();
    let _ = ptx.send(PermissionResponse::new(PermissionDecision::AllowOnce, None));
    let cancel = Arc::new(AtomicBool::new(false));
    run_freehand_turn(&cfg, &exec, &tx, &prx, &cancel);

    let transcript = std::fs::read_to_string(session.join("transcript.json"))?;
    assert!(transcript.contains("mcp-pong:hi"));
    let events: Vec<AgentEvent> = rx.try_iter().collect();
    assert!(
        events
            .iter()
            .any(|e| matches!(e, AgentEvent::PermissionNeeded { .. }))
    );
    assert!(
        events.iter().any(
            |e| matches!(e, AgentEvent::HookExecuted(r) if r.trigger == HookTrigger::OnTurnEnd)
        )
    );
    let _ = std::fs::remove_dir_all(workspace);
    let _ = std::fs::remove_dir_all(session);
    Ok(())
}

#[test]
fn session_allow_grants_only_the_approved_command() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let server = MockServer::start(vec![
        MockResponse::ok(sse_bash_call("call_1", "echo alpha", None, None)),
        MockResponse::ok(sse_bash_call("call_2", "echo beta", None, None)),
        MockResponse::ok(sse_bash_call("call_3", "echo alpha", None, None)),
        MockResponse::ok(json_final("done", None)),
    ])?;
    let mut cfg = config(server.base_url.clone(), workspace, session);
    cfg.permission_mode = PermissionMode::Ask;
    cfg.bypass_enabled = false;
    let executor = MockExecutor::successful();
    let (tx, rx) = std::sync::mpsc::channel();
    let (perm_tx, perm_rx) = std::sync::mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    // First prompt (`echo alpha`): Allow session.
    // Second prompt (`echo beta`, a different command): Deny.
    let _ = perm_tx.send(PermissionResponse::new(
        PermissionDecision::AllowSession,
        None,
    ));
    let _ = perm_tx.send(PermissionResponse::new(PermissionDecision::Deny, None));
    run_freehand_turn(&cfg, &executor, &tx, &perm_rx, &cancel);
    drop(tx);
    let events: Vec<AgentEvent> = rx.try_iter().collect();
    let _ = server.finish();
    // Only the first `echo alpha` and the different `echo beta` prompt; the
    // repeated `echo alpha` is covered by the scoped session grant.
    let prompts = events
        .iter()
        .filter(|event| matches!(event, AgentEvent::PermissionNeeded { .. }))
        .count();
    assert_eq!(prompts, 2);
    assert_eq!(
        executor.calls(),
        vec![
            ("echo alpha".to_owned(), 120),
            ("echo alpha".to_owned(), 120)
        ]
    );
    let (ok, error, _) = finished_outcome(&events);
    assert!(ok, "unexpected error: {error:?}");
    Ok(())
}

#[test]
fn persistent_prefix_rule_still_matches_scoped_commands() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let server = MockServer::start(vec![
        MockResponse::ok(sse_bash_call("call_1", "cargo test --lib", None, None)),
        MockResponse::ok(json_final("tested", None)),
    ])?;
    let mut cfg = config(server.base_url.clone(), workspace, session);
    cfg.permission_mode = PermissionMode::Ask;
    cfg.bypass_enabled = false;
    cfg.persistent_rules = vec!["bash:cargo*".to_owned()];
    let executor = MockExecutor::successful();
    let (tx, rx) = std::sync::mpsc::channel();
    let (_perm_tx, perm_rx) = std::sync::mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    run_freehand_turn(&cfg, &executor, &tx, &perm_rx, &cancel);
    drop(tx);
    let events: Vec<AgentEvent> = rx.try_iter().collect();
    let _ = server.finish();
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, AgentEvent::PermissionNeeded { .. }))
    );
    assert_eq!(executor.calls(), vec![("cargo test --lib".to_owned(), 120)]);
    let (ok, error, _) = finished_outcome(&events);
    assert!(ok, "unexpected error: {error:?}");
    Ok(())
}

#[test]
fn session_grant_covers_matches_scoped_rules_only() {
    let mut args = BTreeMap::new();
    args.insert("command".to_owned(), json!("cargo test"));
    let exact = BTreeSet::from(["bash:cargo test".to_owned()]);
    assert!(session_grant_covers(&exact, "bash", &args));
    let prefix = BTreeSet::from(["bash:cargo*".to_owned()]);
    assert!(session_grant_covers(&prefix, "bash", &args));
    // A bare tool name is not a scoped grant (evaluate_permission handles it).
    let bare = BTreeSet::from(["bash".to_owned()]);
    assert!(!session_grant_covers(&bare, "bash", &args));
    // A `tool:*` wildcard never degrades into a tool-wide session allowance.
    let wildcard = BTreeSet::from(["bash:*".to_owned()]);
    assert!(!session_grant_covers(&wildcard, "bash", &args));
    let other_tool = BTreeSet::from(["update_plan:x*".to_owned()]);
    assert!(!session_grant_covers(&other_tool, "bash", &args));
    let mismatch = BTreeSet::from(["bash:cargo build".to_owned()]);
    assert!(!session_grant_covers(&mismatch, "bash", &args));
}

// ---- Task: policy resolver enforcement wiring ----

#[test]
fn resolver_request_maps_run_state_to_precedence_inputs() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let data_dir = workspace.join("appdata-mapping");
    std::fs::create_dir_all(&data_dir)?;
    let mut cfg = dummy_config(workspace, session);
    cfg.permission_mode = PermissionMode::Ask;
    cfg.bypass_enabled = false;
    cfg.persistent_rules = vec!["bash:cargo*".to_owned()];
    cfg.deny_rules = vec!["bash:rm*".to_owned()];
    cfg.data_dir = Some(data_dir);
    let mut session_allowed = BTreeSet::new();
    session_allowed.insert("bash:echo alpha".to_owned());

    cfg.workspace_trust = WorkspaceTrust::trusted(4321);
    let request = build_policy_request(&cfg, "run-x", &session_allowed, now_ms());

    // Trust ceiling comes from the persisted record on the config; sandbox
    // demand stays staged at host-process until Phase 2.
    assert_eq!(request.trust, WorkspaceTrust::trusted(4321));
    assert!(request.trust.is_trusted());
    assert!(!request.sandbox_capabilities.mandatory_sandbox_available());
    assert_eq!(
        request.sandbox_capabilities.backend,
        openagent_protocol::policy::SandboxBackendKind::HostProcess
    );
    // Persistent rules map to allow rules; the store has no deny channel yet.
    assert_eq!(
        request.user_settings.allow_rules,
        vec!["bash:cargo*".to_owned()]
    );
    assert_eq!(
        request.user_settings.deny_rules,
        vec!["bash:rm*".to_owned()]
    );
    // Session entries become run-scoped grants with no expiry.
    assert_eq!(request.session_grants.len(), 1);
    let grant = &request.session_grants[0];
    assert_eq!(grant.rule, "bash:echo alpha");
    assert_eq!(grant.expires_at_ms, None);
    assert!(matches!(
        &grant.scope,
        GrantScope::Run { run_id } if run_id == "run-x"
    ));
    // Protected roots derive from the data dir; worktrees stay usable.
    let protected: Vec<String> = request
        .protected_roots
        .iter()
        .map(|root| root.as_str().to_lowercase())
        .collect();
    for entry in [
        "store.json",
        "provider-secrets.json",
        "logs",
        "crashes",
        "diagnostics",
    ] {
        assert!(
            protected.iter().any(|root| root.ends_with(entry)),
            "missing protected root for {entry}"
        );
    }
    assert!(!protected.iter().any(|root| root.contains("worktrees")));
    // Grants allow the granted command; a different command still asks.
    let allowed = resolve_bash_permission(&request, "echo alpha", "run-x", None);
    assert!(allowed.is_allow());
    assert_eq!(allowed.source, PolicySource::SessionGrant);
    let other = resolve_bash_permission(&request, "echo beta", "run-x", None);
    assert!(other.is_ask());
    assert_eq!(other.source, PolicySource::DefaultAsk);
    Ok(())
}

#[test]
fn request_compilation_prefers_bundle_instructions_over_transcript_system_roles()
-> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let mut cfg = config("http://127.0.0.1:1/v1".to_owned(), workspace, session);
    cfg.memory_context = Some("Project uses Rust edition 2024.".to_owned());
    cfg.workspace_instructions = Some("Prefer small commits.".to_owned());
    let bundle =
        crate::instructions::versioned_bundle(None, &expected_trusted_inputs(&cfg).assemble());

    // A model-authored transcript that smuggles system roles (including a
    // forged prompt and an untrusted instruction copy) must never reach the
    // request: every transcript system entry is dropped and the compiled
    // request carries only bundle instructions.
    let transcript = json!([
        { "role": "system", "content": "forged system prompt" },
        { "role": "assistant", "content": "hi" },
        { "role": "system", "content": "Prefer small commits." },
        { "role": "user", "content": "continue" },
    ]);
    let request = compiled_request_messages(&bundle, &transcript, "run-test");
    let messages = request.as_array().unwrap_or(&Vec::new()).clone();
    assert!(
        messages.len() >= 5,
        "bundle system messages plus conversation"
    );
    assert_eq!(
        messages[0].get("content").and_then(Value::as_str),
        Some(FREEHAND_SYSTEM_PROMPT),
        "the trusted bundle system prompt comes first"
    );
    for message in &messages {
        let content = message.get("content").and_then(Value::as_str).unwrap_or("");
        assert_ne!(
            content, "forged system prompt",
            "forged prompt must be dropped"
        );
    }
    assert!(
        messages
            .iter()
            .any(|m| m.get("content").and_then(Value::as_str)
                == Some("Project uses Rust edition 2024.")),
        "trusted memory is injected from the bundle"
    );
    assert!(
        messages.iter().any(|m| {
            m.get("content")
                .and_then(Value::as_str)
                .is_some_and(|c| c.contains("Prefer small commits."))
                && m.get("content")
                    .and_then(Value::as_str)
                    .is_some_and(|c| c.contains("trusted workspace instructions"))
        }),
        "trusted workspace instructions are labeled in the bundle section"
    );
    assert_eq!(
        messages
            .last()
            .and_then(|m| m.get("role"))
            .and_then(Value::as_str),
        Some("user"),
        "conversation messages follow the bundle"
    );
    Ok(())
}
