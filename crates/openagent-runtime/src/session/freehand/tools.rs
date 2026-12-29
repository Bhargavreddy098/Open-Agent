//! Built-in tool schemas, bash executor trait, and host shell executor.

use crate::policy::{
    PolicyRequest, UserPolicySettings, baseline_host_env_allowlist, resolve_policy,
};
use crate::process_service::{ProcessRequest, ProcessService};
use crate::tools::tool_definitions_json;
use openagent_protocol::policy::{
    CapabilitySet, EffectivePolicy, NetworkPolicy, WorkspaceRoot, WorkspaceTrust,
};
use openagent_protocol::{FreehandConfig, PermissionMode};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

/// Returns the built-in tool schemas advertised by the harness (`bash`, `update_plan`, `spawn_subagent`).
pub fn freehand_tool_definitions() -> Value {
    tool_definitions_json()
}

/// Metadata returned by a [`BashExecutor`] after one bash tool invocation.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BashExecResult {
    /// Combined stdout and stderr output.
    pub output: String,
    /// Process exit code when available.
    pub exit_code: Option<i32>,
    /// Whether the execution hit its timeout.
    pub timed_out: bool,
    /// Whether execution was cancelled by the host cancel flag.
    pub cancelled: bool,
    /// Whether output was truncated at the executor's output cap.
    pub truncated: bool,
}

/// Pluggable bash execution backend for FREEHAND mode.
pub trait BashExecutor: Send + Sync {
    /// Executes `command` with `timeout_s`, polling `cancel` while running.
    fn execute(
        &self,
        command: &str,
        timeout_s: u64,
        cancel: &AtomicBool,
    ) -> Result<BashExecResult, String>;

    /// Executes `command` inside an explicit workspace directory and `FREEHAND_SESSION` dir.
    ///
    /// Used by isolated subagents (including parallel git worktrees). Defaults to [`Self::execute`]
    /// for mock/test executors that do not spawn a host shell.
    fn execute_in_context(
        &self,
        command: &str,
        timeout_s: u64,
        cancel: &AtomicBool,
        _workspace_root: &Path,
        _session_dir: &Path,
    ) -> Result<BashExecResult, String> {
        self.execute(command, timeout_s, cancel)
    }

    /// Executes `command` under a resolved effective `policy`.
    ///
    /// Defaults to [`Self::execute`] for executors that do not consume policy.
    fn execute_with_policy(
        &self,
        command: &str,
        timeout_s: u64,
        cancel: &AtomicBool,
        _policy: &EffectivePolicy,
    ) -> Result<BashExecResult, String> {
        self.execute(command, timeout_s, cancel)
    }

    /// Executes `command` inside an explicit workspace directory and `FREEHAND_SESSION`
    /// dir under a resolved effective `policy`.
    ///
    /// Defaults to [`Self::execute_in_context`] for executors that do not consume policy.
    fn execute_in_context_with_policy(
        &self,
        command: &str,
        timeout_s: u64,
        cancel: &AtomicBool,
        workspace_root: &Path,
        session_dir: &Path,
        _policy: &EffectivePolicy,
    ) -> Result<BashExecResult, String> {
        self.execute_in_context(command, timeout_s, cancel, workspace_root, session_dir)
    }
}

/// Locates a native host `bash` executable without redirecting to WSL.
pub fn resolve_host_bash() -> Result<PathBuf, String> {
    #[cfg(target_os = "windows")]
    {
        for candidate in [
            r"C:\Program Files\Git\bin\bash.exe",
            r"C:\Program Files\Git\usr\bin\bash.exe",
            r"C:\Program Files (x86)\Git\bin\bash.exe",
            r"C:\Program Files (x86)\Git\usr\bin\bash.exe",
        ] {
            let path = PathBuf::from(candidate);
            if path.is_file() {
                return Ok(path);
            }
        }
        if let Some(paths) = std::env::var_os("PATH") {
            for dir in std::env::split_paths(&paths) {
                let candidate = dir.join("bash.exe");
                if !candidate.is_file() {
                    continue;
                }
                let lower = candidate.to_string_lossy().to_ascii_lowercase();
                if lower.ends_with(r"\system32\bash.exe")
                    || lower.ends_with(r"\sysnative\bash.exe")
                    || lower.ends_with(r"\windowsapps\bash.exe")
                {
                    continue;
                }
                return Ok(candidate);
            }
        }
        Err(
            "Host bash.exe not found. Install Git for Windows or add a native bash.exe to PATH."
                .to_owned(),
        )
    }
    #[cfg(not(target_os = "windows"))]
    {
        let bin_bash = PathBuf::from("/bin/bash");
        if bin_bash.is_file() {
            return Ok(bin_bash);
        }
        if let Some(paths) = std::env::var_os("PATH") {
            for dir in std::env::split_paths(&paths) {
                let candidate = dir.join("bash");
                if candidate.is_file() {
                    return Ok(candidate);
                }
            }
        }
        Err("Host bash executable not found on /bin/bash or PATH.".to_owned())
    }
}

