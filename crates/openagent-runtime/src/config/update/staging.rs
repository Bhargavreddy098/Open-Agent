use super::{
    ActiveVersionRecord, COPY_BUFFER_BYTES, Digest, ErrorKind, File, OpenOptions, Ordering, Path,
    PathBuf, Read, STAGING_TEMP_SEQ, Sha256, StagedUpdate, UPDATE_STATE_SCHEMA_VERSION,
    UpdateError, UpdateJournal, UpdateJournalState, UpdateRecoveryReport, VerifiedUpdate, Write,
    active_path, atomic_write_file, cleanup_after_commit, cleanup_staging_version,
    compute_file_sha256, ensure_no_journal, fs, hex_decode, hex_encode, journal_path,
    read_active_version, read_update_journal, remove_dir_if_exists, remove_file_if_exists,
    rollback_failed_staging, staging_version_dir, validate_sha256_hex, verify_artifact_bytes,
    version_dir, write_active_record, write_journal,
};

/// Verifies the artifact bytes and stages them into the versioned staging directory.
///
/// The manifest signature must already have been verified (this function accepts
/// only a [`VerifiedUpdate`]). The SHA-256 of `artifact` is checked before any
/// journal or staging file is written. On success a journal in state `Staged`
/// remains for [`activate_staged_update`] or [`recover_update`]; the active
/// version is never modified.
pub fn stage_update(
    update_root: &Path,
    verified: &VerifiedUpdate,
    artifact: &[u8],
) -> Result<StagedUpdate, UpdateError> {
    let manifest = verified.manifest();
    manifest.validate()?;
    verify_artifact_bytes(manifest, artifact)?;
    ensure_no_journal(update_root)?;
    let previous_active = read_active_version(update_root)?;
    let mut journal = UpdateJournal::new(UpdateJournalState::Staging, manifest, previous_active);
    write_journal(update_root, &journal)?;

    let staging_dir = staging_version_dir(update_root, &manifest.version);
    let staged_path = staging_dir.join(&manifest.artifact_file_name);
    if let Err(err) = atomic_write_file(&staged_path, artifact).map_err(UpdateError::Io) {
        rollback_failed_staging(update_root, &manifest.version);
        return Err(err);
    }
    journal.state = UpdateJournalState::Staged;
    if let Err(err) = write_journal(update_root, &journal) {
        rollback_failed_staging(update_root, &manifest.version);
        return Err(err);
    }
    Ok(StagedUpdate {
        version: manifest.version,
        artifact_file_name: manifest.artifact_file_name.clone(),
        artifact_sha256: manifest.artifact_sha256.clone(),
        staged_path,
    })
}

/// Streams an artifact file, verifies its SHA-256, and stages it into the versioned staging directory.
///
/// Bytes are hashed while copied to a temporary file inside the staging directory;
/// the file is synced and atomically renamed to its final staged name only after
/// the hash matches. On mismatch or I/O failure, temporary and staged files and
/// the journal are removed, and the active version is untouched.
pub fn stage_update_from_file(
    update_root: &Path,
    verified: &VerifiedUpdate,
    artifact_path: &Path,
) -> Result<StagedUpdate, UpdateError> {
    let manifest = verified.manifest();
    manifest.validate()?;
    ensure_no_journal(update_root)?;
    let previous_active = read_active_version(update_root)?;
    let mut journal = UpdateJournal::new(UpdateJournalState::Staging, manifest, previous_active);
    write_journal(update_root, &journal)?;

    let staging_dir = staging_version_dir(update_root, &manifest.version);
    let staged_path = staging_dir.join(&manifest.artifact_file_name);
    let result = stream_artifact_into_staging(
        artifact_path,
        &staging_dir,
        &staged_path,
        &manifest.artifact_file_name,
        &manifest.artifact_sha256,
    );
    let staged_path = match result {
        Ok(()) => staged_path,
        Err(err) => {
            rollback_failed_staging(update_root, &manifest.version);
            return Err(err);
        }
    };
    journal.state = UpdateJournalState::Staged;
    if let Err(err) = write_journal(update_root, &journal) {
        rollback_failed_staging(update_root, &manifest.version);
        return Err(err);
    }
    Ok(StagedUpdate {
        version: manifest.version,
        artifact_file_name: manifest.artifact_file_name.clone(),
        artifact_sha256: manifest.artifact_sha256.clone(),
        staged_path,
    })
}

