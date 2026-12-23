//! Change origins, hash-guarded diff review, and hunk apply (refactor-plan Phase 7).
//!
//! Every review item is a [`FileChange`] carrying the workspace-relative
//! `path`, a [`FileChangeKind`], the SHA-256 hashes of the bytes before
//! (`base_hash`) and after (`observed_hash`) the change, the [`ChangeOrigin`]
//! that produced it, and line-level [`Hunk`]s preserving exact line endings.
//! An absent file is represented by `None`; an existing empty file hashes to
//! the SHA-256 of zero bytes.
//!
//! Everything in this module is pure and IO-free: parsing, snapshot
//! attribution, hunk application, and revert operate on caller-supplied bytes
//! and maps. Callers that persist bytes must run applied reverts through the
//! recovery transaction layer, and never write a conflict report wholesale.
//!
//! # Safety model
//!
//! - [`FileChange::apply_checked`] requires the current bytes to hash to
//!   `base_hash`, matches every hunk by exact context, and verifies the result
//!   hashes to `observed_hash`.
//! - [`FileChange::revert_checked`] requires the current bytes to hash to
//!   `observed_hash`; a user or external edit after the observed version is
//!   refused with [`ReviewError::StaleObserved`].
//! - [`FileChange::apply_hunks`] and [`FileChange::revert_hunks`] split mixed
//!   user/agent edits per hunk: clean hunks are applied, conflicting hunks are
//!   left untouched, and a detailed [`ApplyReport`] is returned. They never
//!   replace the whole file on a hash mismatch.
//! - [`diff_snapshots`] compares before/after snapshots with no git
//!   assumptions, attributes every difference to an explicit origin, detects
//!   renames (exact content first, then line similarity), and distinguishes
//!   adds, edits, and deletes. [`detect_external_changes`] attributes unknown
//!   snapshot differences to [`ChangeOrigin::External`].

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

/// Minimum line similarity percentage for heuristic rename pairing in
/// [`diff_snapshots`] when content was edited during a move.
const RENAME_SIMILARITY_PERCENT: usize = 60;

/// Number of unchanged context lines included around each generated hunk.
const DIFF_CONTEXT_LINES: usize = 3;

/// Returns the lowercase hex SHA-256 digest of `bytes`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex
}

fn hash_option(bytes: Option<&[u8]>) -> Option<String> {
    bytes.map(sha256_hex)
}

/// Who wrote a change to a workspace file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ChangeOrigin {
    /// An explicit save from the built-in editor or another user action.
    UserEditor,
    /// A mutation made by an agent tool call.
    AgentTool {
        /// Identifier of the agent run that invoked the tool.
        run_id: String,
        /// Identifier of the tool call within that run.
        tool_call_id: String,
    },
    /// A mutation made by a spawned subagent run.
    Subagent {
        /// Identifier of the subagent run.
        run_id: String,
    },
    /// A change no known session writer claimed.
    External,
    /// A git operation such as checkout, merge, reset, or staging.
    Git,
}

impl ChangeOrigin {
    /// Returns true when this origin is an agent tool or subagent run.
    pub fn is_agent(&self) -> bool {
        matches!(self, Self::AgentTool { .. } | Self::Subagent { .. })
    }

    /// Returns true when review must treat this origin as a user or external
    /// writer whose bytes are never overwritten by an agent revert.
    pub fn is_user_or_external(&self) -> bool {
        matches!(self, Self::UserEditor | Self::External)
    }
}

/// The structural kind of a file change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FileChangeKind {
    /// The file did not exist before the change.
    Added,
    /// The file existed before and after with changed bytes.
    Modified,
    /// The file was removed.
    Deleted,
    /// The file moved from the `from` path to the change's `path`.
    Renamed {
        /// Previous workspace-relative path.
        from: String,
    },
}

/// One line inside a unified-diff hunk, preserving exact bytes and line ending.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HunkLine {
    /// Unchanged context line present in both old and new bytes.
    Context(Vec<u8>),
    /// Line added in the new bytes.
    Added(Vec<u8>),
    /// Line removed from the old bytes.
    Removed(Vec<u8>),
}

impl HunkLine {
    /// Returns the exact line bytes, including any line terminator.
    pub fn bytes(&self) -> &[u8] {
        match self {
            Self::Context(bytes) | Self::Added(bytes) | Self::Removed(bytes) => bytes,
        }
    }

    fn bytes_mut(&mut self) -> &mut Vec<u8> {
        match self {
            Self::Context(bytes) | Self::Added(bytes) | Self::Removed(bytes) => bytes,
        }
    }
}

/// A line-level unified-diff hunk.
///
/// Starts are 1-based line numbers as in `@@ -old_start,old_len
/// +new_start,new_len @@`. As in unified diff, a zero-length range stores the
/// line count before the insertion point (so `old_start == 0` means insert at
/// the beginning of the file).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Hunk {
    /// First old line number, or the number of old lines before a pure insertion.
    pub old_start: usize,
    /// Number of old lines (context plus removed).
    pub old_len: usize,
    /// First new line number, or the number of new lines before a pure deletion.
    pub new_start: usize,
    /// Number of new lines (context plus added).
    pub new_len: usize,
    /// Ordered context, removed, and added lines.
    pub lines: Vec<HunkLine>,
}

impl Hunk {
    /// Validates that the header counts match the contained lines.
    pub fn validate(&self) -> Result<(), ReviewError> {
        let mut old_count = 0usize;
        let mut new_count = 0usize;
        for line in &self.lines {
            match line {
                HunkLine::Context(_) => {
                    old_count = old_count.saturating_add(1);
                    new_count = new_count.saturating_add(1);
                }
                HunkLine::Added(_) => new_count = new_count.saturating_add(1),
                HunkLine::Removed(_) => old_count = old_count.saturating_add(1),
            }
        }
        if old_count != self.old_len || new_count != self.new_len {
            return Err(ReviewError::InvalidHunk(format!(
                "hunk header declares -{},{} +{},{} but contains -{old_count} +{new_count} lines",
                self.old_start, self.old_len, self.new_start, self.new_len
            )));
        }
        Ok(())
    }
}

/// A review item for a single workspace file path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileChange {
    /// Workspace-relative path after the change (or the old path when deleted).
    pub path: String,
    /// Whether the path was added, modified, deleted, or renamed.
    pub kind: FileChangeKind,
    /// SHA-256 hex hash of the bytes before the change, or `None` if absent.
    pub base_hash: Option<String>,
    /// SHA-256 hex hash of the bytes after the change, or `None` if deleted.
    pub observed_hash: Option<String>,
    /// Writer that produced this change.
    pub origin: ChangeOrigin,
    /// Line-level hunks transforming base bytes into observed bytes.
    pub hunks: Vec<Hunk>,
}

impl FileChange {
    /// Builds a change from explicit before/after bytes, computing hashes and
    /// line-level hunks. No filesystem or git access is performed.
    pub fn from_bytes(
        path: impl Into<String>,
        kind: FileChangeKind,
        base: Option<&[u8]>,
        observed: Option<&[u8]>,
        origin: ChangeOrigin,
    ) -> Self {
        let hunks = diff_hunks(base.unwrap_or(&[]), observed.unwrap_or(&[]));
        Self {
            path: path.into(),
            kind,
            base_hash: hash_option(base),
            observed_hash: hash_option(observed),
            origin,
            hunks,
        }
    }

    /// Builds a change from a unified diff for one file and the before/after
    /// bytes. Hunks are parsed from `diff`; hashes are computed from the bytes.
    pub fn from_unified_diff(
        path: impl Into<String>,
        kind: FileChangeKind,
        base: Option<&[u8]>,
        observed: Option<&[u8]>,
        origin: ChangeOrigin,
        diff: &[u8],
    ) -> Result<Self, ReviewError> {
        let hunks = parse_hunks(diff)?;
        Ok(Self {
            path: path.into(),
            kind,
            base_hash: hash_option(base),
            observed_hash: hash_option(observed),
            origin,
            hunks,
        })
    }

    /// Builds a change from a single-file git-style diff, inferring path and
    /// kind (`Added`, `Deleted`, `Renamed { from }`, or `Modified`) from the
    /// diff headers.
    pub fn from_git_diff(
        diff: &[u8],
        base: Option<&[u8]>,
        observed: Option<&[u8]>,
        origin: ChangeOrigin,
    ) -> Result<Self, ReviewError> {
        let mut files = parse_git_diff(diff)?;
        if files.len() != 1 {
            return Err(ReviewError::InvalidDiff(format!(
                "expected a single-file diff, found {} files",
                files.len()
            )));
        }
        let Some(file) = files.pop() else {
            return Err(ReviewError::InvalidDiff(
                "diff contained no file entries".to_owned(),
            ));
        };
        Ok(Self {
            path: file.path,
            kind: file.kind,
            base_hash: hash_option(base),
            observed_hash: hash_option(observed),
            origin,
            hunks: file.hunks,
        })
    }