/// Direct host shell executor for FREEHAND bash commands.
///
/// Every execution path runs through the policy-scoped [`ProcessService`], which
/// applies the resolved [`EffectivePolicy`] environment allowlist, timeout,
/// cancellation, and output cap.
pub struct HostShellExecutor {
    config: FreehandConfig,
    workspace_root: PathBuf,
    session_dir: PathBuf,
}

impl HostShellExecutor {
    /// Creates an executor bound directly to `workspace_root` and host `session_dir`.
    pub fn new(config: FreehandConfig, workspace_root: PathBuf, session_dir: PathBuf) -> Self {
        Self {
            config,
            workspace_root,
            session_dir,
        }
    }

    fn default_host_policy(workspace_root: &Path) -> Result<EffectivePolicy, String> {
        let root = WorkspaceRoot::new(workspace_root)?;
        let mut req = PolicyRequest::new(
            WorkspaceTrust::trusted(0),
            PermissionMode::Ask,
            CapabilitySet::host_process(),
        );
        req.user_settings = UserPolicySettings {
            env_allowlist: baseline_host_env_allowlist(),
            network: NetworkPolicy::Deny,
            ..UserPolicySettings::default()
        };
        req.workspace_root = Some(root);
        Ok(resolve_policy(&req))
    }

    fn policy_with_context_roots(
        policy: &EffectivePolicy,
        workspace_root: &Path,
        session_dir: &Path,
    ) -> Result<EffectivePolicy, String> {
        let mut policy = policy.clone();
        for path in [workspace_root, session_dir] {
            let root = WorkspaceRoot::new(path)?;
            if !policy.fs_read_roots.contains(&root) {
                policy.fs_read_roots.push(root.clone());
            }
            if !policy.fs_write_roots.contains(&root) {
                policy.fs_write_roots.push(root);
            }
        }
        Ok(policy)
    }

    fn run_with_policy(
        &self,
        command: &str,
        timeout_s: u64,
        cancel: &AtomicBool,
        workspace_root: &Path,
        session_dir: &Path,
        policy: &EffectivePolicy,
    ) -> Result<BashExecResult, String> {
        let bash_path = resolve_host_bash()?;
        std::fs::create_dir_all(session_dir)
            .map_err(|e| format!("Failed to create session dir: {e}"))?;
        let mut extra_env = BTreeMap::new();
        extra_env.insert(
            "FREEHAND_SESSION".to_owned(),
            session_dir.to_string_lossy().into_owned(),
        );
        let request = ProcessRequest {
            program: bash_path.to_string_lossy().into_owned(),
            args: vec!["-lc".to_owned(), command.to_owned()],
            cwd: workspace_root.to_path_buf(),
            timeout: Duration::from_secs(timeout_s.clamp(1, 86_400)),
            output_cap_bytes: self.config.max_output_bytes.max(1),
            extra_env,
        };
        let outcome = ProcessService::new()
            .run(&request, policy, Some(cancel))
            .map_err(|err| format!("Host shell denied or unavailable: {err}"))?;
        let mut output = outcome.stdout;
        if !outcome.stderr.is_empty() {
            if !output.is_empty() && !output.ends_with('\n') {
                output.push('\n');
            }
            output.push_str(&outcome.stderr);
        }
        Ok(BashExecResult {
            output,
            exit_code: outcome.exit_code,
            timed_out: outcome.timed_out,
            cancelled: outcome.cancelled,
            truncated: outcome.truncated,
        })
    }
}

impl BashExecutor for HostShellExecutor {
    fn execute(
        &self,
        command: &str,
        timeout_s: u64,
        cancel: &AtomicBool,
    ) -> Result<BashExecResult, String> {
        let policy = Self::default_host_policy(&self.workspace_root)?;
        self.run_with_policy(
            command,
            timeout_s,
            cancel,
            &self.workspace_root,
            &self.session_dir,
            &policy,
        )
    }

    fn execute_in_context(
        &self,
        command: &str,
        timeout_s: u64,
        cancel: &AtomicBool,
        workspace_root: &Path,
        session_dir: &Path,
    ) -> Result<BashExecResult, String> {
        let policy = Self::default_host_policy(workspace_root)?;
        self.run_with_policy(
            command,
            timeout_s,
            cancel,
            workspace_root,
            session_dir,
            &policy,
        )
    }

    fn execute_with_policy(
        &self,
        command: &str,
        timeout_s: u64,
        cancel: &AtomicBool,
        policy: &EffectivePolicy,
    ) -> Result<BashExecResult, String> {
        let policy =
            Self::policy_with_context_roots(policy, &self.workspace_root, &self.session_dir)?;
        self.run_with_policy(
            command,
            timeout_s,
            cancel,
            &self.workspace_root,
            &self.session_dir,
            &policy,
        )
    }

    fn execute_in_context_with_policy(
        &self,
        command: &str,
        timeout_s: u64,
        cancel: &AtomicBool,
        workspace_root: &Path,
        session_dir: &Path,
        policy: &EffectivePolicy,
    ) -> Result<BashExecResult, String> {
        let policy = Self::policy_with_context_roots(policy, workspace_root, session_dir)?;
        self.run_with_policy(
            command,
            timeout_s,
            cancel,
            workspace_root,
            session_dir,
            &policy,
        )
    }
}