fn create_staging_temp_file(dir: &Path, stem: &str) -> Result<(PathBuf, File), UpdateError> {
    fs::create_dir_all(dir)
        .map_err(|err| UpdateError::Io(format!("failed to create {}: {err}", dir.display())))?;
    let pid = std::process::id();
    for _ in 0..64 {
        let seq = STAGING_TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let candidate = dir.join(format!(".{stem}.{pid}.{seq}.tmp"));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => return Ok((candidate, file)),
            Err(err) if err.kind() == ErrorKind::AlreadyExists => {}
            Err(err) => {
                return Err(UpdateError::Io(format!(
                    "failed to create temp file in {}: {err}",
                    dir.display()
                )));
            }
        }
    }
    Err(UpdateError::Io(format!(
        "failed to allocate unique staging temp file in {}",
        dir.display()
    )))
}

fn stream_artifact_into_staging(
    artifact_path: &Path,
    staging_dir: &Path,
    staged_path: &Path,
    file_name: &str,
    expected_hex: &str,
) -> Result<(), UpdateError> {
    let expected = decode_expected_hash(expected_hex)?;
    let mut source = File::open(artifact_path).map_err(|err| {
        UpdateError::Io(format!("failed to open {}: {err}", artifact_path.display()))
    })?;
    let (temp_path, mut temp) = create_staging_temp_file(staging_dir, file_name)?;
    let result = copy_and_hash(&mut source, &mut temp, &expected, artifact_path);
    if let Err(err) = result {
        drop(temp);
        let _ = fs::remove_file(&temp_path);
        return Err(err);
    }
    if let Err(err) = temp.sync_all() {
        drop(temp);
        let _ = fs::remove_file(&temp_path);
        return Err(UpdateError::Io(format!(
            "failed to sync temp file {}: {err}",
            temp_path.display()
        )));
    }
    drop(temp);
    if let Err(err) = fs::rename(&temp_path, staged_path) {
        let _ = fs::remove_file(&temp_path);
        return Err(UpdateError::Io(format!(
            "failed to rename {} to {}: {err}",
            temp_path.display(),
            staged_path.display()
        )));
    }
    Ok(())
}

fn decode_expected_hash(expected_hex: &str) -> Result<[u8; 32], UpdateError> {
    validate_sha256_hex(expected_hex)?;
    let bytes = hex_decode(expected_hex)?;
    if bytes.len() != 32 {
        return Err(UpdateError::InvalidManifest(
            "artifact_sha256 must decode to 32 bytes".to_owned(),
        ));
    }
    let mut out = [0u8; 32];
    out.copy_from_slice(&bytes);
    Ok(out)
}

fn copy_and_hash(
    source: &mut File,
    temp: &mut File,
    expected: &[u8; 32],
    artifact_path: &Path,
) -> Result<(), UpdateError> {
    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; COPY_BUFFER_BYTES];
    loop {
        let read = source.read(&mut buffer).map_err(|err| {
            UpdateError::Io(format!("failed to read {}: {err}", artifact_path.display()))
        })?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        temp.write_all(&buffer[..read])
            .map_err(|err| UpdateError::Io(format!("failed to write staging temp: {err}")))?;
    }
    let digest = hasher.finalize();
    if digest[..] != expected[..] {
        return Err(UpdateError::ArtifactHashMismatch {
            expected: hex_encode(expected),
            actual: hex_encode(&digest[..]),
        });
    }
    Ok(())
}

