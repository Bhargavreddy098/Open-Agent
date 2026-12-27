use super::*;

impl RecoveryEngine {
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

    pub(super) fn verify_workspace_image(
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
}
