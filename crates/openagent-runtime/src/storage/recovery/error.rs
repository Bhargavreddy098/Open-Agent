use super::*;
use std::error::Error;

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

pub(super) fn io_error(operation: &'static str, path: &Path, source: io::Error) -> RecoveryError {
    RecoveryError::Io {
        operation,
        path: path.to_path_buf(),
        source,
    }
}

pub(super) fn display_hash(hash: Option<&str>) -> String {
    match hash {
        Some(value) => value.to_owned(),
        None => "<absent>".to_owned(),
    }
}

pub(super) fn hash_mismatch(
    path: &str,
    expected: Option<&str>,
    observed: Option<&str>,
) -> RecoveryError {
    RecoveryError::HashMismatch {
        path: path.to_owned(),
        expected: display_hash(expected),
        observed: display_hash(observed),
    }
}