    /// Returns the previous path for a renamed change.
    pub fn rename_from(&self) -> Option<&str> {
        match &self.kind {
            FileChangeKind::Renamed { from } => Some(from),
            _ => None,
        }
    }

    /// Applies the change to `current` with strict hash and context guards.
    ///
    /// Returns `None` when the result is file deletion, otherwise the exact
    /// resulting bytes. Stale base bytes, conflicting context, or a result that
    /// does not hash to `observed_hash` are rejected without writing anything.
    pub fn apply_checked(&self, current: Option<&[u8]>) -> Result<Option<Vec<u8>>, ReviewError> {
        self.checked_operation(current, true)
    }

    /// Reverts the change on `current` under a strict observed-hash guard.
    ///
    /// Refuses with [`ReviewError::StaleObserved`] unless the current bytes
    /// still hash to `observed_hash`, so user or external edits after the
    /// observed version are never overwritten. Returns `None` when the revert
    /// restores absence (for example reverting an added file).
    pub fn revert_checked(&self, current: Option<&[u8]>) -> Result<Option<Vec<u8>>, ReviewError> {
        self.checked_operation(current, false)
    }

    /// Reverts an agent-origin change under the strict observed-hash guard.
    ///
    /// Returns [`ReviewError::NotAgentOrigin`] for user, external, or git
    /// origins.
    pub fn revert_agent_checked(
        &self,
        current: Option<&[u8]>,
    ) -> Result<Option<Vec<u8>>, ReviewError> {
        if !self.origin.is_agent() {
            return Err(ReviewError::NotAgentOrigin(self.origin.clone()));
        }
        self.revert_checked(current)
    }

    /// Applies hunt-by-hunk against `current`, returning clean applications and
    /// conflict details for the rest.
    ///
    /// This is the mixed-edit path: clean hunks are applied in order, hunks
    /// whose old context does not match are left untouched, and the whole file
    /// is never replaced on a hash mismatch. Check [`ApplyReport::complete`] to
    /// know whether the result is a full, hash-verified forward apply.
    pub fn apply_hunks(&self, current: Option<&[u8]>) -> Result<ApplyReport, ReviewError> {
        self.run_partial(current, true)
    }

    /// Reverts hunk-by-hunk against `current`, leaving conflicting hunks and
    /// user/external edits untouched.
    ///
    /// Use [`Self::revert_checked`] when the whole file must still match
    /// `observed_hash`; use this method to split mixed user and agent changes
    /// per hunk and inspect the returned conflict details.
    pub fn revert_hunks(&self, current: Option<&[u8]>) -> Result<ApplyReport, ReviewError> {
        self.run_partial(current, false)
    }

    fn checked_operation(
        &self,
        current: Option<&[u8]>,
        forward: bool,
    ) -> Result<Option<Vec<u8>>, ReviewError> {
        for hunk in &self.hunks {
            hunk.validate()?;
        }
        let actual = hash_option(current);
        if forward {
            if actual != self.base_hash {
                return Err(ReviewError::StaleBase {
                    expected: self.base_hash.clone(),
                    actual,
                });
            }
        } else if actual != self.observed_hash {
            return Err(ReviewError::StaleObserved {
                expected: self.observed_hash.clone(),
                actual,
            });
        }
        let report = self.run_partial(current, forward)?;
        if let Some(conflict) = report.conflicts.first() {
            return Err(ReviewError::HunkConflict {
                hunk_index: conflict.hunk_index,
                reason: conflict.reason,
            });
        }
        if let Some(mismatch) = report.result_hash_mismatch {
            return Err(ReviewError::ResultHashMismatch {
                expected: mismatch.expected,
                actual: mismatch.actual,
            });
        }
        Ok(report.bytes)
    }

    fn run_partial(
        &self,
        current: Option<&[u8]>,
        forward: bool,
    ) -> Result<ApplyReport, ReviewError> {
        for hunk in &self.hunks {
            hunk.validate()?;
        }
        let (precondition, target) = if forward {
            (&self.base_hash, &self.observed_hash)
        } else {
            (&self.observed_hash, &self.base_hash)
        };
        let actual_hash = hash_option(current);
        let input_hash_mismatch = if actual_hash == *precondition {
            None
        } else {
            Some(HashMismatch {
                expected: (*precondition).clone(),
                actual: actual_hash,
            })
        };
        let mut lines: Vec<Vec<u8>> = match current {
            Some(bytes) => split_lines(bytes).into_iter().map(Vec::from).collect(),
            None => Vec::new(),
        };
        let mut applied_hunks = Vec::new();
        let mut conflicts = Vec::new();
        let structural_ok = current.is_some() == precondition.is_some();
        if structural_ok {
            if forward {
                forward_hunks(&mut lines, &self.hunks, &mut applied_hunks, &mut conflicts);
            } else {
                reverse_hunks(&mut lines, &self.hunks, &mut applied_hunks, &mut conflicts);
            }
        } else {
            for index in 0..self.hunks.len() {
                conflicts.push(HunkConflict {
                    hunk_index: index,
                    reason: HunkConflictReason::WholeFileMismatch,
                });
            }
        }
        let all_applied = conflicts.is_empty() && applied_hunks.len() == self.hunks.len();
        let guard_ok = input_hash_mismatch.is_none();
        let raw = lines_to_bytes(&lines);
        let result_bytes: Option<Vec<u8>> = if guard_ok && all_applied {
            if target.is_none() { None } else { Some(raw) }
        } else if applied_hunks.is_empty() {
            current.map(Vec::from)
        } else {
            Some(raw)
        };
        let result_hash = hash_option(result_bytes.as_deref());
        let result_hash_mismatch = if result_hash == *target {
            None
        } else {
            Some(HashMismatch {
                expected: (*target).clone(),
                actual: result_hash,
            })
        };
        let complete = guard_ok && all_applied && result_hash_mismatch.is_none();
        Ok(ApplyReport {
            bytes: result_bytes,
            applied_hunks,
            conflicts,
            input_hash_mismatch,
            result_hash_mismatch,
            complete,
        })
    }
}

/// A single-file entry parsed from a git-style unified diff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnifiedDiffFile {
    /// Old path without the `a/` prefix, or `None` if created in this diff.
    pub old_path: Option<String>,
    /// New path without the `b/` prefix, or `None` if deleted in this diff.
    pub new_path: Option<String>,
    /// Primary workspace-relative path for the review item.
    pub path: String,
    /// Kind inferred from `new file mode`, `deleted file mode`, and rename headers.
    pub kind: FileChangeKind,
    /// Parsed hunks (empty for binary or pure-rename diffs).
    pub hunks: Vec<Hunk>,
    /// True when the entry is a binary diff.
    pub binary: bool,
}

/// A hash guard or context conflict encountered while applying or reverting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HunkConflictReason {
    /// No location in the current bytes matched the hunk's required lines.
    ContextMismatch,
    /// Multiple equally near locations matched, so placement would be ambiguous.
    AmbiguousContext,
    /// The file presence (absent versus present) contradicted the guard hash,
    /// so no hunk-level split was attempted.
    WholeFileMismatch,
}

/// Details for one hunk that could not be applied cleanly.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HunkConflict {
    /// Zero-based index of the conflicting hunk in [`FileChange::hunks`].
    pub hunk_index: usize,
    /// Why the hunk was left untouched.
    pub reason: HunkConflictReason,
}

/// An expected hash and the actual hash that differed from it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HashMismatch {
    /// Hash required by the guard or operation target.
    pub expected: Option<String>,
    /// Hash actually observed.
    pub actual: Option<String>,
}

/// Result of per-hunk apply or revert, including partial mixed-edit reports.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyReport {
    /// Resulting bytes after applying every clean hunk, or `None` for deletion.
    pub bytes: Option<Vec<u8>>,
    /// Indices of hunks that applied cleanly, in ascending order.
    pub applied_hunks: Vec<usize>,
    /// Hunks left untouched because their context did not match.
    pub conflicts: Vec<HunkConflict>,
    /// Present when input bytes did not match the operation's precondition hash.
    pub input_hash_mismatch: Option<HashMismatch>,
    /// Present when the resulting bytes do not hash to the expected target.
    pub result_hash_mismatch: Option<HashMismatch>,
    /// True only when the guard passed, every hunk applied, and the target hash matched.
    pub complete: bool,
}

