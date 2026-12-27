use super::*;

#[test]
fn trusted_workspace_skill_loads_normally() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let (skill, body) = workspace_skill_fixture(&workspace)?;
    let server = MockServer::start(vec![
        MockResponse::ok(sse_tool_call(
            "call_ws_skill",
            "load_skill",
            &json!({ "skill_id": "workspace-only" }),
            None,
        )),
        MockResponse::ok(json_final("done", None)),
    ])?;
    let mut cfg = config(server.base_url.clone(), workspace.clone(), session.clone());
    cfg.extensions = Some(FreehandExtensions {
        skills: vec![skill],
        ..Default::default()
    });
    let exec = MockExecutor::successful();
    let events = run_events(&cfg, &exec);
    let requests = server.finish();
    let transcript =
        std::fs::read_to_string(session.join("transcript.json")).map_err(std::io::Error::other)?;
    assert!(
        transcript.contains(&body),
        "trusted workspace skill body must load into the transcript"
    );
    let first_request = requests
        .first()
        .ok_or_else(|| std::io::Error::other("provider request missing"))?;
    assert!(
        request_tool_names(first_request).contains(&"load_skill"),
        "trusted workspace skill must advertise load_skill"
    );
    assert!(events.iter().any(|event| matches!(
        event,
        AgentEvent::ToolUpdate { record, .. }
            if record.name == "load_skill" && record.status == ToolStatus::Completed
    )));
    let (ok, error, _) = finished_outcome(&events);
    assert!(ok, "unexpected error: {error:?}");
    let _ = std::fs::remove_dir_all(workspace);
    let _ = std::fs::remove_dir_all(session);
    Ok(())
}

#[test]
fn resolver_untrusted_workspace_ceiling_denies_host_execution() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let mut cfg = dummy_config(workspace, session);
    cfg.permission_mode = PermissionMode::Bypass;
    cfg.bypass_enabled = true;
    cfg.persistent_rules = vec!["bash:*".to_owned()];
    cfg.workspace_trust = WorkspaceTrust::untrusted();
    let mut session_allowed = BTreeSet::new();
    session_allowed.insert("bash:echo alpha".to_owned());

    let request = build_policy_request(&cfg, "run-untrusted", &session_allowed, now_ms());
    assert!(!request.trust.is_trusted());
    // No mandatory sandbox exists yet, so an untrusted workspace both
    // forbids host execution and requires a sandbox: bash is hard-denied at
    // rank 1 even in Bypass with an explicit grant, and never downgraded to
    // host execution.
    let decision = resolve_bash_permission(&request, "echo alpha", "run-untrusted", None);
    assert!(decision.is_deny());
    assert_eq!(decision.source, PolicySource::HardDeny);

    // An unrecorded workspace resolves to untrusted through the trust store
    // helper, so the ceiling cannot be bypassed by omitting the record.
    let data = crate::store::PersistedData::default();
    let root = request
        .workspace_root
        .as_ref()
        .ok_or_else(|| std::io::Error::other("workspace root missing from request"))?;
    let level = crate::trust::trust_level(&data, root.as_path()).map_err(std::io::Error::other)?;
    assert_eq!(level, openagent_protocol::policy::TrustLevel::Untrusted);
    Ok(())
}

#[test]
fn resolver_config_deny_rules_beat_grants_allow_and_bypass() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let mut cfg = dummy_config(workspace, session);
    cfg.permission_mode = PermissionMode::Bypass;
    cfg.bypass_enabled = true;
    cfg.persistent_rules = vec!["bash:*".to_owned()];
    cfg.deny_rules = vec!["bash:rm*".to_owned()];
    let mut session_allowed = BTreeSet::new();
    session_allowed.insert("bash:rm -rf target".to_owned());

    let request = build_policy_request(&cfg, "run-deny-cfg", &session_allowed, now_ms());
    let denied = resolve_bash_permission(&request, "rm -rf target", "run-deny-cfg", None);
    assert!(denied.is_deny());
    assert_eq!(denied.source, PolicySource::ExplicitDeny);
    let allowed = resolve_bash_permission(&request, "cargo build", "run-deny-cfg", None);
    assert!(allowed.is_allow());
    Ok(())
}

