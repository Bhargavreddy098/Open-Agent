use super::*;
use crate::policy::resolver::resolve_policy_with_appcontainer_gate;

#[test]
fn precedence_order_matches_the_plan() {
    assert_eq!(Precedence::ORDER.len(), 7);
    let mut previous_rank = 0;
    for level in Precedence::ORDER {
        assert!(level.rank() > previous_rank, "rank must ascend");
        previous_rank = level.rank();
        assert_ne!(level.label(), "");
    }
    let sources = [
        PolicySource::HardDeny,
        PolicySource::ExplicitDeny,
        PolicySource::TrustCeiling,
        PolicySource::SessionGrant,
        PolicySource::PersistentAllow,
        PolicySource::ModeDefault,
        PolicySource::DefaultAsk,
    ];
    for (index, source) in sources.iter().enumerate() {
        let expected_rank = u8::try_from(index + 1).unwrap_or(0);
        assert_eq!(source.precedence(), Precedence::ORDER[index]);
        assert_eq!(source.precedence().rank(), expected_rank);
    }
    assert!(Precedence::HardDeny < Precedence::ExplicitDeny);
    assert!(Precedence::ExplicitDeny < Precedence::TrustCeiling);
    assert!(Precedence::TrustCeiling < Precedence::SessionGrant);
    assert!(Precedence::SessionGrant < Precedence::PersistentAllow);
    assert!(Precedence::PersistentAllow < Precedence::ModeDefault);
    assert!(Precedence::ModeDefault < Precedence::DefaultAsk);
}

#[test]
fn resolve_policy_maps_trust_and_capabilities() -> Result<(), String> {
    let root = WorkspaceRoot::new(std::env::temp_dir().join("openagent-policy-ws"))?;
    let cases = [
        (
            WorkspaceTrust::trusted(1),
            sandboxed(),
            HostExecution::Allowed,
            SandboxRequirement::NotRequired,
        ),
        (
            WorkspaceTrust::trusted(1),
            no_sandbox(),
            HostExecution::Allowed,
            SandboxRequirement::NotRequired,
        ),
        (
            WorkspaceTrust::untrusted(),
            sandboxed(),
            HostExecution::Forbidden,
            SandboxRequirement::Required,
        ),
        (
            WorkspaceTrust::untrusted(),
            no_sandbox(),
            HostExecution::Forbidden,
            SandboxRequirement::Required,
        ),
    ];
    for (trust, sandbox, expected_host, expected_sandbox) in cases {
        let mut req = request(trust, PermissionMode::Ask, sandbox);
        req.workspace_root = Some(root.clone());
        req.user_settings.network =
            NetworkPolicy::AllowDomains(std::collections::BTreeSet::from(["crates.io".to_owned()]));
        req.user_settings.env_allowlist = EnvPolicy::new(["PATH"]);
        let policy = resolve_policy(&req);
        assert_eq!(policy.generation, PolicyGeneration::initial());
        assert_eq!(policy.fs_read_roots, vec![root.clone()]);
        assert_eq!(policy.fs_write_roots, vec![root.clone()]);
        assert_eq!(
            policy.network,
            NetworkPolicy::AllowDomains(std::collections::BTreeSet::from(["crates.io".to_owned()]))
        );
        assert!(policy.env.allows("PATH"));
        assert!(!policy.env.allows("OPENAI_API_KEY"));
        assert_eq!(policy.host_execution, expected_host);
        assert_eq!(policy.sandbox_required, expected_sandbox);
    }

    let empty = resolve_policy(&request(
        WorkspaceTrust::trusted(1),
        PermissionMode::Ask,
        sandboxed(),
    ));
    assert_eq!(empty.fs_read_roots, Vec::new());
    assert_eq!(empty.fs_write_roots, Vec::new());
    assert!(empty.network.is_denied());
    assert!(empty.env.is_empty());
    // When the trusted AppContainer gate is explicitly enabled, trusted + sandboxed requires it.
    let gated = resolve_policy_with_appcontainer_gate(
        &request(WorkspaceTrust::trusted(1), PermissionMode::Ask, sandboxed()),
        true,
    );
    assert_eq!(gated.sandbox_required, SandboxRequirement::Required);
    Ok(())
}

#[test]
fn generation_is_stable_when_effective_policy_is_unchanged() -> Result<(), String> {
    let root = WorkspaceRoot::new(std::env::temp_dir().join("openagent-policy-gen"))?;
    let mut req = request(WorkspaceTrust::trusted(1), PermissionMode::Ask, sandboxed());
    req.workspace_root = Some(root);
    let first = resolve_policy(&req);
    assert_eq!(first.generation, PolicyGeneration::initial());

    req.previous_policy = Some(first.clone());
    req.permission_mode = PermissionMode::Bypass;
    req.now_ms += 5_000;
    req.session_grants.push(run_grant("bash", "run-1"));
    req.user_settings.allow_rules.push("bash:cargo*".to_owned());
    req.user_settings.deny_rules.push("bash:rm*".to_owned());
    let second = resolve_policy(&req);
    assert_eq!(second.generation, first.generation);
    assert_eq!(second, first);

    req.previous_policy = Some(second);
    let third = resolve_policy(&req);
    assert_eq!(third.generation, first.generation);
    Ok(())
}

