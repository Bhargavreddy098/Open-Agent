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
use std::error::Error;
use std::fmt;
use std::fs;
use std::io;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Monotonic suffix for atomic-write temp files so concurrent operations never collide.
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

/// Error type returned by recovery manifest validation and [`RecoveryEngine`] operations.
#[derive(Debug)]
pub enum RecoveryError {
    /// Underlying `SQLite` authority error.
    Db(SqliteError),
    /// `JSON` serialization or deserialization failure.
    Json(serde_json::Error),
    /// Filesystem operation failure with path context.
    Io {
        /// Short description of the attempted operation.
        operation: &'static str,
        /// Path involved in the failure.
        path: PathBuf,
        /// Underlying I/O error.
        source: io::Error,
    },
    /// Transaction ID is not a safe single directory component.
    InvalidTxnId {
        /// Rejected transaction ID.
        txn_id: String,
        /// Human-readable reason.
        reason: &'static str,
    },
    /// Workspace-relative path failed strict validation.
    InvalidPath {
        /// Rejected path.
        path: String,
        /// Human-readable reason.
        reason: String,
    },
    /// Recovery manifest is structurally invalid.
    InvalidManifest {
        /// Human-readable reason.
        reason: String,
    },
    /// A transaction row does not exist.
    TxnNotFound {
        /// Missing transaction ID.
        txn_id: String,
    },
    /// Transaction is in a state that does not allow the requested action.
    InvalidState {
        /// Transaction ID.
        txn_id: String,
        /// Observed state.
        state: RecoveryTxnState,
        /// Requested action.
        action: &'static str,
    },
    /// A file's hash did not match the expected before or after image.
    HashMismatch {
        /// Path or artifact label whose hash differed.
        path: String,
        /// Expected SHA-256 digest or `"<absent>"`.
        expected: String,
        /// Observed SHA-256 digest or `"<absent>"`.
        observed: String,
    },
    /// A staged copy needed to apply or verify a change is missing.
    StagedMissing {
        /// Staged artifact name.
        staged_name: String,
        /// Workspace-relative path of the entry.
        path: String,
    },
    /// A backup copy needed to restore a file is missing.
    BackupMissing {
        /// Backup artifact name.
        backup_name: String,
        /// Workspace-relative path of the entry.
        path: String,
    },
    /// A deletion was staged for a path that does not exist.
    TargetMissing {
        /// Workspace-relative path.
        path: String,
    },
}

impl fmt::Display for RecoveryError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Db(err) => write!(formatter, "recovery database error: {err}"),
            Self::Json(err) => write!(formatter, "recovery manifest JSON error: {err}"),
            Self::Io {
                operation,
                path,
                source,
            } => write!(
                formatter,
                "recovery I/O error while attempting to {operation} '{}': {source}",
                path.display()
            ),
            Self::InvalidTxnId { txn_id, reason } => {
                write!(
                    formatter,
                    "invalid recovery transaction ID '{txn_id}': {reason}"
                )
            }
            Self::InvalidPath { path, reason } => {
                write!(formatter, "invalid recovery path '{path}': {reason}")
            }
            Self::InvalidManifest { reason } => {
                write!(formatter, "invalid recovery manifest: {reason}")
            }
            Self::TxnNotFound { txn_id } => {
                write!(formatter, "recovery transaction '{txn_id}' not found")
            }
            Self::InvalidState {
                txn_id,
                state,
                action,
            } => write!(
                formatter,
                "cannot {action} for transaction '{txn_id}' in state {}",
                state.as_str()
            ),
            Self::HashMismatch {
                path,
                expected,
                observed,
            } => write!(
                formatter,
                "hash mismatch for '{path}': expected {expected}, observed {observed}"
            ),
            Self::StagedMissing { staged_name, path } => write!(
                formatter,
                "staged copy '{staged_name}' for '{path}' is missing"
            ),
            Self::BackupMissing { backup_name, path } => write!(
                formatter,
                "backup copy '{backup_name}' for '{path}' is missing"
            ),
            Self::TargetMissing { path } => {
                write!(formatter, "cannot stage deletion for missing file '{path}'")
            }
        }
    }
}

impl Error for RecoveryError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Db(err) => Some(err),
            Self::Json(err) => Some(err),
            Self::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

impl From<SqliteError> for RecoveryError {
    fn from(value: SqliteError) -> Self {
        Self::Db(value)
    }
}

impl From<serde_json::Error> for RecoveryError {
    fn from(value: serde_json::Error) -> Self {
        Self::Json(value)
    }
}

fn io_error(operation: &'static str, path: &Path, source: io::Error) -> RecoveryError {
    RecoveryError::Io {
        operation,
        path: path.to_path_buf(),
        source,
    }
}

fn display_hash(hash: Option<&str>) -> String {
    match hash {
        Some(value) => value.to_owned(),
        None => "<absent>".to_owned(),
    }
}

fn hash_mismatch(path: &str, expected: Option<&str>, observed: Option<&str>) -> RecoveryError {
    RecoveryError::HashMismatch {
        path: path.to_owned(),
        expected: display_hash(expected),
        observed: display_hash(observed),
    }
}

// ---------------------------------------------------------------------------
// Hashing and validation helpers
// ---------------------------------------------------------------------------

fn sha256_hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;

    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex
}

fn validate_hash(hash: &str, label: &str) -> Result<(), String> {
    let valid = hash.len() == 64
        && hash
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'));
    if valid {
        Ok(())
    } else {
        Err(format!(
            "{label} must be 64 lowercase hexadecimal characters"
        ))
    }
}

fn simple_name_problem(name: &str) -> Option<&'static str> {
    if name.is_empty() {
        Some("must not be empty")
    } else if name == "." || name == ".." {
        Some("must not be '.' or '..'")
    } else if name.contains('/') || name.contains('\\') {
        Some("must not contain path separators")
    } else if name.contains('\0') {
        Some("must not contain NUL")
    } else if name.contains(':') {
        Some("must not contain ':'")
    } else {
        None
    }
}

fn validate_txn_id(txn_id: &str) -> Result<(), RecoveryError> {
    match simple_name_problem(txn_id) {
        Some(reason) => Err(RecoveryError::InvalidTxnId {
            txn_id: txn_id.to_owned(),
            reason,
        }),
        None => Ok(()),
    }
}

/// Validates a strict workspace-relative path and returns its components.
fn validated_components(path: &str) -> Result<Vec<&str>, RecoveryError> {
    let invalid = |reason: &str| RecoveryError::InvalidPath {
        path: path.to_owned(),
        reason: reason.to_owned(),
    };
    if path.is_empty() {
        return Err(invalid("path must not be empty"));
    }
    if path.contains('\0') {
        return Err(invalid("path must not contain NUL"));
    }
    let bytes = path.as_bytes();
    if matches!(bytes.first(), Some(b'/' | b'\\')) {
        return Err(invalid(
            "path must be relative; absolute, rooted, and UNC paths are rejected",
        ));
    }
    if bytes.get(1) == Some(&b':') {
        return Err(invalid("path must not have a drive prefix"));
    }
    if path.contains(':') {
        return Err(invalid("path must not contain ':'"));
    }
    let mut components = Vec::new();
    for component in path.split(['/', '\\']) {
        if component.is_empty() {
            return Err(invalid("path must not contain empty components"));
        }
        if component == "." || component == ".." {
            return Err(invalid("path must not contain '.' or '..' components"));
        }
        components.push(component);
    }
    Ok(components)
}

fn path_key(path: &str) -> Result<String, RecoveryError> {
    Ok(validated_components(path)?.join("/"))
}

// ---------------------------------------------------------------------------
// Manifest
// ---------------------------------------------------------------------------

/// Kind of file change recorded by a recovery manifest entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecoveryFileKind {
    /// Create or overwrite a file with the staged bytes.
    Write,
    /// Delete an existing file after backing up its prior bytes.
    Delete,
}

