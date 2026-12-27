//! Plugin staging filesystem helpers and policy-scoped `git` clone execution.

use crate::policy::baseline_host_env_allowlist;
use crate::process_service::{ProcessError, ProcessRequest, ProcessService};
use openagent_protocol::policy::{
    EffectivePolicy, HostExecution, NetworkPolicy, PolicyGeneration, SandboxRequirement,
    WorkspaceRoot,
};
use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

pub(super) const GIT_CLONE_TIMEOUT_SECS: u64 = 120;
const GIT_OUTPUT_CAP_BYTES: usize = 1024 * 1024;

pub(super) fn list_skill_folders(dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut ids = Vec::new();
    for entry in entries.filter_map(Result::ok) {
        let p = entry.path();
        if p.is_dir()
            && p.join("SKILL.md").is_file()
            && let Some(name) = p.file_name().and_then(|n| n.to_str())
        {
            ids.push(name.to_owned());
        }
    }
    ids.sort();
    ids
}

pub(super) fn copy_dir_no_symlinks(src: &Path, dst: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dst).map_err(|e| format!("Failed creating {}: {e}", dst.display()))?;
    for entry in
        std::fs::read_dir(src).map_err(|e| format!("Failed reading {}: {e}", src.display()))?
    {
        let entry = entry.map_err(|e| e.to_string())?;
        let file_type = entry.file_type().map_err(|e| e.to_string())?;
        if file_type.is_symlink() {
            continue;
        }
        let name = entry.file_name();
        if name == ".git" {
            continue;
        }
        let from = entry.path();
        let to = dst.join(name);
        if file_type.is_dir() {
            copy_dir_no_symlinks(&from, &to)?;
        } else if file_type.is_file() {
            std::fs::copy(&from, &to)
                .map_err(|e| format!("Failed copying {}: {e}", from.display()))?;
        }
    }
    Ok(())
}

pub(super) fn run_git_with_timeout(
    cwd: &Path,
    args: &[&str],
    timeout: Duration,
) -> Result<(), String> {
    let root = WorkspaceRoot::new(cwd)?;
    let policy = EffectivePolicy {
        generation: PolicyGeneration::initial(),
        fs_read_roots: vec![root.clone()],
        fs_write_roots: vec![root.clone()],
        network: NetworkPolicy::AllowAll,
        env: baseline_host_env_allowlist(),
        host_execution: HostExecution::Allowed,
        sandbox_required: SandboxRequirement::NotRequired,
    };
    let mut extra_env = BTreeMap::new();
    extra_env.insert("GIT_TERMINAL_PROMPT".to_owned(), "0".to_owned());
    let request = ProcessRequest {
        program: "git".to_owned(),
        args: args.iter().map(|arg| (*arg).to_owned()).collect(),
        cwd: root.as_path().to_path_buf(),
        timeout,
        output_cap_bytes: GIT_OUTPUT_CAP_BYTES,
        extra_env,
    };
    let outcome = ProcessService::new()
        .run(&request, &policy, None)
        .map_err(|err| match err {
            ProcessError::Spawn { source, .. } => format!("spawn failed: {source}"),
            ProcessError::Io(source) => format!("wait failed: {source}"),
            other => other.to_string(),
        })?;
    if outcome.timed_out {
        return Err(format!("timed out after {} s", timeout.as_secs()));
    }
    if outcome.cancelled {
        return Err("cancelled".to_owned());
    }
    if outcome.exit_code == Some(0) {
        return Ok(());
    }
    let detail = outcome.stderr.trim();
    if detail.is_empty() {
        let code = outcome
            .exit_code
            .map_or_else(|| "unknown".to_owned(), |c| c.to_string());
        Err(format!("exited with status {code}"))
    } else {
        Err(detail.to_owned())
    }
}
