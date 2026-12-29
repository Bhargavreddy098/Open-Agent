use super::*;

#[test]
fn trust_ceiling_wins_over_bypass_grants_and_allow_rules() {
    let action = with_run(bash("cargo test"), "run-1", "call-1");
    let host_only = PolicyAction {
        sandbox: SandboxDemand::HostOnly,
        ..action.clone()
    };
    let cases: Vec<(&str, PolicyRequest, PolicyAction, PolicyDecision)> = vec![
        (
            "bypass cannot exceed trust ceiling",
            request(
                WorkspaceTrust::untrusted(),
                PermissionMode::Bypass,
                sandboxed(),
            ),
            host_only.clone(),
            decision(DecisionOutcome::Deny, PolicySource::TrustCeiling),
        ),
        (
            "session grant cannot exceed trust ceiling",
            PolicyRequest {
                session_grants: vec![run_grant("bash", "run-1")],
                ..request(
                    WorkspaceTrust::untrusted(),
                    PermissionMode::Ask,
                    sandboxed(),
                )
            },
            host_only.clone(),
            decision(DecisionOutcome::Deny, PolicySource::TrustCeiling),
        ),
        (
            "persistent allow cannot exceed trust ceiling",
            PolicyRequest {
                user_settings: UserPolicySettings {
                    allow_rules: vec!["bash".to_owned()],
                    ..UserPolicySettings::default()
                },
                ..request(
                    WorkspaceTrust::untrusted(),
                    PermissionMode::Ask,
                    sandboxed(),
                )
            },
            host_only.clone(),
            decision(DecisionOutcome::Deny, PolicySource::TrustCeiling),
        ),
        (
            "trust ceiling beats default ask",
            request(
                WorkspaceTrust::untrusted(),
                PermissionMode::Ask,
                sandboxed(),
            ),
            host_only.clone(),
            decision(DecisionOutcome::Deny, PolicySource::TrustCeiling),
        ),
        (
            "trusted workspace allows host-only action under bypass",
            request(
                WorkspaceTrust::trusted(1),
                PermissionMode::Bypass,
                sandboxed(),
            ),
            host_only.clone(),
            decision(DecisionOutcome::Allow, PolicySource::ModeDefault),
        ),
        (
            "untrusted workspace still denies host-only under plan",
            request(
                WorkspaceTrust::untrusted(),
                PermissionMode::Plan,
                sandboxed(),
            ),
            host_only,
            decision(DecisionOutcome::Deny, PolicySource::TrustCeiling),
        ),
        (
            "untrusted workspace allows sandboxed action under bypass",
            request(
                WorkspaceTrust::untrusted(),
                PermissionMode::Bypass,
                sandboxed(),
            ),
            action,
            decision(DecisionOutcome::Allow, PolicySource::ModeDefault),
        ),
    ];
    for (name, req, act, expected) in cases {
        assert_eq!(resolve_tool_permission(&req, &act), expected, "{name}");
    }
}

#[test]
fn grants_win_over_allow_rules_and_mode_defaults_when_active() {
    let action = with_run(bash("cargo test"), "run-1", "call-1");
    let cases: Vec<(&str, PolicyRequest, PolicyAction, PolicyDecision)> = vec![
        (
            "active run grant allows in ask mode",
            PolicyRequest {
                session_grants: vec![run_grant("bash", "run-1")],
                ..request(WorkspaceTrust::trusted(1), PermissionMode::Ask, sandboxed())
            },
            action.clone(),
            decision(DecisionOutcome::Allow, PolicySource::SessionGrant),
        ),
        (
            "grant beats persistent allow",
            PolicyRequest {
                session_grants: vec![run_grant("bash", "run-1")],
                user_settings: UserPolicySettings {
                    allow_rules: vec!["bash".to_owned()],
                    ..UserPolicySettings::default()
                },
                ..request(WorkspaceTrust::trusted(1), PermissionMode::Ask, sandboxed())
            },
            action.clone(),
            decision(DecisionOutcome::Allow, PolicySource::SessionGrant),
        ),
        (
            "tool call grant matches scoped call",
            PolicyRequest {
                // Phase 4 HPC-1: bash session grants match literally without `*`-stripping;
                // persistent prefix rules (`bash:cargo*`) remain tested directly below.
                session_grants: vec![tool_call_grant("bash:cargo test", "run-1", "call-1")],
                ..request(WorkspaceTrust::trusted(1), PermissionMode::Ask, sandboxed())
            },
            action.clone(),
            decision(DecisionOutcome::Allow, PolicySource::SessionGrant),
        ),
        (
            "persistent allow wins when no grant matches",
            PolicyRequest {
                session_grants: vec![run_grant("bash", "other-run")],
                user_settings: UserPolicySettings {
                    allow_rules: vec!["bash:cargo*".to_owned()],
                    ..UserPolicySettings::default()
                },
                ..request(WorkspaceTrust::trusted(1), PermissionMode::Ask, sandboxed())
            },
            action.clone(),
            decision(DecisionOutcome::Allow, PolicySource::PersistentAllow),
        ),
        (
            "grant and allow together still lose to deny",
            PolicyRequest {
                session_grants: vec![run_grant("bash", "run-1")],
                user_settings: UserPolicySettings {
                    allow_rules: vec!["bash".to_owned()],
                    deny_rules: vec!["bash".to_owned()],
                    ..UserPolicySettings::default()
                },
                ..request(
                    WorkspaceTrust::trusted(1),
                    PermissionMode::Bypass,
                    sandboxed(),
                )
            },
            action,
            decision(DecisionOutcome::Deny, PolicySource::ExplicitDeny),
        ),
    ];
    for (name, req, act, expected) in cases {
        assert_eq!(resolve_tool_permission(&req, &act), expected, "{name}");
    }
}

