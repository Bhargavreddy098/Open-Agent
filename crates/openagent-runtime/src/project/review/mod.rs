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

pub(super) fn hash_option(bytes: Option<&[u8]>) -> Option<String> {
    bytes.map(sha256_hex)
}

/// Who wrote a change to a workspace file.
mod change;
mod diff;
mod hunks;
mod parser;
mod types;

pub use change::FileChange;
pub use diff::{detect_external_changes, diff_hunks, diff_snapshots};
pub use parser::{parse_git_diff, parse_hunks};
pub use types::{
    ApplyReport, ChangeOrigin, FileChangeKind, HashMismatch, Hunk, HunkConflict,
    HunkConflictReason, HunkLine, ReviewError, Snapshot, UnifiedDiffFile,
};

#[cfg(test)]
mod tests;

use hunks::{forward_hunks, lines_to_bytes, reverse_hunks, split_lines};
