use super::*;

pub(super) fn ensure_unique_path(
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

pub(super) fn persist_manifest(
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

pub(super) fn read_optional_bytes(path: &Path) -> Result<Option<Vec<u8>>, RecoveryError> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(io_error("read file", path, err)),
    }
}

pub(super) fn remove_file_if_exists(path: &Path) -> Result<(), RecoveryError> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(io_error("remove file", path, err)),
    }
}

pub(super) fn verify_staged_copy(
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

pub(super) fn atomic_write(target: &Path, bytes: &[u8]) -> Result<(), RecoveryError> {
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
