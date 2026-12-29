use super::*;
use crate::policy::resolver::TRUSTED_APPCONTAINER_ENABLED;

#[test]
fn unavailable_mandatory_sandbox_sets_effective_policy_and_decision() {
    let cases = [
        (
            "trusted host workspace asks instead of denying host-or-sandbox work",
            WorkspaceTrust::trusted(1),
            PermissionMode::Ask,
            no_sandbox(),
            SandboxDemand::HostOrSandbox,
            decision(DecisionOutcome::Ask, PolicySource::DefaultAsk),
        ),
        (
            "untrusted workspace cannot host-execute without sandbox",
            WorkspaceTrust::untrusted(),
            PermissionMode::Ask,
            no_sandbox(),
            SandboxDemand::HostOrSandbox,
            decision(DecisionOutcome::Deny, PolicySource::HardDeny),
        ),
        (
            "untrusted bypass cannot host-execute without sandbox",
            WorkspaceTrust::untrusted(),
            PermissionMode::Bypass,
            no_sandbox(),
            SandboxDemand::HostOrSandbox,
            decision(DecisionOutcome::Deny, PolicySource::HardDeny),
        ),
        (
            "trusted workspace denies sandbox-only work without sandbox",
            WorkspaceTrust::trusted(1),
            PermissionMode::Bypass,
            no_sandbox(),
            SandboxDemand::SandboxOnly,
            decision(DecisionOutcome::Deny, PolicySource::HardDeny),
        ),
        (
            "untrusted workspace denies host-only work as a trust-ceiling violation",
            WorkspaceTrust::untrusted(),
            PermissionMode::Bypass,
            no_sandbox(),
            SandboxDemand::HostOnly,
            decision(DecisionOutcome::Deny, PolicySource::TrustCeiling),
        ),
        (
            "trusted workspace allows host-only work without sandbox",
            WorkspaceTrust::trusted(1),
            PermissionMode::Bypass,
            no_sandbox(),
            SandboxDemand::HostOnly,
            decision(DecisionOutcome::Allow, PolicySource::ModeDefault),
        ),
        (
            "trusted workspace asks for sandbox-only work with sandbox",
            WorkspaceTrust::trusted(1),
            PermissionMode::Ask,
            sandboxed(),
            SandboxDemand::SandboxOnly,
            decision(DecisionOutcome::Ask, PolicySource::DefaultAsk),
        ),
    ];
    for (name, trust, mode, capabilities, demand, expected) in cases {
        let req = request(trust, mode, capabilities);
        let action = PolicyAction {
            sandbox: demand,
            ..bash("cargo test")
        };
        let resolved = resolve(&req, &action);
        assert_eq!(resolved.decision, expected, "{name}");
        let sandbox_available = req.sandbox_capabilities.mandatory_sandbox_available();
        let expected_requirement =
            if req.trust.is_trusted() && !(TRUSTED_APPCONTAINER_ENABLED && sandbox_available) {
                SandboxRequirement::NotRequired
            } else {
                SandboxRequirement::Required
            };
        assert_eq!(
            resolved.effective.sandbox_required, expected_requirement,
            "{name}"
        );
        let expected_host = if req.trust.is_trusted() {
            HostExecution::Allowed
        } else {
            HostExecution::Forbidden
        };
        assert_eq!(resolved.effective.host_execution, expected_host, "{name}");
    }
}

#[test]
fn unavailable_mandatory_sandbox_hard_deny_precedes_explicit_deny() {
    let req = PolicyRequest {
        user_settings: UserPolicySettings {
            deny_rules: vec!["bash".to_owned()],
            ..UserPolicySettings::default()
        },
        ..request(
            WorkspaceTrust::untrusted(),
            PermissionMode::Bypass,
            no_sandbox(),
        )
    };
    let action = bash("cargo test");
    assert_eq!(
        resolve_tool_permission(&req, &action),
        decision(DecisionOutcome::Deny, PolicySource::HardDeny)
    );
}