/// Error from diff parsing, hunk validation, hash guards, or hunk apply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReviewError {
    /// Diff text could not be parsed as a unified diff.
    InvalidDiff(String),
    /// A hunk header, line list, or marker was malformed.
    InvalidHunk(String),
    /// Forward apply required current bytes to hash to `base_hash`.
    StaleBase {
        /// Expected base hash, or `None` when the base was absent.
        expected: Option<String>,
        /// Actual current hash, or `None` when the file is absent.
        actual: Option<String>,
    },
    /// Revert required current bytes to hash to `observed_hash`.
    StaleObserved {
        /// Expected observed hash, or `None` when the observed file was absent.
        expected: Option<String>,
        /// Actual current hash, or `None` when the file is absent.
        actual: Option<String>,
    },
    /// A hunk could not be applied at an unambiguous matching context.
    HunkConflict {
        /// Zero-based index of the conflicting hunk.
        hunk_index: usize,
        /// Why the hunk did not match.
        reason: HunkConflictReason,
    },
    /// Applying or reverting all hunks did not produce the recorded target hash.
    ResultHashMismatch {
        /// Expected target hash, or `None` when the target is absence.
        expected: Option<String>,
        /// Actual result hash, or `None` when the result is absence.
        actual: Option<String>,
    },
    /// Strict agent revert was requested for a non-agent origin.
    NotAgentOrigin(ChangeOrigin),
}

impl fmt::Display for ReviewError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidDiff(message) => write!(f, "invalid unified diff: {message}"),
            Self::InvalidHunk(message) => write!(f, "invalid hunk: {message}"),
            Self::StaleBase { expected, actual } => write!(
                f,
                "apply refused: base hash {expected:?} does not match current hash {actual:?}"
            ),
            Self::StaleObserved { expected, actual } => write!(
                f,
                "revert refused: observed hash {expected:?} does not match current hash {actual:?}"
            ),
            Self::HunkConflict { hunk_index, reason } => {
                write!(f, "hunk {hunk_index} conflict: {reason:?}")
            }
            Self::ResultHashMismatch { expected, actual } => write!(
                f,
                "result hash {actual:?} does not match expected {expected:?}"
            ),
            Self::NotAgentOrigin(origin) => {
                write!(f, "revert refused for non-agent origin {origin:?}")
            }
        }
    }
}

impl std::error::Error for ReviewError {}

/// In-memory workspace snapshot keyed by workspace-relative path.
pub type Snapshot = BTreeMap<String, Vec<u8>>;

/// Compares two snapshots and attributes every difference to `origin`.
///
/// Added, modified, and deleted paths are detected directly from the maps.
/// Exact-content renames and high-similarity renames (line overlap of at least
/// [`RENAME_SIMILARITY_PERCENT`]) are emitted as
/// [`FileChangeKind::Renamed`] with hunks for any content edits. No git
/// metadata, repository root, or filesystem access is required.
pub fn diff_snapshots(
    before: &Snapshot,
    after: &Snapshot,
    origin: ChangeOrigin,
) -> Vec<FileChange> {
    let paths: BTreeSet<&String> = before.keys().chain(after.keys()).collect();
    let mut changes = Vec::new();
    let mut added: Vec<(&str, &[u8])> = Vec::new();
    let mut deleted: Vec<(&str, &[u8])> = Vec::new();
    for path in paths {
        match (before.get(path), after.get(path)) {
            (None, Some(after_bytes)) => {
                added.push((path.as_str(), after_bytes.as_slice()));
            }
            (Some(before_bytes), None) => {
                deleted.push((path.as_str(), before_bytes.as_slice()));
            }
            (Some(before_bytes), Some(after_bytes)) if before_bytes != after_bytes => {
                changes.push(FileChange::from_bytes(
                    path.clone(),
                    FileChangeKind::Modified,
                    Some(before_bytes.as_slice()),
                    Some(after_bytes.as_slice()),
                    origin.clone(),
                ));
            }
            _ => {}
        }
    }

    let mut used_deleted = vec![false; deleted.len()];
    let mut unmatched_added: Vec<(&str, &[u8])> = Vec::new();

    for (add_path, add_bytes) in added {
        let exact = deleted
            .iter()
            .enumerate()
            .find(|(index, (_, del_bytes))| !used_deleted[*index] && *del_bytes == add_bytes);
        if let Some((index, (del_path, del_bytes))) = exact {
            used_deleted[index] = true;
            changes.push(FileChange::from_bytes(
                add_path.to_owned(),
                FileChangeKind::Renamed {
                    from: (*del_path).to_owned(),
                },
                Some(*del_bytes),
                Some(add_bytes),
                origin.clone(),
            ));
        } else {
            unmatched_added.push((add_path, add_bytes));
        }
    }

    for (add_path, add_bytes) in unmatched_added {
        let mut best: Option<(usize, usize)> = None;
        for (index, (_, del_bytes)) in deleted.iter().enumerate() {
            if used_deleted[index] {
                continue;
            }
            let score = similarity_percent(del_bytes, add_bytes);
            if score < RENAME_SIMILARITY_PERCENT {
                continue;
            }
            let improves = match best {
                Some((_, best_score)) => score > best_score,
                None => true,
            };
            if improves {
                best = Some((index, score));
            }
        }
        if let Some((index, _)) = best {
            used_deleted[index] = true;
            let (del_path, del_bytes) = deleted[index];
            changes.push(FileChange::from_bytes(
                add_path.to_owned(),
                FileChangeKind::Renamed {
                    from: del_path.to_owned(),
                },
                Some(del_bytes),
                Some(add_bytes),
                origin.clone(),
            ));
        } else {
            changes.push(FileChange::from_bytes(
                add_path.to_owned(),
                FileChangeKind::Added,
                None,
                Some(add_bytes),
                origin.clone(),
            ));
        }
    }

    for (index, (del_path, del_bytes)) in deleted.iter().enumerate() {
        if !used_deleted[index] {
            changes.push(FileChange::from_bytes(
                (*del_path).to_owned(),
                FileChangeKind::Deleted,
                Some(*del_bytes),
                None,
                origin.clone(),
            ));
        }
    }
    changes.sort_by(|left, right| left.path.cmp(&right.path));
    drop(origin);
    changes
}

/// Attributes every difference between an expected snapshot and the current
/// snapshot to [`ChangeOrigin::External`].
///
/// Use this after an agent run when the current workspace differs from the
/// workspace state the run was expected to leave behind: unknown differences
/// are external edits (or user edits made outside the tracked editor flow).
pub fn detect_external_changes(expected: &Snapshot, current: &Snapshot) -> Vec<FileChange> {
    diff_snapshots(expected, current, ChangeOrigin::External)
}

/// Parses a git-style unified diff into hunks only.
///
/// Accepts either a bare `---`/`+++`/`@@` diff or a full `diff --git` entry.
/// Returns an error when the input contains more than one file; use
/// [`parse_git_diff`] to inspect multi-file diffs.
pub fn parse_hunks(diff: &[u8]) -> Result<Vec<Hunk>, ReviewError> {
    let mut files = parse_git_diff(diff)?;
    if files.len() > 1 {
        return Err(ReviewError::InvalidDiff(format!(
            "expected a single-file diff, found {} files",
            files.len()
        )));
    }
    Ok(files.pop().map(|file| file.hunks).unwrap_or_default())
}

struct ActiveHunk {
    hunk: Hunk,
    old_seen: usize,
    new_seen: usize,
}

impl ActiveHunk {
    fn new(hunk: Hunk) -> Self {
        Self {
            hunk,
            old_seen: 0,
            new_seen: 0,
        }
    }

    fn complete(&self) -> bool {
        self.old_seen == self.hunk.old_len && self.new_seen == self.hunk.new_len
    }

    fn mark_no_newline(&mut self) -> Result<(), ReviewError> {
        let Some(line) = self.hunk.lines.last_mut() else {
            return Err(ReviewError::InvalidHunk(
                "'\\ No newline at end of file' marker has no preceding line".to_owned(),
            ));
        };
        let bytes = line.bytes_mut();
        if bytes.last() == Some(&b'\n') {
            let _ = bytes.pop();
            Ok(())
        } else {
            Err(ReviewError::InvalidHunk(
                "'\\ No newline at end of file' marker follows a line without a terminator"
                    .to_owned(),
            ))
        }
    }
}

struct FileBuilder {
    old_path: Option<String>,
    new_path: Option<String>,
    old_seen: bool,
    new_seen: bool,
    old_null: bool,
    new_null: bool,
    rename_from: Option<String>,
    rename_to: Option<String>,
    is_new: bool,
    is_deleted: bool,
    binary: bool,
    hunks: Vec<Hunk>,
}

impl FileBuilder {
    fn new() -> Self {
        Self {
            old_path: None,
            new_path: None,
            old_seen: false,
            new_seen: false,
            old_null: false,
            new_null: false,
            rename_from: None,
            rename_to: None,
            is_new: false,
            is_deleted: false,
            binary: false,
            hunks: Vec::new(),
        }
    }
}

fn ensure_builder(builder: &mut Option<FileBuilder>) -> &mut FileBuilder {
    builder.get_or_insert_with(FileBuilder::new)
}

