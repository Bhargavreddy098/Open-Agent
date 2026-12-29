//! Host shell and file I/O helpers backing the inspector panel.
//!
//! Feature crates cannot touch `std::fs` or spawn processes directly, so the
//! desktop shell routes inspector terminal, workspace file listing, editor
//! read, and editor write operations here through callback ports wired in
//! `apps/desktop/src/app.rs`.

use crate::policy::{
    PolicyRequest, UserPolicySettings, baseline_host_env_allowlist, resolve_policy,
};
use crate::process_service::{ProcessError, ProcessRequest, ProcessService};
use crate::workspace_fs::{WorkspaceEntryKind, WorkspaceFs};
use openagent_protocol::PermissionMode;
use openagent_protocol::policy::{
    CapabilitySet, EffectivePolicy, NetworkPolicy, PolicyGeneration, WorkspaceRoot, WorkspaceTrust,
};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Marker line the inspector terminal wrapper prints so the host can track `cd`.
///
/// Keep in sync with the inspector panel's `CWD_SENTINEL`, which strips this
/// line from captured output.
const CWD_SENTINEL: &str = "__OPENAGENT_CWD__";

/// Wall-clock timeout applied to each inspector terminal command.
const TERMINAL_TIMEOUT_SECS: u64 = 600;

/// Maximum combined stdout + stderr bytes captured per terminal command.
const TERMINAL_OUTPUT_CAP_BYTES: usize = 4 * 1024 * 1024;

/// Directories never listed by [`list_workspace_files`].
const SKIP_DIRS: &[&str] = &[
    ".git",
    "node_modules",
    "target",
    "dist",
    "dist-electron",
    "release",
    ".next",
    "__pycache__",
];

/// Raw output of one inspector terminal command, before cwd-sentinel parsing.
pub struct TerminalRawOutput {
    /// Raw stdout, including the trailing cwd sentinel line when the shell ran.
    pub stdout: String,
    /// Raw stderr.
    pub stderr: String,
    /// Process exit code when the shell process ran to completion.
    pub exit_code: Option<i32>,
}

/// Resolves the effective policy for an inspector terminal command rooted at
/// `cwd` under `trust`, enforcing the workspace trust ceiling (`Untrusted`
/// resolves to `HostExecution::Forbidden`).
pub fn terminal_effective_policy(
    cwd: &Path,
    trust: &WorkspaceTrust,
    generation: PolicyGeneration,
) -> Result<EffectivePolicy, String> {
    let root = WorkspaceRoot::new(cwd)?;
    let mut req = PolicyRequest::new(
        trust.clone(),
        PermissionMode::Ask,
        CapabilitySet::host_process(),
    );
    req.user_settings = UserPolicySettings {
        env_allowlist: baseline_host_env_allowlist(),
        network: NetworkPolicy::Deny,
        ..UserPolicySettings::default()
    };
    req.workspace_root = Some(root);
    Ok(resolve_policy(&req).with_generation(generation))
}

/// Test-only helper running `cmd` under a trusted workspace policy.
/// Production callers must use [`run_terminal_command_with_trust`].
#[cfg(test)]
pub fn run_terminal_command(cmd: &str, cwd: &Path) -> TerminalRawOutput {
    run_terminal_command_with_trust(cmd, cwd, &WorkspaceTrust::trusted(0))
}

/// Runs `cmd` in the host shell at `cwd` through [`ProcessService`] under the
/// resolved workspace trust ceiling (`Untrusted` workspaces fail closed with
/// `exit_code: None` and never spawn on the host).
pub fn run_terminal_command_with_trust(
    cmd: &str,
    cwd: &Path,
    trust: &WorkspaceTrust,
) -> TerminalRawOutput {
    let policy = match terminal_effective_policy(cwd, trust, PolicyGeneration::initial()) {
        Ok(policy) => policy,
        Err(err) => {
            return TerminalRawOutput {
                stdout: String::new(),
                stderr: format!("Failed to start shell: {err}"),
                exit_code: None,
            };
        }
    };
    let root = match WorkspaceRoot::new(cwd) {
        Ok(root) => root,
        Err(err) => {
            return TerminalRawOutput {
                stdout: String::new(),
                stderr: format!("Failed to start shell: {err}"),
                exit_code: None,
            };
        }
    };

    #[cfg(target_os = "windows")]
    let (program, args) = {
        let wrapped = format!(
            "$global:LASTEXITCODE = 0\n\
             {cmd}\n\
             $__oa_ok = $?\n\
             $__oa_ec = if ($LASTEXITCODE -ne 0) {{ $LASTEXITCODE }} elseif (-not $__oa_ok) {{ 1 }} else {{ 0 }}\n\
             Write-Output \"{CWD_SENTINEL}$((Get-Location).Path)\"\n\
             if ($__oa_ec -ne 0) {{ exit $__oa_ec }}"
        );
        (
            "powershell.exe".to_owned(),
            vec!["-NoProfile".to_owned(), "-Command".to_owned(), wrapped],
        )
    };

    #[cfg(not(target_os = "windows"))]
    let (program, args) = {
        let wrapped = format!(
            "{cmd}\n\
             __oa_ec=$?\n\
             printf '\\n{CWD_SENTINEL}%s\\n' \"$PWD\"\n\
             exit $__oa_ec"
        );
        ("sh".to_owned(), vec!["-c".to_owned(), wrapped])
    };

    let request = ProcessRequest {
        program,
        args,
        cwd: root.as_path().to_path_buf(),
        timeout: Duration::from_secs(TERMINAL_TIMEOUT_SECS),
        output_cap_bytes: TERMINAL_OUTPUT_CAP_BYTES,
        extra_env: BTreeMap::new(),
    };

    match ProcessService::new().run(&request, &policy, None) {
        Ok(outcome) => {
            let (stderr, exit_code) = if outcome.timed_out {
                let msg = format!("Command timed out after {TERMINAL_TIMEOUT_SECS} s.");
                let combined = if outcome.stderr.is_empty() {
                    msg
                } else if outcome.stderr.ends_with('\n') {
                    format!("{}{msg}", outcome.stderr)
                } else {
                    format!("{}\n{msg}", outcome.stderr)
                };
                (combined, None)
            } else {
                (outcome.stderr, outcome.exit_code)
            };
            TerminalRawOutput {
                stdout: outcome.stdout,
                stderr,
                exit_code,
            }
        }
        Err(ProcessError::Spawn { source, .. }) => TerminalRawOutput {
            stdout: String::new(),
            stderr: format!("Failed to start shell: {source}"),
            exit_code: None,
        },
        Err(err) => TerminalRawOutput {
            stdout: String::new(),
            stderr: format!("Failed to start shell: {err}"),
            exit_code: None,
        },
    }
}