#[test]
fn session_grants_expire_and_are_scoped() {
    let action = with_run(bash("cargo test"), "run-1", "call-1");
    let make_grant = |scope: GrantScope, issued: u64, expires: Option<u64>| SessionGrant {
        rule: "bash".to_owned(),
        scope,
        issued_at_ms: issued,
        expires_at_ms: expires,
    };
    let run_scope = GrantScope::Run {
        run_id: "run-1".to_owned(),
    };
    let bare_action = bash("cargo test");
    let cases: Vec<(&str, SessionGrant, &PolicyAction, PolicyDecision)> = vec![
        (
            "active grant without expiry",
            make_grant(run_scope.clone(), NOW_MS - 1, None),
            &action,
            decision(DecisionOutcome::Allow, PolicySource::SessionGrant),
        ),
        (
            "grant is active one millisecond before expiry",
            make_grant(run_scope.clone(), NOW_MS - 1, Some(NOW_MS + 1)),
            &action,
            decision(DecisionOutcome::Allow, PolicySource::SessionGrant),
        ),
        (
            "grant is expired at exact expiry time",
            make_grant(run_scope.clone(), NOW_MS - 1, Some(NOW_MS)),
            &action,
            decision(DecisionOutcome::Ask, PolicySource::DefaultAsk),
        ),
        (
            "grant is expired after expiry time",
            make_grant(run_scope.clone(), NOW_MS - 5, Some(NOW_MS - 1)),
            &action,
            decision(DecisionOutcome::Ask, PolicySource::DefaultAsk),
        ),
        (
            "grant issued in the future is ignored",
            make_grant(run_scope.clone(), NOW_MS + 1, None),
            &action,
            decision(DecisionOutcome::Ask, PolicySource::DefaultAsk),
        ),
        (
            "grant for another run is ignored",
            make_grant(
                GrantScope::Run {
                    run_id: "run-2".to_owned(),
                },
                NOW_MS - 1,
                None,
            ),
            &action,
            decision(DecisionOutcome::Ask, PolicySource::DefaultAsk),
        ),
        (
            "tool call grant ignores another tool call",
            make_grant(
                GrantScope::ToolCall {
                    run_id: "run-1".to_owned(),
                    tool_call_id: "call-2".to_owned(),
                },
                NOW_MS - 1,
                None,
            ),
            &action,
            decision(DecisionOutcome::Ask, PolicySource::DefaultAsk),
        ),
        (
            "tool call grant does not match missing identifiers",
            make_grant(
                GrantScope::ToolCall {
                    run_id: "run-1".to_owned(),
                    tool_call_id: "call-1".to_owned(),
                },
                NOW_MS - 1,
                None,
            ),
            &bare_action,
            decision(DecisionOutcome::Ask, PolicySource::DefaultAsk),
        ),
    ];
    for (name, grant, act, expected) in cases {
        let req = PolicyRequest {
            session_grants: vec![grant],
            ..request(WorkspaceTrust::trusted(1), PermissionMode::Ask, sandboxed())
        };
        assert_eq!(resolve_tool_permission(&req, act), expected, "{name}");
    }
}

