use super::*;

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

impl RecoveryEngine {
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

    pub(super) fn cleanup_txn_dirs(&self, txn_id: &str) -> Result<(), RecoveryError> {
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
pub(super) enum ExpectedImage {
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
