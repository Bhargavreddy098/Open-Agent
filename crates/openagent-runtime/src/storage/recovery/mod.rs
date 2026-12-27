//! DB-backed recovery transactions with hash-verified idempotent recovery (refactor-plan Phase 4).
//!
//! [`RecoveryEngine`] coordinates file mutations with the `SQLite` authority table managed by
//! [`SqliteStore`]. The transaction row is committed before any workspace file is touched, every
//! state transition is a compare-and-swap update, and the final domain update plus `committed`
//! state are written in one `SQLite` transaction through
//! [`SqliteStore::commit_with_recovery_transaction`].
//!
//! File state is journaled in a serializable [`RecoveryManifest`] stored in the transaction's
//! `manifest_json` column. Each entry records a strictly validated workspace-relative path, the
//! SHA-256 hash of the bytes before and after the change, and the names of the staged and backup
//! copies kept under the caller-supplied recovery root (`staging/<txn_id>/` and
//! `backup/<txn_id>/`). The recovery root is never the workspace itself.
//!
//! Startup recovery ([`RecoveryEngine::recover_on_startup`]) inspects incomplete transactions and
//! converges by state: `prepared`, `files_staged`, and `files_applied` rows are rolled back; rows
//! in `needs_manual` are preserved; `committed` and `rolled_back` rows have their staging and
//! backup directories cleaned up. Every file step is hash-checked. If a file's current on-disk
//! hash matches neither its recorded before-hash nor after-hash (a concurrent external edit), the
//! transaction moves to `needs_manual` and all files are left untouched. Repeating recovery is
//! idempotent.

use crate::db::{RecoveryTransaction, RecoveryTxnState, SqliteError, SqliteStore};
use rusqlite::{Transaction, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fmt;
use std::fs;
use std::io;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Monotonic suffix for atomic-write temp files so concurrent operations never collide.
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

mod error;
mod fs_io;
mod manifest;
mod rollback;
mod staging;

pub use error::RecoveryError;
pub use manifest::{RecoveryFileEntry, RecoveryFileKind, RecoveryManifest};
pub use rollback::{RecoveryOutcome, RecoveryReport};

use error::{hash_mismatch, io_error};
use fs_io::{
    atomic_write, ensure_unique_path, persist_manifest, read_optional_bytes, remove_file_if_exists,
    verify_staged_copy,
};
use manifest::{parse_manifest, path_key, sha256_hex, validate_txn_id, validated_components};
use rollback::ExpectedImage;

#[cfg(test)]
mod tests;

// ---------------------------------------------------------------------------
// Engine
// ---------------------------------------------------------------------------

/// DB-backed recovery transaction engine bound to a `SQLite` store, a workspace root, and a
/// separate txn-scoped recovery root for staging and backup copies.
///
/// The recovery root must not be the workspace itself. Callers own timestamps (`Unix` seconds)
/// and pass them to state-changing operations; the engine never reads the system clock.
pub struct RecoveryEngine {
    pub(super) db: SqliteStore,
    pub(super) workspace_root: PathBuf,
    pub(super) recovery_root: PathBuf,
}

impl RecoveryEngine {
    /// Creates an engine over the given database, workspace root, and recovery root.
    ///
    /// The recovery root should be a dedicated directory outside the workspace; staging copies
    /// live under `staging/<txn_id>/` and backups under `backup/<txn_id>/`.
    pub fn new(
        db: SqliteStore,
        workspace_root: impl AsRef<Path>,
        recovery_root: impl AsRef<Path>,
    ) -> Self {
        Self {
            db,
            workspace_root: workspace_root.as_ref().to_path_buf(),
            recovery_root: recovery_root.as_ref().to_path_buf(),
        }
    }

    /// Borrows the underlying `SQLite` store.
    pub fn db(&self) -> &SqliteStore {
        &self.db
    }

    /// Mutably borrows the underlying `SQLite` store.
    pub fn db_mut(&mut self) -> &mut SqliteStore {
        &mut self.db
    }

    /// Consumes the engine and returns the underlying `SQLite` store.
    pub fn into_db(self) -> SqliteStore {
        self.db
    }

    /// Workspace root used to resolve manifest paths.
    pub fn workspace_root(&self) -> &Path {
        &self.workspace_root
    }

    /// Recovery root holding txn-scoped staging and backup directories.
    pub fn recovery_root(&self) -> &Path {
        &self.recovery_root
    }

    /// Loads and validates the manifest stored for a transaction.
    ///
    /// # Errors
    ///
    /// Returns [`RecoveryError::TxnNotFound`] when the row is absent, or manifest validation
    /// errors when the stored `JSON` is invalid.
    pub fn load_manifest(&self, txn_id: &str) -> Result<RecoveryManifest, RecoveryError> {
        validate_txn_id(txn_id)?;
        let txn = self.fetch_txn(txn_id)?;
        parse_manifest(&txn)
    }

    pub(super) fn staging_dir(&self, txn_id: &str) -> Result<PathBuf, RecoveryError> {
        validate_txn_id(txn_id)?;
        Ok(self.recovery_root.join("staging").join(txn_id))
    }

    pub(super) fn backup_dir(&self, txn_id: &str) -> Result<PathBuf, RecoveryError> {
        validate_txn_id(txn_id)?;
        Ok(self.recovery_root.join("backup").join(txn_id))
    }

    pub(super) fn resolve_workspace_path(&self, path: &str) -> Result<PathBuf, RecoveryError> {
        let mut target = self.workspace_root.clone();
        for component in validated_components(path)? {
            target.push(component);
        }
        Ok(target)
    }

    pub(super) fn fetch_txn(&self, txn_id: &str) -> Result<RecoveryTransaction, RecoveryError> {
        self.db
            .recovery_transaction(txn_id)?
            .ok_or_else(|| RecoveryError::TxnNotFound {
                txn_id: txn_id.to_owned(),
            })
    }

    pub(super) fn current_hash(&self, path: &str) -> Result<Option<String>, RecoveryError> {
        let target = self.resolve_workspace_path(path)?;
        Ok(read_optional_bytes(&target)?.map(|bytes| sha256_hex(&bytes)))
    }
}
