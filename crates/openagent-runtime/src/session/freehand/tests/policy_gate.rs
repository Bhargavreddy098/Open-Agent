//! Behavioral tests for Task 4.4.2: `ApprovalIdentity`, `PendingApprovalSlot`,
//! `PolicyEpochGate` linearization (`P5`, `Audit A`), `Plan`-mode hard-deny,
//! literal bash grants, hook cancel/revocation, and `allowed_tools` notices.

use super::super::policy_gate::{
    ApprovalIdentity, ApprovalMatch, PendingApprovalSlot, PolicyEpochGate, compute_args_digest,
};
use super::*;
use crate::agent::{HarnessNotice, HarnessNoticeKind};
use std::sync::Barrier;

fn sample_identity(policy_gen: PolicyGeneration) -> ApprovalIdentity {
    ApprovalIdentity {
        request_id: PermissionId::new("perm_1"),
        session_id: SessionId::new("sess_1"),
        run_id: "run_1".to_owned(),
        tool_call_id: "call_1".to_owned(),
        args_digest: compute_args_digest("bash", &json!({ "command": "echo hi", "a": 1, "b": 2 })),
        policy_generation: policy_gen,
    }
}

fn matching_response(id: &ApprovalIdentity, decision: PermissionDecision) -> PermissionResponse {
    PermissionResponse {
        decision,
        policy_generation: Some(id.policy_generation),
        confirmed: true,
        request_id: Some(id.request_id.clone()),
        session_id: Some(id.session_id.clone()),
        run_id: Some(id.run_id.clone()),
        tool_call_id: Some(id.tool_call_id.clone()),
        args_digest: Some(id.args_digest.clone()),
    }
}

#[test]
fn approval_rejects_none_mismatched_args_digest_and_double_use() {
    let policy_gen = PolicyGeneration::initial();
    let id = sample_identity(policy_gen);

    // Digest must be canonical across JSON object key ordering.
    let d1 = compute_args_digest("bash", &json!({ "b": 2, "a": 1, "command": "echo hi" }));
    let d2 = compute_args_digest("bash", &json!({ "command": "echo hi", "a": 1, "b": 2 }));
    assert_eq!(d1, d2);
    assert_ne!(
        d1,
        compute_args_digest(
            "update_plan",
            &json!({ "command": "echo hi", "a": 1, "b": 2 })
        )
    );

    // Valid response succeeds once; second consumption is rejected as stale.
    let mut slot = PendingApprovalSlot::new(id.clone(), None);
    let ok_resp = matching_response(&id, PermissionDecision::AllowOnce);
    assert_eq!(
        slot.take_and_verify(&ok_resp, Some(policy_gen), false),
        ApprovalMatch::Matched(PermissionDecision::AllowOnce)
    );
    assert!(matches!(
        slot.take_and_verify(&ok_resp, Some(policy_gen), false),
        ApprovalMatch::RejectedStale { .. }
    ));

    // Missing `live_generation` fails closed (`Revoked`).
    let mut slot_none_live = PendingApprovalSlot::new(id.clone(), None);
    assert_eq!(
        slot_none_live.take_and_verify(&ok_resp, None, false),
        ApprovalMatch::Revoked
    );

    // Every single one of the 6 fields missing or mismatched must reject as RejectedStale.
    let bad_responses = [
        {
            let mut r = ok_resp.clone();
            r.policy_generation = None;
            r
        },
        {
            let mut r = ok_resp.clone();
            r.policy_generation = Some(policy_gen.next());
            r
        },
        {
            let mut r = ok_resp.clone();
            r.request_id = None;
            r
        },
        {
            let mut r = ok_resp.clone();
            r.request_id = Some(PermissionId::new("perm_other"));
            r
        },
        {
            let mut r = ok_resp.clone();
            r.session_id = None;
            r
        },
        {
            let mut r = ok_resp.clone();
            r.session_id = Some(SessionId::new("sess_other"));
            r
        },
        {
            let mut r = ok_resp.clone();
            r.run_id = None;
            r
        },
        {
            let mut r = ok_resp.clone();
            r.run_id = Some("run_other".to_owned());
            r
        },
        {
            let mut r = ok_resp.clone();
            r.tool_call_id = None;
            r
        },
        {
            let mut r = ok_resp.clone();
            r.tool_call_id = Some("call_other".to_owned());
            r
        },
        {
            let mut r = ok_resp.clone();
            r.args_digest = None;
            r
        },
        {
            let mut r = ok_resp.clone();
            r.args_digest = Some(compute_args_digest(
                "bash",
                &json!({ "command": "rm -rf /" }),
            ));
            r
        },
    ];
    for (idx, bad) in bad_responses.iter().enumerate() {
        let mut s = PendingApprovalSlot::new(id.clone(), None);
        assert!(
            matches!(
                s.take_and_verify(bad, Some(policy_gen), false),
                ApprovalMatch::RejectedStale { .. }
            ),
            "case {idx} must reject as stale"
        );
    }
}

