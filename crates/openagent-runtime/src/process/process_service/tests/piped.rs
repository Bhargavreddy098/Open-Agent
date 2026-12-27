use super::super::{ProcessError, ProcessService};
use super::{
    baseline_env_names, cleanup, echo_program, env_dump_program, has_env_entry, has_env_name,
    marker_program, parent_canary, policy_for, request, slow_program, test_dir,
};
use openagent_protocol::policy::{HostExecution, SandboxRequirement};
use std::io::Read as _;
use std::time::Duration;

#[test]
fn spawn_piped_rejects_unavailable_sandbox_without_spawning() -> Result<(), String> {
    let dir = test_dir("piped-sandbox-unavailable")?;
    let marker = "piped-sandbox-marker.txt";
    let policy = policy_for(
        &dir,
        HostExecution::Allowed,
        SandboxRequirement::Required,
        &baseline_env_names(),
    )?;
    let req = request(marker_program(marker), &dir, Duration::from_secs(5), 0);
    let service = ProcessService::new();
    let result = service.spawn_piped(&req, &policy);
    let marker_exists = dir.join(marker).exists();
    cleanup(&dir);
    match result {
        Err(ProcessError::Unavailable { reason }) => {
            assert_ne!(reason, "");
            assert!(
                !marker_exists,
                "spawn_piped must not spawn when sandbox is unavailable"
            );
            Ok(())
        }
        other => Err(format!("expected Unavailable, got {other:?}")),
    }
}

#[test]
fn spawn_piped_rejects_forbidden_host_without_spawning() -> Result<(), String> {
    let dir = test_dir("piped-host-denied")?;
    let marker = "piped-denied-marker.txt";
    let policy = policy_for(
        &dir,
        HostExecution::Forbidden,
        SandboxRequirement::NotRequired,
        &baseline_env_names(),
    )?;
    let req = request(marker_program(marker), &dir, Duration::from_secs(5), 0);
    let service = ProcessService::new();
    let result = service.spawn_piped(&req, &policy);
    let marker_exists = dir.join(marker).exists();
    cleanup(&dir);
    match result {
        Err(ProcessError::Denied { reason }) => {
            assert_ne!(reason, "");
            assert!(
                !marker_exists,
                "spawn_piped must not spawn when host execution is denied"
            );
            Ok(())
        }
        other => Err(format!("expected Denied, got {other:?}")),
    }
}

#[test]
fn spawn_piped_rejects_cwd_outside_read_roots() -> Result<(), String> {
    let allowed_dir = test_dir("piped-allowed")?;
    let outside_dir = test_dir("piped-outside")?;
    let policy = policy_for(
        &allowed_dir,
        HostExecution::Allowed,
        SandboxRequirement::NotRequired,
        &baseline_env_names(),
    )?;
    let req = request(
        echo_program("outside"),
        &outside_dir,
        Duration::from_secs(5),
        0,
    );
    let service = ProcessService::new();
    let result = service.spawn_piped(&req, &policy);
    cleanup(&allowed_dir);
    cleanup(&outside_dir);
    match result {
        Err(ProcessError::Denied { .. }) => Ok(()),
        other => Err(format!("expected Denied outside roots, got {other:?}")),
    }
}

#[test]
fn spawn_piped_honors_env_allowlist_and_extra_env() -> Result<(), String> {
    let dir = test_dir("piped-env")?;
    let (canary_name, canary_value) = parent_canary()?;
    let policy = policy_for(
        &dir,
        HostExecution::Allowed,
        SandboxRequirement::NotRequired,
        &baseline_env_names(),
    )?;
    let mut req = request(env_dump_program(), &dir, Duration::from_secs(10), 0);
    req.extra_env
        .insert("MCP_EXPLICIT_VAR".to_owned(), "explicit-value".to_owned());
    let service = ProcessService::new();
    let mut child = service
        .spawn_piped(&req, &policy)
        .map_err(|error| error.to_string())?;
    assert!(child.stdin().is_some());
    drop(child.take_stdin());
    drop(child.take_stderr());
    let mut stdout = child
        .take_stdout()
        .ok_or_else(|| "expected piped stdout".to_owned())?;
    let mut output = String::new();
    stdout
        .read_to_string(&mut output)
        .map_err(|error| error.to_string())?;
    let status = child.wait().map_err(|error| error.to_string())?;
    cleanup(&dir);
    assert_eq!(status.code(), Some(0));
    assert!(
        has_env_entry(&output, "MCP_EXPLICIT_VAR", "explicit-value"),
        "extra_env must reach piped child; stdout was: {output}"
    );
    assert!(
        !has_env_name(&output, &canary_name),
        "non-allowlisted parent variable {canary_name} must not leak; stdout was: {output}"
    );
    assert!(
        !has_env_entry(&output, &canary_name, &canary_value),
        "parent canary value must not leak to piped child"
    );
    Ok(())
}

#[test]
fn spawn_piped_kill_tree_terminates_running_child() -> Result<(), String> {
    let dir = test_dir("piped-kill")?;
    let policy = policy_for(
        &dir,
        HostExecution::Allowed,
        SandboxRequirement::NotRequired,
        &baseline_env_names(),
    )?;
    let req = request(slow_program(), &dir, Duration::from_secs(10), 0);
    let service = ProcessService::new();
    let mut child = service
        .spawn_piped(&req, &policy)
        .map_err(|error| error.to_string())?;
    let running = child.try_wait().map_err(|error| error.to_string())?;
    assert!(running.is_none(), "slow child should still be running");
    child.kill_tree();
    let status = child.wait().map_err(|error| error.to_string())?;
    cleanup(&dir);
    assert!(!status.success(), "killed child must not report success");
    Ok(())
}
