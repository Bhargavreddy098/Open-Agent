use super::{
    ApplyReport, ChangeOrigin, Deserialize, FileChangeKind, HashMismatch, Hunk, HunkConflict,
    HunkConflictReason, ReviewError, Serialize, diff_hunks, forward_hunks, hash_option,
    lines_to_bytes, parse_git_diff, parse_hunks, reverse_hunks, split_lines,
};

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