fn finalize_file(
    builder: &mut Option<FileBuilder>,
    files: &mut Vec<UnifiedDiffFile>,
) -> Result<(), ReviewError> {
    let Some(mut current) = builder.take() else {
        return Ok(());
    };
    let has_any = current.old_seen
        || current.new_seen
        || current.rename_from.is_some()
        || current.rename_to.is_some()
        || current.is_new
        || current.is_deleted
        || current.binary
        || !current.hunks.is_empty();
    if !has_any {
        return Ok(());
    }
    let kind = if let Some(from) = current.rename_from.take() {
        if current.rename_to.is_none() {
            return Err(ReviewError::InvalidDiff(
                "rename header is missing its destination".to_owned(),
            ));
        }
        FileChangeKind::Renamed { from }
    } else if current.is_new || current.old_null {
        FileChangeKind::Added
    } else if current.is_deleted || current.new_null {
        FileChangeKind::Deleted
    } else {
        FileChangeKind::Modified
    };
    let old_path = if current.old_null {
        None
    } else {
        current.old_path.take()
    };
    let new_path = if current.new_null {
        None
    } else {
        current.new_path.take()
    };
    let path = match &kind {
        FileChangeKind::Added => new_path.clone().or_else(|| old_path.clone()),
        FileChangeKind::Deleted => old_path.clone().or_else(|| new_path.clone()),
        FileChangeKind::Renamed { .. } => current
            .rename_to
            .take()
            .or_else(|| new_path.clone())
            .or_else(|| old_path.clone()),
        FileChangeKind::Modified => new_path.clone().or_else(|| old_path.clone()),
    };
    let Some(path) = path else {
        return Err(ReviewError::InvalidDiff(
            "diff entry does not name a file path".to_owned(),
        ));
    };
    files.push(UnifiedDiffFile {
        old_path,
        new_path,
        path,
        kind,
        hunks: current.hunks,
        binary: current.binary,
    });
    Ok(())
}

fn strip_line_ending(line: &[u8]) -> &[u8] {
    let line = line.strip_suffix(b"\n").unwrap_or(line);
    line.strip_suffix(b"\r").unwrap_or(line)
}

fn parse_range(spec: &str) -> Result<(usize, usize), ReviewError> {
    if let Some((start, len)) = spec.split_once(',') {
        let start = start
            .parse::<usize>()
            .map_err(|_| ReviewError::InvalidHunk(format!("invalid hunk start {start:?}")))?;
        let len = len
            .parse::<usize>()
            .map_err(|_| ReviewError::InvalidHunk(format!("invalid hunk length {len:?}")))?;
        Ok((start, len))
    } else {
        let start = spec
            .parse::<usize>()
            .map_err(|_| ReviewError::InvalidHunk(format!("invalid hunk start {spec:?}")))?;
        Ok((start, 1))
    }
}

fn parse_hunk_header(line: &[u8]) -> Result<Hunk, ReviewError> {
    let text = std::str::from_utf8(line)
        .map_err(|_| ReviewError::InvalidHunk("hunk header is not UTF-8".to_owned()))?;
    let rest = text
        .strip_prefix("@@ ")
        .ok_or_else(|| ReviewError::InvalidHunk(format!("malformed hunk header {text:?}")))?;
    let (ranges, _section) = rest
        .split_once(" @@")
        .ok_or_else(|| ReviewError::InvalidHunk(format!("malformed hunk header {text:?}")))?;
    let mut parts = ranges.split(' ');
    let old = parts
        .next()
        .ok_or_else(|| ReviewError::InvalidHunk("hunk header is missing old range".to_owned()))?;
    let new = parts
        .next()
        .ok_or_else(|| ReviewError::InvalidHunk("hunk header is missing new range".to_owned()))?;
    if parts.next().is_some() {
        return Err(ReviewError::InvalidHunk(format!(
            "unexpected trailing tokens in hunk ranges {ranges:?}"
        )));
    }
    let old = old
        .strip_prefix('-')
        .ok_or_else(|| ReviewError::InvalidHunk(format!("old range {old:?} lacks '-'")))?;
    let new = new
        .strip_prefix('+')
        .ok_or_else(|| ReviewError::InvalidHunk(format!("new range {new:?} lacks '+'")))?;
    let (old_start, old_len) = parse_range(old)?;
    let (new_start, new_len) = parse_range(new)?;
    Ok(Hunk {
        old_start,
        old_len,
        new_start,
        new_len,
        lines: Vec::new(),
    })
}

fn unquote_git_path(raw: &str) -> Result<String, ReviewError> {
    if !raw.starts_with('"') {
        return Ok(raw.to_owned());
    }
    if !raw.ends_with('"') || raw.len() < 2 {
        return Err(ReviewError::InvalidDiff(format!(
            "unterminated quoted diff path {raw:?}"
        )));
    }
    let inner = &raw[1..raw.len() - 1];
    let mut decoded = String::new();
    let mut chars = inner.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            decoded.push(ch);
            continue;
        }
        let Some(escaped) = chars.next() else {
            return Err(ReviewError::InvalidDiff(format!(
                "dangling escape in quoted diff path {raw:?}"
            )));
        };
        match escaped {
            'n' => decoded.push('\n'),
            'r' => decoded.push('\r'),
            't' => decoded.push('\t'),
            '"' => decoded.push('"'),
            '\\' => decoded.push('\\'),
            '0'..='7' => {
                let mut value = escaped.to_digit(8).unwrap_or(0);
                for _ in 0..2 {
                    let next = chars.peek().copied();
                    if let Some(digit) = next.filter(|candidate| matches!(*candidate, '0'..='7')) {
                        let _ = chars.next();
                        value = value * 8 + digit.to_digit(8).unwrap_or(0);
                    } else {
                        break;
                    }
                }
                if let Some(decoded_char) = char::from_u32(value) {
                    decoded.push(decoded_char);
                }
            }
            other => decoded.push(other),
        }
    }
    Ok(decoded)
}

fn parse_diff_header_path(raw: &str, kind_prefix: char) -> Result<Option<String>, ReviewError> {
    let trimmed = raw.split('\t').next().unwrap_or(raw).trim_end_matches('\r');
    if trimmed == "/dev/null" {
        return Ok(None);
    }
    let unquoted = unquote_git_path(trimmed)?;
    let prefix = if kind_prefix == 'a' { "a/" } else { "b/" };
    let stripped = unquoted.strip_prefix(prefix).unwrap_or(&unquoted);
    if stripped.trim().is_empty() {
        return Err(ReviewError::InvalidDiff(
            "diff header contains an empty path".to_owned(),
        ));
    }
    Ok(Some(stripped.to_owned()))
}

/// Parses a git-style unified diff into per-file entries with inferred paths,
/// kinds, and line-level hunks. Binary entries carry no hunks and set
/// [`UnifiedDiffFile::binary`].
pub fn parse_git_diff(diff: &[u8]) -> Result<Vec<UnifiedDiffFile>, ReviewError> {
    let raw_lines = split_lines(diff);
    let mut files = Vec::new();
    let mut builder: Option<FileBuilder> = None;
    let mut active: Option<ActiveHunk> = None;
    let mut index = 0usize;
    while index < raw_lines.len() {
        let raw = raw_lines[index];
        if let Some(mut hunk) = active.take() {
            if !hunk.complete() {
                match raw.first().copied() {
                    Some(b' ') => {
                        hunk.hunk.lines.push(HunkLine::Context(raw[1..].to_vec()));
                        hunk.old_seen = hunk.old_seen.saturating_add(1);
                        hunk.new_seen = hunk.new_seen.saturating_add(1);
                    }
                    Some(b'+') => {
                        hunk.hunk.lines.push(HunkLine::Added(raw[1..].to_vec()));
                        hunk.new_seen = hunk.new_seen.saturating_add(1);
                    }
                    Some(b'-') => {
                        hunk.hunk.lines.push(HunkLine::Removed(raw[1..].to_vec()));
                        hunk.old_seen = hunk.old_seen.saturating_add(1);
                    }
                    Some(b'\\') => hunk.mark_no_newline()?,
                    _ => {
                        return Err(ReviewError::InvalidHunk(format!(
                            "unexpected line inside hunk before line {}",
                            index + 1
                        )));
                    }
                }
                active = Some(hunk);
                index += 1;
                continue;
            }
            if raw.first().copied() == Some(b'\\') {
                hunk.mark_no_newline()?;
                active = Some(hunk);
                index += 1;
                continue;
            }
            hunk.hunk.validate()?;
            let Some(current_builder) = builder.as_mut() else {
                return Err(ReviewError::InvalidHunk(
                    "hunk appeared before any diff file header".to_owned(),
                ));
            };
            current_builder.hunks.push(hunk.hunk);
            continue;
        }

        let header_bytes = strip_line_ending(raw);
        let header = String::from_utf8_lossy(header_bytes);
        if header.starts_with("diff --git ") {
            finalize_file(&mut builder, &mut files)?;
            builder = Some(FileBuilder::new());
        } else if let Some(rest) = header.strip_prefix("--- ") {
            if builder
                .as_ref()
                .is_some_and(|entry| entry.old_seen || entry.new_seen || !entry.hunks.is_empty())
            {
                finalize_file(&mut builder, &mut files)?;
            }
            let entry = ensure_builder(&mut builder);
            entry.old_seen = true;
            match parse_diff_header_path(rest, 'a')? {
                Some(path) => entry.old_path = Some(path),
                None => entry.old_null = true,
            }
        } else if let Some(rest) = header.strip_prefix("+++ ") {
            let entry = ensure_builder(&mut builder);
            entry.new_seen = true;
            match parse_diff_header_path(rest, 'b')? {
                Some(path) => entry.new_path = Some(path),
                None => entry.new_null = true,
            }
        } else if header.starts_with("new file mode") {
            ensure_builder(&mut builder).is_new = true;
        } else if header.starts_with("deleted file mode") {
            ensure_builder(&mut builder).is_deleted = true;
        } else if let Some(rest) = header.strip_prefix("rename from ") {
            ensure_builder(&mut builder).rename_from = Some(rest.trim_end().to_owned());
        } else if let Some(rest) = header.strip_prefix("rename to ") {
            ensure_builder(&mut builder).rename_to = Some(rest.trim_end().to_owned());
        } else if header.starts_with("Binary files ") || header.as_ref() == "GIT binary patch" {
            ensure_builder(&mut builder).binary = true;
        } else if header.starts_with("@@ ") {
            let hunk = parse_hunk_header(header_bytes)?;
            active = Some(ActiveHunk::new(hunk));
        }
        index += 1;
    }
    if let Some(hunk) = active {
        if !hunk.complete() {
            return Err(ReviewError::InvalidHunk(format!(
                "hunk at end of diff is incomplete: expected -{},{} +{},{} lines, saw -{} +{}",
                hunk.hunk.old_start,
                hunk.hunk.old_len,
                hunk.hunk.new_start,
                hunk.hunk.new_len,
                hunk.old_seen,
                hunk.new_seen
            )));
        }
        hunk.hunk.validate()?;
        let Some(current_builder) = builder.as_mut() else {
            return Err(ReviewError::InvalidHunk(
                "hunk appeared before any diff file header".to_owned(),
            ));
        };
        current_builder.hunks.push(hunk.hunk);
    }
    finalize_file(&mut builder, &mut files)?;
    Ok(files)
}