/// One file operation journaled in a [`RecoveryManifest`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveryFileEntry {
    /// Strict workspace-relative path of the target file.
    pub path: String,
    /// Kind of change applied to the target.
    pub kind: RecoveryFileKind,
    /// SHA-256 of the target bytes before the change; `None` when the file did not exist.
    pub before_sha256: Option<String>,
    /// SHA-256 of the target bytes after the change; `None` for deletion.
    pub after_sha256: Option<String>,
    /// File name of the staged after-image under `staging/<txn_id>/`.
    pub staged_name: Option<String>,
    /// File name of the backup before-image under `backup/<txn_id>/`.
    pub backup_name: Option<String>,
}

/// Serializable recovery manifest stored in `recovery_transactions.manifest_json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecoveryManifest {
    /// Ordered file entries journaled by this transaction.
    #[serde(default)]
    pub files: Vec<RecoveryFileEntry>,
}

impl RecoveryManifest {
    /// Parses and validates a manifest from `JSON`.
    ///
    /// # Errors
    ///
    /// Returns [`RecoveryError::Json`] for malformed `JSON`, and
    /// [`RecoveryError::InvalidPath`] or [`RecoveryError::InvalidManifest`] when the parsed
    /// manifest fails validation.
    pub fn parse(json: &str) -> Result<Self, RecoveryError> {
        let manifest: Self = serde_json::from_str(json)?;
        manifest.validate()?;
        Ok(manifest)
    }

    /// Validates and serializes the manifest to `JSON`.
    ///
    /// # Errors
    ///
    /// Returns validation errors or [`RecoveryError::Json`] on serialization failure.
    pub fn to_json(&self) -> Result<String, RecoveryError> {
        self.validate()?;
        Ok(serde_json::to_string(self)?)
    }

    /// Validates every entry's path, hashes, kind, artifact names, and uniqueness.
    ///
    /// # Errors
    ///
    /// Returns [`RecoveryError::InvalidPath`] for an invalid workspace-relative path, or
    /// [`RecoveryError::InvalidManifest`] for inconsistent hashes, missing artifact names,
    /// malformed digest strings, or duplicate paths/artifact names.
    pub fn validate(&self) -> Result<(), RecoveryError> {
        let mut seen_paths = HashSet::new();
        let mut seen_staged = HashSet::new();
        let mut seen_backups = HashSet::new();
        for (index, entry) in self.files.iter().enumerate() {
            let key = path_key(&entry.path)?;
            if !seen_paths.insert(key) {
                return Err(RecoveryError::InvalidManifest {
                    reason: format!("entry {index} duplicates path '{}'", entry.path),
                });
            }
            validate_entry_hashes(index, entry)?;
            validate_entry_artifacts(index, entry, &mut seen_staged, &mut seen_backups)?;
        }
        Ok(())
    }
}

fn validate_entry_hashes(index: usize, entry: &RecoveryFileEntry) -> Result<(), RecoveryError> {
    for (label, hash) in [
        ("before_sha256", entry.before_sha256.as_deref()),
        ("after_sha256", entry.after_sha256.as_deref()),
    ] {
        if let Some(value) = hash {
            validate_hash(value, label).map_err(|reason| RecoveryError::InvalidManifest {
                reason: format!("entry {index} ('{}'): {reason}", entry.path),
            })?;
        }
    }
    Ok(())
}

fn validate_artifact_name(
    index: usize,
    entry: &RecoveryFileEntry,
    name: &str,
    label: &str,
) -> Result<(), RecoveryError> {
    match simple_name_problem(name) {
        Some(reason) => Err(RecoveryError::InvalidManifest {
            reason: format!(
                "entry {index} ('{}') {label} '{name}': {reason}",
                entry.path
            ),
        }),
        None => Ok(()),
    }
}

fn validate_entry_artifacts(
    index: usize,
    entry: &RecoveryFileEntry,
    seen_staged: &mut HashSet<String>,
    seen_backups: &mut HashSet<String>,
) -> Result<(), RecoveryError> {
    let invalid = |reason: String| RecoveryError::InvalidManifest {
        reason: format!("entry {index} ('{}'): {reason}", entry.path),
    };
    match entry.kind {
        RecoveryFileKind::Write => {
            if entry.after_sha256.is_none() {
                return Err(invalid("write entry requires after_sha256".to_owned()));
            }
            let staged = entry
                .staged_name
                .as_deref()
                .ok_or_else(|| invalid("write entry requires staged_name".to_owned()))?;
            validate_artifact_name(index, entry, staged, "staged_name")?;
            if !seen_staged.insert(staged.to_owned()) {
                return Err(invalid(format!("duplicate staged_name '{staged}'")));
            }
            match (&entry.before_sha256, &entry.backup_name) {
                (Some(_), Some(backup)) => {
                    validate_artifact_name(index, entry, backup, "backup_name")?;
                    if !seen_backups.insert(backup.to_owned()) {
                        return Err(invalid(format!("duplicate backup_name '{backup}'")));
                    }
                }
                (Some(_), None) => {
                    return Err(invalid(
                        "entry with before_sha256 requires backup_name".to_owned(),
                    ));
                }
                (None, Some(_)) => {
                    return Err(invalid(
                        "entry without before_sha256 must not set backup_name".to_owned(),
                    ));
                }
                (None, None) => {}
            }
        }
        RecoveryFileKind::Delete => {
            if entry.before_sha256.is_none() {
                return Err(invalid("delete entry requires before_sha256".to_owned()));
            }
            if entry.after_sha256.is_some() {
                return Err(invalid("delete entry must not set after_sha256".to_owned()));
            }
            if entry.staged_name.is_some() {
                return Err(invalid("delete entry must not set staged_name".to_owned()));
            }
            let backup = entry
                .backup_name
                .as_deref()
                .ok_or_else(|| invalid("delete entry requires backup_name".to_owned()))?;
            validate_artifact_name(index, entry, backup, "backup_name")?;
            if !seen_backups.insert(backup.to_owned()) {
                return Err(invalid(format!("duplicate backup_name '{backup}'")));
            }
        }
    }
    Ok(())
}

fn parse_manifest(txn: &RecoveryTransaction) -> Result<RecoveryManifest, RecoveryError> {
    RecoveryManifest::parse(&txn.manifest_json)
}

// ---------------------------------------------------------------------------
// Recovery outcomes
// ---------------------------------------------------------------------------

/// Outcome produced for one transaction during recovery or rollback.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecoveryOutcome {
    /// Transaction files were restored to their before-image and the row is `rolled_back`.
    RolledBack {
        /// Transaction ID.
        txn_id: String,
    },
    /// A concurrent external edit was detected; files were preserved and the row moved to
    /// `needs_manual`.
    NeedsManual {
        /// Transaction ID.
        txn_id: String,
        /// First conflicting workspace-relative path.
        path: String,
        /// On-disk SHA-256 observed for the conflicting file, or `None` when the file is absent.
        observed_hash: Option<String>,
    },
    /// Transaction was already in `needs_manual`; files and artifacts were left untouched.
    AlreadyNeedsManual {
        /// Transaction ID.
        txn_id: String,
    },
    /// Staging and backup artifacts were removed for a terminal transaction state.
    Cleaned {
        /// Transaction ID.
        txn_id: String,
        /// Terminal state whose artifacts were cleaned.
        state: RecoveryTxnState,
    },
}

/// Report produced by [`RecoveryEngine::recover_on_startup`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RecoveryReport {
    /// Per-transaction outcomes in deterministic processing order.
    pub outcomes: Vec<RecoveryOutcome>,
}

// ---------------------------------------------------------------------------
// Engine
// ---------------------------------------------------------------------------

