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

#[test]
fn mandatory_sandbox_piped_fails_closed_without_host_downgrade() -> Result<(), String> {
    let dir = test_dir("piped-mandatory-sandbox")?;
    let marker = "piped-mandatory-marker.txt";
    let policy = policy_for(
        &dir,
        HostExecution::Allowed,
        SandboxRequirement::Required,
        &baseline_env_names(),
    )?;
    let req = request(marker_program(marker), &dir, Duration::from_secs(5), 0);
    // Explicitly test with an admitted sandbox backend to ensure spawn_piped
    // never downgrades mandatory-sandbox requests to host execution.
    let service = super::super::ProcessService::with_admission(
        super::super::SandboxAdmission::WindowsAppContainer,
    );
    let result = service.spawn_piped(&req, &policy);
    let marker_exists = dir.join(marker).exists();
    cleanup(&dir);
    match result {
        Err(ProcessError::Unavailable { reason }) => {
            assert_ne!(reason, "");
            assert!(
                !marker_exists,
                "spawn_piped must fail closed without spawning on host"
            );
            Ok(())
        }
        other => Err(format!("expected Unavailable, got {other:?}")),
    }
}

#[cfg(target_os = "windows")]
#[test]
fn piped_process_kill_terminates_concurrent_bash_trees_under_two_seconds() -> Result<(), String> {
    use std::io::BufRead as _;

    let bash_program = crate::session::freehand::resolve_host_bash()
        .map(|p| p.to_string_lossy().into_owned())
        .ok();
    let dir = test_dir("piped-concurrent-bash-kill")?;
    let policy = policy_for(
        &dir,
        HostExecution::Allowed,
        SandboxRequirement::NotRequired,
        &baseline_env_names(),
    )?;

    let kill_started = std::time::Instant::now();
    let spawn_handles: Vec<_> = (0..8)
        .map(|idx| {
            let bash_program = bash_program.clone();
            let dir = dir.clone();
            let policy = policy.clone();
            std::thread::spawn(move || {
                let marker_name = format!("orphan-{idx}.txt");
                let marker_path = dir.join(&marker_name);
                let program = if let Some(bash) = bash_program {
                    // Use a 5s sleep and kill immediately after this worker's own
                    // READY handshake so slow sibling cold-starts never let the
                    // grandchild expire before kill_tree() fires.
                    let cmd = format!(
                        "((sleep 5; echo LEAKED > {marker_name}) & echo READY; sleep 30)"
                    );
                    (bash, vec!["-lc".to_owned(), cmd])
                } else {
                    let cmd = format!(
                        "start /b cmd /c \"ping -n 6 127.0.0.1 >nul & echo LEAKED > {marker_name}\" & echo READY & ping -n 30 127.0.0.1 >nul"
                    );
                    ("cmd".to_owned(), vec!["/C".to_owned(), cmd])
                };
                let req = request(program, &dir, Duration::from_secs(30), 0);
                let mut child = ProcessService::new()
                    .spawn_piped(&req, &policy)
                    .map_err(|error| format!("worker {idx}: {error}"))?;
                drop(child.take_stdin());
                drop(child.take_stderr());
                let stdout = child
                    .take_stdout()
                    .ok_or_else(|| format!("worker {idx}: missing stdout"))?;
                let (ready_tx, ready_rx) = std::sync::mpsc::channel();
                let (eof_tx, eof_rx) = std::sync::mpsc::channel();
                std::thread::spawn(move || {
                    let mut reader = std::io::BufReader::new(stdout);
                    let mut line = String::new();
                    let got_ready = reader.read_line(&mut line).is_ok() && line.contains("READY");
                    let _ = ready_tx.send(got_ready);
                    let mut rest = Vec::new();
                    let read_res = reader.read_to_end(&mut rest);
                    let _ = eof_tx.send(read_res.is_ok());
                });
                let Ok(got_ready) = ready_rx.recv_timeout(Duration::from_secs(20)) else {
                    child.shutdown();
                    return Err(format!("worker {idx}: timed out waiting for READY"));
                };
                if !got_ready {
                    child.shutdown();
                    return Err(format!("worker {idx}: child did not emit READY"));
                }
                let tree_start = std::time::Instant::now();
                child.kill_tree();
                let _ = child.wait();
                let eof_ok = eof_rx.recv_timeout(Duration::from_secs(2));
                let elapsed = tree_start.elapsed();
                let worker_failure = match eof_ok {
                    Ok(true) if elapsed < Duration::from_secs(2) => None,
                    Ok(true) => Some(format!("worker {idx}: stdout EOF took {elapsed:?}")),
                    Ok(false) => Some(format!("worker {idx}: stdout read error after kill")),
                    Err(_) => Some(format!(
                        "worker {idx}: stdout stayed open >= 2s after kill (surviving grandchild)"
                    )),
                };
                Ok::<_, String>((marker_path, worker_failure))
            })
        })
        .collect();
    let mut markers = Vec::new();
    let mut failures = Vec::new();
    for handle in spawn_handles {
        match handle.join() {
            Ok(Ok((marker_path, worker_failure))) => {
                markers.push(marker_path);
                if let Some(msg) = worker_failure {
                    failures.push(msg);
                }
            }
            Ok(Err(err)) => failures.push(err),
            Err(_) => failures.push("spawn worker panicked".to_owned()),
        }
    }
    let total_elapsed = kill_started.elapsed();
    // Wait past the grandchild's 5s sleep duration to confirm zero orphans survived.
    std::thread::sleep(Duration::from_millis(5_500));
    let leaked: Vec<_> = markers
        .iter()
        .enumerate()
        .filter(|(_, path)| path.exists())
        .map(|(idx, _)| idx)
        .collect();
    cleanup(&dir);
    if !leaked.is_empty() {
        failures.push(format!("orphaned grandchildren wrote markers: {leaked:?}"));
    }
    assert!(
        failures.is_empty(),
        "concurrent piped bash kill failures (total={total_elapsed:?}):\n{}",
        failures.join("\n")
    );
    Ok(())
}