fn split_lines(bytes: &[u8]) -> Vec<&[u8]> {
    let mut lines = Vec::new();
    let mut start = 0usize;
    for (index, byte) in bytes.iter().enumerate() {
        if *byte == b'\n' {
            lines.push(&bytes[start..=index]);
            start = index + 1;
        }
    }
    if start < bytes.len() {
        lines.push(&bytes[start..]);
    }
    lines
}

fn lines_to_bytes(lines: &[Vec<u8>]) -> Vec<u8> {
    let total = lines.iter().map(Vec::len).sum::<usize>();
    let mut bytes = Vec::with_capacity(total);
    for line in lines {
        bytes.extend_from_slice(line);
    }
    bytes
}

fn hunk_old_block(hunk: &Hunk) -> Vec<&[u8]> {
    hunk.lines
        .iter()
        .filter_map(|line| match line {
            HunkLine::Context(bytes) | HunkLine::Removed(bytes) => Some(bytes.as_slice()),
            HunkLine::Added(_) => None,
        })
        .collect()
}

fn hunk_new_block(hunk: &Hunk) -> Vec<&[u8]> {
    hunk.lines
        .iter()
        .filter_map(|line| match line {
            HunkLine::Context(bytes) | HunkLine::Added(bytes) => Some(bytes.as_slice()),
            HunkLine::Removed(_) => None,
        })
        .collect()
}

fn hunk_old_block_owned(hunk: &Hunk) -> Vec<Vec<u8>> {
    hunk.lines
        .iter()
        .filter_map(|line| match line {
            HunkLine::Context(bytes) | HunkLine::Removed(bytes) => Some(bytes.clone()),
            HunkLine::Added(_) => None,
        })
        .collect()
}

fn hunk_new_block_owned(hunk: &Hunk) -> Vec<Vec<u8>> {
    hunk.lines
        .iter()
        .filter_map(|line| match line {
            HunkLine::Context(bytes) | HunkLine::Added(bytes) => Some(bytes.clone()),
            HunkLine::Removed(_) => None,
        })
        .collect()
}

fn hunk_old_start_index(hunk: &Hunk) -> usize {
    if hunk.old_len == 0 {
        hunk.old_start
    } else {
        hunk.old_start.saturating_sub(1)
    }
}

fn hunk_new_start_index(hunk: &Hunk) -> usize {
    if hunk.new_len == 0 {
        hunk.new_start
    } else {
        hunk.new_start.saturating_sub(1)
    }
}

fn block_matches(lines: &[Vec<u8>], block: &[&[u8]], start: usize) -> bool {
    if start.saturating_add(block.len()) > lines.len() {
        return false;
    }
    block
        .iter()
        .enumerate()
        .all(|(offset, line)| lines[start + offset].as_slice() == *line)
}

fn find_block(
    lines: &[Vec<u8>],
    block: &[&[u8]],
    expected: usize,
) -> Result<usize, HunkConflictReason> {
    if block.is_empty() {
        return if expected <= lines.len() {
            Ok(expected.min(lines.len()))
        } else {
            Err(HunkConflictReason::ContextMismatch)
        };
    }
    if block.len() > lines.len() {
        return Err(HunkConflictReason::ContextMismatch);
    }
    let max_start = lines.len() - block.len();
    let expected = expected.min(max_start);
    if block_matches(lines, block, expected) {
        return Ok(expected);
    }
    let mut best: Option<(usize, usize)> = None;
    let mut ambiguous = false;
    for start in 0..=max_start {
        if !block_matches(lines, block, start) {
            continue;
        }
        let distance = start.abs_diff(expected);
        match best {
            None => {
                best = Some((distance, start));
                ambiguous = false;
            }
            Some((best_distance, _)) if distance < best_distance => {
                best = Some((distance, start));
                ambiguous = false;
            }
            Some((best_distance, _)) if distance == best_distance => ambiguous = true,
            Some(_) => {}
        }
    }
    match best {
        Some(_) if ambiguous => Err(HunkConflictReason::AmbiguousContext),
        Some((_, start)) => Ok(start),
        None => Err(HunkConflictReason::ContextMismatch),
    }
}

fn forward_hunks(
    lines: &mut Vec<Vec<u8>>,
    hunks: &[Hunk],
    applied: &mut Vec<usize>,
    conflicts: &mut Vec<HunkConflict>,
) {
    let mut shift_add = 0usize;
    let mut shift_sub = 0usize;
    for (index, hunk) in hunks.iter().enumerate() {
        let base = hunk_old_start_index(hunk);
        let expected = base
            .saturating_add(shift_add)
            .saturating_sub(shift_sub)
            .min(lines.len());
        let old_block = hunk_old_block(hunk);
        let new_block = hunk_new_block_owned(hunk);
        match find_block(lines, &old_block, expected) {
            Ok(start) => {
                let old_count = old_block.len();
                let new_count = new_block.len();
                lines.splice(start..start + old_count, new_block);
                applied.push(index);
                if new_count > old_count {
                    shift_add = shift_add.saturating_add(new_count - old_count);
                } else {
                    shift_sub = shift_sub.saturating_add(old_count - new_count);
                }
            }
            Err(reason) => conflicts.push(HunkConflict {
                hunk_index: index,
                reason,
            }),
        }
    }
}

