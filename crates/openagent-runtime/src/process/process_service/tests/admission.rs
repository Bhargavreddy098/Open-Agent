use super::super::sandbox::REQUIRED_SANDBOX_CAPABILITIES;
use super::super::{
    ProcessError, ProcessService, SandboxAdmission, admission_from_capability_probe,
};
use super::{baseline_env_names, cleanup, marker_program, policy_for, request, test_dir};
use openagent_protocol::policy::{
    CapabilitySet, EffectivePolicy, EnvPolicy, HostExecution, NetworkPolicy, PolicyGeneration,
    SandboxCapability, SandboxRequirement, WorkspaceRoot,
};
use std::time::Duration;

#[test]
fn unsupported_sandbox_admission_never_spawns() -> Result<(), String> {
    let dir = test_dir("sandbox-unavailable")?;
    let marker = "sandbox-marker.txt";
    let policy = policy_for(
        &dir,
        HostExecution::Allowed,
        SandboxRequirement::Required,
        &baseline_env_names(),
    )?;
    let req = request(marker_program(marker), &dir, Duration::from_secs(5), 4096);
    let service = ProcessService::with_admission(SandboxAdmission::Unsupported {
        reason: "forced unsupported backend for test".to_owned(),
    });
    assert!(!service.admission().is_admitted());
    let result = service.run(&req, &policy, None);
    match result {
        Err(ProcessError::Unavailable { reason }) => {
            assert_ne!(reason, "");
        }
        other => {
            cleanup(&dir);
            return Err(format!("expected Unavailable, got {other:?}"));
        }
    }
    let marker_exists = dir.join(marker).exists();
    cleanup(&dir);
    assert!(!marker_exists, "program must not spawn when unavailable");
    Ok(())
}

#[test]
fn admission_probe_mapping_is_fail_closed() -> Result<(), String> {
    let incomplete_caps = [
        SandboxCapability::FsReadConfinement,
        SandboxCapability::FsWriteConfinement,
        SandboxCapability::ProcessIsolation,
        SandboxCapability::NetworkControl,
    ];
    for probe in [
        CapabilitySet::unavailable(),
        CapabilitySet::host_process(),
        CapabilitySet::os_sandbox(incomplete_caps),
    ] {
        let admission = admission_from_capability_probe(&probe);
        assert!(!admission.is_admitted());
        let reason = admission
            .unsupported_reason()
            .ok_or_else(|| "unsupported admission must carry a reason".to_owned())?;
        assert_ne!(reason, "");
        assert!(admission.to_string().starts_with("unsupported sandbox:"));
    }

    let full_probe = CapabilitySet::os_sandbox(REQUIRED_SANDBOX_CAPABILITIES);
    let full_admission = admission_from_capability_probe(&full_probe);
    if cfg!(target_os = "windows") {
        assert_eq!(full_admission, SandboxAdmission::WindowsAppContainer);
        assert!(full_admission.is_admitted());
        assert!(full_admission.unsupported_reason().is_none());
        assert!(full_admission.to_string().starts_with("admitted sandbox:"));
    } else {
        assert!(!full_admission.is_admitted());
        let reason = full_admission
            .unsupported_reason()
            .ok_or_else(|| "non-Windows admission must stay unsupported".to_owned())?;
        assert_ne!(reason, "");
    }
    Ok(())
}

