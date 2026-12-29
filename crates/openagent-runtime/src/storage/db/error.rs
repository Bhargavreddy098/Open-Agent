use super::{AttemptState, Error, LeaseState, RecoveryTxnState, fmt};

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

/// Error type returned by all [`SqliteStore`] operations.
#[derive(Debug)]
pub enum SqliteError {
    /// Underlying `SQLite` error.
    Sqlite(rusqlite::Error),
    /// Filesystem error during open, backup, or restore.
    Io(std::io::Error),
    /// `JSON` serialization error.
    Json(serde_json::Error),
    /// Database schema is newer than this application build supports.
    SchemaTooNew {
        /// Highest schema version found in the database.
        found: u32,
        /// Highest schema version supported by this build.
        supported: u32,
    },
    /// A recorded migration checksum or name does not match the compiled migration.
    MigrationChecksumMismatch {
        /// Migration version whose record failed verification.
        version: u32,
        /// Checksum expected by the compiled migration.
        expected: String,
        /// Checksum recorded in the database.
        actual: String,
    },
    /// Migration history is not a contiguous forward-only sequence starting at 1.
    MigrationHistoryCorrupt {
        /// Human-readable reason.
        reason: String,
    },
    /// `PRAGMA integrity_check` did not return `ok`.
    IntegrityCheckFailed {
        /// Raw integrity check output.
        details: String,
    },
    /// Pre-migration backup or automatic restore failed.
    BackupFailed {
        /// Human-readable failure details.
        details: String,
    },
    /// A stored column contained a value outside its allowed domain.
    InvalidStateColumn {
        /// Table name.
        table: &'static str,
        /// Column name.
        column: &'static str,
        /// Stored value.
        value: String,
    },
    /// Another active lease exists for the workspace.
    LeaseConflict {
        /// Workspace that is already leased.
        workspace_id: String,
        /// Lease currently held.
        lease_id: String,
        /// Session that owns the active lease.
        owner_session_id: String,
        /// Run that owns the active lease, if any.
        owner_run_id: Option<String>,
        /// Process that owns the active lease.
        owner_process_id: u32,
    },
    /// Lease ID does not exist.
    LeaseNotFound {
        /// Missing lease ID.
        lease_id: String,
    },
    /// Workspace has no active lease.
    NoActiveLease {
        /// Workspace queried.
        workspace_id: String,
    },
    /// Lease ID is already in use.
    DuplicateLeaseId {
        /// Duplicate lease ID.
        lease_id: String,
    },
    /// Caller is not the lease owner.
    LeaseNotOwned {
        /// Lease ID involved.
        lease_id: String,
    },
    /// Lease is no longer active.
    LeaseNotActive {
        /// Lease ID involved.
        lease_id: String,
        /// Current lease state.
        state: LeaseState,
    },
    /// Lease cannot be reclaimed because liveness evidence does not prove it stale.
    LeaseNotStale {
        /// Lease ID involved.
        lease_id: String,
        /// Why reclaim was refused.
        reason: String,
    },
    /// Attempt record does not exist.
    AttemptNotFound {
        /// Missing attempt ID.
        attempt_id: String,
    },
    /// Attempt insertion requires `Prepared` state.
    InvalidAttemptInitialState {
        /// Attempt ID.
        attempt_id: String,
        /// Supplied state.
        state: AttemptState,
    },
    /// Attempt ID already exists.
    DuplicateAttemptId {
        /// Duplicate attempt ID.
        attempt_id: String,
    },
    /// Another active attempt already owns this execution key.
    AlreadyClaimed {
        /// Owning run identifier.
        run_id: String,
        /// Agent scope.
        agent_scope: String,
        /// Logical turn identifier.
        logical_turn_id: i64,
        /// Tool call identifier.
        tool_call_id: String,
    },
    /// Attempt cannot be retried sequentially because it is not a proven pre-dispatch failure.
    NotRetryable {
        /// Attempt ID rejected for retry.
        attempt_id: String,
        /// Human-readable reason.
        reason: String,
    },
    /// Caller does not own the active claim for this attempt.
    ClaimOwnershipLost {
        /// Attempt ID involved.
        attempt_id: String,
        /// Claim owner presented by the caller.
        claim_owner: String,
    },
    /// Attempt state transition is not allowed.
    InvalidAttemptTransition {
        /// Attempt ID.
        attempt_id: String,
        /// Current state.
        from: AttemptState,
        /// Rejected target state.
        to: AttemptState,
    },
    /// Attempt identifier or metadata field failed validation.
    InvalidAttemptInput {
        /// Field that failed validation.
        field: &'static str,
        /// Validation failure reason.
        reason: &'static str,
    },
    /// Billed usage row failed validation.
    InvalidBilledUsage {
        /// Reason.
        reason: String,
    },
    /// Recovery transaction record failed validation.
    InvalidRecoveryRecord {
        /// Reason.
        reason: String,
    },
    /// Recovery transaction ID already exists.
    DuplicateTxnId {
        /// Duplicate transaction ID.
        txn_id: String,
    },
    /// Recovery transaction does not exist.
    RecoveryTxnNotFound {
        /// Missing transaction ID.
        txn_id: String,
    },
    /// Recovery transaction insertion requires `Prepared` state.
    InvalidRecoveryInitialState {
        /// Supplied state.
        state: RecoveryTxnState,
    },
    /// Compare-and-swap failed because the stored state differed from the expected state.
    RecoveryCasConflict {
        /// Transaction ID.
        txn_id: String,
        /// Expected state.
        expected: RecoveryTxnState,
        /// Actual stored state.
        actual: RecoveryTxnState,
    },
    /// Recovery state transition is not allowed.
    InvalidRecoveryTransition {
        /// Transaction ID.
        txn_id: String,
        /// Current state.
        from: RecoveryTxnState,
        /// Rejected target state.
        to: RecoveryTxnState,
    },
    /// Recovery transaction was not in the expected state.
    RecoveryStateMismatch {
        /// Transaction ID.
        txn_id: String,
        /// Expected state.
        expected: RecoveryTxnState,
        /// Actual stored state.
        actual: RecoveryTxnState,
    },
    /// Shared `SQLite` writer actor panicked, disconnected, or was shut down.
    WriterStopped,
}