#[test]
fn protected_paths_are_hard_denied_regardless_of_rules_grants_or_bypass() -> Result<(), String> {
    let temp = std::env::temp_dir();
    let protected_root = WorkspaceRoot::new(temp.join("openagent-protected-vault"))?;
    let protected_child = WorkspaceRoot::new(
        temp.join("openagent-protected-vault")
            .join("keys")
            .join("vault.json"),
    )?;
    let sibling = WorkspaceRoot::new(temp.join("openagent-protected-vault-other"))?;
    let workspace_file =
        WorkspaceRoot::new(temp.join("openagent-workspace").join("src").join("main.rs"))?;
    let case_variant = WorkspaceRoot::new(protected_child.as_str().to_uppercase())?;

    let modes = [
        PermissionMode::Ask,
        PermissionMode::AcceptEdits,
        PermissionMode::Plan,
        PermissionMode::Auto,
        PermissionMode::Bypass,
    ];
    for mode in modes {
        let req = PolicyRequest {
            user_settings: UserPolicySettings {
                allow_rules: vec!["*".to_owned()],
                ..UserPolicySettings::default()
            },
            session_grants: vec![run_grant("bash", "run-1")],
            protected_roots: vec![protected_root.clone()],
            ..request(WorkspaceTrust::trusted(1), mode, sandboxed())
        };
        let base = with_run(bash("cargo test"), "run-1", "call-1");
        for path in [
            protected_root.clone(),
            protected_child.clone(),
            case_variant.clone(),
        ] {
            let action = PolicyAction {
                paths: vec![path],
                ..base.clone()
            };
            assert_eq!(
                resolve_tool_permission(&req, &action),
                decision(DecisionOutcome::Deny, PolicySource::HardDeny),
                "mode={mode:?} must hard deny protected path"
            );
        }
        for path in [sibling.clone(), workspace_file.clone()] {
            let action = PolicyAction {
                paths: vec![path],
                ..base.clone()
            };
            assert!(
                !resolve_tool_permission(&req, &action).is_deny(),
                "mode={mode:?} must not deny non-protected sibling or workspace path"
            );
        }
        let no_paths = resolve_tool_permission(&req, &base);
        assert!(!no_paths.is_deny());
    }

    let untrusted_req = PolicyRequest {
        protected_roots: vec![protected_root],
        ..request(
            WorkspaceTrust::untrusted(),
            PermissionMode::Bypass,
            no_sandbox(),
        )
    };
    let action = PolicyAction {
        paths: vec![protected_child],
        ..bash("cargo test")
    };
    assert_eq!(
        resolve_tool_permission(&untrusted_req, &action),
        decision(DecisionOutcome::Deny, PolicySource::HardDeny)
    );
    Ok(())
}

#[test]
fn baseline_host_env_allowlist_allows_ordinary_shell_variables() {
    let policy = baseline_host_env_allowlist();
    assert!(!policy.is_empty());
    let expected = [
        "PATH",
        "PATHEXT",
        "HOME",
        "USERPROFILE",
        "HOMEDRIVE",
        "HOMEPATH",
        "USER",
        "LOGNAME",
        "SHELL",
        "LANG",
        "LC_ALL",
        "TERM",
        "TMPDIR",
        "TEMP",
        "TMP",
        "SYSTEMROOT",
        "COMSPEC",
        "WINDIR",
        "APPDATA",
        "LOCALAPPDATA",
        "PROGRAMDATA",
        "PROGRAMFILES",
        "OS",
    ];
    for name in expected {
        assert!(policy.allows(name), "baseline must allow {name}");
    }
    assert_eq!(policy.names().len(), expected.len());
    assert!(policy.allows("PATH"));
}

#[test]
fn baseline_host_env_allowlist_matches_case_insensitively_on_windows() {
    let policy = baseline_host_env_allowlist();
    assert_eq!(
        policy.allows("Path"),
        cfg!(windows),
        "EnvPolicy::allows is ASCII case-insensitive on Windows and exact elsewhere"
    );
    assert_eq!(
        policy.allows("systemroot"),
        cfg!(windows),
        "EnvPolicy::allows is ASCII case-insensitive on Windows and exact elsewhere"
    );
}

#[test]
fn baseline_host_env_allowlist_rejects_credential_like_variables() {
    let policy = baseline_host_env_allowlist();
    let denied = [
        "OPENAI_API_KEY",
        "OPENROUTER_API_KEY",
        "AWS_SECRET_ACCESS_KEY",
        "OPENAGENT_TEST_CANARY",
        "GITHUB_TOKEN",
        "DEEPSEEK_API_KEY",
    ];
    for name in denied {
        assert!(
            !policy.allows(name),
            "baseline must exclude credential-like variable {name}"
        );
    }
}

#[test]
fn resolve_policy_carries_baseline_host_env_allowlist() {
    let mut req = request(
        WorkspaceTrust::trusted(1),
        PermissionMode::Ask,
        no_sandbox(),
    );
    req.user_settings.env_allowlist = baseline_host_env_allowlist();
    let policy = resolve_policy(&req);
    assert!(policy.env.allows("PATH"));
    assert!(policy.env.allows("HOME"));
    assert!(!policy.env.allows("OPENAI_API_KEY"));
    assert!(!policy.env.allows("OPENAGENT_TEST_CANARY"));
}