fn reverse_hunks(
    lines: &mut Vec<Vec<u8>>,
    hunks: &[Hunk],
    applied: &mut Vec<usize>,
    conflicts: &mut Vec<HunkConflict>,
) {
    for index in (0..hunks.len()).rev() {
        let hunk = &hunks[index];
        let expected = hunk_new_start_index(hunk).min(lines.len());
        let new_block = hunk_new_block(hunk);
        let old_block = hunk_old_block_owned(hunk);
        match find_block(lines, &new_block, expected) {
            Ok(start) => {
                let new_count = new_block.len();
                lines.splice(start..start + new_count, old_block);
                applied.push(index);
            }
            Err(reason) => conflicts.push(HunkConflict {
                hunk_index: index,
                reason,
            }),
        }
    }
    applied.sort_unstable();
    conflicts.sort_by_key(|conflict| conflict.hunk_index);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EditOp {
    Equal { old: usize, new: usize },
    Delete { old: usize },
    Insert { new: usize },
}

fn to_isize(value: usize) -> isize {
    isize::try_from(value).unwrap_or(isize::MAX)
}

fn to_usize(value: isize) -> usize {
    usize::try_from(value).unwrap_or(0)
}

fn frontier_at(frontier: &[isize], diagonal: isize, offset: isize) -> isize {
    usize::try_from(diagonal.saturating_add(offset))
        .ok()
        .and_then(|index| frontier.get(index))
        .copied()
        .unwrap_or(0)
}

fn myers_edits(old: &[Vec<u8>], new: &[Vec<u8>]) -> Vec<EditOp> {
    let old_len = old.len();
    let new_len = new.len();
    let max = old_len.saturating_add(new_len);
    if max == 0 {
        return Vec::new();
    }
    let offset = to_isize(max);
    let frontier_len = max.saturating_mul(2).saturating_add(1);
    let mut frontier = vec![0isize; frontier_len];
    let mut trace: Vec<Vec<isize>> = Vec::new();
    'outer: for distance in 0..=max {
        trace.push(frontier.clone());
        let distance_i = to_isize(distance);
        let mut diagonal = -distance_i;
        while diagonal <= distance_i {
            let index = usize::try_from(diagonal.saturating_add(offset)).unwrap_or(0);
            let left = frontier_at(&frontier, diagonal - 1, offset);
            let right = frontier_at(&frontier, diagonal + 1, offset);
            let mut old_pos = if diagonal == -distance_i || (diagonal != distance_i && left < right)
            {
                right
            } else {
                left + 1
            };
            let mut new_pos = old_pos - diagonal;
            while new_pos >= 0
                && to_usize(old_pos) < old_len
                && to_usize(new_pos) < new_len
                && old[to_usize(old_pos)] == new[to_usize(new_pos)]
            {
                old_pos += 1;
                new_pos += 1;
            }
            if let Some(slot) = frontier.get_mut(index) {
                *slot = old_pos;
            }
            if to_usize(old_pos) >= old_len && to_usize(new_pos) >= new_len {
                break 'outer;
            }
            diagonal += 2;
        }
    }
    let mut old_pos = to_isize(old_len);
    let mut new_pos = to_isize(new_len);
    let mut reversed = Vec::new();
    let mut distance = to_isize(trace.len().saturating_sub(1));
    while distance >= 0 {
        let Some(frontier_row) = trace.get(to_usize(distance)) else {
            break;
        };
        let diagonal = old_pos - new_pos;
        let go_down = diagonal == -distance
            || (diagonal != distance
                && frontier_at(frontier_row, diagonal - 1, offset)
                    < frontier_at(frontier_row, diagonal + 1, offset));
        let prev_diagonal = if go_down { diagonal + 1 } else { diagonal - 1 };
        let prev_old = frontier_at(frontier_row, prev_diagonal, offset);
        let prev_new = prev_old - prev_diagonal;
        while old_pos > prev_old && new_pos > prev_new {
            old_pos -= 1;
            new_pos -= 1;
            reversed.push(EditOp::Equal {
                old: to_usize(old_pos),
                new: to_usize(new_pos),
            });
        }
        if distance > 0 {
            if old_pos == prev_old {
                new_pos -= 1;
                reversed.push(EditOp::Insert {
                    new: to_usize(new_pos),
                });
            } else {
                old_pos -= 1;
                reversed.push(EditOp::Delete {
                    old: to_usize(old_pos),
                });
            }
        }
        distance -= 1;
    }
    reversed.reverse();
    reversed
}

struct DiffRecord {
    old_at: usize,
    new_at: usize,
    line: HunkLine,
}

/// Computes line-level unified-diff hunks transforming `base` into `observed`.
///
/// Line endings are preserved byte-for-byte, including CRLF and files without
/// a trailing newline. Context lines are emitted on both sides of each change
/// and nearby changes are merged into one hunk.
pub fn diff_hunks(base: &[u8], observed: &[u8]) -> Vec<Hunk> {
    let old_lines: Vec<Vec<u8>> = split_lines(base).into_iter().map(Vec::from).collect();
    let new_lines: Vec<Vec<u8>> = split_lines(observed).into_iter().map(Vec::from).collect();
    let edits = myers_edits(&old_lines, &new_lines);
    let mut records: Vec<DiffRecord> = Vec::with_capacity(edits.len());
    let mut old_pos = 0usize;
    let mut new_pos = 0usize;
    for edit in &edits {
        match *edit {
            EditOp::Equal { old: old_index, .. } => {
                let line = old_lines.get(old_index).cloned().unwrap_or_default();
                records.push(DiffRecord {
                    old_at: old_pos,
                    new_at: new_pos,
                    line: HunkLine::Context(line),
                });
                old_pos = old_pos.saturating_add(1);
                new_pos = new_pos.saturating_add(1);
            }
            EditOp::Delete { old: old_index } => {
                let line = old_lines.get(old_index).cloned().unwrap_or_default();
                records.push(DiffRecord {
                    old_at: old_pos,
                    new_at: new_pos,
                    line: HunkLine::Removed(line),
                });
                old_pos = old_pos.saturating_add(1);
            }
            EditOp::Insert { new: new_index } => {
                let line = new_lines.get(new_index).cloned().unwrap_or_default();
                records.push(DiffRecord {
                    old_at: old_pos,
                    new_at: new_pos,
                    line: HunkLine::Added(line),
                });
                new_pos = new_pos.saturating_add(1);
            }
        }
    }
    let mut change_indices = Vec::new();
    for (record_index, record) in records.iter().enumerate() {
        if !matches!(record.line, HunkLine::Context(_)) {
            change_indices.push(record_index);
        }
    }
    if change_indices.is_empty() {
        return Vec::new();
    }
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    let last_record = records.len().saturating_sub(1);
    for change in change_indices {
        let start = change.saturating_sub(DIFF_CONTEXT_LINES);
        let end = change.saturating_add(DIFF_CONTEXT_LINES).min(last_record);
        if let Some(last) = ranges.last_mut() {
            if start <= last.1.saturating_add(1) {
                if end > last.1 {
                    last.1 = end;
                }
                continue;
            }
        }
        ranges.push((start, end));
    }
    let mut hunks = Vec::with_capacity(ranges.len());
    for (start, end) in ranges {
        let mut old_len = 0usize;
        let mut new_len = 0usize;
        let mut lines = Vec::with_capacity(end.saturating_sub(start).saturating_add(1));
        for record in &records[start..=end] {
            match &record.line {
                HunkLine::Context(_) => {
                    old_len = old_len.saturating_add(1);
                    new_len = new_len.saturating_add(1);
                }
                HunkLine::Added(_) => new_len = new_len.saturating_add(1),
                HunkLine::Removed(_) => old_len = old_len.saturating_add(1),
            }
            lines.push(record.line.clone());
        }
        let old_start = records[start].old_at + usize::from(old_len > 0);
        let new_start = records[start].new_at + usize::from(new_len > 0);
        hunks.push(Hunk {
            old_start,
            old_len,
            new_start,
            new_len,
            lines,
        });
    }
    hunks
}