/// DB-backed recovery transaction engine bound to a `SQLite` store, a workspace root, and a
/// separate txn-scoped recovery root for staging and backup copies.
///
/// The recovery root must not be the workspace itself. Callers own timestamps (`Unix` seconds)
/// and pass them to state-changing operations; the engine never reads the system clock.
pub struct RecoveryEngine {
    db: SqliteStore,
    workspace_root: PathBuf,
    recovery_root: PathBuf,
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

    fn staging_dir(&self, txn_id: &str) -> Result<PathBuf, RecoveryError> {
        validate_txn_id(txn_id)?;
        Ok(self.recovery_root.join("staging").join(txn_id))
    }

    fn backup_dir(&self, txn_id: &str) -> Result<PathBuf, RecoveryError> {
        validate_txn_id(txn_id)?;
        Ok(self.recovery_root.join("backup").join(txn_id))
    }

    fn resolve_workspace_path(&self, path: &str) -> Result<PathBuf, RecoveryError> {
        let mut target = self.workspace_root.clone();
        for component in validated_components(path)? {
            target.push(component);
        }
        Ok(target)
    }

    fn fetch_txn(&self, txn_id: &str) -> Result<RecoveryTransaction, RecoveryError> {
        self.db
            .recovery_transaction(txn_id)?
            .ok_or_else(|| RecoveryError::TxnNotFound {
                txn_id: txn_id.to_owned(),
            })
    }

    fn current_hash(&self, path: &str) -> Result<Option<String>, RecoveryError> {
        let target = self.resolve_workspace_path(path)?;
        Ok(read_optional_bytes(&target)?.map(|bytes| sha256_hex(&bytes)))
    }

    /// Inserts a `prepared` transaction row before any file mutation.
    ///
    /// # Errors
    ///
    /// Returns [`RecoveryError::InvalidTxnId`] for an unsafe ID, or
    /// [`RecoveryError::Db`] carrying [`SqliteError::DuplicateTxnId`] when the ID is already in
    /// use. A reused/stale transaction ID is never accepted or swallowed.
    pub fn begin(&mut self, txn_id: &str, kind: &str, now: i64) -> Result<(), RecoveryError> {
        validate_txn_id(txn_id)?;
        let manifest = RecoveryManifest::default();
        let txn = RecoveryTransaction {
            txn_id: txn_id.to_owned(),
            kind: kind.to_owned(),
            state: RecoveryTxnState::Prepared,
            manifest_json: manifest.to_json()?,
            created_at: now,
            updated_at: now,
        };
        self.db.insert_recovery_transaction(&txn)?;
        Ok(())
    }

    /// Stages a write of `bytes` to a workspace-relative `path`.
    ///
    /// Records the current on-disk before-hash, hashes the after-bytes, writes the staged copy
    /// under `staging/<txn_id>/`, and persists the updated manifest. The workspace itself is not
    /// modified.
    ///
    /// # Errors
    ///
    /// Returns validation, I/O, or database errors.
    pub fn stage_write(
        &mut self,
        txn_id: &str,
        path: &str,
        bytes: &[u8],
    ) -> Result<(), RecoveryError> {
        validate_txn_id(txn_id)?;
        let key = path_key(path)?;
        let txn = self
            .db
            .expect_recovery_state(txn_id, RecoveryTxnState::Prepared)?;
        let mut manifest = parse_manifest(&txn)?;
        ensure_unique_path(&manifest, &key, path)?;

        let target = self.resolve_workspace_path(path)?;
        let before_sha256 = read_optional_bytes(&target)?.map(|bytes| sha256_hex(&bytes));
        let after_sha256 = sha256_hex(bytes);

        let index = manifest.files.len();
        let staged_name = format!("{index:04}.staged");
        let backup_name = before_sha256.as_ref().map(|_| format!("{index:04}.backup"));

        let staging_dir = self.staging_dir(txn_id)?;
        let staged_path = staging_dir.join(&staged_name);
        atomic_write(&staged_path, bytes)?;
        verify_staged_copy(&staged_path, path, &after_sha256)?;

        manifest.files.push(RecoveryFileEntry {
            path: path.to_owned(),
            kind: RecoveryFileKind::Write,
            before_sha256,
            after_sha256: Some(after_sha256),
            staged_name: Some(staged_name),
            backup_name,
        });
        persist_manifest(&mut self.db, txn_id, &manifest)
    }

    /// Stages deletion of an existing workspace-relative `path`.
    ///
    /// Records the current on-disk before-hash and assigns a backup name. The workspace itself is
    /// not modified and the backup is written when the change is applied.
    ///
    /// # Errors
    ///
    /// Returns [`RecoveryError::TargetMissing`] when the target does not exist, or validation,
    /// I/O, and database errors.
    pub fn stage_delete(&mut self, txn_id: &str, path: &str) -> Result<(), RecoveryError> {
        validate_txn_id(txn_id)?;
        let key = path_key(path)?;
        let txn = self
            .db
            .expect_recovery_state(txn_id, RecoveryTxnState::Prepared)?;
        let mut manifest = parse_manifest(&txn)?;
        ensure_unique_path(&manifest, &key, path)?;

        let target = self.resolve_workspace_path(path)?;
        let Some(before_bytes) = read_optional_bytes(&target)? else {
            return Err(RecoveryError::TargetMissing {
                path: path.to_owned(),
            });
        };
        let before_sha256 = sha256_hex(&before_bytes);
        let index = manifest.files.len();
        manifest.files.push(RecoveryFileEntry {
            path: path.to_owned(),
            kind: RecoveryFileKind::Delete,
            before_sha256: Some(before_sha256),
            after_sha256: None,
            staged_name: None,
            backup_name: Some(format!("{index:04}.backup")),
        });
        persist_manifest(&mut self.db, txn_id, &manifest)
    }

    /// Verifies all staged copies and CAS-transitions `prepared` -> `files_staged`.
    ///
    /// # Errors
    ///
    /// Returns [`RecoveryError::HashMismatch`] if a staged copy no longer matches its recorded
    /// after-hash, or database errors on CAS conflict.
    pub fn mark_files_staged(
        &mut self,
        txn_id: &str,
        now: i64,
    ) -> Result<RecoveryTransaction, RecoveryError> {
        validate_txn_id(txn_id)?;
        let txn = self
            .db
            .expect_recovery_state(txn_id, RecoveryTxnState::Prepared)?;
        let manifest = parse_manifest(&txn)?;
        self.verify_staged_files(txn_id, &manifest)?;
        let updated = self.db.cas_recovery_transition(
            txn_id,
            RecoveryTxnState::Prepared,
            RecoveryTxnState::FilesStaged,
            now,
        )?;
        Ok(updated)
    }

    fn verify_staged_files(
        &self,
        txn_id: &str,
        manifest: &RecoveryManifest,
    ) -> Result<(), RecoveryError> {
        let staging_dir = self.staging_dir(txn_id)?;
        for entry in &manifest.files {
            let Some(staged_name) = entry.staged_name.as_deref() else {
                continue;
            };
            let staged_path = staging_dir.join(staged_name);
            let bytes = read_optional_bytes(&staged_path)?;
            let Some(bytes) = bytes else {
                return Err(RecoveryError::StagedMissing {
                    staged_name: staged_name.to_owned(),
                    path: entry.path.clone(),
                });
            };
            let observed = sha256_hex(&bytes);
            if Some(observed.as_str()) != entry.after_sha256.as_deref() {
                return Err(hash_mismatch(
                    &entry.path,
                    entry.after_sha256.as_deref(),
                    Some(&observed),
                ));
            }
        }
        Ok(())
    }