#[test]
fn resolver_explicit_deny_beats_grants_allow_and_bypass() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let mut cfg = dummy_config(workspace, session);
    cfg.permission_mode = PermissionMode::Bypass;
    cfg.bypass_enabled = true;
    cfg.persistent_rules = vec!["bash:cargo*".to_owned()];
    let mut session_allowed = BTreeSet::new();
    session_allowed.insert("bash:cargo test".to_owned());
    let mut request = build_policy_request(&cfg, "run-deny", &session_allowed, now_ms());
    // Deny rules reach the resolver through MCP plugin policies today and
    // through persistent deny rules once the store grows that channel.
    request
        .user_settings
        .deny_rules
        .push("bash:cargo*".to_owned());
    let decision = resolve_bash_permission(&request, "cargo test", "run-deny", None);
    assert!(decision.is_deny());
    assert_eq!(decision.source, PolicySource::ExplicitDeny);
    // A non-matching deny rule falls through grants and allows to the
    // mode default (Bypass allow).
    request.session_grants.clear();
    request.user_settings.deny_rules.push("bash:rm*".to_owned());
    let other = resolve_bash_permission(&request, "echo hi", "run-deny", None);
    assert!(other.is_allow());
    assert_eq!(other.source, PolicySource::ModeDefault);
    Ok(())
}

#[test]
fn resolver_mode_defaults_gate_bash_execution() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let mut cfg = dummy_config(workspace, session);

    // Plan denies execution.
    cfg.permission_mode = PermissionMode::Plan;
    cfg.bypass_enabled = false;
    let plan = build_policy_request(&cfg, "run-plan", &BTreeSet::new(), now_ms());
    let decision = resolve_bash_permission(&plan, "cargo test", "run-plan", None);
    assert!(decision.is_deny());
    assert_eq!(decision.source, PolicySource::ModeDefault);

    // Auto allows safe bash and gates unsafe bash back to a default ask.
    cfg.permission_mode = PermissionMode::Auto;
    let auto = build_policy_request(&cfg, "run-auto", &BTreeSet::new(), now_ms());
    let safe = resolve_bash_permission(&auto, "cargo test", "run-auto", None);
    assert!(safe.is_allow());
    assert_eq!(safe.source, PolicySource::ModeDefault);
    let unsafe_cmd =
        resolve_bash_permission(&auto, "git status && rm -rf target", "run-auto", None);
    assert!(unsafe_cmd.is_ask());
    assert_eq!(unsafe_cmd.source, PolicySource::DefaultAsk);

    // AcceptEdits allows write-kind actions but defers execution to ask.
    cfg.permission_mode = PermissionMode::AcceptEdits;
    let edits = build_policy_request(&cfg, "run-edits", &BTreeSet::new(), now_ms());
    let write = PolicyAction::new(
        "edit",
        "src/main.rs",
        ActionKind::Write,
        SandboxDemand::HostOrSandbox,
    );
    let write_decision = resolve_tool_permission(&edits, &write);
    assert!(write_decision.is_allow());
    assert_eq!(write_decision.source, PolicySource::ModeDefault);
    let exec = resolve_bash_permission(&edits, "cargo test", "run-edits", None);
    assert!(exec.is_ask());
    assert_eq!(exec.source, PolicySource::DefaultAsk);

    // Bypass allows everything inside the (staged) ceiling.
    cfg.permission_mode = PermissionMode::Bypass;
    cfg.bypass_enabled = true;
    let bypass = build_policy_request(&cfg, "run-bypass", &BTreeSet::new(), now_ms());
    let anything =
        resolve_bash_permission(&bypass, "git status && rm -rf target", "run-bypass", None);
    assert!(anything.is_allow());
    assert_eq!(anything.source, PolicySource::ModeDefault);
    Ok(())
}

