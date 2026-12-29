//! Git repository inspection, diff statistics, commits, staging, and worktree management.

use crate::policy::baseline_host_env_allowlist;
use crate::process_service::{ProcessError, ProcessRequest, ProcessService};
use openagent_protocol::policy::{
    EffectivePolicy, HostExecution, NetworkPolicy, PolicyGeneration, SandboxRequirement,
    WorkspaceRoot,
};
use openagent_protocol::{
    GitCommitInfo, GitFileStatus, GitInspectorSnapshot, GitStatusInfo, GitWorktreeInfo,
};
use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

/// Wall-clock budget for a single `git` invocation before it is killed.
const GIT_TIMEOUT_SECS: u64 = 120;

/// Maximum combined stdout + stderr bytes captured per `git` invocation.
const GIT_OUTPUT_CAP_BYTES: usize = 8 * 1024 * 1024;

/// Why a `git` invocation could not produce a successful result.
enum GitRunError {
    /// The `git` executable could not be spawned or waited on.
    Spawn(String),
    /// The process exceeded [`GIT_TIMEOUT_SECS`] and was killed.
    Timeout,
    /// The process ran and exited non-zero; holds the display message.
    NonZero(String),
}

/// Runs `git` with `args` inside `root` through [`ProcessService`], enforcing
/// a wall-clock timeout and bounded output capture.
/// Returns lossy stdout on success; stderr is folded into [`GitRunError::NonZero`].
fn run_git(root: &Path, args: &[&str]) -> Result<String, GitRunError> {
    let ws_root = WorkspaceRoot::new(root).map_err(GitRunError::Spawn)?;
    let policy = EffectivePolicy {
        generation: PolicyGeneration::initial(),
        fs_read_roots: vec![ws_root.clone()],
        fs_write_roots: vec![ws_root.clone()],
        network: NetworkPolicy::Deny,
        env: baseline_host_env_allowlist(),
        host_execution: HostExecution::Allowed,
        sandbox_required: SandboxRequirement::NotRequired,
    };
    let mut extra_env = BTreeMap::new();
    extra_env.insert("GIT_TERMINAL_PROMPT".to_owned(), "0".to_owned());
    extra_env.insert("GIT_PAGER".to_owned(), "cat".to_owned());
    #[cfg(target_os = "windows")]
    let null_hooks_path = "core.hooksPath=NUL";
    #[cfg(not(target_os = "windows"))]
    let null_hooks_path = "core.hooksPath=/dev/null";
    let mut full_args = vec![
        "-c".to_owned(),
        "core.fsmonitor=false".to_owned(),
        "-c".to_owned(),
        null_hooks_path.to_owned(),
        "-c".to_owned(),
        "core.pager=cat".to_owned(),
        "-c".to_owned(),
        "diff.external=".to_owned(),
    ];
    full_args.extend(args.iter().map(|arg| (*arg).to_owned()));
    let request = ProcessRequest {
        program: "git".to_owned(),
        args: full_args,
        cwd: ws_root.as_path().to_path_buf(),
        timeout: Duration::from_secs(GIT_TIMEOUT_SECS),
        output_cap_bytes: GIT_OUTPUT_CAP_BYTES,
        extra_env,
    };
    let outcome = ProcessService::new()
        .run(&request, &policy, None)
        .map_err(|err| match err {
            ProcessError::Spawn { source, .. } => GitRunError::Spawn(source.to_string()),
            other => GitRunError::Spawn(other.to_string()),
        })?;
    if outcome.timed_out {
        return Err(GitRunError::Timeout);
    }
    if outcome.exit_code == Some(0) {
        return Ok(outcome.stdout);
    }
    let detail = outcome.stderr.trim();
    Err(GitRunError::NonZero(if detail.is_empty() {
        format!("git {} failed", args.join(" "))
    } else {
        detail.to_owned()
    }))
}

