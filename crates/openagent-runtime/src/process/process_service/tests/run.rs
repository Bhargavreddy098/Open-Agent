use super::super::{ProcessError, ProcessService};
use super::{
    baseline_env_names, cleanup, echo_program, marker_program, policy_for, request, slow_program,
    test_dir,
};
use openagent_protocol::policy::{HostExecution, SandboxRequirement};
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

#[test]
fn successful_run_captures_stdout_and_exit_code() -> Result<(), String> {
    let dir = test_dir("success")?;
    let policy = policy_for(
        &dir,
        HostExecution::Allowed,
        SandboxRequirement::NotRequired,
        &baseline_env_names(),
    )?;
    let req = request(echo_program("hello"), &dir, Duration::from_secs(10), 4096);
    let service = ProcessService::new();
    let outcome = service
        .run(&req, &policy, None)
        .map_err(|error| error.to_string())?;
    cleanup(&dir);
    assert_eq!(outcome.exit_code, Some(0));
    assert!(outcome.stdout.contains("hello"));
    assert!(!outcome.truncated);
    assert!(!outcome.timed_out);
    assert!(!outcome.cancelled);
    Ok(())
}

#[test]
fn output_cap_truncates_and_flags() -> Result<(), String> {
    let dir = test_dir("truncate")?;
    let policy = policy_for(
        &dir,
        HostExecution::Allowed,
        SandboxRequirement::NotRequired,
        &baseline_env_names(),
    )?;
    let long = "a".repeat(120);
    let cap = 16;
    let req = request(echo_program(&long), &dir, Duration::from_secs(10), cap);
    let service = ProcessService::new();
    let outcome = service
        .run(&req, &policy, None)
        .map_err(|error| error.to_string())?;
    cleanup(&dir);
    assert!(outcome.truncated, "expected truncation flag");
    assert!(
        outcome.stdout.len() + outcome.stderr.len() <= cap,
        "captured output must not exceed cap"
    );
    assert_eq!(outcome.stdout.len() + outcome.stderr.len(), cap);
    Ok(())
}

#[test]
fn timeout_kills_child_and_reports_elapsed() -> Result<(), String> {
    let dir = test_dir("timeout")?;
    let policy = policy_for(
        &dir,
        HostExecution::Allowed,
        SandboxRequirement::NotRequired,
        &baseline_env_names(),
    )?;
    let req = request(slow_program(), &dir, Duration::from_millis(500), 4096);
    let service = ProcessService::new();
    let outcome = service
        .run(&req, &policy, None)
        .map_err(|error| error.to_string())?;
    cleanup(&dir);
    assert!(outcome.timed_out, "expected timed_out outcome");
    assert!(!outcome.cancelled);
    assert!(outcome.elapsed > Duration::ZERO, "elapsed must be non-zero");
    assert!(
        outcome.elapsed < Duration::from_secs(4),
        "timeout must kill the slow child instead of waiting for it"
    );
    Ok(())
}

#[test]
fn preset_cancellation_prevents_spawn() -> Result<(), String> {
    let dir = test_dir("cancel")?;
    let marker = "cancel-marker.txt";
    let policy = policy_for(
        &dir,
        HostExecution::Allowed,
        SandboxRequirement::NotRequired,
        &baseline_env_names(),
    )?;
    let req = request(marker_program(marker), &dir, Duration::from_secs(5), 4096);
    let cancel = AtomicBool::new(true);
    let service = ProcessService::new();
    let outcome = service
        .run(&req, &policy, Some(&cancel))
        .map_err(|error| error.to_string())?;
    let marker_exists = dir.join(marker).exists();
    cleanup(&dir);
    assert!(outcome.cancelled);
    assert!(!outcome.timed_out);
    assert!(!outcome.truncated);
    assert_eq!(outcome.exit_code, None);
    assert_eq!(outcome.stdout, "");
    assert!(!marker_exists, "pre-set cancel must not spawn the child");
    Ok(())
}

#[test]
fn relative_cwd_and_empty_program_are_rejected() -> Result<(), String> {
    let dir = test_dir("validation")?;
    let policy = policy_for(
        &dir,
        HostExecution::Allowed,
        SandboxRequirement::NotRequired,
        &baseline_env_names(),
    )?;
    let service = ProcessService::new();

    let relative_req = request(
        echo_program("nope"),
        Path::new("relative/workdir"),
        Duration::from_secs(5),
        4096,
    );
    match service.run(&relative_req, &policy, None) {
        Err(ProcessError::InvalidRequest { .. }) => {}
        other => {
            cleanup(&dir);
            return Err(format!("expected InvalidRequest, got {other:?}"));
        }
    }

    let mut empty_req = request(echo_program("nope"), &dir, Duration::from_secs(5), 4096);
    empty_req.program = String::new();
    match service.run(&empty_req, &policy, None) {
        Err(ProcessError::InvalidRequest { .. }) => {}
        other => {
            cleanup(&dir);
            return Err(format!("expected InvalidRequest, got {other:?}"));
        }
    }

    let parent_req = request(
        echo_program("nope"),
        &dir.join(".."),
        Duration::from_secs(5),
        4096,
    );
    let result = service.run(&parent_req, &policy, None);
    cleanup(&dir);
    match result {
        Err(ProcessError::InvalidRequest { .. }) => Ok(()),
        other => Err(format!("expected InvalidRequest, got {other:?}")),
    }
}