/// Verifies and activates the staged update, atomically swapping `active.json`.
///
/// Requires a valid journal in state `Staged`, re-verifies the staged artifact
/// hash before promotion, refuses if the active version changed since staging,
/// and promotes the artifact with an atomic rename into `versions/<version>/`.
/// The previous version directory is retained. On failure after the journal
/// transitions to `Activating`, subsequent [`recover_update`] rolls back safely.
pub fn activate_staged_update(update_root: &Path) -> Result<ActiveVersionRecord, UpdateError> {
    let mut journal = read_update_journal(update_root)?.ok_or(UpdateError::NoUpdateJournal)?;
    if journal.state != UpdateJournalState::Staged {
        return Err(UpdateError::UnexpectedJournalState(journal.state));
    }
    let staged_path =
        staging_version_dir(update_root, &journal.target_version).join(&journal.artifact_file_name);
    let expected_hash = decode_expected_hash(&journal.artifact_sha256)?;
    let actual_hash = compute_file_sha256(&staged_path).map_err(|err| match err {
        UpdateError::Io(detail) => UpdateError::Io(format!(
            "staged artifact {} is unavailable: {detail}",
            staged_path.display()
        )),
        other => other,
    })?;
    if actual_hash != expected_hash {
        return Err(UpdateError::ArtifactHashMismatch {
            expected: hex_encode(&expected_hash),
            actual: hex_encode(&actual_hash),
        });
    }
    let current_active = read_active_version(update_root)?;
    if current_active != journal.previous_active {
        return Err(UpdateError::ActiveVersionChanged);
    }
    let installed_dir = version_dir(update_root, &journal.target_version);
    if installed_dir.exists() {
        return Err(UpdateError::InstalledVersionExists(journal.target_version));
    }
    journal.state = UpdateJournalState::Activating;
    write_journal(update_root, &journal)?;

    fs::create_dir_all(&installed_dir).map_err(|err| {
        UpdateError::Io(format!(
            "failed to create {}: {err}",
            installed_dir.display()
        ))
    })?;
    let installed_path = installed_dir.join(&journal.artifact_file_name);
    fs::rename(&staged_path, &installed_path).map_err(|err| {
        UpdateError::Io(format!(
            "failed to promote {} to {}: {err}",
            staged_path.display(),
            installed_path.display()
        ))
    })?;
    let record = ActiveVersionRecord {
        schema_version: UPDATE_STATE_SCHEMA_VERSION,
        version: journal.target_version,
        artifact_file_name: journal.artifact_file_name.clone(),
        artifact_sha256: journal.artifact_sha256.clone(),
    };
    write_active_record(update_root, &record)?;
    journal.state = UpdateJournalState::Activated;
    write_journal(update_root, &journal)?;
    cleanup_after_commit(update_root, &journal.target_version);
    Ok(record)
}

/// Recovers from an interrupted staging or activation transaction using `journal.json`.
///
/// * `Staging` / `Staged`: removes staged files and the journal; active version is untouched.
/// * `Activating`: removes the partially installed target version directory, restores
///   the recorded previous active pointer (or removes `active.json` if none existed),
///   cleans staging, and removes the journal.
/// * `Activated`: finishes cleanup while keeping the new active version.
///
/// Calling this when no journal exists returns [`UpdateRecoveryReport::NoJournal`],
/// so repeated recovery is idempotent.
pub fn recover_update(update_root: &Path) -> Result<UpdateRecoveryReport, UpdateError> {
    let Some(journal) = read_update_journal(update_root)? else {
        return Ok(UpdateRecoveryReport::NoJournal);
    };
    match journal.state {
        UpdateJournalState::Staging | UpdateJournalState::Staged => {
            cleanup_staging_version(update_root, &journal.target_version)?;
            remove_file_if_exists(&journal_path(update_root))?;
            Ok(UpdateRecoveryReport::RolledBackStaging {
                target_version: journal.target_version,
            })
        }
        UpdateJournalState::Activating => {
            let previous_version = journal
                .previous_active
                .as_ref()
                .map(|record| record.version);
            if previous_version != Some(journal.target_version) {
                remove_dir_if_exists(&version_dir(update_root, &journal.target_version))?;
            }
            if let Some(previous) = &journal.previous_active {
                write_active_record(update_root, previous)?;
            } else {
                remove_file_if_exists(&active_path(update_root))?;
            }
            cleanup_staging_version(update_root, &journal.target_version)?;
            remove_file_if_exists(&journal_path(update_root))?;
            Ok(UpdateRecoveryReport::RolledBackActivation {
                target_version: journal.target_version,
                restored_version: previous_version,
            })
        }
        UpdateJournalState::Activated => {
            cleanup_staging_version(update_root, &journal.target_version)?;
            remove_file_if_exists(&journal_path(update_root))?;
            let active_version = read_active_version(update_root)?.map(|record| record.version);
            Ok(UpdateRecoveryReport::CompletedActivationCleanup { active_version })
        }
    }
}
