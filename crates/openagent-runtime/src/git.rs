//! Git repository inspection, diff statistics, commits, staging, and worktree management.

use openagent_protocol::{
    GitCommitInfo, GitFileStatus, GitInspectorSnapshot, GitStatusInfo, GitWorktreeInfo,
};
use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;

/// Reads a rich git repository status snapshot including numstat, commits, and worktrees.
pub fn read_git_status_full(root: &Path) -> GitStatusInfo {
    let Ok(out) = Command::new("git")
        .args(["status", "--short", "--branch"])
        .current_dir(root)
        .output()
    else {
        return GitStatusInfo::default();
    };
    if !out.status.success() {
        return GitStatusInfo::default();
    }

    let text = String::from_utf8_lossy(&out.stdout);
    let mut branch = String::new();
    let mut ahead = 0u32;
    let mut behind = 0u32;
    let mut files = Vec::new();

    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("## ") {
            let (b_part, tracking) = rest.split_once(" [").unwrap_or((rest, ""));
            branch = b_part
                .split("...")
                .next()
                .unwrap_or(b_part)
                .trim()
                .to_owned();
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

/// Reads the full inspector git snapshot, preserving repository error messages.
pub fn read_git_inspector_snapshot(root: &Path) -> GitInspectorSnapshot {
    let Ok(out) = Command::new("git")
        .args(["status", "--short", "--branch"])
        .current_dir(root)
        .output()
    else {
        return GitInspectorSnapshot {
            error: Some("Git executable not available.".to_owned()),
            ..GitInspectorSnapshot::default()
        };
    };
    if !out.status.success() {
        return GitInspectorSnapshot {
            error: Some("Selected folder is not a git repository.".to_owned()),
            ..GitInspectorSnapshot::default()
        };
    }
    let mut status = read_git_status_full(root);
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
    let out = Command::new("git")
        .args(["rev-parse", "--short", "HEAD"])
        .current_dir(root)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let sha = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    (!sha.is_empty()).then_some(sha)
}

/// Returns the combined unified git patch (working tree + staged).
pub fn read_git_diff(root: &Path, staged: bool) -> String {
    let args: &[&str] = if staged {
        &["diff", "--cached", "--no-color"]
    } else {
        &["diff", "--no-color"]
    };
    Command::new("git")
        .args(args)
        .current_dir(root)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default()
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
    let Ok(out) = Command::new("git")
        .args(["worktree", "list", "--porcelain"])
        .current_dir(root)
        .output()
    else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    let canon_root = root
        .canonicalize()
        .ok()
        .map(|p| p.display().to_string().to_lowercase());
    let text = String::from_utf8_lossy(&out.stdout);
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
            current_path = p.trim().to_owned();
        } else if let Some(h) = line.strip_prefix("HEAD ") {
            current_head = h.trim().chars().take(8).collect();
        } else if let Some(b) = line.strip_prefix("branch ") {
            current_branch = b
                .trim()
                .strip_prefix("refs/heads/")
                .unwrap_or(b.trim())
                .to_owned();
        } else if line.trim() == "detached" {
            current_branch = "detached".to_owned();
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
    let Ok(out) = Command::new("git")
        .args(["log", &limit_arg, "--pretty=format:%h\t%s\t%an\t%cr"])
        .current_dir(root)
        .output()
    else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    String::from_utf8_lossy(&out.stdout)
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

fn read_numstat(root: &Path) -> BTreeMap<String, (u32, u32)> {
    let mut map = BTreeMap::new();
    let Ok(out) = Command::new("git")
        .args(["diff", "--numstat"])
        .current_dir(root)
        .output()
    else {
        return map;
    };
    if !out.status.success() {
        return map;
    }
    for line in String::from_utf8_lossy(&out.stdout).lines() {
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

fn run_git_ok(root: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new("git")
        .args(args)
        .current_dir(root)
        .output()
        .map_err(|e| format!("Failed to invoke git: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        return Err(if err.is_empty() {
            format!("git {} failed", args.join(" "))
        } else {
            err
        });
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}