    /// Applies staged files to the workspace and CAS-transitions `files_staged` ->
    /// `files_applied`.
    ///
    /// Every staged copy is hash-verified against its recorded after-hash, every target against
    /// its before-hash. Prior bytes are written to backup copies before targets change. Writes
    /// use a temp file plus rename in the same target directory.
    ///
    /// # Errors
    ///
    /// Returns hash mismatches, I/O errors, or database errors. A crash or failure mid-apply
    /// leaves the row in `files_staged`; startup recovery rolls back partially applied files.
    #[allow(clippy::too_many_lines)]
    pub fn apply_files(
        &mut self,
        txn_id: &str,
        now: i64,
    ) -> Result<RecoveryTransaction, RecoveryError> {
        validate_txn_id(txn_id)?;
        let txn = self
            .db
            .expect_recovery_state(txn_id, RecoveryTxnState::FilesStaged)?;
        let manifest = parse_manifest(&txn)?;
        self.verify_staged_files(txn_id, &manifest)?;
        self.verify_workspace_image(&manifest, ExpectedImage::Before)?;

        for entry in &manifest.files {
            let target = self.resolve_workspace_path(&entry.path)?;
            let current = read_optional_bytes(&target)?;
            let current_hash = current.as_ref().map(|bytes| sha256_hex(bytes));
            if current_hash != entry.before_sha256 {
                return Err(hash_mismatch(
                    &entry.path,
                    entry.before_sha256.as_deref(),
                    current_hash.as_deref(),
                ));
            }
            match entry.kind {
                RecoveryFileKind::Write => {
                    self.apply_write(txn_id, entry, current.as_deref(), &target)?;
                }
                RecoveryFileKind::Delete => {
                    let backup_name = entry.backup_name.as_deref().ok_or_else(|| {
                        RecoveryError::InvalidManifest {
                            reason: format!("entry '{}' is missing backup_name", entry.path),
                        }
                    })?;
                    let before_hash = entry.before_sha256.as_deref().ok_or_else(|| {
                        RecoveryError::InvalidManifest {
                            reason: format!("entry '{}' is missing before_sha256", entry.path),
                        }
                    })?;
                    let current_bytes = current
                        .as_deref()
                        .ok_or_else(|| hash_mismatch(&entry.path, Some(before_hash), None))?;
                    self.write_backup(
                        txn_id,
                        &entry.path,
                        backup_name,
                        current_bytes,
                        before_hash,
                    )?;
                    remove_file_if_exists(&target)?;
                }
            }
        }

        self.verify_workspace_image(&manifest, ExpectedImage::After)?;
        let updated = self.db.cas_recovery_transition(
            txn_id,
            RecoveryTxnState::FilesStaged,
            RecoveryTxnState::FilesApplied,
            now,
        )?;
        Ok(updated)
    }

    fn apply_write(
        &self,
        txn_id: &str,
        entry: &RecoveryFileEntry,
        current: Option<&[u8]>,
        target: &Path,
    ) -> Result<(), RecoveryError> {
        let staged_name =
            entry
                .staged_name
                .as_deref()
                .ok_or_else(|| RecoveryError::InvalidManifest {
                    reason: format!("entry '{}' is missing staged_name", entry.path),
                })?;
        let staging_dir = self.staging_dir(txn_id)?;
        let staged_path = staging_dir.join(staged_name);
        let Some(staged_bytes) = read_optional_bytes(&staged_path)? else {
            return Err(RecoveryError::StagedMissing {
                staged_name: staged_name.to_owned(),
                path: entry.path.clone(),
            });
        };
        let staged_hash = sha256_hex(&staged_bytes);
        if Some(staged_hash.as_str()) != entry.after_sha256.as_deref() {
            return Err(hash_mismatch(
                &entry.path,
                entry.after_sha256.as_deref(),
                Some(&staged_hash),
            ));
        }
        if let Some(before_hash) = entry.before_sha256.as_deref() {
            let backup_name =
                entry
                    .backup_name
                    .as_deref()
                    .ok_or_else(|| RecoveryError::InvalidManifest {
                        reason: format!("entry '{}' is missing backup_name", entry.path),
                    })?;
            let current_bytes =
                current.ok_or_else(|| hash_mismatch(&entry.path, Some(before_hash), None))?;
            self.write_backup(txn_id, &entry.path, backup_name, current_bytes, before_hash)?;
        }
        atomic_write(target, &staged_bytes)
    }

    fn write_backup(
        &self,
        txn_id: &str,
        entry_path: &str,
        backup_name: &str,
        bytes: &[u8],
        expected_hash: &str,
    ) -> Result<(), RecoveryError> {
        let observed = sha256_hex(bytes);
        if observed != expected_hash {
            return Err(hash_mismatch(
                entry_path,
                Some(expected_hash),
                Some(&observed),
            ));
        }
        let backup_path = self.backup_dir(txn_id)?.join(backup_name);
        atomic_write(&backup_path, bytes)?;
        let written = read_optional_bytes(&backup_path)?;
        let written_hash = written.as_ref().map(|data| sha256_hex(data));
        if written_hash.as_deref() != Some(expected_hash) {
            return Err(hash_mismatch(
                entry_path,
                Some(expected_hash),
                written_hash.as_deref(),
            ));
        }
        Ok(())
    }

    fn verify_workspace_image(
        &self,
        manifest: &RecoveryManifest,
        image: ExpectedImage,
    ) -> Result<(), RecoveryError> {
        for entry in &manifest.files {
            let expected = match image {
                ExpectedImage::Before => entry.before_sha256.as_deref(),
                ExpectedImage::After => entry.after_sha256.as_deref(),
            };
            let observed = self.current_hash(&entry.path)?;
            if observed.as_deref() != expected {
                return Err(hash_mismatch(&entry.path, expected, observed.as_deref()));
            }
        }
        Ok(())
    }

