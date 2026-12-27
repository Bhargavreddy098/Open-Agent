//! `SQLite` authority layer: schema migrations, workspace write leases, attempt records,
//! append-only billed usage, and recovery transactions (refactor-plan Phases 3 and 4).
//!
//! # Authority boundary
//!
//! [`SqliteStore`] (aliased as [`Db`]) is the single durable authority for the tables declared
//! in this module. Callers own wall-clock timestamps and pass them explicitly (Unix seconds) so
//! lease and recovery behavior is deterministic and testable. File mutation, transcript
//! projection, and recovery file hashing live outside this module; recovery code calls
//! [`SqliteStore::commit_with_recovery_transaction`] to commit the final domain update and the
//! `committed` state atomically. `billed_usage` rows are protected by `SQLite` triggers and can
//! only be appended through [`SqliteStore::insert_billed_usage`].

use std::error::Error;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::types::Type;
use rusqlite::{Connection, OptionalExtension, Row, Transaction, TransactionBehavior, params};
use sha2::{Digest, Sha256};

/// Schema version understood by this application build.
pub const APP_SCHEMA_VERSION: u32 = 3;

const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

mod attempts;
mod billing;
mod error;
mod leases;
mod migrations;
mod recovery;
mod types;

pub use error::SqliteError;
pub use types::{
    AttemptRecord, AttemptState, BilledTotals, BilledUsage, LeaseOwner, LeaseRequest, LeaseState,
    LivenessEvidence, RecoveryTransaction, RecoveryTxnState, RetryClass, UsageSource,
    WorkspaceWriteLease,
};

use leases::conversion_err;
use migrations::{
    apply_pending_migrations, backup_before_migration, configure_connection, create_parent_dir,
    integrity_check_conn, load_or_bootstrap_migrations, restore_backup, verify_migration_history,
};

#[cfg(test)]
mod tests;

// ---------------------------------------------------------------------------
// Store
// ---------------------------------------------------------------------------

/// `SQLite` authority store.
pub struct SqliteStore {
    pub(super) conn: Connection,
    pub(super) path: Option<PathBuf>,
    pub(super) last_migration_backup: Option<PathBuf>,
}

/// Convenience alias for [`SqliteStore`].
pub type Db = SqliteStore;

impl SqliteStore {
    /// Open (or create) a file-backed database, verify migration history, back up before
    /// upgrading an existing database, and apply pending forward-only migrations.
    ///
    /// # Errors
    ///
    /// Returns [`SqliteError::SchemaTooNew`] when the database is newer than
    /// [`APP_SCHEMA_VERSION`], [`SqliteError::MigrationChecksumMismatch`] when a recorded
    /// migration no longer matches the compiled checksum, and any I/O or `SQLite` error.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, SqliteError> {
        let path = path.as_ref().to_path_buf();
        create_parent_dir(&path)?;
        let existed_before = path.exists();
        let existing_size = if existed_before {
            fs::metadata(&path).map_or(0, |meta| meta.len())
        } else {
            0
        };
        let mut conn = Connection::open(&path)?;
        configure_connection(&conn, true)?;
        let applied = load_or_bootstrap_migrations(&conn)?;
        let current = verify_migration_history(&applied)?;
        if existed_before && existing_size > 0 {
            integrity_check_conn(&conn)?;
        }
        let backup = if current < APP_SCHEMA_VERSION && existed_before && existing_size > 0 {
            Some(backup_before_migration(&conn, &path, current)?)
        } else {
            None
        };
        if let Err(err) = apply_pending_migrations(&mut conn, current) {
            drop(conn);
            if let Some(backup_path) = &backup {
                restore_backup(&path, backup_path).map_err(|restore_err| {
                    SqliteError::BackupFailed {
                        details: format!(
                            "migration failed ({err}) and backup restore failed ({restore_err})"
                        ),
                    }
                })?;
            } else if !existed_before {
                let _ = fs::remove_file(&path);
            }
            return Err(err);
        }
        integrity_check_conn(&conn)?;
        Ok(Self {
            conn,
            path: Some(path),
            last_migration_backup: backup,
        })
    }

    /// Open an in-memory database and apply all migrations.
    ///
    /// # Errors
    ///
    /// Returns any `SQLite` migration or integrity error.
    pub fn open_in_memory() -> Result<Self, SqliteError> {
        let mut conn = Connection::open_in_memory()?;
        configure_connection(&conn, false)?;
        let applied = load_or_bootstrap_migrations(&conn)?;
        let current = verify_migration_history(&applied)?;
        apply_pending_migrations(&mut conn, current)?;
        integrity_check_conn(&conn)?;
        Ok(Self {
            conn,
            path: None,
            last_migration_backup: None,
        })
    }

    /// Backup file created during the last open, if a pre-migration backup was taken.
    #[must_use]
    pub fn last_migration_backup(&self) -> Option<&Path> {
        self.last_migration_backup.as_deref()
    }

    /// Path of the database file, if file-backed.
    #[must_use]
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Highest applied schema migration version.
    ///
    /// # Errors
    ///
    /// Returns a `SQLite` error or [`SqliteError::MigrationHistoryCorrupt`] on invalid values.
    pub fn schema_version(&self) -> Result<u32, SqliteError> {
        let version: i64 = self.conn.query_row(
            "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
            [],
            |row| row.get(0),
        )?;
        u32::try_from(version).map_err(|_| SqliteError::MigrationHistoryCorrupt {
            reason: format!("invalid schema version {version}"),
        })
    }

    /// Run `PRAGMA integrity_check` and fail unless it returns `ok`.
    ///
    /// # Errors
    ///
    /// Returns [`SqliteError::IntegrityCheckFailed`] when the database reports corruption.
    pub fn integrity_check(&self) -> Result<(), SqliteError> {
        integrity_check_conn(&self.conn)
    }

    /// Begin an immediate transaction (serializes writers).
    ///
    /// # Errors
    ///
    /// Returns a `SQLite` error when the transaction cannot begin.
    pub fn immediate_transaction(&mut self) -> Result<Transaction<'_>, SqliteError> {
        Ok(self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?)
    }

    /// Run a closure inside an immediate transaction, committing on `Ok` and rolling back on
    /// `Err`.
    ///
    /// # Errors
    ///
    /// Propagates the closure error, commit error, or begin error.
    pub fn with_immediate_transaction<T>(
        &mut self,
        operation: impl FnOnce(&Transaction<'_>) -> Result<T, SqliteError>,
    ) -> Result<T, SqliteError> {
        let tx = self.immediate_transaction()?;
        let value = operation(&tx)?;
        tx.commit()?;
        Ok(value)
    }
}