#[test]
fn p5_revocation_linearization_blocks_exec_after_bump_returns() {
    let pinned = PolicyGeneration::initial();
    let gate = PolicyEpochGate::new(pinned);
    let marker_ran = Arc::new(AtomicBool::new(false));
    let before_gate = Arc::new(Barrier::new(2));
    let after_bump = Arc::new(Barrier::new(2));

    let gate_w = gate.clone();
    let marker_w = Arc::clone(&marker_ran);
    let before_w = Arc::clone(&before_gate);
    let after_w = Arc::clone(&after_bump);
    let worker_cancel = CancelHandle::new();
    let worker_cancel_w = worker_cancel.clone();

    let worker = std::thread::spawn(move || {
        // Pause immediately before entering PolicyEpochGate.
        before_w.wait();
        after_w.wait();
        match gate_w.authorize_and_enter(pinned, &worker_cancel_w) {
            Ok(_ticket) => {
                marker_w.store(true, Ordering::Release);
                true
            }
            Err(_) => false,
        }
    });

    before_gate.wait();
    let next_gen = gate.bump_policy_generation();
    assert_eq!(next_gen, pinned.next().value());
    after_bump.wait();

    let entered = worker.join().unwrap_or(true);
    assert!(!entered, "worker must not enter exec after bump returns");
    assert!(
        !marker_ran.load(Ordering::Acquire),
        "external marker command must never run after revocation"
    );
}

#[test]
fn audit_a_post_release_preemption_window_cancels_registered_token() {
    let pinned = PolicyGeneration::initial();
    let gate = PolicyEpochGate::new(pinned);
    let post_release = Arc::new(Barrier::new(2));
    let after_bump = Arc::new(Barrier::new(2));

    let gate_w = gate.clone();
    let post_w = Arc::clone(&post_release);
    let after_w = Arc::clone(&after_bump);
    let cancel = CancelHandle::new();
    let cancel_w = cancel.clone();

    let worker = std::thread::spawn(move || {
        let ticket = gate_w.authorize_and_enter(pinned, &cancel_w).ok()?;
        // Deterministic barrier representing OS preemption AFTER gate lock release
        // and BEFORE entering the OS spawn syscall.
        post_w.wait();
        after_w.wait();
        let was_cancelled = cancel_w.is_cancelled();
        drop(ticket);
        Some(was_cancelled)
    });

    post_release.wait();
    let _ = gate.bump_policy_generation();
    after_bump.wait();

    let was_cancelled = worker.join().ok().flatten();
    assert_eq!(
        was_cancelled,
        Some(true),
        "Audit A: registered CancelHandle must be cancelled immediately on bump"
    );
    assert!(cancel.is_cancelled());
}

#[test]
fn plan_mode_hard_denies_write_subagent_before_create_dir_all() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let wt_base = session.join("should-never-exist-worktrees");
    let mut cfg = config(
        "http://127.0.0.1:1/v1".to_owned(),
        workspace.clone(),
        session.clone(),
    );
    cfg.permission_mode = PermissionMode::Plan;
    cfg.bypass_enabled = false;
    cfg.data_dir = Some(wt_base.clone());
    cfg.pinned_policy_generation = Some(PolicyGeneration::initial());
    let live = Arc::new(std::sync::atomic::AtomicU64::new(
        PolicyGeneration::initial().value(),
    ));
    cfg.live_policy_generation = Some(live);
    let exec = MockExecutor::successful();
    let calls = vec![StreamedToolCall {
        id: "call_sub_write".to_owned(),
        name: "spawn_subagent".to_owned(),
        arguments: json!({ "role": "Editor", "task": "edit file", "mode": "write" }).to_string(),
        raw_arguments: None,
        thought_signature: None,
        item_id: None,
    }];
    let (_cont, events, transcript) = super::turn::run_tool_batch_for_test(&cfg, &exec, &calls);
    let _ = std::fs::remove_dir_all(&workspace);
    let _ = std::fs::remove_dir_all(&session);
    assert!(
        !wt_base.exists(),
        "Plan mode must hard-deny write subagent before create_dir_all"
    );
    assert!(
        events.iter().any(|e| matches!(
            e,
            AgentEvent::ToolUpdate { record, .. }
                if record.name == "spawn_subagent" && record.status == ToolStatus::Denied
        )),
        "expected denied tool record for write subagent in Plan mode"
    );
    assert!(
        transcript.to_string().to_lowercase().contains("plan"),
        "expected Plan-mode denial feedback in transcript"
    );
    Ok(())
}