    /// Commits the final domain update and marks the transaction `committed` in one `SQLite`
    /// transaction.
    ///
    /// The closure receives the open `SQLite` transaction so domain rows and the `committed`
    /// state commit or roll back together.
    ///
    /// # Errors
    ///
    /// Returns hash mismatches when applied workspace files no longer match their after-hashes,
    /// or database errors from [`SqliteStore::commit_with_recovery_transaction`] (including any
    /// error returned by `domain_update`). Staging and backup copies are left in place for
    /// cleanup.
    pub fn commit(
        &mut self,
        txn_id: &str,
        now: i64,
        domain_update: impl FnOnce(&Transaction<'_>) -> Result<(), SqliteError>,
    ) -> Result<(), RecoveryError> {
        validate_txn_id(txn_id)?;
        let txn = self
            .db
            .expect_recovery_state(txn_id, RecoveryTxnState::FilesApplied)?;
        let manifest = parse_manifest(&txn)?;
        self.verify_workspace_image(&manifest, ExpectedImage::After)?;
        self.db.commit_with_recovery_transaction(
            txn_id,
            RecoveryTxnState::FilesApplied,
            now,
            domain_update,
        )?;
        Ok(())
    }

    /// Cleans up staging and backup directories for a `committed` transaction.
    ///
    /// The transaction row and committed workspace files are left intact. Cleanup is idempotent:
    /// missing directories are treated as already clean.
    ///
    /// # Errors
    ///
    /// Returns [`RecoveryError::InvalidState`] when the transaction is not `committed`, manifest
    /// validation errors, or I/O errors.
    pub fn cleanup_committed(&self, txn_id: &str) -> Result<(), RecoveryError> {
        validate_txn_id(txn_id)?;
        let txn = self.fetch_txn(txn_id)?;
        if txn.state != RecoveryTxnState::Committed {
            return Err(RecoveryError::InvalidState {
                txn_id: txn_id.to_owned(),
                state: txn.state,
                action: "clean up committed transaction",
            });
        }
        let _manifest = parse_manifest(&txn)?;
        self.cleanup_txn_dirs(txn_id)
    }

    /// Rolls back a transaction's file changes and CAS-transitions it to `rolled_back`.
    ///
    /// Preflights every entry before touching any file. A current on-disk hash matching the
    /// before-hash is left untouched; a hash matching the after-hash is reverted by restoring a
    /// hash-verified backup (or removing the file when it did not exist before). A hash matching
    /// neither moves the transaction to `needs_manual` and preserves all files untouched.
    ///
    /// # Errors
    ///
    /// Returns [`RecoveryError::InvalidState`] for committed rows, missing/corrupt backup or
    /// staged artifact errors, hash mismatches, I/O errors, and database CAS errors. A rollback of
    /// an already rolled-back transaction cleans artifacts and succeeds idempotently.
    pub fn rollback(&mut self, txn_id: &str, now: i64) -> Result<RecoveryOutcome, RecoveryError> {
        validate_txn_id(txn_id)?;
        let txn = self.fetch_txn(txn_id)?;
        if txn.state == RecoveryTxnState::Committed {
            return Err(RecoveryError::InvalidState {
                txn_id: txn_id.to_owned(),
                state: txn.state,
                action: "roll back transaction",
            });
        }
        let manifest = parse_manifest(&txn)?;
        if txn.state == RecoveryTxnState::RolledBack {
            self.cleanup_txn_dirs(txn_id)?;
            return Ok(RecoveryOutcome::RolledBack {
                txn_id: txn_id.to_owned(),
            });
        }
        match self.plan_rollback(&manifest)? {
            RollbackPlan::Conflict { path, observed } => {
                if txn.state != RecoveryTxnState::NeedsManual {
                    self.db.cas_recovery_transition(
                        txn_id,
                        txn.state,
                        RecoveryTxnState::NeedsManual,
                        now,
                    )?;
                }
                Ok(RecoveryOutcome::NeedsManual {
                    txn_id: txn_id.to_owned(),
                    path,
                    observed_hash: observed,
                })
            }
            RollbackPlan::Actions(actions) => {
                self.execute_rollback(txn_id, &manifest, &actions)?;
                self.db.cas_recovery_transition(
                    txn_id,
                    txn.state,
                    RecoveryTxnState::RolledBack,
                    now,
                )?;
                self.cleanup_txn_dirs(txn_id)?;
                Ok(RecoveryOutcome::RolledBack {
                    txn_id: txn_id.to_owned(),
                })
            }
        }
    }

    fn plan_rollback(&self, manifest: &RecoveryManifest) -> Result<RollbackPlan, RecoveryError> {
        let mut actions = Vec::with_capacity(manifest.files.len());
        for entry in &manifest.files {
            let observed = self.current_hash(&entry.path)?;
            if observed == entry.before_sha256 {
                actions.push(RollbackAction::Leave);
            } else if observed == entry.after_sha256 {
                if let Some(before) = entry.before_sha256.clone() {
                    let backup_name = entry.backup_name.clone().ok_or_else(|| {
                        RecoveryError::InvalidManifest {
                            reason: format!("entry '{}' is missing backup_name", entry.path),
                        }
                    })?;
                    actions.push(RollbackAction::Restore {
                        before,
                        backup_name,
                    });
                } else {
                    actions.push(RollbackAction::Remove);
                }
            } else {
                return Ok(RollbackPlan::Conflict {
                    path: entry.path.clone(),
                    observed,
                });
            }
        }
        Ok(RollbackPlan::Actions(actions))
    }

    fn execute_rollback(
        &self,
        txn_id: &str,
        manifest: &RecoveryManifest,
        actions: &[RollbackAction],
    ) -> Result<(), RecoveryError> {
        for (entry, action) in manifest.files.iter().zip(actions) {
            match action {
                RollbackAction::Leave => {}
                RollbackAction::Remove => {
                    let target = self.resolve_workspace_path(&entry.path)?;
                    remove_file_if_exists(&target)?;
                }
                RollbackAction::Restore {
                    before,
                    backup_name,
                } => {
                    self.restore_from_backup(txn_id, &entry.path, backup_name, before)?;
                }
            }
        }
        self.verify_workspace_image(manifest, ExpectedImage::Before)
    }

    fn restore_from_backup(
        &self,
        txn_id: &str,
        entry_path: &str,
        backup_name: &str,
        expected_hash: &str,
    ) -> Result<(), RecoveryError> {
        let backup_path = self.backup_dir(txn_id)?.join(backup_name);
        let Some(bytes) = read_optional_bytes(&backup_path)? else {
            return Err(RecoveryError::BackupMissing {
                backup_name: backup_name.to_owned(),
                path: entry_path.to_owned(),
            });
        };
        let observed = sha256_hex(&bytes);
        if observed != expected_hash {
            return Err(hash_mismatch(
                entry_path,
                Some(expected_hash),
                Some(&observed),
            ));
        }
        let target = self.resolve_workspace_path(entry_path)?;
        atomic_write(&target, &bytes)?;
        let written = read_optional_bytes(&target)?;
        let written_hash = written.as_ref().map(|data| sha256_hex(data));
        if written_hash.as_deref() != Some(expected_hash) {
            return Err(hash_mismatch(
                entry_path,
                Some(expected_hash),
                written_hash.as_deref(),
            ));
        }
        Ok(())
    }

    /// Converges all incomplete, committed, and rolled-back transactions on startup.
    ///
    /// - `prepared`, `files_staged`, and `files_applied` rows are rolled back by hash-checked
    ///   restore/remove; if any file hash matches neither image, the row moves to `needs_manual`
    ///   and all files stay untouched.
    /// - Existing `needs_manual` rows are validated and left untouched.
    /// - `committed` and `rolled_back` rows have txn-scoped staging and backup directories
    ///   cleaned.
    ///
    /// Running recovery repeatedly is idempotent: file bytes, transaction rows, states, and row
    /// counts are unchanged on subsequent runs.
    ///
    /// # Errors
    ///
    /// Returns manifest validation, database, hash-check, and I/O errors. A failed cleanup after a
    /// `rolled_back` transition is retried on the next startup.
    pub fn recover_on_startup(&mut self, now: i64) -> Result<RecoveryReport, RecoveryError> {
        let incomplete = self.db.list_incomplete_recovery_transactions()?;
        let committed = self.db.list_committed_recovery_transactions()?;
        let rolled_back = self
            .db
            .list_recovery_transactions_in_state(RecoveryTxnState::RolledBack)?;
        let mut outcomes = Vec::new();

        for txn in &incomplete {
            match txn.state {
                RecoveryTxnState::NeedsManual => {
                    let _manifest = parse_manifest(txn)?;
                    outcomes.push(RecoveryOutcome::AlreadyNeedsManual {
                        txn_id: txn.txn_id.clone(),
                    });
                }
                RecoveryTxnState::Prepared
                | RecoveryTxnState::FilesStaged
                | RecoveryTxnState::FilesApplied => {
                    let outcome = self.rollback(&txn.txn_id, now)?;
                    outcomes.push(outcome);
                }
                RecoveryTxnState::Committed | RecoveryTxnState::RolledBack => {
                    return Err(RecoveryError::InvalidState {
                        txn_id: txn.txn_id.clone(),
                        state: txn.state,
                        action: "recover incomplete transaction",
                    });
                }
            }
        }

        for txn in &committed {
            let _manifest = parse_manifest(txn)?;
            self.cleanup_txn_dirs(&txn.txn_id)?;
            outcomes.push(RecoveryOutcome::Cleaned {
                txn_id: txn.txn_id.clone(),
                state: RecoveryTxnState::Committed,
            });
        }

        for txn in &rolled_back {
            let _manifest = parse_manifest(txn)?;
            self.cleanup_txn_dirs(&txn.txn_id)?;
            outcomes.push(RecoveryOutcome::Cleaned {
                txn_id: txn.txn_id.clone(),
                state: RecoveryTxnState::RolledBack,
            });
        }

        Ok(RecoveryReport { outcomes })
    }

    fn cleanup_txn_dirs(&self, txn_id: &str) -> Result<(), RecoveryError> {
        validate_txn_id(txn_id)?;
        for category in ["staging", "backup"] {
            let dir = self.recovery_root.join(category).join(txn_id);
            match fs::remove_dir_all(&dir) {
                Ok(()) => {}
                Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                Err(err) => return Err(io_error("remove recovery directory", &dir, err)),
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy)]
enum ExpectedImage {
    Before,
    After,
}

enum RollbackAction {
    Leave,
    Restore { before: String, backup_name: String },
    Remove,
}

enum RollbackPlan {
    Actions(Vec<RollbackAction>),
    Conflict {
        path: String,
        observed: Option<String>,
    },
}

fn ensure_unique_path(
    manifest: &RecoveryManifest,
    key: &str,
    path: &str,
) -> Result<(), RecoveryError> {
    for existing in &manifest.files {
        if path_key(&existing.path)? == key {
            return Err(RecoveryError::InvalidManifest {
                reason: format!("duplicate path '{path}' in manifest"),
            });
        }
    }
    Ok(())
}

fn persist_manifest(
    db: &mut SqliteStore,
    txn_id: &str,
    manifest: &RecoveryManifest,
) -> Result<(), RecoveryError> {
    let json = manifest.to_json()?;
    let changed = db.with_immediate_transaction(|tx| {
        let changed = tx.execute(
            "UPDATE recovery_transactions SET manifest_json = ?1 \
             WHERE txn_id = ?2 AND state = 'prepared'",
            params![json, txn_id],
        )?;
        Ok(changed)
    })?;
    if changed != 1 {
        let txn = db
            .recovery_transaction(txn_id)?
            .ok_or_else(|| RecoveryError::TxnNotFound {
                txn_id: txn_id.to_owned(),
            })?;
        return Err(RecoveryError::InvalidState {
            txn_id: txn_id.to_owned(),
            state: txn.state,
            action: "persist staged manifest",
        });
    }
    Ok(())
}

fn read_optional_bytes(path: &Path) -> Result<Option<Vec<u8>>, RecoveryError> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(io_error("read file", path, err)),
    }
}

fn remove_file_if_exists(path: &Path) -> Result<(), RecoveryError> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(io_error("remove file", path, err)),
    }
}

