use super::{JsonExt, temp_root};
use crate::policy::*;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

#[test]
fn workspace_root_accepts_valid_absolute_paths() -> Result<(), String> {
    let temp = std::env::temp_dir();
    let root = WorkspaceRoot::new(&temp)?;
    assert_eq!(root.as_path(), temp.as_path());
    assert_ne!(root.as_str(), "");
    assert_eq!(root.to_string(), root.as_str());
    let child = WorkspaceRoot::new(temp.join("workspace").join("src"))?;
    assert!(child.as_path().starts_with(temp.as_path()));
    let dotted = WorkspaceRoot::new(temp.join("workspace").join(".").join("src"))?;
    assert_eq!(dotted, child);
    Ok(())
}

#[test]
fn workspace_root_rejects_invalid_paths() {
    assert!(WorkspaceRoot::new("").is_err());
    assert!(WorkspaceRoot::new("relative/workspace").is_err());
    assert!(WorkspaceRoot::new("./workspace").is_err());
    let temp = std::env::temp_dir();
    assert!(WorkspaceRoot::new(temp.join("..")).is_err());
    assert!(WorkspaceRoot::new(temp.join("a").join("..").join("b")).is_err());
    let fs_root: PathBuf = temp
        .ancestors()
        .last()
        .map(Path::to_path_buf)
        .unwrap_or_default();
    assert!(fs_root.is_absolute());
    assert!(WorkspaceRoot::new(fs_root).is_err());
}

#[test]
fn workspace_root_serde_validates_on_deserialize() -> Result<(), String> {
    let root = temp_root()?;
    let encoded = serde_json::to_string(&root).json_err()?;
    let decoded: WorkspaceRoot = serde_json::from_str(&encoded).json_err()?;
    assert_eq!(decoded, root);
    assert!(serde_json::from_str::<WorkspaceRoot>("\"relative/path\"").is_err());
    assert!(serde_json::from_str::<WorkspaceRoot>("\"\"").is_err());
    Ok(())
}

#[test]
fn workspace_trust_round_trips() -> Result<(), String> {
    assert_eq!(WorkspaceTrust::default(), WorkspaceTrust::untrusted());
    assert!(!WorkspaceTrust::untrusted().is_trusted());
    assert_eq!(WorkspaceTrust::untrusted().level(), TrustLevel::Untrusted);
    assert_eq!(TrustLevel::default(), TrustLevel::Untrusted);

    let trusted = WorkspaceTrust::trusted_with_note(1_700_000_000_000, "reviewed repo");
    assert!(trusted.is_trusted());
    assert_eq!(trusted.level(), TrustLevel::Trusted);
    let encoded = serde_json::to_string(&trusted).json_err()?;
    let decoded: WorkspaceTrust = serde_json::from_str(&encoded).json_err()?;
    assert_eq!(decoded, trusted);

    let untrusted_encoded = serde_json::to_string(&WorkspaceTrust::untrusted()).json_err()?;
    let untrusted_decoded: WorkspaceTrust = serde_json::from_str(&untrusted_encoded).json_err()?;
    assert_eq!(untrusted_decoded, WorkspaceTrust::untrusted());

    assert_eq!(TrustLevel::Trusted.label(), "trusted");
    assert_eq!(TrustLevel::Untrusted.label(), "untrusted");
    Ok(())
}

#[test]
fn capability_set_reports_mandatory_sandbox() -> Result<(), String> {
    let unavailable = CapabilitySet::unavailable();
    assert!(!unavailable.mandatory_sandbox_available());
    assert!(!unavailable.supports(SandboxCapability::ProcessIsolation));
    assert_eq!(unavailable.backend, SandboxBackendKind::Unsupported);

    let host = CapabilitySet::host_process();
    assert!(!host.mandatory_sandbox_available());
    assert_eq!(host.backend, SandboxBackendKind::HostProcess);

    let sandboxed = CapabilitySet::os_sandbox([
        SandboxCapability::FsReadConfinement,
        SandboxCapability::FsWriteConfinement,
        SandboxCapability::ProcessIsolation,
        SandboxCapability::NetworkControl,
        SandboxCapability::EnvControl,
    ]);
    assert!(sandboxed.mandatory_sandbox_available());
    assert!(sandboxed.supports(SandboxCapability::NetworkControl));
    assert!(sandboxed.supports(SandboxCapability::FsReadConfinement));

    let encoded = serde_json::to_string(&sandboxed).json_err()?;
    let decoded: CapabilitySet = serde_json::from_str(&encoded).json_err()?;
    assert_eq!(decoded, sandboxed);
    Ok(())
}