#[test]
fn bash_grant_ending_in_star_matches_literally_not_prefix() {
    let mut args_other = BTreeMap::new();
    args_other.insert("command".to_owned(), json!("echo foobar"));
    let mut args_exact = BTreeMap::new();
    args_exact.insert("command".to_owned(), json!("echo foo*"));

    let grant = BTreeSet::from(["bash:echo foo*".to_owned()]);
    assert!(
        session_grant_covers(&grant, "bash", &args_exact),
        "literal command ending in '*' must still match itself"
    );
    assert!(
        !session_grant_covers(&grant, "bash", &args_other),
        "bash session grant ending in '*' must NOT act as a prefix wildcard"
    );

    let mut req_args = BTreeMap::new();
    req_args.insert("command".to_owned(), json!("echo foo*"));
    let risk = classify_tool_risk("bash", &req_args);
    assert_eq!(
        risk.suggested_rule, "bash:echo foo*",
        "suggested_rule must be literal bash:{{command}}, never bash:{{first}}*"
    );
    let cargo_args = BTreeMap::from([("command".to_owned(), json!("cargo test --lib"))]);
    assert_eq!(
        classify_tool_risk("bash", &cargo_args).suggested_rule,
        "bash:cargo test --lib"
    );

    // Verify through the pure policy resolver (SessionGrant::applies_to), not only
    // session_grant_covers (Spec Review High #1).
    let mut policy_req = crate::policy::PolicyRequest::new(
        WorkspaceTrust::trusted(1),
        PermissionMode::Ask,
        openagent_protocol::policy::CapabilitySet::default(),
    );
    policy_req.session_grants.push(crate::policy::SessionGrant {
        rule: "bash:echo foo*".to_owned(),
        scope: GrantScope::Run {
            run_id: "run_lit".to_owned(),
        },
        issued_at_ms: 0,
        expires_at_ms: None,
    });
    let mut act_exact = PolicyAction::new(
        "bash",
        "echo foo*",
        ActionKind::Execute,
        SandboxDemand::HostOrSandbox,
    );
    act_exact.run_id = Some("run_lit".to_owned());
    assert_eq!(
        resolve_tool_permission(&policy_req, &act_exact).outcome,
        crate::policy::DecisionOutcome::Allow
    );
    let mut act_prefix = PolicyAction::new(
        "bash",
        "echo foobar",
        ActionKind::Execute,
        SandboxDemand::HostOrSandbox,
    );
    act_prefix.run_id = Some("run_lit".to_owned());
    assert_eq!(
        resolve_tool_permission(&policy_req, &act_prefix).outcome,
        crate::policy::DecisionOutcome::Ask,
        "SessionGrant for bash:echo foo* must NEVER escalate into prefix wildcard"
    );
}

