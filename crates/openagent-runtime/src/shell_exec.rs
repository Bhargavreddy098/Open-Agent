//! Host shell and file I/O helpers backing the inspector panel.
//!
//! Feature crates cannot touch `std::fs` or spawn processes directly, so the
//! desktop shell routes inspector terminal, workspace file listing, editor
//! read, and editor write operations here through callback ports wired in
//! `apps/desktop/src/app.rs`.

use crate::policy::baseline_host_env_allowlist;
use crate::process_service::{ProcessError, ProcessRequest, ProcessService};
use crate::workspace_fs::{WorkspaceEntryKind, WorkspaceFs};
use openagent_protocol::policy::{
    EffectivePolicy, HostExecution, NetworkPolicy, PolicyGeneration, SandboxRequirement,
    WorkspaceRoot,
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

/// Runs `cmd` in the host shell at `cwd` through [`ProcessService`], appending
/// exit-code and cwd reporting.
///
/// Applies a 10-minute wall-clock timeout and a 4 MiB combined output cap;
/// spawn, policy, and timeout failures are reported as `stderr` text with a
/// `None` exit code so the panel renders them like any other command failure.
pub fn run_terminal_command(cmd: &str, cwd: &Path) -> TerminalRawOutput {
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
mod tests {
    use super::*;
    use crate::store::new_id;

    fn unique_dir(label: &str) -> Result<PathBuf, String> {
        let dir = std::env::temp_dir().join(format!(
            "openagent-shell-{label}-{}-{}",
            std::process::id(),
            new_id("fx")
        ));
        std::fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
        Ok(dir)
    }

    fn cleanup_dir(dir: &Path) {
        if let Ok(entries) = std::fs::read_dir(dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                let Ok(meta) = std::fs::symlink_metadata(&path) else {
                    continue;
                };
                if meta.file_type().is_symlink() {
                    let points_at_dir = std::fs::metadata(&path).is_ok_and(|m| m.is_dir());
                    let _ = if points_at_dir {
                        std::fs::remove_dir(&path)
                    } else {
                        std::fs::remove_file(&path)
                    };
                } else if meta.is_dir() {
                    cleanup_dir(&path);
                }
            }
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    fn create_dir_link(link: &Path, target: &Path) -> Result<(), String> {
        #[cfg(windows)]
        {
            if std::os::windows::fs::symlink_dir(target, link).is_ok() {
                return Ok(());
            }
            let output = std::process::Command::new("cmd")
                .args([
                    "/C",
                    "mklink",
                    "/J",
                    &link.to_string_lossy(),
                    &target.to_string_lossy(),
                ])
                .output()
                .map_err(|err| {
                    format!("directory symlink failed and mklink /J could not run: {err}")
                })?;
            if output.status.success() {
                Ok(())
            } else {
                Err(format!(
                    "directory symlink failed and mklink /J failed: {}",
                    String::from_utf8_lossy(&output.stderr).trim()
                ))
            }
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(target, link).map_err(|err| err.to_string())
        }
        #[cfg(not(any(windows, unix)))]
        {
            let _ = (link, target);
            Err("directory links unsupported on this platform".to_owned())
        }
    }

    fn create_file_link(link: &Path, target: &Path) -> Result<(), String> {
        #[cfg(windows)]
        {
            std::os::windows::fs::symlink_file(target, link).map_err(|err| err.to_string())
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(target, link).map_err(|err| err.to_string())
        }
        #[cfg(not(any(windows, unix)))]
        {
            let _ = (link, target);
            Err("file links unsupported on this platform".to_owned())
        }
    }

    #[test]
    fn lists_workspace_files_sorted_and_skips_dirs() -> std::io::Result<()> {
        let dir = std::env::temp_dir().join(format!("openagent-files-{}", new_id("fx")));
        std::fs::create_dir_all(dir.join("node_modules/x"))?;
        std::fs::create_dir_all(dir.join("src"))?;
        std::fs::write(dir.join("src/b.rs"), "b")?;
        std::fs::write(dir.join("src/a.rs"), "a")?;
        std::fs::write(dir.join("node_modules/x/index.js"), "x")?;
        std::fs::write(dir.join("README.md"), "r")?;

        let files = list_workspace_files(&dir, 50);
        let rels: Vec<&str> = files.iter().map(|(rel, _)| rel.as_str()).collect();
        assert_eq!(rels, ["README.md", "src/a.rs", "src/b.rs"]);
        assert_eq!(files[0].1, dir.join("README.md"));
        assert_eq!(list_workspace_files(&dir, 2).len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn list_workspace_files_walks_nested_dirs_and_skips_vcs_and_build_dirs() -> Result<(), String> {
        let dir = unique_dir("nested")?;
        std::fs::create_dir_all(dir.join("src/nested")).map_err(|err| err.to_string())?;
        std::fs::create_dir_all(dir.join("target/debug")).map_err(|err| err.to_string())?;
        std::fs::create_dir_all(dir.join(".git/objects")).map_err(|err| err.to_string())?;
        std::fs::write(dir.join("README.md"), "r").map_err(|err| err.to_string())?;
        std::fs::write(dir.join("src/main.rs"), "m").map_err(|err| err.to_string())?;
        std::fs::write(dir.join("src/nested/deep.rs"), "d").map_err(|err| err.to_string())?;
        std::fs::write(dir.join("target/debug/out.bin"), "o").map_err(|err| err.to_string())?;
        std::fs::write(dir.join(".git/objects/abc"), "g").map_err(|err| err.to_string())?;

        let files = list_workspace_files(&dir, 100);
        let rels: Vec<&str> = files.iter().map(|(rel, _)| rel.as_str()).collect();
        assert_eq!(rels, ["README.md", "src/main.rs", "src/nested/deep.rs"]);
        assert_eq!(files[2].1, dir.join("src/nested/deep.rs"));
        assert!(
            files
                .iter()
                .all(|(rel, _)| !rel.starts_with("target/") && !rel.starts_with(".git/"))
        );
        cleanup_dir(&dir);
        Ok(())
    }

    #[test]
    fn list_workspace_files_refuses_links_out_of_workspace() -> Result<(), String> {
        let dir = unique_dir("links")?;
        let root = dir.join("root");
        let outside = dir.join("outside");
        std::fs::create_dir_all(root.join("src")).map_err(|err| err.to_string())?;
        std::fs::create_dir_all(outside.join("outdir")).map_err(|err| err.to_string())?;
        std::fs::write(root.join("src/keep.rs"), "k").map_err(|err| err.to_string())?;
        std::fs::write(outside.join("secret.txt"), "s").map_err(|err| err.to_string())?;
        std::fs::write(outside.join("outdir/leak.txt"), "l").map_err(|err| err.to_string())?;

        create_dir_link(&root.join("linked-dir"), &outside.join("outdir"))?;
        if let Err(err) =
            create_file_link(&root.join("linked-file.txt"), &outside.join("secret.txt"))
        {
            println!("notice: skipping file-link case, cannot create file symlink: {err}");
        }

        let files = list_workspace_files(&root, 100);
        let rels: Vec<&str> = files.iter().map(|(rel, _)| rel.as_str()).collect();
        assert_eq!(rels, ["src/keep.rs"]);
        assert!(
            rels.iter()
                .all(|rel| !rel.contains("linked-dir") && !rel.contains("linked-file"))
        );
        assert!(outside.join("outdir/leak.txt").exists());
        assert!(outside.join("secret.txt").exists());
        cleanup_dir(&root);
        cleanup_dir(&outside);
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn list_workspace_files_sorts_before_applying_limit() -> Result<(), String> {
        let dir = unique_dir("limit")?;
        for rel in ["b.txt", "a.txt", "zeta/c.txt", "alpha/x.txt"] {
            let path = dir.join(rel);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|err| err.to_string())?;
            }
            std::fs::write(&path, rel).map_err(|err| err.to_string())?;
        }

        let all = list_workspace_files(&dir, 50);
        let all_rels: Vec<&str> = all.iter().map(|(rel, _)| rel.as_str()).collect();
        assert_eq!(all_rels, ["a.txt", "alpha/x.txt", "b.txt", "zeta/c.txt"]);

        let limited = list_workspace_files(&dir, 2);
        let limited_rels: Vec<&str> = limited.iter().map(|(rel, _)| rel.as_str()).collect();
        assert_eq!(limited_rels, ["a.txt", "alpha/x.txt"]);
        assert_eq!(limited[1].1, dir.join("alpha/x.txt"));
        assert_eq!(list_workspace_files(&dir, 0).len(), 0);
        assert_eq!(list_workspace_files(&dir.join("missing"), 10).len(), 0);
        cleanup_dir(&dir);
        Ok(())
    }

    #[test]
    fn file_size_bytes_returns_exact_length() -> Result<(), String> {
        let dir = std::env::temp_dir().join(format!(
            "openagent-file-size-{}-{}",
            std::process::id(),
            new_id("sz")
        ));
        std::fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
        let file = dir.join("payload.txt");
        std::fs::write(&file, "twelve bytes").map_err(|err| err.to_string())?;
        let size = file_size_bytes(&file);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(size, 12);
        Ok(())
    }

    #[test]
    fn file_size_bytes_missing_path_is_zero() -> Result<(), String> {
        let dir = std::env::temp_dir().join(format!(
            "openagent-file-size-missing-{}-{}",
            std::process::id(),
            new_id("sz")
        ));
        std::fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
        let missing = dir.join("does-not-exist.bin");
        let size = file_size_bytes(&missing);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(size, 0);
        Ok(())
    }

    #[test]
    fn editor_file_round_trip_preserves_content() {
        let dir = std::env::temp_dir().join(format!("openagent-editor-{}", new_id("ex")));
        let _ = std::fs::create_dir_all(&dir);
        let file = dir.join("note.txt");
        assert!(read_text_file(&file).is_err());
        assert!(write_text_file(&file, "hello\nworld").is_ok());
        assert_eq!(read_text_file(&file).ok().as_deref(), Some("hello\nworld"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn workspace_fs_routed_editor_io_round_trips_and_refuses_escapes() -> std::io::Result<()> {
        let dir = std::env::temp_dir().join(format!("openagent-editor-fs-{}", new_id("fx")));
        let root = dir.join("root");
        let outside = dir.join("outside");
        std::fs::create_dir_all(&root)?;
        std::fs::create_dir_all(&outside)?;
        std::fs::write(outside.join("secret.txt"), "SECRET")?;
        let target = root.join("note.txt");
        assert!(read_text_file_in(&root, &target).is_err());
        assert!(write_text_file_in(&root, &target, "hello\nworld").is_ok());
        assert_eq!(
            read_text_file_in(&root, &target).ok().as_deref(),
            Some("hello\nworld")
        );
        assert_eq!(std::fs::read_to_string(&target)?, "hello\nworld");
        // Paths outside the workspace root are refused even if they exist.
        assert!(read_text_file_in(&root, &outside.join("secret.txt")).is_err());
        assert!(write_text_file_in(&root, &outside.join("injected.txt"), "x").is_err());
        // Traversal is refused by the path validator.
        assert!(
            read_text_file_in(&root, &root.join("..").join("outside").join("secret.txt")).is_err()
        );
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn terminal_command_reports_output_sentinel_and_exit_code() {
        let result = run_terminal_command("echo oa-terminal-ok", &std::env::temp_dir());
        assert_eq!(result.exit_code, Some(0));
        assert!(result.stdout.contains("oa-terminal-ok"));
        assert!(result.stdout.contains(CWD_SENTINEL));
        assert_eq!(result.stderr.trim(), "");
    }
}