/// Recursively lists up to `limit` workspace files under `root`, skipping
/// [`SKIP_DIRS`], as `(relative_path, full_path)` pairs sorted by relative path.
///
/// The walk is rooted in one [`WorkspaceFs`] directory handle opened for
/// `root` and classifies entries from each already-open parent handle, so no
/// path is checked by name and reopened. Symlinks, junctions, and other
/// reparse points are never traversed or listed as regular workspace files.
/// When the root cannot be opened, an empty list is returned.
pub fn list_workspace_files(root: &Path, limit: usize) -> Vec<(String, PathBuf)> {
    if limit == 0 {
        return Vec::new();
    }
    let Ok(fs) = open_workspace_fs(root) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut stack = vec![String::new()];
    while let Some(dir) = stack.pop() {
        let listing = if dir.is_empty() {
            fs.list_root_entries()
        } else {
            fs.list_entries(&dir)
        };
        let Ok(entries) = listing else {
            continue;
        };
        for entry in entries {
            let (name, kind) = (entry.name, entry.kind);
            if SKIP_DIRS.contains(&name.as_str()) {
                continue;
            }
            let rel = if dir.is_empty() {
                name
            } else {
                format!("{dir}/{name}")
            };
            match kind {
                WorkspaceEntryKind::Directory => stack.push(rel),
                WorkspaceEntryKind::File => {
                    let full_path = root.join(&rel);
                    out.push((rel, full_path));
                }
                WorkspaceEntryKind::Symlink | WorkspaceEntryKind::Other => {}
            }
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out.truncate(limit);
    out
}

/// Returns the byte length of the file at `path`, or `0` when it cannot be read.
pub fn file_size_bytes(path: &Path) -> u64 {
    std::fs::metadata(path).map_or(0, |metadata| metadata.len())
}

/// Reads a workspace text file for the inspector editor.
pub fn read_text_file(path: &Path) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|err| err.to_string())
}

/// Writes inspector editor content back to a workspace file.
pub fn write_text_file(path: &Path, content: &str) -> Result<(), String> {
    std::fs::write(path, content).map_err(|err| err.to_string())
}

fn open_workspace_fs(root: &Path) -> Result<WorkspaceFs, String> {
    let validated =
        WorkspaceRoot::new(root).map_err(|err| format!("invalid workspace root: {err}"))?;
    WorkspaceFs::open(validated).map_err(|err| err.to_string())
}

fn relative_to_root(root: &Path, path: &Path) -> Result<String, String> {
    let rel = path.strip_prefix(root).map_err(|_| {
        format!(
            "path {} is outside the workspace root {}",
            path.display(),
            root.display()
        )
    })?;
    let mut parts = Vec::new();
    for component in rel.components() {
        match component {
            std::path::Component::Normal(part) => {
                let text = part
                    .to_str()
                    .ok_or_else(|| format!("non-UTF-8 path component in {}", path.display()))?;
                parts.push(text.to_owned());
            }
            _ => {
                return Err(format!(
                    "path {} contains unsupported components",
                    path.display()
                ));
            }
        }
    }
    if parts.is_empty() {
        return Err("path is the workspace root, not a file".to_owned());
    }
    Ok(parts.join("/"))
}

/// Reads a workspace text file through the handle-based [`WorkspaceFs`].
///
/// `path` must be inside `root`; the operation is handle-relative and refuses
/// symlink, junction, and swap escapes instead of following them by name.
pub fn read_text_file_in(root: &Path, path: &Path) -> Result<String, String> {
    let fs = open_workspace_fs(root)?;
    let rel = relative_to_root(root, path)?;
    fs.read_text(&rel).map_err(|err| err.to_string())
}

/// Atomically writes inspector editor content through [`WorkspaceFs`].
///
/// `path` must be inside `root`; the write is temp-plus-rename inside the
/// parent directory handle, so hard-linked targets are replaced (link broken)
/// rather than overwritten in place.
pub fn write_text_file_in(root: &Path, path: &Path, content: &str) -> Result<(), String> {
    let fs = open_workspace_fs(root)?;
    let rel = relative_to_root(root, path)?;
    fs.write(&rel, content.as_bytes(), None)
        .map(|_| ())
        .map_err(|err| err.to_string())
}

#[cfg(test)]
mod tests;