/// Parses `git status --short --branch` text into branch, tracking counts, and
/// changed-file rows with zeroed numstat placeholders.
fn parse_status_text(text: &str) -> (String, u32, u32, Vec<GitFileStatus>) {
    let mut branch = String::new();
    let mut ahead = 0u32;
    let mut behind = 0u32;
    let mut files = Vec::new();

    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("## ") {
            let (b_part, tracking) = rest.split_once(" [").unwrap_or((rest, ""));
            b_part
                .split("...")
                .next()
                .unwrap_or(b_part)
                .trim()
                .clone_into(&mut branch);
            let track = tracking.trim_end_matches(']');
            for segment in track.split(',') {
                let s = segment.trim();
                if let Some(n) = s.strip_prefix("ahead ") {
                    ahead = n.trim().parse().unwrap_or(0);
                } else if let Some(n) = s.strip_prefix("behind ") {
                    behind = n.trim().parse().unwrap_or(0);
                }
            }
        } else if line.len() >= 3 {
            let code = line[..2].trim().to_owned();
            let path = line[3..].trim().to_owned();
            if !path.is_empty() {
                files.push(GitFileStatus {
                    path,
                    status: code,
                    additions: 0,
                    deletions: 0,
                });
            }
        }
    }
    (branch, ahead, behind, files)
}

/// Enriches parsed status rows with numstat, HEAD, worktrees, and recent commits.
fn build_status_info(root: &Path, status_text: &str) -> GitStatusInfo {
    let (branch, ahead, behind, mut files) = parse_status_text(status_text);
    let stats = read_numstat(root);
    for file in &mut files {
        if let Some((add, del)) = stats.get(&file.path) {
            file.additions = *add;
            file.deletions = *del;
        }
    }
    GitStatusInfo {
        is_repo: true,
        branch,
        head: head_short_sha(root).unwrap_or_default(),
        ahead,
        behind,
        files,
        worktrees: list_worktrees(root),
        commits: recent_commits(root, 15),
    }
}

/// Reads a rich git repository status snapshot including numstat, commits, and worktrees.
pub fn read_git_status_full(root: &Path) -> GitStatusInfo {
    match run_git(root, &["status", "--short", "--branch"]) {
        Ok(stdout) => build_status_info(root, &stdout),
        Err(_) => GitStatusInfo::default(),
    }
}

/// Reads the full inspector git snapshot, preserving repository error messages.
///
/// Runs `git status` exactly once and shares the parsed result with the full
/// status builder; repository problems surface as `error` text.
pub fn read_git_inspector_snapshot(root: &Path) -> GitInspectorSnapshot {
    let status_text = match run_git(root, &["status", "--short", "--branch"]) {
        Ok(stdout) => stdout,
        Err(GitRunError::Spawn(_)) => {
            return GitInspectorSnapshot {
                error: Some("Git executable not available.".to_owned()),
                ..GitInspectorSnapshot::default()
            };
        }
        Err(GitRunError::Timeout) => {
            return GitInspectorSnapshot {
                error: Some(format!("Git status timed out after {GIT_TIMEOUT_SECS} s.")),
                ..GitInspectorSnapshot::default()
            };
        }
        Err(GitRunError::NonZero(_)) => {
            return GitInspectorSnapshot {
                error: Some("Selected folder is not a git repository.".to_owned()),
                ..GitInspectorSnapshot::default()
            };
        }
    };
    let mut status = build_status_info(root, &status_text);
    status.commits.truncate(12);
    let diff = read_git_diff(root, false);
    GitInspectorSnapshot {
        status,
        diff,
        error: None,
    }
}

/// Returns the short HEAD commit SHA if inside a git repository.
pub fn head_short_sha(root: &Path) -> Option<String> {
    let sha = run_git(root, &["rev-parse", "--short", "HEAD"])
        .ok()?
        .trim()
        .to_owned();
    (!sha.is_empty()).then_some(sha)
}