impl fmt::Display for SqliteError {
    #[allow(clippy::too_many_lines)]
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sqlite(err) => write!(formatter, "sqlite error: {err}"),
            Self::Io(err) => write!(formatter, "io error: {err}"),
            Self::Json(err) => write!(formatter, "json error: {err}"),
            Self::SchemaTooNew { found, supported } => write!(
                formatter,
                "database schema version {found} is newer than supported version {supported}"
            ),
            Self::MigrationChecksumMismatch {
                version,
                expected,
                actual,
            } => write!(
                formatter,
                "migration {version} checksum mismatch (expected {expected}, found {actual})"
            ),
            Self::MigrationHistoryCorrupt { reason } => {
                write!(formatter, "migration history is corrupt: {reason}")
            }
            Self::IntegrityCheckFailed { details } => {
                write!(formatter, "database integrity check failed: {details}")
            }
            Self::BackupFailed { details } => {
                write!(formatter, "pre-migration backup failed: {details}")
            }
            Self::InvalidStateColumn {
                table,
                column,
                value,
            } => write!(
                formatter,
                "invalid state value '{value}' in {table}.{column}"
            ),
            Self::LeaseConflict {
                workspace_id,
                lease_id,
                owner_session_id,
                owner_run_id,
                owner_process_id,
            } => {
                let run = owner_run_id.as_deref().unwrap_or("none");
                write!(
                    formatter,
                    "workspace '{workspace_id}' write lease {lease_id} is held by session \
                     '{owner_session_id}' (run {run}, pid {owner_process_id}); cancel the owner \
                     or run read-only"
                )
            }
            Self::LeaseNotFound { lease_id } => write!(formatter, "lease '{lease_id}' not found"),
            Self::NoActiveLease { workspace_id } => {
                write!(formatter, "workspace '{workspace_id}' has no active lease")
            }
            Self::DuplicateLeaseId { lease_id } => {
                write!(formatter, "lease id '{lease_id}' is already in use")
            }
            Self::LeaseNotOwned { lease_id } => {
                write!(formatter, "caller does not own lease '{lease_id}'")
            }
            Self::LeaseNotActive { lease_id, state } => write!(
                formatter,
                "lease '{lease_id}' is not active (state {})",
                state.as_str()
            ),
            Self::LeaseNotStale { lease_id, reason } => {
                write!(
                    formatter,
                    "lease '{lease_id}' cannot be reclaimed: {reason}"
                )
            }
            Self::AttemptNotFound { attempt_id } => {
                write!(formatter, "attempt '{attempt_id}' not found")
            }
            Self::InvalidAttemptInitialState { attempt_id, state } => write!(
                formatter,
                "attempt '{attempt_id}' must be inserted as prepared, got {}",
                state.as_str()
            ),
            Self::DuplicateAttemptId { attempt_id } => {
                write!(formatter, "attempt id '{attempt_id}' already exists")
            }
            Self::AlreadyClaimed {
                run_id,
                agent_scope,
                logical_turn_id,
                tool_call_id,
            } => write!(
                formatter,
                "execution key ({run_id}, {agent_scope}, {logical_turn_id}, {tool_call_id}) \
                 already has an active attempt claim"
            ),
            Self::NotRetryable { attempt_id, reason } => {
                write!(
                    formatter,
                    "attempt '{attempt_id}' is not retryable: {reason}"
                )
            }
            Self::ClaimOwnershipLost {
                attempt_id,
                claim_owner,
            } => write!(
                formatter,
                "worker '{claim_owner}' lost claim ownership for attempt '{attempt_id}'"
            ),
            Self::InvalidAttemptTransition {
                attempt_id,
                from,
                to,
            } => write!(
                formatter,
                "invalid attempt transition for '{attempt_id}': {} -> {}",
                from.as_str(),
                to.as_str()
            ),
            Self::InvalidAttemptInput { field, reason } => {
                write!(formatter, "invalid attempt field '{field}': {reason}")
            }
            Self::InvalidBilledUsage { reason } => {
                write!(formatter, "invalid billed usage row: {reason}")
            }
            Self::InvalidRecoveryRecord { reason } => {
                write!(formatter, "invalid recovery transaction: {reason}")
            }
            Self::DuplicateTxnId { txn_id } => {
                write!(formatter, "recovery transaction '{txn_id}' already exists")
            }
            Self::RecoveryTxnNotFound { txn_id } => {
                write!(formatter, "recovery transaction '{txn_id}' not found")
            }
            Self::InvalidRecoveryInitialState { state } => write!(
                formatter,
                "recovery transaction must be inserted as prepared, got {}",
                state.as_str()
            ),
            Self::RecoveryCasConflict {
                txn_id,
                expected,
                actual,
            } => write!(
                formatter,
                "recovery transaction '{txn_id}' expected state {}, found {}",
                expected.as_str(),
                actual.as_str()
            ),
            Self::InvalidRecoveryTransition { txn_id, from, to } => write!(
                formatter,
                "invalid recovery transition for '{txn_id}': {} -> {}",
                from.as_str(),
                to.as_str()
            ),
            Self::RecoveryStateMismatch {
                txn_id,
                expected,
                actual,
            } => write!(
                formatter,
                "recovery transaction '{txn_id}' is {}, expected {}",
                actual.as_str(),
                expected.as_str()
            ),
            Self::WriterStopped => write!(formatter, "sqlite writer actor stopped"),
        }
    }
}

impl Error for SqliteError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Sqlite(err) => Some(err),
            Self::Io(err) => Some(err),
            Self::Json(err) => Some(err),
            _ => None,
        }
    }
}

impl From<rusqlite::Error> for SqliteError {
    fn from(value: rusqlite::Error) -> Self {
        Self::Sqlite(value)
    }
}

impl From<std::io::Error> for SqliteError {
    fn from(value: std::io::Error) -> Self {
        Self::Io(value)
    }
}

impl From<serde_json::Error> for SqliteError {
    fn from(value: serde_json::Error) -> Self {
        Self::Json(value)
    }
}
