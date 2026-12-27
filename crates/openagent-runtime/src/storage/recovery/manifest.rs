use super::*;

// ---------------------------------------------------------------------------
// Hashing and validation helpers
// ---------------------------------------------------------------------------

pub(super) fn sha256_hex(bytes: &[u8]) -> String {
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

pub(super) fn validate_txn_id(txn_id: &str) -> Result<(), RecoveryError> {
    match simple_name_problem(txn_id) {
        Some(reason) => Err(RecoveryError::InvalidTxnId {
            txn_id: txn_id.to_owned(),
            reason,
        }),
        None => Ok(()),
    }
}

/// Validates a strict workspace-relative path and returns its components.
pub(super) fn validated_components(path: &str) -> Result<Vec<&str>, RecoveryError> {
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

pub(super) fn path_key(path: &str) -> Result<String, RecoveryError> {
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

pub(super) fn parse_manifest(txn: &RecoveryTransaction) -> Result<RecoveryManifest, RecoveryError> {
    RecoveryManifest::parse(&txn.manifest_json)
}