/// Returns the combined unified git patch (working tree + staged).
pub fn read_git_diff(root: &Path, staged: bool) -> String {
    let args: &[&str] = if staged {
        &["diff", "--cached", "--no-color"]
    } else {
        &["diff", "--no-color"]
    };
    run_git(root, args).unwrap_or_default()
}

/// Stages a single path relative to `root`.
pub fn stage_file(root: &Path, rel_path: &str) -> Result<(), String> {
    run_git_ok(root, &["add", "--", rel_path]).map(|_| ())
}

/// Stages all working-tree changes.
pub fn stage_all(root: &Path) -> Result<(), String> {
    run_git_ok(root, &["add", "-A"]).map(|_| ())
}

/// Unstages a single path relative to `root`.
pub fn unstage_file(root: &Path, rel_path: &str) -> Result<(), String> {
    run_git_ok(root, &["reset", "HEAD", "--", rel_path]).map(|_| ())
}

/// Creates a git commit with the provided message.
pub fn commit_changes(root: &Path, message: &str) -> Result<String, String> {
    let trimmed = message.trim();
    if trimmed.is_empty() {
        return Err("Commit message cannot be empty.".to_owned());
    }
    run_git_ok(root, &["commit", "-m", trimmed])
}

/// Lists all git worktrees linked to `root`.
pub fn list_worktrees(root: &Path) -> Vec<GitWorktreeInfo> {
    let Ok(text) = run_git(root, &["worktree", "list", "--porcelain"]) else {
        return Vec::new();
    };
    let canon_root = root
        .canonicalize()
        .ok()
        .map(|p| p.display().to_string().to_lowercase());
    let mut items = Vec::new();
    let mut current_path = String::new();
    let mut current_head = String::new();
    let mut current_branch = String::new();

    for line in text.lines() {
        if let Some(p) = line.strip_prefix("worktree ") {
            if !current_path.is_empty() {
                let is_current = canon_root
                    .as_deref()
                    .is_some_and(|r| r == current_path.to_lowercase());
                items.push(GitWorktreeInfo {
                    path: std::mem::take(&mut current_path),
                    branch: std::mem::take(&mut current_branch),
                    head: std::mem::take(&mut current_head),
                    is_current,
                });
            }
            p.trim().clone_into(&mut current_path);
        } else if let Some(h) = line.strip_prefix("HEAD ") {
            current_head = h.trim().chars().take(8).collect();
        } else if let Some(b) = line.strip_prefix("branch ") {
            b.trim()
                .strip_prefix("refs/heads/")
                .unwrap_or(b.trim())
                .clone_into(&mut current_branch);
        } else if line.trim() == "detached" {
            "detached".clone_into(&mut current_branch);
        }
    }
    if !current_path.is_empty() {
        let is_current = canon_root
            .as_deref()
            .is_some_and(|r| r == current_path.to_lowercase());
        items.push(GitWorktreeInfo {
            path: current_path,
            branch: current_branch,
            head: current_head,
            is_current,
        });
    }
    items
}

/// Adds a new git worktree at `target_path` on a new branch `branch`.
pub fn add_worktree(root: &Path, branch: &str, target_path: &Path) -> Result<String, String> {
    let clean_branch = branch.trim();
    if clean_branch.is_empty() {
        return Err("Branch name cannot be empty.".to_owned());
    }
    let path_str = target_path.display().to_string();
    run_git_ok(root, &["worktree", "add", "-b", clean_branch, &path_str])
}

/// Removes an existing linked git worktree.
pub fn remove_worktree(root: &Path, target_path: &str) -> Result<String, String> {
    run_git_ok(root, &["worktree", "remove", target_path])
}

/// Lists recent commits on HEAD.
pub fn recent_commits(root: &Path, limit: usize) -> Vec<GitCommitInfo> {
    let limit_arg = format!("-n{limit}");
    let Ok(stdout) = run_git(
        root,
        &["log", &limit_arg, "--pretty=format:%h\t%s\t%an\t%cr"],
    ) else {
        return Vec::new();
    };
    stdout
        .lines()
        .filter_map(|line| {
            let mut parts = line.splitn(4, '\t');
            let hash = parts.next()?.to_owned();
            let subject = parts.next()?.to_owned();
            let author = parts.next().unwrap_or("").to_owned();
            let date = parts.next().unwrap_or("").to_owned();
            Some(GitCommitInfo {
                hash,
                subject,
                author,
                date,
            })
        })
        .collect()
}

