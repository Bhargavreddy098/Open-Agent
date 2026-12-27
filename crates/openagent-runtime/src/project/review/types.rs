use super::{BTreeMap, Deserialize, Serialize, fmt};

/// Who originated a file change.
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

    pub(super) fn bytes_mut(&mut self) -> &mut Vec<u8> {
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
