//! Git repository status, worktrees, commits, and workspace file tree models.

use serde::{Deserialize, Serialize};

/// Metadata for a git worktree linked to the repository.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitWorktreeInfo {
    /// Absolute filesystem path of the worktree.
    pub path: String,
    /// Checked-out branch name (or detached label).
    #[serde(default)]
    pub branch: String,
    /// Short HEAD commit hash.
    #[serde(default)]
    pub head: String,
    /// Whether this is the active workspace worktree.
    #[serde(default)]
    pub is_current: bool,
}

/// Summary row for a recent git commit.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitCommitInfo {
    /// Short commit hash.
    pub hash: String,
    /// Commit subject line.
    pub subject: String,
    /// Author name.
    #[serde(default)]
    pub author: String,
    /// Relative commit date string.
    #[serde(default)]
    pub date: String,
}

/// Workspace file tree entry.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct FileNode {
    /// Entry filename.
    pub name: String,
    /// Absolute path.
    pub path: String,
    /// Relative path from workspace root.
    pub relative_path: String,
    /// Entry kind (`"file"` or `"directory"`).
    #[serde(rename = "type")]
    pub kind: String,
    /// Optional git status badge (`M`, `A`, `D`, `?`).
    #[serde(default)]
    pub git_status: Option<String>,
    /// Child entries for directories.
    #[serde(default)]
    pub children: Vec<FileNode>,
}

/// Git change status for a single file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitFileStatus {
    /// Relative path within the repository.
    pub path: String,
    /// Short git status code.
    pub status: String,
    /// Lines added.
    #[serde(default)]
    pub additions: u32,
    /// Lines deleted.
    #[serde(default)]
    pub deletions: u32,
}

/// Git repository status snapshot.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitStatusInfo {
    /// Whether the workspace is inside a git repository.
    #[serde(default)]
    pub is_repo: bool,
    /// Current branch name.
    #[serde(default)]
    pub branch: String,
    /// Short HEAD commit hash.
    #[serde(default)]
    pub head: String,
    /// Commits ahead of upstream.
    #[serde(default)]
    pub ahead: u32,
    /// Commits behind upstream.
    #[serde(default)]
    pub behind: u32,
    /// Changed files in the working tree or index.
    #[serde(default)]
    pub files: Vec<GitFileStatus>,
    /// Linked git worktrees.
    #[serde(default)]
    pub worktrees: Vec<GitWorktreeInfo>,
    /// Recent commits on the active branch.
    #[serde(default)]
    pub commits: Vec<GitCommitInfo>,
}

/// Complete git snapshot rendered by the inspector Review and Worktrees views.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitInspectorSnapshot {
    /// Repository status including branch, changed files, worktrees, and commits.
    #[serde(default)]
    pub status: GitStatusInfo,
    /// Unified working-tree diff text.
    #[serde(default)]
    pub diff: String,
    /// Human-readable error when the folder cannot be inspected as a git repository.
    #[serde(default)]
    pub error: Option<String>,
}