#[test]
fn expired_grant_is_inactive_and_falls_through() {
    let action = with_run(bash("cargo test"), "run-1", "call-1");
    let expired = SessionGrant {
        rule: "bash".to_owned(),
        scope: GrantScope::Run {
            run_id: "run-1".to_owned(),
        },
        issued_at_ms: NOW_MS - 5,
        expires_at_ms: Some(NOW_MS),
    };
    assert!(!expired.is_active(NOW_MS));
    let req = PolicyRequest {
        session_grants: vec![expired],
        user_settings: UserPolicySettings {
            allow_rules: vec!["bash".to_owned()],
            ..UserPolicySettings::default()
        },
        ..request(WorkspaceTrust::trusted(1), PermissionMode::Ask, sandboxed())
    };
    assert_eq!(
        resolve_tool_permission(&req, &action),
        decision(DecisionOutcome::Allow, PolicySource::PersistentAllow),
        "expired grant must fall through to the persistent allow rule"
    );
}

#[test]
fn rule_matching_grammar_and_legacy_alias() {
    let action = bash("cargo test");
    let cases = [
        ("bash", true),
        ("*", false),
        ("bash:cargo test", true),
        ("bash:cargo*", true),
        ("bash:cargo", false),
        ("bash:rm*", false),
        ("run_command", true),
        ("run_command:cargo*", true),
        ("  bash  ", true),
        ("", false),
        ("other", false),
        ("other:cargo*", false),
    ];
    for (rule, expected) in cases {
        let req = PolicyRequest {
            user_settings: UserPolicySettings {
                allow_rules: vec![rule.to_owned()],
                ..UserPolicySettings::default()
            },
            ..request(WorkspaceTrust::trusted(1), PermissionMode::Ask, sandboxed())
        };
        let result = resolve_tool_permission(&req, &action);
        assert_eq!(result.is_allow(), expected, "rule {rule:?}");
        if expected {
            assert_eq!(result.source, PolicySource::PersistentAllow);
        }
    }
    let mcp_action = PolicyAction::new(
        "mcp__github:search",
        "issues",
        ActionKind::Read,
        SandboxDemand::HostOrSandbox,
    );
    let req = PolicyRequest {
        user_settings: UserPolicySettings {
            deny_rules: vec!["mcp__github:search".to_owned()],
            ..UserPolicySettings::default()
        },
        ..request(WorkspaceTrust::trusted(1), PermissionMode::Ask, sandboxed())
    };
    assert_eq!(
        resolve_tool_permission(&req, &mcp_action),
        decision(DecisionOutcome::Deny, PolicySource::ExplicitDeny)
    );
}

#[test]
fn mcp_server_deny_default_still_blocks_with_scoped_wildcard() {
    let mcp_action = PolicyAction::new(
        "mcp__github",
        "create_issue",
        ActionKind::Network,
        SandboxDemand::HostOrSandbox,
    );
    let deny_req = PolicyRequest {
        user_settings: UserPolicySettings {
            deny_rules: vec!["mcp__github:*".to_owned()],
            allow_rules: vec!["*".to_owned(), "bash:*".to_owned()],
            ..UserPolicySettings::default()
        },
        ..request(
            WorkspaceTrust::trusted(1),
            PermissionMode::Bypass,
            sandboxed(),
        )
    };
    assert_eq!(
        resolve_tool_permission(&deny_req, &mcp_action),
        decision(DecisionOutcome::Deny, PolicySource::ExplicitDeny),
        "scoped mcp__<id>:* deny default must still block"
    );

    // Bare `*` and `bash:*` allow rules must NEVER grant execution.
    let bash_action = bash("rm -rf /");
    for bad_rule in ["*", "bash:*", "run_command:*"] {
        let req = PolicyRequest {
            user_settings: UserPolicySettings {
                allow_rules: vec![bad_rule.to_owned()],
                ..UserPolicySettings::default()
            },
            ..request(WorkspaceTrust::trusted(1), PermissionMode::Ask, sandboxed())
        };
        assert_eq!(
            resolve_tool_permission(&req, &bash_action),
            decision(DecisionOutcome::Ask, PolicySource::DefaultAsk),
            "broad wildcard allow rule {bad_rule:?} must be rejected"
        );
    }
}

#[test]
fn bash_ls_and_dir_word_boundary_no_false_allow() {
    use crate::tools::is_safe_auto_bash_command;

    assert!(is_safe_auto_bash_command("ls"));
    assert!(is_safe_auto_bash_command("ls -la"));
    assert!(is_safe_auto_bash_command("dir"));
    assert!(is_safe_auto_bash_command("dir /b"));
    assert!(is_safe_auto_bash_command("git status"));
    assert!(!is_safe_auto_bash_command("lsof -i"));
    assert!(!is_safe_auto_bash_command("lsblk"));
    assert!(!is_safe_auto_bash_command("dirname /tmp/a"));
    assert!(!is_safe_auto_bash_command("dircolors -b"));
    assert!(!is_safe_auto_bash_command("git statusbar"));
}
