use super::{
    ACTIVE_FILE_NAME, Deserialize, ErrorKind, JOURNAL_FILE_NAME, Path, PathBuf, ReleaseVersion,
    STAGING_DIR_NAME, Serialize, UPDATE_STATE_SCHEMA_VERSION, UpdateError, UpdateManifest,
    VERSIONS_DIR_NAME, atomic_write_file, fs, validate_artifact_file_name, validate_sha256_hex,
};

/// State machine recorded in `journal.json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateJournalState {
    /// Journal written before artifact staging completed.
    Staging,
    /// Artifact verified and atomically placed in the versioned staging directory.
    Staged,
    /// Activation started; active pointer and installed version may be partially updated.
    Activating,
    /// Activation committed; only cleanup remains.
    Activated,
}

/// Crash-recovery record for an in-flight staged or activated update.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateJournal {
    /// Journal schema version; must equal [`UPDATE_STATE_SCHEMA_VERSION`].
    pub schema_version: u32,
    /// Current transaction state.
    pub state: UpdateJournalState,
    /// Version being staged or activated.
    pub target_version: ReleaseVersion,
    /// Staged or installed artifact file name.
    pub artifact_file_name: String,
    /// Expected lowercase hex SHA-256 of the artifact.
    pub artifact_sha256: String,
    /// Active version record observed before staging, restored on activation rollback.
    #[serde(default)]
    pub previous_active: Option<ActiveVersionRecord>,
}

impl UpdateJournal {
    pub(super) fn new(
        state: UpdateJournalState,
        manifest: &UpdateManifest,
        previous_active: Option<ActiveVersionRecord>,
    ) -> Self {
        Self {
            schema_version: UPDATE_STATE_SCHEMA_VERSION,
            state,
            target_version: manifest.version,
            artifact_file_name: manifest.artifact_file_name.clone(),
            artifact_sha256: manifest.artifact_sha256.clone(),
            previous_active,
        }
    }
}

fn validate_journal(journal: &UpdateJournal) -> Result<(), UpdateError> {
    if journal.schema_version != UPDATE_STATE_SCHEMA_VERSION {
        return Err(UpdateError::InvalidJournal(format!(
            "unsupported journal schema version {}",
            journal.schema_version
        )));
    }
    validate_artifact_file_name(&journal.artifact_file_name)
        .map_err(|err| UpdateError::InvalidJournal(err.to_string()))?;
    validate_sha256_hex(&journal.artifact_sha256)
        .map_err(|err| UpdateError::InvalidJournal(err.to_string()))?;
    if let Some(previous) = &journal.previous_active {
        previous
            .validate()
            .map_err(|err| UpdateError::InvalidJournal(err.to_string()))?;
    }
    Ok(())
}

/// Pointer record for the currently active installed version (`active.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActiveVersionRecord {
    /// Active record schema version; must equal [`UPDATE_STATE_SCHEMA_VERSION`].
    pub schema_version: u32,
    /// Active release version.
    pub version: ReleaseVersion,
    /// Installed artifact file name.
    pub artifact_file_name: String,
    /// Lowercase hex SHA-256 of the active artifact.
    pub artifact_sha256: String,
}

impl ActiveVersionRecord {
    fn validate(&self) -> Result<(), UpdateError> {
        if self.schema_version != UPDATE_STATE_SCHEMA_VERSION {
            return Err(UpdateError::InvalidActiveRecord(format!(
                "unsupported active record schema version {}",
                self.schema_version
            )));
        }
        validate_artifact_file_name(&self.artifact_file_name)
            .map_err(|err| UpdateError::InvalidActiveRecord(err.to_string()))?;
        validate_sha256_hex(&self.artifact_sha256)
            .map_err(|err| UpdateError::InvalidActiveRecord(err.to_string()))?;
        Ok(())
    }
}

/// Result of staging a verified update.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StagedUpdate {
    /// Staged target version.
    pub version: ReleaseVersion,
    /// Staged artifact file name.
    pub artifact_file_name: String,
    /// Expected lowercase hex SHA-256.
    pub artifact_sha256: String,
    /// Final path of the verified artifact inside the versioned staging directory.
    pub staged_path: PathBuf,
}

/// Result of [`recover_update`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateRecoveryReport {
    /// No journal existed; nothing to recover.
    NoJournal,
    /// Incomplete staging was removed; active version was left untouched.
    RolledBackStaging {
        /// Version whose staged files were removed.
        target_version: ReleaseVersion,
    },
    /// Incomplete activation was rolled back to the previous active version.
    RolledBackActivation {
        /// Version whose partially installed directory and staging were removed.
        target_version: ReleaseVersion,
        /// Version restored as active, or `None` when no active version existed.
        restored_version: Option<ReleaseVersion>,
    },
    /// Committed activation cleanup was completed; active version remains in place.
    CompletedActivationCleanup {
        /// Active version observed after cleanup.
        active_version: Option<ReleaseVersion>,
    },
}

