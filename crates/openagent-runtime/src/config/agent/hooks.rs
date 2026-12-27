//! Lifecycle shell hook execution with bounded output and timeouts.

use crate::policy::baseline_host_env_allowlist;
use crate::process_service::{ProcessError, ProcessRequest, ProcessService};
use openagent_protocol::policy::{
    EffectivePolicy, HostExecution, NetworkPolicy, PolicyGeneration, SandboxRequirement,
    WorkspaceRoot,
};
use openagent_protocol::{HookConfig, HookExecutionRecord, HookTrigger};
use std::collections::BTreeMap;
use std::path::Path;
use std::time::{Duration, Instant};

/// Maximum combined stdout + stderr bytes captured per lifecycle hook run.
const HOOK_OUTPUT_CAP_BYTES: usize = 256 * 1024;

/// Runs all enabled `OnSessionStart` hooks for a workspace and returns their execution records.
pub fn run_session_start_hooks(
    hooks: &[HookConfig],
    workspace_root: &Path,
) -> Vec<HookExecutionRecord> {
    execute_hooks(hooks, HookTrigger::OnSessionStart, "", workspace_root)
}

/// Executes enabled lifecycle hooks matching `trigger` and `tool_name` with a timeout.
pub fn execute_hooks_with_timeout(
    hooks: &[HookConfig],
    trigger: HookTrigger,
    tool_name: &str,
    workspace_root: &Path,
    timeout: Duration,
) -> Vec<HookExecutionRecord> {
    let mut records = Vec::new();
    for hook in hooks {
        if !hook.enabled || hook.trigger != trigger {
            continue;
        }
        let matcher = hook.matcher.trim();
        if !matcher.is_empty() && !tool_name.contains(matcher) && matcher != "*" {
            continue;
        }
        let start = Instant::now();
        let (ok, output) = run_single_hook(&hook.command, workspace_root, timeout);
        let duration_ms = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
        records.push(HookExecutionRecord {
            hook_id: hook.id.clone(),
            name: hook.name.clone(),
            trigger,
            ok,
            output,
            duration_ms,
        });
    }
    records
}

fn run_single_hook(command: &str, workspace_root: &Path, timeout: Duration) -> (bool, String) {
    let root = match WorkspaceRoot::new(workspace_root) {
        Ok(root) => root,
        Err(err) => return (false, format!("Hook failed: {err}")),
    };
    let policy = EffectivePolicy {
        generation: PolicyGeneration::initial(),
        fs_read_roots: vec![root.clone()],
        fs_write_roots: vec![root.clone()],
        network: NetworkPolicy::Deny,
        env: baseline_host_env_allowlist(),
        host_execution: HostExecution::Allowed,
        sandbox_required: SandboxRequirement::NotRequired,
    };
    #[cfg(target_os = "windows")]
    let (program, args) = (
        "powershell.exe".to_owned(),
        vec![
            "-NoProfile".to_owned(),
            "-Command".to_owned(),
            command.to_owned(),
        ],
    );
    #[cfg(not(target_os = "windows"))]
    let (program, args) = ("sh".to_owned(), vec!["-c".to_owned(), command.to_owned()]);

    let request = ProcessRequest {
        program,
        args,
        cwd: root.as_path().to_path_buf(),
        timeout,
        output_cap_bytes: HOOK_OUTPUT_CAP_BYTES,
        extra_env: BTreeMap::new(),
    };
    match ProcessService::new().run(&request, &policy, None) {
        Ok(outcome) if outcome.timed_out => (
            false,
            format!("Hook timed out after {} ms.", timeout.as_millis()),
        ),
        Ok(outcome) if outcome.cancelled => (false, "Hook cancelled.".to_owned()),
        Ok(outcome) => {
            let s = outcome.stdout.trim();
            let e = outcome.stderr.trim();
            let combined = if s.is_empty() { e } else { s };
            (
                outcome.exit_code == Some(0),
                combined.chars().take(400).collect::<String>(),
            )
        }
        Err(ProcessError::Io(err)) => (false, format!("Hook wait failed: {err}")),
        Err(ProcessError::Spawn { source, .. }) => (false, format!("Hook failed: {source}")),
        Err(err) => (false, format!("Hook failed: {err}")),
    }
}

fn execute_hooks(
    hooks: &[HookConfig],
    trigger: HookTrigger,
    tool_name: &str,
    workspace_root: &Path,
) -> Vec<HookExecutionRecord> {
    execute_hooks_with_timeout(
        hooks,
        trigger,
        tool_name,
        workspace_root,
        Duration::from_secs(30),
    )
}