#[test]
fn generation_bumps_when_effective_policy_changes() -> Result<(), String> {
    let root = WorkspaceRoot::new(std::env::temp_dir().join("openagent-policy-bump"))?;
    let mut req = request(WorkspaceTrust::trusted(1), PermissionMode::Ask, sandboxed());
    req.workspace_root = Some(root);
    let first = resolve_policy(&req);
    assert_eq!(first.generation.value(), 1);

    req.previous_policy = Some(first.clone());
    req.trust = WorkspaceTrust::untrusted();
    let second = resolve_policy(&req);
    assert_eq!(second.generation.value(), 2);
    assert!(!second.has_same_content(&first));

    req.previous_policy = Some(second.clone());
    req.sandbox_capabilities = no_sandbox();
    let unchanged = resolve_policy(&req);
    assert_eq!(
        unchanged.generation.value(),
        2,
        "untrusted workspaces require a sandbox with or without a backend"
    );
    assert!(unchanged.has_same_content(&second));

    req.previous_policy = Some(unchanged);
    req.trust = WorkspaceTrust::trusted(2);
    let third = resolve_policy(&req);
    assert_eq!(third.generation.value(), 3);
    assert_eq!(third.sandbox_required, SandboxRequirement::NotRequired);
    assert_eq!(third.host_execution, HostExecution::Allowed);

    req.previous_policy = Some(third);
    req.user_settings.network = NetworkPolicy::AllowAll;
    let fourth = resolve_policy(&req);
    assert_eq!(fourth.generation.value(), 4);
    assert_eq!(fourth.network, NetworkPolicy::AllowAll);

    req.previous_policy = Some(fourth);
    req.user_settings.env_allowlist = EnvPolicy::new(["PATH"]);
    let fifth = resolve_policy(&req);
    assert_eq!(fifth.generation.value(), 5);

    req.previous_policy = Some(fifth);
    req.workspace_root = None;
    let sixth = resolve_policy(&req);
    assert_eq!(sixth.generation.value(), 6);
    assert_eq!(sixth.fs_read_roots, Vec::new());
    Ok(())
}

#[test]
fn explicit_deny_wins_over_grants_allow_rules_and_bypass() {
    let action = with_run(bash("cargo test"), "run-1", "call-1");
    let cases: Vec<(&str, PolicyRequest, PolicyAction, PolicyDecision)> = vec![
        (
            "explicit deny beats bypass",
            PolicyRequest {
                user_settings: UserPolicySettings {
                    deny_rules: vec!["bash:*".to_owned()],
                    allow_rules: vec!["bash:*".to_owned()],
                    ..UserPolicySettings::default()
                },
                session_grants: vec![run_grant("bash", "run-1")],
                ..request(
                    WorkspaceTrust::trusted(1),
                    PermissionMode::Bypass,
                    sandboxed(),
                )
            },
            action.clone(),
            decision(DecisionOutcome::Deny, PolicySource::ExplicitDeny),
        ),
        (
            "explicit deny beats session grant",
            PolicyRequest {
                user_settings: UserPolicySettings {
                    deny_rules: vec!["bash:cargo*".to_owned()],
                    ..UserPolicySettings::default()
                },
                session_grants: vec![run_grant("bash", "run-1")],
                ..request(WorkspaceTrust::trusted(1), PermissionMode::Ask, sandboxed())
            },
            action.clone(),
            decision(DecisionOutcome::Deny, PolicySource::ExplicitDeny),
        ),
        (
            "explicit deny beats persistent allow",
            PolicyRequest {
                user_settings: UserPolicySettings {
                    deny_rules: vec!["bash".to_owned()],
                    allow_rules: vec!["bash".to_owned()],
                    ..UserPolicySettings::default()
                },
                ..request(WorkspaceTrust::trusted(1), PermissionMode::Ask, sandboxed())
            },
            action.clone(),
            decision(DecisionOutcome::Deny, PolicySource::ExplicitDeny),
        ),
        (
            "explicit deny beats trust ceiling precedence",
            PolicyRequest {
                user_settings: UserPolicySettings {
                    deny_rules: vec!["bash".to_owned()],
                    ..UserPolicySettings::default()
                },
                ..request(
                    WorkspaceTrust::untrusted(),
                    PermissionMode::Ask,
                    sandboxed(),
                )
            },
            PolicyAction {
                sandbox: SandboxDemand::HostOnly,
                ..action.clone()
            },
            decision(DecisionOutcome::Deny, PolicySource::ExplicitDeny),
        ),
        (
            "non-matching deny rule falls through to ask",
            PolicyRequest {
                user_settings: UserPolicySettings {
                    deny_rules: vec!["bash:rm*".to_owned()],
                    ..UserPolicySettings::default()
                },
                ..request(WorkspaceTrust::trusted(1), PermissionMode::Ask, sandboxed())
            },
            action,
            decision(DecisionOutcome::Ask, PolicySource::DefaultAsk),
        ),
    ];
    for (name, req, act, expected) in cases {
        assert_eq!(resolve_tool_permission(&req, &act), expected, "{name}");
    }
}