#[test]
fn policy_generation_is_stable_for_identical_inputs() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let data_dir = workspace.join("appdata-generation");
    std::fs::create_dir_all(&data_dir)?;
    let mut cfg = dummy_config(workspace, session);
    cfg.data_dir = Some(data_dir);
    cfg.persistent_rules = vec!["bash:cargo*".to_owned()];
    let request = build_policy_request(&cfg, "run-gen", &BTreeSet::new(), now_ms());
    let first = crate::policy::resolve_policy(&request);
    assert_eq!(
        first.generation,
        openagent_protocol::policy::PolicyGeneration::initial()
    );

    // Identical inputs keep the generation stable.
    let mut same = request.clone();
    same.previous_policy = Some(first.clone());
    same.now_ms = same.now_ms.saturating_add(5_000);
    let second = crate::policy::resolve_policy(&same);
    assert_eq!(second.generation, first.generation);

    // Rule-only changes do not alter effective policy content (rules are
    // not part of `EffectivePolicy`), so the generation stays stable.
    let mut rules_changed = same.clone();
    rules_changed
        .user_settings
        .allow_rules
        .push("bash:rm*".to_owned());
    let third = crate::policy::resolve_policy(&rules_changed);
    assert_eq!(third.generation, first.generation);

    // A trust change (the staged ceiling input) bumps the generation.
    let mut trust_changed = rules_changed.clone();
    trust_changed.trust = WorkspaceTrust::untrusted();
    let fourth = crate::policy::resolve_policy(&trust_changed);
    assert_eq!(fourth.generation, first.generation.next());
    Ok(())
}

#[test]
fn protected_roots_hard_deny_path_targeted_actions() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let data_dir = workspace.join("appdata-protected");
    let logs = data_dir.join("logs");
    std::fs::create_dir_all(&logs)?;
    let mut cfg = dummy_config(workspace.clone(), session);
    cfg.permission_mode = PermissionMode::Bypass;
    cfg.bypass_enabled = true;
    cfg.data_dir = Some(data_dir);
    cfg.persistent_rules = vec!["*".to_owned()];
    let mut session_allowed = BTreeSet::new();
    session_allowed.insert("bash".to_owned());
    let request = build_policy_request(&cfg, "run-protected", &session_allowed, now_ms());

    // Wildcard allow rule + bare session grant + Bypass cannot override hard deny.
    let logs_root = WorkspaceRoot::new(std::fs::canonicalize(&logs).unwrap_or(logs.clone()))
        .map_err(std::io::Error::other)?;
    let log_file = WorkspaceRoot::new(logs_root.as_path().join("openagent.log.2026-01-01"))
        .map_err(std::io::Error::other)?;
    let mut action = PolicyAction::new(
        "bash",
        "cat anything",
        ActionKind::Execute,
        SandboxDemand::HostOrSandbox,
    );
    action.paths = vec![log_file];
    action.run_id = Some("run-protected".to_owned());
    let decision = resolve_tool_permission(&request, &action);
    assert!(decision.is_deny());
    assert_eq!(decision.source, PolicySource::HardDeny);

    // A sibling path outside the protected roots is not hard denied.
    let sibling = WorkspaceRoot::new(workspace.join("notes.txt")).map_err(std::io::Error::other)?;
    let mut sibling_action = PolicyAction::new(
        "bash",
        "cat notes.txt",
        ActionKind::Execute,
        SandboxDemand::HostOrSandbox,
    );
    sibling_action.paths = vec![sibling];
    assert!(!resolve_tool_permission(&request, &sibling_action).is_deny());
    Ok(())
}

#[test]
fn plan_mode_denies_bash_without_prompt() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let server = MockServer::start(vec![
        MockResponse::ok(sse_bash_call("call_1", "echo should-not-run", None, None)),
        MockResponse::ok(json_final("Understood, denied.", None)),
    ])?;
    let mut cfg = config(server.base_url.clone(), workspace, session);
    cfg.permission_mode = PermissionMode::Plan;
    cfg.bypass_enabled = false;
    let executor = MockExecutor::successful();
    let events = run_events(&cfg, &executor);
    let _ = server.finish();
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, AgentEvent::PermissionNeeded { .. }))
    );
    assert_eq!(executor.calls(), [] as [(std::string::String, u64); 0]);
    let (ok, error, _) = finished_outcome(&events);
    assert!(ok, "unexpected error: {error:?}");
    Ok(())
}