pub(super) fn journal_path(root: &Path) -> PathBuf {
    root.join(JOURNAL_FILE_NAME)
}

pub(super) fn active_path(root: &Path) -> PathBuf {
    root.join(ACTIVE_FILE_NAME)
}

pub(super) fn staging_root(root: &Path) -> PathBuf {
    root.join(STAGING_DIR_NAME)
}

pub(super) fn versions_root(root: &Path) -> PathBuf {
    root.join(VERSIONS_DIR_NAME)
}

pub(super) fn staging_version_dir(root: &Path, version: &ReleaseVersion) -> PathBuf {
    staging_root(root).join(version.to_string())
}

pub(super) fn version_dir(root: &Path, version: &ReleaseVersion) -> PathBuf {
    versions_root(root).join(version.to_string())
}

pub(super) fn write_journal(root: &Path, journal: &UpdateJournal) -> Result<(), UpdateError> {
    let bytes = serde_json::to_vec_pretty(journal)
        .map_err(|err| UpdateError::InvalidJournal(format!("serialize journal: {err}")))?;
    atomic_write_file(&journal_path(root), &bytes).map_err(UpdateError::Io)
}

/// Reads and validates the update journal if present.
pub fn read_update_journal(root: &Path) -> Result<Option<UpdateJournal>, UpdateError> {
    let path = journal_path(root);
    match fs::read(&path) {
        Ok(bytes) => {
            let journal: UpdateJournal = serde_json::from_slice(&bytes)
                .map_err(|err| UpdateError::InvalidJournal(format!("parse journal: {err}")))?;
            validate_journal(&journal)?;
            Ok(Some(journal))
        }
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
        Err(err) => Err(UpdateError::Io(format!(
            "failed to read journal {}: {err}",
            path.display()
        ))),
    }
}

/// Reads and validates the active version record if present.
pub fn read_active_version(root: &Path) -> Result<Option<ActiveVersionRecord>, UpdateError> {
    let path = active_path(root);
    match fs::read(&path) {
        Ok(bytes) => {
            let record: ActiveVersionRecord = serde_json::from_slice(&bytes).map_err(|err| {
                UpdateError::InvalidActiveRecord(format!("parse active record: {err}"))
            })?;
            record.validate()?;
            Ok(Some(record))
        }
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
        Err(err) => Err(UpdateError::Io(format!(
            "failed to read active record {}: {err}",
            path.display()
        ))),
    }
}

pub(super) fn write_active_record(
    root: &Path,
    record: &ActiveVersionRecord,
) -> Result<(), UpdateError> {
    record.validate()?;
    let bytes = serde_json::to_vec_pretty(record).map_err(|err| {
        UpdateError::InvalidActiveRecord(format!("serialize active record: {err}"))
    })?;
    atomic_write_file(&active_path(root), &bytes).map_err(UpdateError::Io)
}

/// Returns the path of the active artifact for a validated active version record.
pub fn active_artifact_path(
    root: &Path,
    record: &ActiveVersionRecord,
) -> Result<PathBuf, UpdateError> {
    record.validate()?;
    Ok(version_dir(root, &record.version).join(&record.artifact_file_name))
}

pub(super) fn ensure_no_journal(root: &Path) -> Result<(), UpdateError> {
    if read_update_journal(root)?.is_some() {
        return Err(UpdateError::UpdateInProgress);
    }
    Ok(())
}

pub(super) fn remove_dir_if_exists(path: &Path) -> Result<(), UpdateError> {
    match fs::remove_dir_all(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
        Err(err) => Err(UpdateError::Io(format!(
            "failed to remove {}: {err}",
            path.display()
        ))),
    }
}

pub(super) fn remove_file_if_exists(path: &Path) -> Result<(), UpdateError> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
        Err(err) => Err(UpdateError::Io(format!(
            "failed to remove {}: {err}",
            path.display()
        ))),
    }
}

pub(super) fn cleanup_staging_version(
    root: &Path,
    version: &ReleaseVersion,
) -> Result<(), UpdateError> {
    remove_dir_if_exists(&staging_version_dir(root, version))?;
    let _ = fs::remove_dir(staging_root(root));
    Ok(())
}

pub(super) fn cleanup_after_commit(root: &Path, version: &ReleaseVersion) {
    let _ = fs::remove_dir_all(staging_version_dir(root, version));
    let _ = fs::remove_dir(staging_root(root));
    let _ = fs::remove_file(journal_path(root));
}

pub(super) fn rollback_failed_staging(root: &Path, version: &ReleaseVersion) {
    let _ = fs::remove_dir_all(staging_version_dir(root, version));
    let _ = fs::remove_dir(staging_root(root));
    let _ = fs::remove_file(journal_path(root));
}