#[test]
fn network_policy_defaults_to_deny_and_matches_domains() -> Result<(), String> {
    let deny = NetworkPolicy::default();
    assert_eq!(deny, NetworkPolicy::Deny);
    assert!(deny.is_denied());
    assert!(!deny.permits_host("example.com"));

    let allow_all = NetworkPolicy::AllowAll;
    assert!(!allow_all.is_denied());
    assert!(allow_all.permits_host("anything.example"));

    let scoped = NetworkPolicy::AllowDomains(BTreeSet::from([
        "crates.io".to_owned(),
        "static.crates.io".to_owned(),
    ]));
    assert!(!scoped.is_denied());
    assert!(scoped.permits_host("crates.io"));
    assert!(scoped.permits_host("CRATES.IO"));
    assert!(!scoped.permits_host("evil.example"));
    assert!(!NetworkPolicy::AllowDomains(BTreeSet::new()).permits_host("crates.io"));

    for policy in [&deny, &allow_all, &scoped] {
        let encoded = serde_json::to_string(policy).json_err()?;
        let decoded: NetworkPolicy = serde_json::from_str(&encoded).json_err()?;
        assert_eq!(&decoded, policy);
    }
    Ok(())
}

#[test]
fn env_policy_allows_only_named_variables() -> Result<(), String> {
    let empty = EnvPolicy::default();
    assert!(empty.is_empty());
    assert!(!empty.allows("PATH"));

    let policy = EnvPolicy::new(["PATH", "CARGO_HOME"]);
    assert!(!policy.is_empty());
    assert!(policy.allows("PATH"));
    assert!(policy.allows("CARGO_HOME"));
    assert!(!policy.allows("OPENAI_API_KEY"));
    assert_eq!(policy.names().len(), 2);

    let case_variant = policy.allows("path");
    assert_eq!(case_variant, cfg!(windows));

    let encoded = serde_json::to_string(&policy).json_err()?;
    let decoded: EnvPolicy = serde_json::from_str(&encoded).json_err()?;
    assert_eq!(decoded, policy);
    Ok(())
}

#[test]
fn policy_generation_is_monotonic_and_displays() -> Result<(), String> {
    let initial = PolicyGeneration::initial();
    assert_eq!(initial, PolicyGeneration::INITIAL);
    assert_eq!(initial.value(), 1);
    assert_eq!(initial.to_string(), "1");
    let next = initial.next();
    assert_eq!(next.value(), 2);
    assert!(next > initial);
    assert_eq!(PolicyGeneration::new(u64::MAX).next().value(), u64::MAX);
    let encoded = serde_json::to_string(&next).json_err()?;
    assert_eq!(encoded, "2");
    let decoded: PolicyGeneration = serde_json::from_str(&encoded).json_err()?;
    assert_eq!(decoded, next);
    Ok(())
}

#[test]
fn effective_policy_round_trips_and_compares_content() -> Result<(), String> {
    assert_eq!(HostExecution::default(), HostExecution::Forbidden);
    assert_eq!(SandboxRequirement::default(), SandboxRequirement::Required);
    assert!(!HostExecution::Forbidden.is_allowed());
    assert!(HostExecution::Allowed.is_allowed());
    assert!(SandboxRequirement::Required.is_required());
    assert!(!SandboxRequirement::NotRequired.is_required());

    let root = temp_root()?;
    let policy = EffectivePolicy {
        generation: PolicyGeneration::initial(),
        fs_read_roots: vec![root.clone()],
        fs_write_roots: vec![root.clone()],
        network: NetworkPolicy::Deny,
        env: EnvPolicy::new(["PATH"]),
        host_execution: HostExecution::Forbidden,
        sandbox_required: SandboxRequirement::Required,
    };
    let encoded = serde_json::to_string(&policy).json_err()?;
    let decoded: EffectivePolicy = serde_json::from_str(&encoded).json_err()?;
    assert_eq!(decoded, policy);

    let bumped = policy
        .clone()
        .with_generation(PolicyGeneration::initial().next());
    assert_eq!(bumped.generation.value(), 2);
    assert!(bumped.has_same_content(&policy));

    let mut changed = policy.clone();
    changed.network = NetworkPolicy::AllowAll;
    assert!(!changed.has_same_content(&policy));

    let mut changed_root = policy.clone();
    changed_root.fs_write_roots.clear();
    assert!(!changed_root.has_same_content(&policy));
    Ok(())
}