#[test]
fn cwd_outside_read_roots_is_denied() -> Result<(), String> {
    let allowed_dir = test_dir("containment-allowed")?;
    let outside_dir = test_dir("containment-outside")?;
    let policy = policy_for(
        &allowed_dir,
        HostExecution::Allowed,
        SandboxRequirement::NotRequired,
        &baseline_env_names(),
    )?;
    let service = ProcessService::new();

    let outside_req = request(
        echo_program("outside"),
        &outside_dir,
        Duration::from_secs(5),
        4096,
    );
    let result = service.run(&outside_req, &policy, None);
    let inside_req = request(
        echo_program("inside"),
        &allowed_dir,
        Duration::from_secs(5),
        4096,
    );
    let inside_result = service.run(&inside_req, &policy, None);
    cleanup(&allowed_dir);
    cleanup(&outside_dir);

    match result {
        Err(ProcessError::Denied { .. }) => {}
        other => return Err(format!("expected Denied outside roots, got {other:?}")),
    }
    let inside = inside_result.map_err(|error| error.to_string())?;
    assert_eq!(inside.exit_code, Some(0));
    assert!(inside.stdout.contains("inside"));
    Ok(())
}

#[cfg(target_os = "windows")]
#[test]
fn timeout_kills_concurrent_bash_trees_without_orphaning_pipes() -> Result<(), String> {
    let bash = crate::session::freehand::resolve_host_bash()?;
    let bash_program = bash.to_string_lossy().into_owned();
    let dir = test_dir("concurrent-bash-timeout")?;
    let policy = policy_for(
        &dir,
        HostExecution::Allowed,
        SandboxRequirement::NotRequired,
        &baseline_env_names(),
    )?;
    let handles: Vec<_> = (0..16)
        .map(|_| {
            let program = bash_program.clone();
            let dir = dir.clone();
            let policy = policy.clone();
            std::thread::spawn(move || {
                let req = request(
                    (program, vec!["-lc".to_owned(), "sleep 10".to_owned()]),
                    &dir,
                    Duration::from_secs(1),
                    4096,
                );
                let started = std::time::Instant::now();
                let outcome = ProcessService::new()
                    .run(&req, &policy, None)
                    .map_err(|error| error.to_string())?;
                Ok::<_, String>((outcome, started.elapsed()))
            })
        })
        .collect();
    let mut failures = Vec::new();
    for (idx, handle) in handles.into_iter().enumerate() {
        let (outcome, wall) = handle
            .join()
            .map_err(|_| format!("worker {idx} panicked"))??;
        if !outcome.timed_out || outcome.cancelled || wall >= Duration::from_secs(5) {
            failures.push(format!(
                "worker {idx}: timed_out={} cancelled={} wall={wall:?} elapsed={:?}",
                outcome.timed_out, outcome.cancelled, outcome.elapsed
            ));
        }
    }
    cleanup(&dir);
    assert!(
        failures.is_empty(),
        "concurrent bash timeout failures:\n{}",
        failures.join("\n")
    );
    Ok(())
}

#[cfg(target_os = "windows")]
#[test]
fn timeout_terminates_background_grandchild_and_unblocks_pipes() -> Result<(), String> {
    let bash = crate::session::freehand::resolve_host_bash()?;
    let bash_program = bash.to_string_lossy().into_owned();
    let dir = test_dir("grandchild-timeout")?;
    let marker = dir.join("grandchild-leaked.txt");
    let policy = policy_for(
        &dir,
        HostExecution::Allowed,
        SandboxRequirement::NotRequired,
        &baseline_env_names(),
    )?;
    // Spawn a detached-style background grandchild inheriting stdout/stderr and
    // writing a marker file well after the 1s timeout expires.
    let cmd = "((sleep 3; echo LEAKED > grandchild-leaked.txt) & sleep 10)";
    let req = request(
        (bash_program, vec!["-lc".to_owned(), cmd.to_owned()]),
        &dir,
        Duration::from_secs(1),
        4096,
    );
    let started = std::time::Instant::now();
    let outcome = ProcessService::new()
        .run(&req, &policy, None)
        .map_err(|error| error.to_string())?;
    let wall = started.elapsed();
    assert!(outcome.timed_out, "expected timed_out, got {outcome:?}");
    assert!(!outcome.cancelled, "unexpected cancelled: {outcome:?}");
    assert!(
        wall < Duration::from_secs(5),
        "pipe remained blocked by surviving grandchild for {wall:?}"
    );
    // Give any orphaned grandchild time to finish sleeping and write the marker.
    std::thread::sleep(Duration::from_millis(3_500));
    let leaked = marker.exists();
    cleanup(&dir);
    assert!(
        !leaked,
        "background grandchild survived timeout and wrote marker file"
    );
    Ok(())
}
