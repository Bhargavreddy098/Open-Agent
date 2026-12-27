use super::*;

#[test]
fn ask_and_accept_edits_mode_defaults() {
    let allow = decision(DecisionOutcome::Allow, PolicySource::ModeDefault);
    let ask = decision(DecisionOutcome::Ask, PolicySource::DefaultAsk);
    let cases = [
        (PermissionMode::Ask, ActionKind::Read, allow),
        (PermissionMode::Ask, ActionKind::Write, ask),
        (PermissionMode::Ask, ActionKind::Execute, ask),
        (PermissionMode::Ask, ActionKind::Network, ask),
        (PermissionMode::AcceptEdits, ActionKind::Read, allow),
        (PermissionMode::AcceptEdits, ActionKind::Write, allow),
        (PermissionMode::AcceptEdits, ActionKind::Execute, ask),
        (PermissionMode::AcceptEdits, ActionKind::Network, ask),
    ];
    for trust in [WorkspaceTrust::trusted(1), WorkspaceTrust::untrusted()] {
        for (mode, kind, expected) in cases {
            assert_mode_default(&trust, mode, kind, expected);
        }
    }
}

#[test]
fn plan_auto_and_bypass_mode_defaults() {
    let allow = decision(DecisionOutcome::Allow, PolicySource::ModeDefault);
    let ask = decision(DecisionOutcome::Ask, PolicySource::DefaultAsk);
    let deny = decision(DecisionOutcome::Deny, PolicySource::ModeDefault);
    let cases = [
        (PermissionMode::Plan, ActionKind::Read, allow),
        (PermissionMode::Plan, ActionKind::Write, deny),
        (PermissionMode::Plan, ActionKind::Execute, deny),
        (PermissionMode::Plan, ActionKind::Network, deny),
        (PermissionMode::Auto, ActionKind::Read, allow),
        (PermissionMode::Auto, ActionKind::Write, allow),
        (PermissionMode::Auto, ActionKind::Execute, allow),
        (PermissionMode::Auto, ActionKind::Network, ask),
        (PermissionMode::Bypass, ActionKind::Read, allow),
        (PermissionMode::Bypass, ActionKind::Write, allow),
        (PermissionMode::Bypass, ActionKind::Execute, allow),
        (PermissionMode::Bypass, ActionKind::Network, allow),
    ];
    for trust in [WorkspaceTrust::trusted(1), WorkspaceTrust::untrusted()] {
        for (mode, kind, expected) in cases {
            assert_mode_default(&trust, mode, kind, expected);
        }
    }
}

#[test]
fn untrusted_without_sandbox_denies_before_mode_defaults() {
    for mode in [
        PermissionMode::Ask,
        PermissionMode::AcceptEdits,
        PermissionMode::Plan,
        PermissionMode::Auto,
        PermissionMode::Bypass,
    ] {
        let req = request(WorkspaceTrust::untrusted(), mode, no_sandbox());
        let action = bash("cargo test");
        assert_eq!(
            resolve_tool_permission(&req, &action),
            decision(DecisionOutcome::Deny, PolicySource::HardDeny),
            "untrusted without sandbox must deny before mode defaults: {mode:?}"
        );
    }
}

#[test]
fn persistent_allow_and_grant_precede_mode_defaults() {
    let action = bash("cargo test");
    let allow_req = PolicyRequest {
        user_settings: UserPolicySettings {
            allow_rules: vec!["bash".to_owned()],
            ..UserPolicySettings::default()
        },
        ..request(
            WorkspaceTrust::trusted(1),
            PermissionMode::Plan,
            sandboxed(),
        )
    };
    assert_eq!(
        resolve_tool_permission(&allow_req, &action),
        decision(DecisionOutcome::Allow, PolicySource::PersistentAllow),
        "precedence 5 (persistent allow) outranks precedence 6 (mode default)"
    );
    let grant_req = PolicyRequest {
        session_grants: vec![run_grant("bash", "run-1")],
        ..request(
            WorkspaceTrust::trusted(1),
            PermissionMode::Plan,
            sandboxed(),
        )
    };
    let with_ids = with_run(action, "run-1", "call-1");
    assert_eq!(
        resolve_tool_permission(&grant_req, &with_ids),
        decision(DecisionOutcome::Allow, PolicySource::SessionGrant)
    );
}