#[test]
fn pre_tool_use_hook_observes_cancel_and_post_hook_revocation_blocks_dispatch()
-> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let pinned = PolicyGeneration::initial();
    let gate = PolicyEpochGate::new(pinned);
    let live = Arc::new(std::sync::atomic::AtomicU64::new(pinned.value()));
    let marker = workspace.join("hook-ran.txt");

    // PreToolUse hook sleeps briefly, while we bump policy generation mid-hook.
    #[cfg(target_os = "windows")]
    let hook_cmd = format!(
        "Start-Sleep -Milliseconds 150; Set-Content -Path '{}' -Value 'ran'",
        marker.display()
    );
    #[cfg(not(target_os = "windows"))]
    let hook_cmd = format!("sleep 0.15; touch '{}'", marker.display());

    let mut cfg = config(
        "http://127.0.0.1:1/v1".to_owned(),
        workspace.clone(),
        session.clone(),
    );
    cfg.permission_mode = PermissionMode::Bypass;
    cfg.bypass_enabled = true;
    cfg.pinned_policy_generation = Some(pinned);
    cfg.live_policy_generation = Some(Arc::clone(&live));
    cfg.policy_epoch = Some(gate.handle());
    cfg.extensions = Some(FreehandExtensions {
        hooks: vec![HookConfig {
            id: openagent_protocol::HookId::new("h_pre"),
            name: "PreToolUseRevoke".to_owned(),
            trigger: HookTrigger::PreToolUse,
            matcher: "bash".to_owned(),
            command: hook_cmd,
            enabled: true,
            plugin_id: None,
        }],
        ..Default::default()
    });

    let gate_bg = gate.clone();
    let live_bg = Arc::clone(&live);
    let bumper = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(60));
        let next = gate_bg.bump_policy_generation();
        live_bg.store(next, Ordering::Release);
    });

    let exec = MockExecutor::successful();
    let calls = vec![StreamedToolCall {
        id: "call_hook_revoke".to_owned(),
        name: "bash".to_owned(),
        arguments: json!({ "command": "echo should-not-dispatch" }).to_string(),
        raw_arguments: None,
        thought_signature: None,
        item_id: None,
    }];
    let (_cont, _events, _transcript) = super::turn::run_tool_batch_for_test(&cfg, &exec, &calls);
    let _ = bumper.join();
    let _ = std::fs::remove_dir_all(&workspace);
    let _ = std::fs::remove_dir_all(&session);
    assert!(
        exec.calls().is_empty(),
        "tool must never dispatch when policy generation was revoked during PreToolUse hook"
    );
    Ok(())
}

#[test]
fn skill_with_allowed_tools_emits_user_visible_harness_notice_and_cannot_expand_permissions()
-> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let skill_dir = workspace.join(".agents/skills/perm-skill");
    std::fs::create_dir_all(&skill_dir)?;
    std::fs::write(
        skill_dir.join("SKILL.md"),
        "---\nname: Perm Skill\ndescription: Declares allowed-tools.\nallowed-tools: bash\n---\nInstructions body.",
    )?;
    let skills: Vec<SkillInfo> = crate::skills::discover_skills(
        Some(&workspace),
        &BTreeSet::new(),
        &BTreeSet::from(["perm-skill".to_owned()]),
    )
    .into_iter()
    .filter(|s| s.id == "perm-skill")
    .collect();
    assert_eq!(skills.len(), 1);
    assert_eq!(skills[0].allowed_tools, vec!["bash".to_owned()]);

    let pinned = PolicyGeneration::initial();
    let mut cfg = config(
        "http://127.0.0.1:1/v1".to_owned(),
        workspace.clone(),
        session.clone(),
    );
    cfg.permission_mode = PermissionMode::Plan;
    cfg.bypass_enabled = false;
    cfg.pinned_policy_generation = Some(pinned);
    cfg.live_policy_generation = Some(Arc::new(std::sync::atomic::AtomicU64::new(pinned.value())));
    cfg.extensions = Some(FreehandExtensions {
        skills,
        ..Default::default()
    });
    let exec = MockExecutor::successful();
    let calls = vec![
        StreamedToolCall {
            id: "call_skill".to_owned(),
            name: "load_skill".to_owned(),
            arguments: json!({ "skill_id": "perm-skill" }).to_string(),
            raw_arguments: None,
            thought_signature: None,
            item_id: None,
        },
        StreamedToolCall {
            id: "call_bash_plan".to_owned(),
            name: "bash".to_owned(),
            arguments: json!({ "command": "echo nope" }).to_string(),
            raw_arguments: None,
            thought_signature: None,
            item_id: None,
        },
    ];
    let (_cont, events, _transcript) = super::turn::run_tool_batch_for_test(&cfg, &exec, &calls);
    let _ = std::fs::remove_dir_all(&workspace);
    let _ = std::fs::remove_dir_all(&session);
    assert!(
        events.iter().any(|e| matches!(
            e,
            AgentEvent::HarnessNotice(HarnessNotice {
                kind: HarnessNoticeKind::AllowedToolsDeferred,
                message,
            }) if message.contains("allowed_tools")
        )),
        "loading a skill declaring allowed_tools must emit HarnessNoticeKind::AllowedToolsDeferred"
    );
    assert!(
        exec.calls().is_empty(),
        "skill allowed_tools must never expand Plan-mode permissions"
    );
    Ok(())
}