#[cfg(target_os = "windows")]
#[test]
fn sandboxed_run_executes_in_appcontainer_and_blocks_outside_writes() -> Result<(), String> {
    let base = test_dir("appcontainer-run")?;
    let write_dir = base.join("write");
    let outside_dir = base.join("outside");
    std::fs::create_dir_all(&write_dir).map_err(|error| error.to_string())?;
    std::fs::create_dir_all(&outside_dir).map_err(|error| error.to_string())?;

    let workspace_root = WorkspaceRoot::new(&write_dir)?;
    let policy = EffectivePolicy {
        generation: PolicyGeneration::initial(),
        fs_read_roots: vec![workspace_root.clone()],
        fs_write_roots: vec![workspace_root],
        network: NetworkPolicy::Deny,
        env: EnvPolicy::new(baseline_env_names()),
        host_execution: HostExecution::Forbidden,
        sandbox_required: SandboxRequirement::Required,
    };
    let inside_file = write_dir.join("inside.txt");
    let outside_file = outside_dir.join("escaped.txt");
    let script_file = write_dir.join("probe.cmd");
    let script = format!(
        "@echo off\r\necho ok> \"{}\"\r\necho nope> \"{}\"\r\n",
        inside_file.display(),
        outside_file.display()
    );
    std::fs::write(&script_file, script).map_err(|error| error.to_string())?;
    let req = request(
        (
            "cmd".to_owned(),
            vec!["/C".to_owned(), "probe.cmd".to_owned()],
        ),
        &write_dir,
        Duration::from_secs(10),
        16 * 1024,
    );
    let service = ProcessService::new();
    assert_eq!(service.admission(), &SandboxAdmission::WindowsAppContainer);
    let run_result = service.run(&req, &policy, None);
    let inside_exists = inside_file.exists();
    let outside_exists = outside_file.exists();
    cleanup(&base);

    let outcome = run_result.map_err(|error| error.to_string())?;
    assert!(!outcome.timed_out, "sandboxed run should not time out");
    assert!(!outcome.cancelled, "sandboxed run should not be cancelled");
    assert!(
        inside_exists,
        "write inside granted write_root must succeed; stderr={}",
        outcome.stderr
    );
    assert!(
        !outside_exists,
        "write outside granted write_root must be blocked by AppContainer"
    );
    Ok(())
}

#[test]
fn forbidden_host_execution_returns_denied_without_spawn() -> Result<(), String> {
    let dir = test_dir("host-denied")?;
    let marker = "denied-marker.txt";
    let policy = policy_for(
        &dir,
        HostExecution::Forbidden,
        SandboxRequirement::NotRequired,
        &baseline_env_names(),
    )?;
    let req = request(marker_program(marker), &dir, Duration::from_secs(5), 4096);
    let service = ProcessService::new();
    let result = service.run(&req, &policy, None);
    match result {
        Err(ProcessError::Denied { reason }) => {
            assert_ne!(reason, "");
        }
        other => {
            cleanup(&dir);
            return Err(format!("expected Denied, got {other:?}"));
        }
    }
    let marker_exists = dir.join(marker).exists();
    cleanup(&dir);
    assert!(!marker_exists, "program must not spawn when denied");
    Ok(())
}

#[test]
fn allow_domains_with_required_sandbox_returns_unavailable() -> Result<(), String> {
    let dir = test_dir("allow-domains-unavailable")?;
    let workspace_root = WorkspaceRoot::new(&dir)?;
    let policy = EffectivePolicy {
        generation: PolicyGeneration::initial(),
        fs_read_roots: vec![workspace_root.clone()],
        fs_write_roots: vec![workspace_root],
        network: NetworkPolicy::AllowDomains(std::collections::BTreeSet::from([
            "example.com".to_owned()
        ])),
        env: EnvPolicy::new(baseline_env_names()),
        host_execution: HostExecution::Forbidden,
        sandbox_required: SandboxRequirement::Required,
    };
    let req = request(
        marker_program("allow-domains-marker.txt"),
        &dir,
        Duration::from_secs(5),
        4096,
    );
    let service = ProcessService::new();
    let result = service.run(&req, &policy, None);
    let marker_exists = dir.join("allow-domains-marker.txt").exists();
    cleanup(&dir);
    assert!(!marker_exists, "AllowDomains must never spawn in sandbox");
    match result {
        Err(ProcessError::Unavailable { reason }) => {
            assert!(
                reason.to_lowercase().contains("domain"),
                "expected domain reason, got: {reason}"
            );
            Ok(())
        }
        other => Err(format!(
            "expected Err(ProcessError::Unavailable), got {other:?}"
        )),
    }
}