fn similarity_percent(old: &[u8], new: &[u8]) -> usize {
    let old_lines: Vec<Vec<u8>> = split_lines(old).into_iter().map(Vec::from).collect();
    let new_lines: Vec<Vec<u8>> = split_lines(new).into_iter().map(Vec::from).collect();
    let max_lines = old_lines.len().max(new_lines.len());
    if max_lines == 0 {
        return 100;
    }
    let edits = myers_edits(&old_lines, &new_lines);
    let equal = edits
        .iter()
        .filter(|edit| matches!(edit, EditOp::Equal { .. }))
        .count();
    equal.saturating_mul(100) / max_lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::error::Error;
    use std::fmt::Write as _;

    type TestResult = Result<(), Box<dyn Error>>;

    fn test_error(message: &str) -> Box<dyn Error> {
        Box::new(std::io::Error::other(message.to_owned()))
    }

    fn agent_origin() -> ChangeOrigin {
        ChangeOrigin::AgentTool {
            run_id: "run-1".to_owned(),
            tool_call_id: "call-1".to_owned(),
        }
    }

    fn modified_change(path: &str, base: &[u8], observed: &[u8]) -> FileChange {
        FileChange::from_bytes(
            path,
            FileChangeKind::Modified,
            Some(base),
            Some(observed),
            agent_origin(),
        )
    }

    #[test]
    fn clean_apply_preserves_exact_bytes() -> TestResult {
        let base: &[u8] = b"first\r\nsecond\r\nthird\r\n";
        let observed: &[u8] = b"first\r\nSECOND\r\nthird\r\nfourth";
        let change = modified_change("src/crlf.txt", base, observed);
        assert_eq!(change.base_hash, Some(sha256_hex(base)));
        assert_eq!(change.observed_hash, Some(sha256_hex(observed)));
        assert_ne!(change.hunks, Vec::<Hunk>::new());

        let applied = change.apply_checked(Some(base))?;
        assert_eq!(applied.as_deref(), Some(observed));
        let reverted = change.revert_checked(applied.as_deref())?;
        assert_eq!(reverted.as_deref(), Some(base));
        Ok(())
    }

    #[test]
    fn parses_git_style_diff_and_applies_exact_bytes() -> TestResult {
        let diff = b"diff --git a/src/a.txt b/src/a.txt\n\
--- a/src/a.txt\n\
+++ b/src/a.txt\n\
@@ -1,3 +1,3 @@\n\
\x20alpha\n\
-old\n\
+new\n\
\x20omega\n";
        let base: &[u8] = b"alpha\nold\nomega\n";
        let observed: &[u8] = b"alpha\nnew\nomega\n";
        let change = FileChange::from_git_diff(diff, Some(base), Some(observed), agent_origin())?;
        assert_eq!(change.path, "src/a.txt");
        assert_eq!(change.kind, FileChangeKind::Modified);
        assert_eq!(change.hunks.len(), 1);
        assert_eq!(change.apply_checked(Some(base))?.as_deref(), Some(observed));
        assert_eq!(
            change.revert_checked(Some(observed))?.as_deref(),
            Some(base)
        );
        Ok(())
    }

    #[test]
    fn parses_no_newline_markers_and_headers() -> TestResult {
        let diff = b"--- a/notes.txt\n\
+++ b/notes.txt\n\
@@ -1,2 +1,2 @@\n\
\x20one\n\
-two\n\
\\ No newline at end of file\n\
+TWO\n\
\\ No newline at end of file\n";
        let base: &[u8] = b"one\ntwo";
        let observed: &[u8] = b"one\nTWO";
        let change = FileChange::from_unified_diff(
            "notes.txt",
            FileChangeKind::Modified,
            Some(base),
            Some(observed),
            agent_origin(),
            diff,
        )?;
        assert_eq!(change.hunks.len(), 1);
        let Some(hunk) = change.hunks.first() else {
            return Err(test_error("missing parsed hunk"));
        };
        let removed_tail = match hunk.lines.get(1) {
            Some(HunkLine::Removed(bytes)) => bytes.as_slice(),
            _ => return Err(test_error("expected removed line in hunk")),
        };
        assert_eq!(removed_tail, b"two");
        let added_tail = match hunk.lines.get(2) {
            Some(HunkLine::Added(bytes)) => bytes.as_slice(),
            _ => return Err(test_error("expected added line in hunk")),
        };
        assert_eq!(added_tail, b"TWO");
        assert_eq!(change.apply_checked(Some(base))?.as_deref(), Some(observed));
        Ok(())
    }

    #[test]
    fn parses_added_deleted_and_renamed_git_entries() -> TestResult {
        let new_file = b"diff --git a/new.txt b/new.txt\n\
new file mode 100644\n\
--- /dev/null\n\
+++ b/new.txt\n\
@@ -0,0 +1 @@\n\
+hello\n";
        let files = parse_git_diff(new_file)?;
        let Some(entry) = files.first() else {
            return Err(test_error("missing added entry"));
        };
        assert_eq!(entry.path, "new.txt");
        assert_eq!(entry.kind, FileChangeKind::Added);
        assert_eq!(entry.old_path, None);
        assert_eq!(entry.new_path.as_deref(), Some("new.txt"));

        let deleted = b"diff --git a/old.txt b/old.txt\n\
deleted file mode 100644\n\
--- a/old.txt\n\
+++ /dev/null\n\
@@ -1 +0,0 @@\n\
-bye\n";
        let files = parse_git_diff(deleted)?;
        let Some(entry) = files.first() else {
            return Err(test_error("missing deleted entry"));
        };
        assert_eq!(entry.path, "old.txt");
        assert_eq!(entry.kind, FileChangeKind::Deleted);
        assert_eq!(entry.new_path, None);

        let renamed = b"diff --git a/from.txt b/to.txt\n\
similarity index 80%\n\
rename from from.txt\n\
rename to to.txt\n\
--- a/from.txt\n\
+++ b/to.txt\n\
@@ -1 +1 @@\n\
-old\n\
+new\n";
        let files = parse_git_diff(renamed)?;
        let Some(entry) = files.first() else {
            return Err(test_error("missing renamed entry"));
        };
        assert_eq!(entry.path, "to.txt");
        assert_eq!(
            entry.kind,
            FileChangeKind::Renamed {
                from: "from.txt".to_owned()
            }
        );
        Ok(())
    }

    #[test]
    fn malformed_hunk_is_rejected() -> TestResult {
        let diff = b"--- a/x\n+++ b/x\n@@ -1,2 +1,2 @@\n only-one\n";
        let result = parse_git_diff(diff);
        match result {
            Err(ReviewError::InvalidHunk(_)) => Ok(()),
            other => Err(test_error(&format!(
                "expected invalid hunk error, got {other:?}"
            ))),
        }
    }

    #[test]
    fn user_edit_after_agent_refuses_revert() -> TestResult {
        let base: &[u8] = b"one\ntwo\nthree\n";
        let agent: &[u8] = b"one\nAGENT\nthree\n";
        let user: &[u8] = b"one\nUSER\nthree\n";
        let change = modified_change("src/app.txt", base, agent);
        let applied = change.apply_checked(Some(base))?;
        assert_eq!(applied.as_deref(), Some(agent));

        match change.revert_checked(Some(user)) {
            Err(ReviewError::StaleObserved { expected, actual }) => {
                assert_eq!(expected, Some(sha256_hex(agent)));
                assert_eq!(actual, Some(sha256_hex(user)));
            }
            other => {
                return Err(test_error(&format!(
                    "expected stale observed refusal, got {other:?}"
                )));
            }
        }

        let unrelated_user_edit: &[u8] = b"USER\none\nAGENT\nthree\n";
        match change.revert_checked(Some(unrelated_user_edit)) {
            Err(ReviewError::StaleObserved { .. }) => {}
            other => {
                return Err(test_error(&format!(
                    "expected stale observed refusal for unrelated edit, got {other:?}"
                )));
            }
        }

        let user_change = FileChange::from_bytes(
            "src/app.txt",
            FileChangeKind::Modified,
            Some(base),
            Some(user),
            ChangeOrigin::UserEditor,
        );
        match user_change.revert_agent_checked(Some(user)) {
            Err(ReviewError::NotAgentOrigin(ChangeOrigin::UserEditor)) => Ok(()),
            other => Err(test_error(&format!(
                "expected non-agent origin refusal, got {other:?}"
            ))),
        }
    }

    #[test]
    fn stale_apply_and_context_conflict_are_refused() -> TestResult {
        let base: &[u8] = b"alpha\nbeta\ngamma\n";
        let observed: &[u8] = b"alpha\nBETA\ngamma\n";
        let external: &[u8] = b"alpha\nbeta\ngamma\nexternal\n";
        let change = modified_change("src/stale.txt", base, observed);
        match change.apply_checked(Some(external)) {
            Err(ReviewError::StaleBase { expected, actual }) => {
                assert_eq!(expected, Some(sha256_hex(base)));
                assert_eq!(actual, Some(sha256_hex(external)));
            }
            other => {
                return Err(test_error(&format!(
                    "expected stale base refusal, got {other:?}"
                )));
            }
        }

        let broken = FileChange {
            path: "src/stale.txt".to_owned(),
            kind: FileChangeKind::Modified,
            base_hash: Some(sha256_hex(base)),
            observed_hash: Some(sha256_hex(observed)),
            origin: agent_origin(),
            hunks: diff_hunks(
                b"unrelated\nnetwork\nlines\n",
                b"unrelated\nCHANGED\nlines\n",
            ),
        };
        match broken.apply_checked(Some(base)) {
            Err(ReviewError::HunkConflict {
                hunk_index: 0,
                reason: HunkConflictReason::ContextMismatch,
            }) => Ok(()),
            other => Err(test_error(&format!(
                "expected hunk conflict refusal, got {other:?}"
            ))),
        }
    }

    #[test]
    fn external_edit_between_diff_and_revert_is_refused() -> TestResult {
        let base: &[u8] = b"line one\nline two\nline three\n";
        let agent: &[u8] = b"line one\nline two agent\nline three\n";
        let external: &[u8] = b"line one\nline two agent\nline three\nexternal\n";
        let change = modified_change("src/ext.txt", base, agent);
        match change.revert_checked(Some(external)) {
            Err(ReviewError::StaleObserved { expected, actual }) => {
                assert_eq!(expected, Some(sha256_hex(agent)));
                assert_eq!(actual, Some(sha256_hex(external)));
                Ok(())
            }
            other => Err(test_error(&format!(
                "expected external edit refusal, got {other:?}"
            ))),
        }
    }

    #[test]
    fn mixed_hunks_apply_and_revert_without_overwriting_user_edits() -> TestResult {
        let mut base_text = String::new();
        for index in 1..=20 {
            let _ = writeln!(base_text, "line{index:02}");
        }
        let agent_text = base_text
            .replace("line03\n", "agent03\n")
            .replace("line17\n", "agent17\n");
        let base = base_text.as_bytes();
        let agent = agent_text.as_bytes();
        let change = modified_change("src/mixed.txt", base, agent);
        assert_eq!(change.hunks.len(), 2);

        let user_before_apply = base_text.replace("line17\n", "user17\n");
        let user_before_apply = user_before_apply.as_bytes();
        let report = change.apply_hunks(Some(user_before_apply))?;
        assert_eq!(report.applied_hunks, vec![0]);
        assert_eq!(report.conflicts.len(), 1);
        let Some(conflict) = report.conflicts.first() else {
            return Err(test_error("expected one apply conflict"));
        };
        assert_eq!(conflict.hunk_index, 1);
        assert_eq!(conflict.reason, HunkConflictReason::ContextMismatch);
        assert!(!report.complete);
        assert!(report.input_hash_mismatch.is_some());
        let expected_mixed = base_text
            .replace("line03\n", "agent03\n")
            .replace("line17\n", "user17\n");
        assert_eq!(report.bytes.as_deref(), Some(expected_mixed.as_bytes()));

        let mixed_after_agent = agent_text.replace("agent17\n", "user17\n");
        let mixed_after_agent = mixed_after_agent.as_bytes();
        let revert_report = change.revert_hunks(Some(mixed_after_agent))?;
        assert_eq!(revert_report.applied_hunks, vec![0]);
        assert_eq!(revert_report.conflicts.len(), 1);
        let Some(conflict) = revert_report.conflicts.first() else {
            return Err(test_error("expected one revert conflict"));
        };
        assert_eq!(conflict.hunk_index, 1);
        assert_eq!(conflict.reason, HunkConflictReason::ContextMismatch);
        assert!(!revert_report.complete);
        let expected_reverted_mixed = base_text.replace("line17\n", "user17\n");
        assert_eq!(
            revert_report.bytes.as_deref(),
            Some(expected_reverted_mixed.as_bytes())
        );

        let user_elsewhere = agent_text.replace("line10\n", "user-far-away\n");
        let user_elsewhere = user_elsewhere.as_bytes();
        let clean_revert = change.revert_hunks(Some(user_elsewhere))?;
        assert_eq!(clean_revert.applied_hunks, vec![0, 1]);
        assert_eq!(clean_revert.conflicts, Vec::<HunkConflict>::new());
        assert!(!clean_revert.complete);
        assert!(clean_revert.input_hash_mismatch.is_some());
        assert!(clean_revert.result_hash_mismatch.is_some());
        let expected_outside = base_text.replace("line10\n", "user-far-away\n");
        assert_eq!(
            clean_revert.bytes.as_deref(),
            Some(expected_outside.as_bytes())
        );
        Ok(())
    }

    #[test]
    fn snapshot_handles_delete_vs_edit_and_recreated_delete() -> TestResult {
        let mut before = Snapshot::new();
        before.insert("remove.txt".to_owned(), b"alpha\nbeta\n".to_vec());
        before.insert("edit.txt".to_owned(), b"one\ntwo\n".to_vec());
        let mut after = Snapshot::new();
        after.insert("edit.txt".to_owned(), b"one\nTWO\n".to_vec());

        let changes = diff_snapshots(&before, &after, agent_origin());
        assert_eq!(changes.len(), 2);
        let Some(removed) = changes.iter().find(|change| change.path == "remove.txt") else {
            return Err(test_error("missing deleted change"));
        };
        assert_eq!(removed.kind, FileChangeKind::Deleted);
        assert_eq!(removed.base_hash, Some(sha256_hex(b"alpha\nbeta\n")));
        assert_eq!(removed.observed_hash, None);
        let Some(edited) = changes.iter().find(|change| change.path == "edit.txt") else {
            return Err(test_error("missing modified change"));
        };
        assert_eq!(edited.kind, FileChangeKind::Modified);

        let base: &[u8] = b"alpha\nbeta\n";
        assert_eq!(removed.apply_checked(Some(base))?, None);
        assert_eq!(removed.revert_checked(None)?.as_deref(), Some(base));

        let edited_before_delete: &[u8] = b"alpha\nUSER\n";
        match removed.apply_checked(Some(edited_before_delete)) {
            Err(ReviewError::StaleBase { .. }) => {}
            other => {
                return Err(test_error(&format!(
                    "expected delete refusal after edit, got {other:?}"
                )));
            }
        }

        let recreated: &[u8] = b"recreated externally\n";
        let report = removed.revert_hunks(Some(recreated))?;
        assert!(!report.complete);
        assert_eq!(report.applied_hunks, Vec::<usize>::new());
        assert!(report.input_hash_mismatch.is_some());
        assert_eq!(report.bytes.as_deref(), Some(recreated));
        let Some(conflict) = report.conflicts.first() else {
            return Err(test_error(
                "expected whole-file conflict for recreated file",
            ));
        };
        assert_eq!(conflict.reason, HunkConflictReason::WholeFileMismatch);
        Ok(())
    }

    #[test]
    fn added_file_round_trips_through_absence() -> TestResult {
        let added_bytes: &[u8] = b"new\nfile\n";
        let change = FileChange::from_bytes(
            "docs/new.md",
            FileChangeKind::Added,
            None,
            Some(added_bytes),
            agent_origin(),
        );
        assert_eq!(change.apply_checked(None)?.as_deref(), Some(added_bytes));
        assert_eq!(change.revert_checked(Some(added_bytes))?, None);
        assert_eq!(change.base_hash, None);
        assert_eq!(change.observed_hash, Some(sha256_hex(added_bytes)));
        Ok(())
    }

    #[test]
    fn snapshot_detects_exact_and_edited_renames() -> TestResult {
        let mut before = Snapshot::new();
        before.insert("old.txt".to_owned(), b"moved content\n".to_vec());
        let mut after = Snapshot::new();
        after.insert("new.txt".to_owned(), b"moved content\n".to_vec());
        let changes = diff_snapshots(&before, &after, agent_origin());
        assert_eq!(changes.len(), 1);
        let Some(moved) = changes.first() else {
            return Err(test_error("missing exact rename"));
        };
        assert_eq!(moved.path, "new.txt");
        assert_eq!(
            moved.kind,
            FileChangeKind::Renamed {
                from: "old.txt".to_owned()
            }
        );
        assert_eq!(moved.rename_from(), Some("old.txt"));
        assert_eq!(moved.base_hash, moved.observed_hash);
        assert_eq!(moved.hunks, Vec::<Hunk>::new());

        let mut before = Snapshot::new();
        before.insert("old-edited.txt".to_owned(), b"a\nb\nc\nd\n".to_vec());
        let mut after = Snapshot::new();
        after.insert("new-edited.txt".to_owned(), b"a\nb\nc\nD\n".to_vec());
        let changes = diff_snapshots(&before, &after, agent_origin());
        assert_eq!(changes.len(), 1);
        let Some(moved) = changes.first() else {
            return Err(test_error("missing edited rename"));
        };
        assert_eq!(
            moved.kind,
            FileChangeKind::Renamed {
                from: "old-edited.txt".to_owned()
            }
        );
        assert_ne!(moved.hunks, Vec::<Hunk>::new());
        let applied = moved.apply_checked(Some(b"a\nb\nc\nd\n"))?;
        assert_eq!(applied.as_deref(), Some(&b"a\nb\nc\nD\n"[..]));
        Ok(())
    }

    #[test]
    fn non_git_snapshot_attribution_is_pure_and_marks_unknown_external() -> TestResult {
        let mut baseline = Snapshot::new();
        baseline.insert("notes/plan.md".to_owned(), b"plan\n".to_vec());
        baseline.insert("src/main.rs".to_owned(), b"fn main() {}\n".to_vec());
        let mut after_agent = baseline.clone();
        after_agent.insert("src/main.rs".to_owned(), b"fn main() { run(); }\n".to_vec());

        let agent_changes = diff_snapshots(&baseline, &after_agent, agent_origin());
        assert_eq!(agent_changes.len(), 1);
        let Some(agent_change) = agent_changes.first() else {
            return Err(test_error("missing agent snapshot change"));
        };
        assert_eq!(agent_change.origin, agent_origin());
        assert_eq!(agent_change.path, "src/main.rs");
        assert_eq!(agent_change.kind, FileChangeKind::Modified);

        let mut current = after_agent.clone();
        current.insert("notes/plan.md".to_owned(), b"plan\nuser note\n".to_vec());
        current.insert("notes/unknown.md".to_owned(), b"created outside\n".to_vec());
        let external = detect_external_changes(&after_agent, &current);
        assert_eq!(external.len(), 2);
        for change in &external {
            assert_eq!(change.origin, ChangeOrigin::External);
        }
        let Some(plan_change) = external
            .iter()
            .find(|change| change.path == "notes/plan.md")
        else {
            return Err(test_error("missing external modified change"));
        };
        assert_eq!(plan_change.kind, FileChangeKind::Modified);
        let Some(created_change) = external
            .iter()
            .find(|change| change.path == "notes/unknown.md")
        else {
            return Err(test_error("missing external added change"));
        };
        assert_eq!(created_change.kind, FileChangeKind::Added);

        let Some(agent_bytes) = after_agent.get("src/main.rs") else {
            return Err(test_error("missing agent snapshot bytes"));
        };
        let Some(base_bytes) = baseline.get("src/main.rs") else {
            return Err(test_error("missing baseline snapshot bytes"));
        };
        let reverted = agent_change.revert_checked(Some(agent_bytes))?;
        assert_eq!(reverted.as_deref(), Some(base_bytes.as_slice()));
        Ok(())
    }
}
