//! Lifecycle shell hook execution with bounded output and timeouts.

use crate::gateway::handle::CancelHandle;
use crate::policy::{
    PolicyRequest, UserPolicySettings, baseline_host_env_allowlist, resolve_policy,
};
use crate::process_service::{ProcessError, ProcessRequest, ProcessService};
use openagent_protocol::PermissionMode;
use openagent_protocol::policy::{CapabilitySet, NetworkPolicy, WorkspaceRoot, WorkspaceTrust};
use openagent_protocol::{HookConfig, HookExecutionRecord, HookTrigger};
use std::collections::BTreeMap;
use std::path::Path;
use std::time::{Duration, Instant};

/// Maximum combined stdout + stderr bytes captured per lifecycle hook run.
const HOOK_OUTPUT_CAP_BYTES: usize = 256 * 1024;

/// Runs all enabled `OnSessionStart` hooks for a workspace and returns their execution records.
///
/// Untrusted workspaces fail closed without spawning any hook process.
pub fn run_session_start_hooks(
    hooks: &[HookConfig],
    workspace_root: &Path,
    trust: &WorkspaceTrust,
    cancel: Option<&CancelHandle>,
) -> Vec<HookExecutionRecord> {
    execute_hooks(
        hooks,
        HookTrigger::OnSessionStart,
        "",
        workspace_root,
        trust,
        cancel,
    )
}

/// Executes enabled lifecycle hooks matching `trigger` and `tool_name` with a timeout.
///
/// Untrusted workspaces fail closed without spawning any hook process.
pub fn execute_hooks_with_timeout(
    hooks: &[HookConfig],
    trigger: HookTrigger,
    tool_name: &str,
    workspace_root: &Path,
    trust: &WorkspaceTrust,
    timeout: Duration,
    cancel: Option<&CancelHandle>,
) -> Vec<HookExecutionRecord> {
    let mut records = Vec::new();
    for hook in hooks {
        if !hook.enabled || hook.trigger != trigger {
            continue;
        }
        let matcher = hook.matcher.trim();
        if !matcher.is_empty() && matcher != "*" && matcher != tool_name {
            continue;
        }
        let start = Instant::now();
        let (ok, output) = run_single_hook(&hook.command, workspace_root, trust, timeout, cancel);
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

fn run_single_hook(
    command: &str,
    workspace_root: &Path,
    trust: &WorkspaceTrust,
    timeout: Duration,
    cancel: Option<&CancelHandle>,
) -> (bool, String) {
    if !matches!(trust, WorkspaceTrust::Trusted { .. }) {
        return (false, "Hook blocked: workspace is untrusted.".to_owned());
    }
    let root = match WorkspaceRoot::new(workspace_root) {
        Ok(root) => root,
        Err(err) => return (false, format!("Hook failed: {err}")),
    };
    let mut policy_req = PolicyRequest::new(
        trust.clone(),
        PermissionMode::Ask,
        CapabilitySet::host_process(),
    );
    policy_req.user_settings = UserPolicySettings {
        env_allowlist: baseline_host_env_allowlist(),
        network: NetworkPolicy::Deny,
        ..UserPolicySettings::default()
    };
    policy_req.workspace_root = Some(root.clone());
    let policy = resolve_policy(&policy_req);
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
    let service = ProcessService::new();
    let result = match cancel {
        Some(handle) => service.run_with_cancel_handle(&request, &policy, handle),
        None => service.run(&request, &policy, None),
    };
    match result {
        Ok(outcome) if outcome.timed_out => (
            false,
            format!("Hook timed out after {} ms.", timeout.as_millis()),
        ),
        Ok(outcome) if outcome.cancelled => (false, "Hook cancelled.".to_owned()),
        Ok(outcome) => {
            let s = outcome.stdout.trim();
            let e = outcome.stderr.trim();
            let combined = if s.is_empty() { e } else { s };
            let scrubbed = crate::secrets::scrub_text_with_registry(combined, &[]);
            (
                outcome.exit_code == Some(0),
                scrubbed.chars().take(400).collect::<String>(),
            )
        }
        Err(ProcessError::Io(err)) => (
            false,
            crate::secrets::scrub_text_with_registry(&format!("Hook wait failed: {err}"), &[]),
        ),
        Err(ProcessError::Spawn { source, .. }) => (
            false,
            crate::secrets::scrub_text_with_registry(&format!("Hook failed: {source}"), &[]),
        ),
        Err(err) => (
            false,
            crate::secrets::scrub_text_with_registry(&format!("Hook failed: {err}"), &[]),
        ),
    }
}

fn execute_hooks(
    hooks: &[HookConfig],
    trigger: HookTrigger,
    tool_name: &str,
    workspace_root: &Path,
    trust: &WorkspaceTrust,
    cancel: Option<&CancelHandle>,
) -> Vec<HookExecutionRecord> {
    execute_hooks_with_timeout(
        hooks,
        trigger,
        tool_name,
        workspace_root,
        trust,
        Duration::from_secs(30),
        cancel,
    )
}