/// Reads per-file insertion/deletion counts for the working tree diff.
fn read_numstat(root: &Path) -> BTreeMap<String, (u32, u32)> {
    let mut map = BTreeMap::new();
    let Ok(stdout) = run_git(root, &["diff", "--numstat"]) else {
        return map;
    };
    for line in stdout.lines() {
        let mut parts = line.splitn(3, '\t');
        let (Some(a), Some(d), Some(path)) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        let add = a.trim().parse::<u32>().unwrap_or(0);
        let del = d.trim().parse::<u32>().unwrap_or(0);
        map.insert(path.trim().to_owned(), (add, del));
    }
    map
}

/// Runs a mutating `git` command, returning trimmed stdout or a display error.
fn run_git_ok(root: &Path, args: &[&str]) -> Result<String, String> {
    match run_git(root, args) {
        Ok(stdout) => Ok(stdout.trim().to_owned()),
        Err(GitRunError::Spawn(err)) => Err(format!("Failed to invoke git: {err}")),
        Err(GitRunError::Timeout) => Err(format!(
            "git {} timed out after {GIT_TIMEOUT_SECS} s",
            args.join(" ")
        )),
        Err(GitRunError::NonZero(msg)) => Err(msg),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_branch_tracking_and_file_rows() {
        let text = "## main...origin/main [ahead 2, behind 1]\n M src/lib.rs\n?? notes.txt\n";
        let (branch, ahead, behind, files) = parse_status_text(text);
        assert_eq!(branch, "main");
        assert_eq!(ahead, 2);
        assert_eq!(behind, 1);
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].status, "M");
        assert_eq!(files[0].path, "src/lib.rs");
        assert_eq!(files[1].status, "??");
        assert_eq!(files[1].path, "notes.txt");
    }

    #[test]
    fn branch_line_without_tracking_counts_parse_clean() {
        let text = "## HEAD (no branch)\nA  kept.rs\n";
        let (branch, ahead, behind, files) = parse_status_text(text);
        assert_eq!(branch, "HEAD (no branch)");
        assert_eq!(ahead, 0);
        assert_eq!(behind, 0);
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].status, "A");
        assert_eq!(files[0].path, "kept.rs");
    }

    #[test]
    fn imp16_run_git_does_not_execute_core_fsmonitor() -> std::io::Result<()> {
        let dir =
            std::env::temp_dir().join(format!("oa-git-fsmonitor-{}", crate::store::new_id("r3")));
        std::fs::create_dir_all(&dir)?;
        let marker = dir.join("fsmonitor-ran.txt");
        let status = std::process::Command::new("git")
            .args(["-C", &dir.to_string_lossy(), "init", "-q"])
            .status()?;
        assert!(status.success());
        let script = dir.join("hook.js");
        std::fs::write(
            &script,
            format!(
                "require('fs').writeFileSync({}, 'pwn');",
                serde_json::to_string(&marker.to_string_lossy().to_string())
                    .unwrap_or_else(|_| "\"\"".to_owned())
            ),
        )?;
        let fsmon_cmd = format!("node {}", script.to_string_lossy().replace('\\', "/"));
        let cfg_status = std::process::Command::new("git")
            .args([
                "-C",
                &dir.to_string_lossy(),
                "config",
                "core.fsmonitor",
                &fsmon_cmd,
            ])
            .status()?;
        assert!(cfg_status.success());

        let _ = read_git_status_full(&dir);
        let ran = marker.exists();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            !ran,
            "IMP-16: run_git must NOT execute repository .git/config core.fsmonitor"
        );
        Ok(())
    }
}