fn verify_staged_copy(
    staged_path: &Path,
    path: &str,
    expected_hash: &str,
) -> Result<(), RecoveryError> {
    let bytes = read_optional_bytes(staged_path)?;
    let observed = bytes.as_ref().map(|data| sha256_hex(data));
    if observed.as_deref() != Some(expected_hash) {
        return Err(hash_mismatch(
            path,
            Some(expected_hash),
            observed.as_deref(),
        ));
    }
    Ok(())
}

fn atomic_write(target: &Path, bytes: &[u8]) -> Result<(), RecoveryError> {
    let parent = target.parent().ok_or_else(|| RecoveryError::InvalidPath {
        path: target.display().to_string(),
        reason: "target has no parent directory".to_owned(),
    })?;
    fs::create_dir_all(parent).map_err(|err| io_error("create parent directory", parent, err))?;
    let file_name = target
        .file_name()
        .ok_or_else(|| RecoveryError::InvalidPath {
            path: target.display().to_string(),
            reason: "target has no file name".to_owned(),
        })?
        .to_string_lossy()
        .into_owned();
    let counter = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let temp_path = parent.join(format!(
        ".{file_name}.openagent-recovery-{}-{counter}.tmp",
        std::process::id()
    ));
    let write_result = (|| -> io::Result<()> {
        let mut file = fs::File::create(&temp_path)?;
        file.write_all(bytes)?;
        file.flush()?;
        Ok(())
    })();
    if let Err(err) = write_result {
        let _ = fs::remove_file(&temp_path);
        return Err(io_error("write temporary file", &temp_path, err));
    }
    if let Err(err) = fs::rename(&temp_path, target) {
        let _ = fs::remove_file(&temp_path);
        return Err(io_error("rename temporary file", target, err));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::{
        RecoveryEngine, RecoveryError, RecoveryFileEntry, RecoveryFileKind, RecoveryManifest,
        RecoveryOutcome, sha256_hex,
    };
    use crate::db::{RecoveryTransaction, RecoveryTxnState, SqliteError, SqliteStore};
    use std::fs;
    use std::path::{Path, PathBuf};

    struct TempRoot {
        root: PathBuf,
        workspace: PathBuf,
        recovery: PathBuf,
    }

    impl TempRoot {
        fn new(name: &str) -> Result<Self, String> {
            let root = std::env::temp_dir()
                .join(format!("openagent-recovery-{}-{name}", std::process::id()));
            let workspace = root.join("workspace");
            let recovery = root.join("recovery");
            fs::create_dir_all(&workspace).map_err(|err| err.to_string())?;
            fs::create_dir_all(&recovery).map_err(|err| err.to_string())?;
            Ok(Self {
                root,
                workspace,
                recovery,
            })
        }
    }

    impl Drop for TempRoot {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn setup(name: &str) -> Result<(TempRoot, RecoveryEngine), String> {
        let dirs = TempRoot::new(name)?;
        let db = SqliteStore::open_in_memory().map_err(|err| err.to_string())?;
        let engine = RecoveryEngine::new(db, &dirs.workspace, &dirs.recovery);
        Ok((dirs, engine))
    }

    fn write_workspace(workspace: &Path, relative: &str, bytes: &[u8]) -> Result<(), String> {
        let path = workspace.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|err| err.to_string())?;
        }
        fs::write(&path, bytes).map_err(|err| err.to_string())
    }

    fn read_workspace(workspace: &Path, relative: &str) -> Result<Option<Vec<u8>>, String> {
        match fs::read(workspace.join(relative)) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(err.to_string()),
        }
    }

    fn workspace_hash(workspace: &Path, relative: &str) -> Result<Option<String>, String> {
        Ok(read_workspace(workspace, relative)?.map(|bytes| sha256_hex(&bytes)))
    }

    fn txn_state(engine: &RecoveryEngine, txn_id: &str) -> Result<RecoveryTxnState, String> {
        let txn = engine
            .db()
            .recovery_transaction(txn_id)
            .map_err(|err| err.to_string())?
            .ok_or_else(|| format!("missing transaction '{txn_id}'"))?;
        Ok(txn.state)
    }

    fn total_txn_count(engine: &RecoveryEngine) -> Result<usize, String> {
        let incomplete = engine
            .db()
            .list_incomplete_recovery_transactions()
            .map_err(|err| err.to_string())?
            .len();
        let committed = engine
            .db()
            .list_committed_recovery_transactions()
            .map_err(|err| err.to_string())?
            .len();
        let rolled_back = engine
            .db()
            .list_recovery_transactions_in_state(RecoveryTxnState::RolledBack)
            .map_err(|err| err.to_string())?
            .len();
        Ok(incomplete + committed + rolled_back)
    }

    fn txn_dirs_exist(dirs: &TempRoot, txn_id: &str) -> bool {
        dirs.recovery.join("staging").join(txn_id).exists()
            || dirs.recovery.join("backup").join(txn_id).exists()
    }

    #[test]
    fn crash_after_prepared_rolls_back() -> Result<(), String> {
        let (dirs, mut engine) = setup("prepared")?;
        write_workspace(&dirs.workspace, "notes.txt", b"old\n")?;
        engine
            .begin("txn-prepared", "apply", 100)
            .map_err(|err| err.to_string())?;
        assert_eq!(
            txn_state(&engine, "txn-prepared")?,
            RecoveryTxnState::Prepared
        );

        let report = engine
            .recover_on_startup(200)
            .map_err(|err| err.to_string())?;
        assert_eq!(
            txn_state(&engine, "txn-prepared")?,
            RecoveryTxnState::RolledBack
        );
        assert_eq!(
            read_workspace(&dirs.workspace, "notes.txt")?,
            Some(b"old\n".to_vec())
        );
        assert!(!txn_dirs_exist(&dirs, "txn-prepared"));
        assert!(report.outcomes.iter().any(|outcome| matches!(
            outcome,
            RecoveryOutcome::RolledBack { txn_id } if txn_id == "txn-prepared"
        )));
        Ok(())
    }

    #[test]
    fn crash_after_files_staged_cleans_staging_and_leaves_workspace() -> Result<(), String> {
        let (dirs, mut engine) = setup("files-staged")?;
        write_workspace(&dirs.workspace, "notes.txt", b"old\n")?;
        engine
            .begin("txn-staged", "apply", 100)
            .map_err(|err| err.to_string())?;
        engine
            .stage_write("txn-staged", "notes.txt", b"new\n")
            .map_err(|err| err.to_string())?;
        engine
            .mark_files_staged("txn-staged", 110)
            .map_err(|err| err.to_string())?;
        assert_eq!(
            txn_state(&engine, "txn-staged")?,
            RecoveryTxnState::FilesStaged
        );
        assert!(dirs.recovery.join("staging").join("txn-staged").exists());
        assert_eq!(
            read_workspace(&dirs.workspace, "notes.txt")?,
            Some(b"old\n".to_vec())
        );

        engine
            .recover_on_startup(120)
            .map_err(|err| err.to_string())?;
        assert_eq!(
            txn_state(&engine, "txn-staged")?,
            RecoveryTxnState::RolledBack
        );
        assert_eq!(
            read_workspace(&dirs.workspace, "notes.txt")?,
            Some(b"old\n".to_vec())
        );
        assert!(!txn_dirs_exist(&dirs, "txn-staged"));
        Ok(())
    }

    #[test]
    fn crash_after_files_applied_restores_prior_bytes() -> Result<(), String> {
        let (dirs, mut engine) = setup("files-applied")?;
        let old_bytes = b"old content\n";
        let new_bytes = b"new content\n";
        write_workspace(&dirs.workspace, "notes.txt", old_bytes)?;
        engine
            .begin("txn-applied", "apply", 100)
            .map_err(|err| err.to_string())?;
        engine
            .stage_write("txn-applied", "notes.txt", new_bytes)
            .map_err(|err| err.to_string())?;
        engine
            .mark_files_staged("txn-applied", 110)
            .map_err(|err| err.to_string())?;
        engine
            .apply_files("txn-applied", 120)
            .map_err(|err| err.to_string())?;
        assert_eq!(
            txn_state(&engine, "txn-applied")?,
            RecoveryTxnState::FilesApplied
        );
        assert_eq!(
            read_workspace(&dirs.workspace, "notes.txt")?,
            Some(new_bytes.to_vec())
        );
        assert!(dirs.recovery.join("backup").join("txn-applied").exists());

        engine
            .recover_on_startup(130)
            .map_err(|err| err.to_string())?;
        assert_eq!(
            txn_state(&engine, "txn-applied")?,
            RecoveryTxnState::RolledBack
        );
        let restored = read_workspace(&dirs.workspace, "notes.txt")?
            .ok_or_else(|| "restored file missing".to_owned())?;
        assert_eq!(sha256_hex(&restored), sha256_hex(old_bytes));
        assert!(!txn_dirs_exist(&dirs, "txn-applied"));
        Ok(())
    }

    #[test]
    fn crash_after_commit_cleans_artifacts_and_keeps_committed_bytes() -> Result<(), String> {
        let (dirs, mut engine) = setup("committed")?;
        let new_bytes = b"committed bytes\n";
        write_workspace(&dirs.workspace, "notes.txt", b"old\n")?;
        engine
            .begin("txn-committed", "apply", 100)
            .map_err(|err| err.to_string())?;
        engine
            .stage_write("txn-committed", "notes.txt", new_bytes)
            .map_err(|err| err.to_string())?;
        engine
            .mark_files_staged("txn-committed", 110)
            .map_err(|err| err.to_string())?;
        engine
            .apply_files("txn-committed", 120)
            .map_err(|err| err.to_string())?;
        engine
            .commit("txn-committed", 130, |_tx| Ok(()))
            .map_err(|err| err.to_string())?;
        assert_eq!(
            txn_state(&engine, "txn-committed")?,
            RecoveryTxnState::Committed
        );
        assert!(txn_dirs_exist(&dirs, "txn-committed"));

        engine
            .recover_on_startup(140)
            .map_err(|err| err.to_string())?;
        assert_eq!(
            txn_state(&engine, "txn-committed")?,
            RecoveryTxnState::Committed
        );
        assert_eq!(
            read_workspace(&dirs.workspace, "notes.txt")?,
            Some(new_bytes.to_vec())
        );
        assert!(!txn_dirs_exist(&dirs, "txn-committed"));
        Ok(())
    }

    #[test]
    fn external_edit_after_apply_moves_to_needs_manual_and_preserves_files() -> Result<(), String> {
        let (dirs, mut engine) = setup("external-edit")?;
        write_workspace(&dirs.workspace, "notes.txt", b"old notes\n")?;
        write_workspace(&dirs.workspace, "other.txt", b"old other\n")?;
        engine
            .begin("txn-external", "apply", 100)
            .map_err(|err| err.to_string())?;
        engine
            .stage_write("txn-external", "notes.txt", b"new notes\n")
            .map_err(|err| err.to_string())?;
        engine
            .stage_write("txn-external", "other.txt", b"new other\n")
            .map_err(|err| err.to_string())?;
        engine
            .mark_files_staged("txn-external", 110)
            .map_err(|err| err.to_string())?;
        engine
            .apply_files("txn-external", 120)
            .map_err(|err| err.to_string())?;

        write_workspace(&dirs.workspace, "notes.txt", b"external edit\n")?;
        let report = engine
            .recover_on_startup(130)
            .map_err(|err| err.to_string())?;
        assert_eq!(
            txn_state(&engine, "txn-external")?,
            RecoveryTxnState::NeedsManual
        );
        assert_eq!(
            read_workspace(&dirs.workspace, "notes.txt")?,
            Some(b"external edit\n".to_vec())
        );
        assert_eq!(
            read_workspace(&dirs.workspace, "other.txt")?,
            Some(b"new other\n".to_vec())
        );
        assert!(txn_dirs_exist(&dirs, "txn-external"));
        assert!(report.outcomes.iter().any(|outcome| matches!(
            outcome,
            RecoveryOutcome::NeedsManual { txn_id, .. } if txn_id == "txn-external"
        )));

        let second = engine
            .recover_on_startup(140)
            .map_err(|err| err.to_string())?;
        assert_eq!(
            txn_state(&engine, "txn-external")?,
            RecoveryTxnState::NeedsManual
        );
        assert_eq!(
            read_workspace(&dirs.workspace, "notes.txt")?,
            Some(b"external edit\n".to_vec())
        );
        assert_eq!(
            read_workspace(&dirs.workspace, "other.txt")?,
            Some(b"new other\n".to_vec())
        );
        assert!(second.outcomes.iter().any(|outcome| matches!(
            outcome,
            RecoveryOutcome::AlreadyNeedsManual { txn_id } if txn_id == "txn-external"
        )));
        Ok(())
    }

    #[test]
    fn recovery_is_idempotent() -> Result<(), String> {
        let (dirs, mut engine) = setup("idempotent")?;
        write_workspace(&dirs.workspace, "notes.txt", b"old\n")?;
        engine
            .begin("txn-rollback", "apply", 100)
            .map_err(|err| err.to_string())?;
        engine
            .stage_write("txn-rollback", "notes.txt", b"new\n")
            .map_err(|err| err.to_string())?;
        engine
            .mark_files_staged("txn-rollback", 110)
            .map_err(|err| err.to_string())?;
        engine
            .apply_files("txn-rollback", 120)
            .map_err(|err| err.to_string())?;

        engine
            .begin("txn-commit", "apply", 101)
            .map_err(|err| err.to_string())?;
        engine
            .stage_write("txn-commit", "created.txt", b"committed\n")
            .map_err(|err| err.to_string())?;
        engine
            .mark_files_staged("txn-commit", 111)
            .map_err(|err| err.to_string())?;
        engine
            .apply_files("txn-commit", 121)
            .map_err(|err| err.to_string())?;
        engine
            .commit("txn-commit", 131, |_tx| Ok(()))
            .map_err(|err| err.to_string())?;

        engine
            .recover_on_startup(200)
            .map_err(|err| err.to_string())?;
        let notes_after_first = workspace_hash(&dirs.workspace, "notes.txt")?;
        let created_after_first = workspace_hash(&dirs.workspace, "created.txt")?;
        let count_after_first = total_txn_count(&engine)?;
        let rollback_row_first = engine
            .db()
            .recovery_transaction("txn-rollback")
            .map_err(|err| err.to_string())?;
        let commit_row_first = engine
            .db()
            .recovery_transaction("txn-commit")
            .map_err(|err| err.to_string())?;

        assert_eq!(notes_after_first, Some(sha256_hex(b"old\n")));
        assert_eq!(created_after_first, Some(sha256_hex(b"committed\n")));
        assert_eq!(
            txn_state(&engine, "txn-rollback")?,
            RecoveryTxnState::RolledBack
        );
        assert_eq!(
            txn_state(&engine, "txn-commit")?,
            RecoveryTxnState::Committed
        );

        engine
            .recover_on_startup(300)
            .map_err(|err| err.to_string())?;
        assert_eq!(
            workspace_hash(&dirs.workspace, "notes.txt")?,
            notes_after_first
        );
        assert_eq!(
            workspace_hash(&dirs.workspace, "created.txt")?,
            created_after_first
        );
        assert_eq!(total_txn_count(&engine)?, count_after_first);
        assert_eq!(
            engine
                .db()
                .recovery_transaction("txn-rollback")
                .map_err(|err| err.to_string())?,
            rollback_row_first
        );
        assert_eq!(
            engine
                .db()
                .recovery_transaction("txn-commit")
                .map_err(|err| err.to_string())?,
            commit_row_first
        );
        assert_eq!(count_after_first, 2);
        Ok(())
    }

    #[test]
    fn duplicate_txn_id_is_rejected() -> Result<(), String> {
        let (_dirs, mut engine) = setup("duplicate")?;
        engine
            .begin("txn-dup", "apply", 100)
            .map_err(|err| err.to_string())?;
        let error = engine
            .begin("txn-dup", "apply", 101)
            .err()
            .ok_or_else(|| "duplicate txn id should fail".to_owned())?;
        match error {
            RecoveryError::Db(SqliteError::DuplicateTxnId { txn_id }) => {
                assert_eq!(txn_id, "txn-dup");
            }
            other => return Err(format!("unexpected duplicate error: {other}")),
        }
        assert_eq!(txn_state(&engine, "txn-dup")?, RecoveryTxnState::Prepared);

        engine
            .recover_on_startup(102)
            .map_err(|err| err.to_string())?;
        assert_eq!(txn_state(&engine, "txn-dup")?, RecoveryTxnState::RolledBack);
        let reused = engine
            .begin("txn-dup", "apply", 103)
            .err()
            .ok_or_else(|| "reused txn id should fail".to_owned())?;
        assert!(matches!(
            reused,
            RecoveryError::Db(SqliteError::DuplicateTxnId { .. })
        ));
        Ok(())
    }

    #[test]
    fn rollback_removes_created_file_and_restores_deleted_file() -> Result<(), String> {
        let (dirs, mut engine) = setup("create-delete")?;
        let obsolete_bytes = b"keep me intact\n";
        write_workspace(&dirs.workspace, "obsolete.txt", obsolete_bytes)?;
        assert_eq!(read_workspace(&dirs.workspace, "created.txt")?, None);

        engine
            .begin("txn-files", "apply", 100)
            .map_err(|err| err.to_string())?;
        engine
            .stage_write("txn-files", "created.txt", b"fresh file\n")
            .map_err(|err| err.to_string())?;
        engine
            .stage_delete("txn-files", "obsolete.txt")
            .map_err(|err| err.to_string())?;
        engine
            .mark_files_staged("txn-files", 110)
            .map_err(|err| err.to_string())?;
        engine
            .apply_files("txn-files", 120)
            .map_err(|err| err.to_string())?;
        assert_eq!(
            read_workspace(&dirs.workspace, "created.txt")?,
            Some(b"fresh file\n".to_vec())
        );
        assert_eq!(read_workspace(&dirs.workspace, "obsolete.txt")?, None);

        let outcome = engine
            .rollback("txn-files", 130)
            .map_err(|err| err.to_string())?;
        assert_eq!(
            outcome,
            RecoveryOutcome::RolledBack {
                txn_id: "txn-files".to_owned()
            }
        );
        assert_eq!(
            txn_state(&engine, "txn-files")?,
            RecoveryTxnState::RolledBack
        );
        assert_eq!(read_workspace(&dirs.workspace, "created.txt")?, None);
        let restored = read_workspace(&dirs.workspace, "obsolete.txt")?
            .ok_or_else(|| "deleted file was not restored".to_owned())?;
        assert_eq!(sha256_hex(&restored), sha256_hex(obsolete_bytes));
        assert!(!txn_dirs_exist(&dirs, "txn-files"));
        Ok(())
    }

    #[test]
    fn manifest_rejects_invalid_paths() {
        let invalid_paths = [
            "",
            "/absolute.txt",
            "\\rooted.txt",
            "\\\\server\\share\\file.txt",
            "//server/share/file.txt",
            "C:/drive.txt",
            "C:drive.txt",
            "a/../escape.txt",
            "./dot.txt",
            "a/./b.txt",
            "a//b.txt",
            "dir/",
            "bad\0path.txt",
            "a:b.txt",
        ];
        for path in invalid_paths {
            let manifest = RecoveryManifest {
                files: vec![RecoveryFileEntry {
                    path: path.to_owned(),
                    kind: RecoveryFileKind::Write,
                    before_sha256: None,
                    after_sha256: Some(sha256_hex(b"data")),
                    staged_name: Some("0000.staged".to_owned()),
                    backup_name: None,
                }],
            };
            assert!(
                manifest.validate().is_err(),
                "path '{path}' should be rejected"
            );
        }
        let valid = RecoveryManifest {
            files: vec![RecoveryFileEntry {
                path: "dir/sub/file.txt".to_owned(),
                kind: RecoveryFileKind::Write,
                before_sha256: None,
                after_sha256: Some(sha256_hex(b"data")),
                staged_name: Some("0000.staged".to_owned()),
                backup_name: None,
            }],
        };
        assert!(valid.validate().is_ok());
    }

    #[test]
    fn invalid_stored_manifest_is_rejected_on_load() -> Result<(), String> {
        let (_dirs, mut engine) = setup("invalid-manifest")?;
        let manifest = RecoveryManifest {
            files: vec![RecoveryFileEntry {
                path: "../escape.txt".to_owned(),
                kind: RecoveryFileKind::Write,
                before_sha256: None,
                after_sha256: Some(sha256_hex(b"data")),
                staged_name: Some("0000.staged".to_owned()),
                backup_name: None,
            }],
        };
        let json = serde_json::to_string(&manifest).map_err(|err| err.to_string())?;
        let txn = RecoveryTransaction {
            txn_id: "txn-invalid".to_owned(),
            kind: "apply".to_owned(),
            state: RecoveryTxnState::Prepared,
            manifest_json: json,
            created_at: 100,
            updated_at: 100,
        };
        engine
            .db_mut()
            .insert_recovery_transaction(&txn)
            .map_err(|err| err.to_string())?;
        let result = engine.recover_on_startup(110);
        assert!(result.is_err());
        assert_eq!(
            txn_state(&engine, "txn-invalid")?,
            RecoveryTxnState::Prepared
        );
        Ok(())
    }
}