#[test]
fn auto_mode_allows_safe_bash_and_asks_unsafe() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let server = MockServer::start(vec![
        MockResponse::ok(sse_bash_call("call_1", "cargo test", None, None)),
        MockResponse::ok(sse_bash_call(
            "call_2",
            "git status && rm -rf target",
            None,
            None,
        )),
        MockResponse::ok(json_final("done", None)),
    ])?;
    let mut cfg = config(server.base_url.clone(), workspace, session);
    cfg.permission_mode = PermissionMode::Auto;
    cfg.bypass_enabled = false;
    let executor = MockExecutor::successful();
    let (tx, rx) = std::sync::mpsc::channel();
    let (perm_tx, perm_rx) = std::sync::mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    // The safe command must not prompt; the unsafe one prompts and is denied.
    let _ = perm_tx.send(PermissionResponse::new(PermissionDecision::Deny, None));
    drop(perm_tx);
    run_freehand_turn(&cfg, &executor, &tx, &perm_rx, &cancel);
    drop(tx);
    let events: Vec<AgentEvent> = rx.try_iter().collect();
    let _ = server.finish();
    let prompts = events
        .iter()
        .filter(|event| matches!(event, AgentEvent::PermissionNeeded { .. }))
        .count();
    assert_eq!(prompts, 1);
    assert_eq!(executor.calls(), vec![("cargo test".to_owned(), 120)]);
    let (ok, error, _) = finished_outcome(&events);
    assert!(ok, "unexpected error: {error:?}");
    Ok(())
}

#[test]
fn accept_edits_mode_asks_for_bash_execution() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let server = MockServer::start(vec![
        MockResponse::ok(sse_bash_call("call_1", "echo edit", None, None)),
        MockResponse::ok(json_final("done", None)),
    ])?;
    let mut cfg = config(server.base_url.clone(), workspace, session);
    cfg.permission_mode = PermissionMode::AcceptEdits;
    cfg.bypass_enabled = false;
    let executor = MockExecutor::successful();
    let (tx, rx) = std::sync::mpsc::channel();
    let (perm_tx, perm_rx) = std::sync::mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let _ = perm_tx.send(PermissionResponse::new(PermissionDecision::AllowOnce, None));
    drop(perm_tx);
    run_freehand_turn(&cfg, &executor, &tx, &perm_rx, &cancel);
    drop(tx);
    let events: Vec<AgentEvent> = rx.try_iter().collect();
    let _ = server.finish();
    assert!(
        events
            .iter()
            .any(|event| matches!(event, AgentEvent::PermissionNeeded { .. }))
    );
    assert_eq!(executor.calls(), vec![("echo edit".to_owned(), 120)]);
    let (ok, error, _) = finished_outcome(&events);
    assert!(ok, "unexpected error: {error:?}");
    Ok(())
}

#[test]
fn mcp_plugin_deny_rule_beats_bypass_through_loop() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let (mut mcp_cfg, status) = echo_mcp_setup(&workspace)?;
    mcp_cfg.plugin_id = Some("echo_plugin".to_owned());
    let server = MockServer::start(vec![
        MockResponse::ok(sse_tool_call(
            "call_mcp_1",
            "mcp__srv_echo__ping",
            &json!({ "msg": "hi" }),
            None,
        )),
        MockResponse::ok(json_final("denied, understood", None)),
    ])?;
    let mut cfg = config(server.base_url.clone(), workspace.clone(), session.clone());
    cfg.permission_mode = PermissionMode::Bypass;
    cfg.bypass_enabled = true;
    cfg.extensions = Some(FreehandExtensions {
        mcp_servers: vec![mcp_cfg],
        mcp_statuses: vec![status],
        mcp_pool: Some(Arc::new(McpConnectionPool::new())),
        plugin_permissions: BTreeMap::from([(
            "echo_plugin".to_owned(),
            PluginPermissionPolicy {
                denied_tools: vec!["ping".to_owned()],
                ..Default::default()
            },
        )]),
        ..Default::default()
    });
    let exec = MockExecutor::successful();
    let (tx, rx) = std::sync::mpsc::channel();
    let (_perm_tx, perm_rx) = std::sync::mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    run_freehand_turn(&cfg, &exec, &tx, &perm_rx, &cancel);
    drop(tx);
    let events: Vec<AgentEvent> = rx.try_iter().collect();
    let _ = server.finish();
    // The plugin deny rule outranks Bypass: no prompt, denied record.
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, AgentEvent::PermissionNeeded { .. }))
    );
    assert!(events.iter().any(|event| matches!(
        event,
        AgentEvent::ToolUpdate { record, .. } if record.status == ToolStatus::Denied
    )));
    let (ok, error, _) = finished_outcome(&events);
    assert!(ok, "unexpected error: {error:?}");
    let _ = std::fs::remove_dir_all(workspace);
    let _ = std::fs::remove_dir_all(session);
    Ok(())
}
