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
    /// Attempt state transition is not allowed.
    InvalidAttemptTransition {
        /// Attempt ID.
        attempt_id: String,
        /// Current state.
        from: AttemptState,
        /// Rejected target state.
        to: AttemptState,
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

// ---------------------------------------------------------------------------
// Domain types: leases
// ---------------------------------------------------------------------------

/// Lifecycle state of a workspace write lease.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LeaseState {
    /// Lease is currently held.
    Active,
    /// Lease was released by its owner.
    Released,
    /// Lease was marked stale.
    Stale,
    /// Stale lease was reclaimed by a new owner.
    Reclaimed,
}

impl LeaseState {
    /// Database representation of the state.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Released => "released",
            Self::Stale => "stale",
            Self::Reclaimed => "reclaimed",
        }
    }

    fn parse(value: &str) -> Result<Self, SqliteError> {
        match value {
            "active" => Ok(Self::Active),
            "released" => Ok(Self::Released),
            "stale" => Ok(Self::Stale),
            "reclaimed" => Ok(Self::Reclaimed),
            other => Err(SqliteError::InvalidStateColumn {
                table: "workspace_leases",
                column: "state",
                value: other.to_owned(),
            }),
        }
    }
}

/// Identity of the session, run, process, and boot that owns a write lease.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeaseOwner {
    /// Owning session ID.
    pub session_id: String,
    /// Owning run ID, if the lease belongs to a model run.
    pub run_id: Option<String>,
    /// Owning process ID.
    pub process_id: u32,
    /// Boot identifier of the owning process.
    pub boot_id: String,
}

impl LeaseOwner {
    fn matches(&self, lease: &WorkspaceWriteLease) -> bool {
        self.session_id == lease.owner_session_id
            && self.run_id == lease.owner_run_id
            && self.process_id == lease.owner_process_id
            && self.boot_id == lease.boot_id
    }
}

/// Request to acquire a workspace write lease.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeaseRequest {
    /// Unique lease ID for this acquisition.
    pub lease_id: String,
    /// Workspace being leased.
    pub workspace_id: String,
    /// Owner that will hold the lease.
    pub owner: LeaseOwner,
}

/// A durable workspace write lease row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceWriteLease {
    /// Unique lease ID.
    pub lease_id: String,
    /// Workspace being leased.
    pub workspace_id: String,
    /// Owning session ID.
    pub owner_session_id: String,
    /// Owning run ID, if any.
    pub owner_run_id: Option<String>,
    /// Owning process ID.
    pub owner_process_id: u32,
    /// Boot identifier of the owning process.
    pub boot_id: String,
    /// Unix seconds when the lease was acquired.
    pub acquired_at: i64,
    /// Unix seconds of the last heartbeat.
    pub heartbeat_at: i64,
    /// Current lease state.
    pub state: LeaseState,
}

/// Liveness evidence supplied by a caller that wants to reclaim a stale lease.
///
/// The store never assumes a lease is stale. It only reclaims when this evidence shows that the
/// owning process is not live (either a different boot or its PID is absent from the live set)
/// and the last heartbeat is at least `min_stale_secs` old.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LivenessEvidence {
    /// Boot identifier observed by the caller right now.
    pub current_boot_id: String,
    /// Process IDs the caller observed as live on the current boot.
    pub live_process_ids: Vec<u32>,
    /// Minimum heartbeat age in seconds required before reclaim.
    pub min_stale_secs: i64,
}

impl LivenessEvidence {
    /// Returns `true` when the lease owner may still be running according to this evidence.
    #[must_use]
    pub fn owner_is_live(&self, lease: &WorkspaceWriteLease) -> bool {
        lease.boot_id == self.current_boot_id
            && self.live_process_ids.contains(&lease.owner_process_id)
    }
}

// ---------------------------------------------------------------------------
// Domain types: attempts
// ---------------------------------------------------------------------------

/// Retry classification for tool, MCP, and provider attempts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RetryClass {
    /// Safe to repeat without side effects.
    Safe,
    /// Repeatable when the target supports an idempotency mechanism.
    Idempotent,
    /// Must never be retried automatically after dispatch.
    NonIdempotent,
    /// Side-effect profile is unknown.
    Unknown,
}

impl RetryClass {
    /// Database representation of the class.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Safe => "safe",
            Self::Idempotent => "idempotent",
            Self::NonIdempotent => "non_idempotent",
            Self::Unknown => "unknown",
        }
    }

    fn parse(value: &str) -> Result<Self, SqliteError> {
        match value {
            "safe" => Ok(Self::Safe),
            "idempotent" => Ok(Self::Idempotent),
            "non_idempotent" => Ok(Self::NonIdempotent),
            "unknown" => Ok(Self::Unknown),
            other => Err(SqliteError::InvalidStateColumn {
                table: "attempt_records",
                column: "class",
                value: other.to_owned(),
            }),
        }
    }
}

/// Attempt lifecycle state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AttemptState {
    /// Recorded before execution.
    Prepared,
    /// Dispatch has started; bytes may have reached the target.
    Dispatched,
    /// Target confirmed completion.
    Confirmed,
    /// Outcome is unknown after dispatch and must not be replayed automatically.
    OutcomeUnknown,
    /// Target reported failure.
    Failed,
}

impl AttemptState {
    /// Database representation of the state.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Prepared => "prepared",
            Self::Dispatched => "dispatched",
            Self::Confirmed => "confirmed",
            Self::OutcomeUnknown => "outcome_unknown",
            Self::Failed => "failed",
        }
    }

    fn parse(value: &str) -> Result<Self, SqliteError> {
        match value {
            "prepared" => Ok(Self::Prepared),
            "dispatched" => Ok(Self::Dispatched),
            "confirmed" => Ok(Self::Confirmed),
            "outcome_unknown" => Ok(Self::OutcomeUnknown),
            "failed" => Ok(Self::Failed),
            other => Err(SqliteError::InvalidStateColumn {
                table: "attempt_records",
                column: "state",
                value: other.to_owned(),
            }),
        }
    }

    fn can_transition_to(self, next: Self) -> bool {
        matches!(
            (self, next),
            (Self::Prepared, Self::Dispatched)
                | (
                    Self::Dispatched,
                    Self::Confirmed | Self::Failed | Self::OutcomeUnknown
                )
        )
    }
}

/// Durable attempt record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttemptRecord {
    /// Unique attempt ID.
    pub attempt_id: String,
    /// Run that owns the attempt.
    pub run_id: String,
    /// Tool call ID, when the attempt is a tool call.
    pub tool_call_id: Option<String>,
    /// Target tool, MCP server, or provider.
    pub target: String,
    /// Retry classification.
    pub class: RetryClass,
    /// Current state.
    pub state: AttemptState,
    /// Unix seconds when the attempt was prepared.
    pub created_at: i64,
    /// Unix seconds of the last transition.
    pub updated_at: i64,
}

impl AttemptRecord {
    /// Whether automatic retry is permitted for this attempt.
    ///
    /// Prepared attempts have not been dispatched. Dispatched or failed attempts may only be
    /// retried when `Safe`, or when `Idempotent` and the target supports idempotency keys.
    /// `OutcomeUnknown` and `Confirmed` attempts are never replayed automatically.
    #[must_use]
    pub fn allows_automatic_retry(&self, idempotency_supported: bool) -> bool {
        match self.state {
            AttemptState::Prepared => true,
            AttemptState::Dispatched | AttemptState::Failed => match self.class {
                RetryClass::Safe => true,
                RetryClass::Idempotent => idempotency_supported,
                RetryClass::NonIdempotent | RetryClass::Unknown => false,
            },
            AttemptState::Confirmed | AttemptState::OutcomeUnknown => false,
        }
    }
}

// ---------------------------------------------------------------------------
// Domain types: billing
// ---------------------------------------------------------------------------

/// Source of a billed usage row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UsageSource {
    /// Provider-reported usage.
    Provider,
    /// Estimated usage (for example a stream that ended without usage).
    Estimated,
    /// Manually reconciled usage.
    Manual,
}

impl UsageSource {
    /// Database representation of the source.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Provider => "provider",
            Self::Estimated => "estimated",
            Self::Manual => "manual",
        }
    }

    fn parse(value: &str) -> Result<Self, SqliteError> {
        match value {
            "provider" => Ok(Self::Provider),
            "estimated" => Ok(Self::Estimated),
            "manual" => Ok(Self::Manual),
            other => Err(SqliteError::InvalidStateColumn {
                table: "billed_usage",
                column: "source",
                value: other.to_owned(),
            }),
        }
    }
}

/// Append-only billed usage row keyed by provider request ID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BilledUsage {
    /// Provider request ID; unique key for idempotent insertion.
    pub request_id: String,
    /// Run that issued the request.
    pub run_id: String,
    /// Session that owns the run.
    pub session_id: String,
    /// Provider ID.
    pub provider: String,
    /// Model ID.
    pub model: String,
    /// Prompt/input tokens.
    pub prompt_tokens: i64,
    /// Completion/output tokens.
    pub completion_tokens: i64,
    /// Total tokens reported or computed.
    pub total_tokens: i64,
    /// Cost in millionths of a US dollar.
    pub cost_usd_micros: i64,
    /// Usage source.
    pub source: UsageSource,
    /// Unix seconds when the request occurred.
    pub occurred_at: i64,
    /// Raw provider usage JSON, stored losslessly.
    pub raw_usage_json: String,
}

/// Derived billed usage aggregate.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BilledTotals {
    /// Number of ledger rows included.
    pub request_count: i64,
    /// Sum of prompt tokens.
    pub prompt_tokens: i64,
    /// Sum of completion tokens.
    pub completion_tokens: i64,
    /// Sum of total tokens.
    pub total_tokens: i64,
    /// Sum of cost in micro-dollars.
    pub cost_usd_micros: i64,
}

// ---------------------------------------------------------------------------
// Domain types: recovery transactions
// ---------------------------------------------------------------------------

/// State of a DB-backed recovery transaction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RecoveryTxnState {
    /// Transaction row committed; no files touched yet.
    Prepared,
    /// Files staged in txn-specific staging directory.
    FilesStaged,
    /// Files applied to the workspace.
    FilesApplied,
    /// Final domain state committed and files retained.
    Committed,
    /// Files rolled back to the prior state.
    RolledBack,
    /// Automatic recovery cannot proceed; files preserved for manual repair.
    NeedsManual,
}

impl RecoveryTxnState {
    /// Database representation of the state.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Prepared => "prepared",
            Self::FilesStaged => "files_staged",
            Self::FilesApplied => "files_applied",
            Self::Committed => "committed",
            Self::RolledBack => "rolled_back",
            Self::NeedsManual => "needs_manual",
        }
    }

    fn parse(value: &str) -> Result<Self, SqliteError> {
        match value {
            "prepared" => Ok(Self::Prepared),
            "files_staged" => Ok(Self::FilesStaged),
            "files_applied" => Ok(Self::FilesApplied),
            "committed" => Ok(Self::Committed),
            "rolled_back" => Ok(Self::RolledBack),
            "needs_manual" => Ok(Self::NeedsManual),
            other => Err(SqliteError::InvalidStateColumn {
                table: "recovery_transactions",
                column: "state",
                value: other.to_owned(),
            }),
        }
    }

    fn can_transition_to(self, next: Self) -> bool {
        matches!(
            (self, next),
            (
                Self::Prepared,
                Self::FilesStaged | Self::RolledBack | Self::NeedsManual
            ) | (
                Self::FilesStaged,
                Self::FilesApplied | Self::RolledBack | Self::NeedsManual
            ) | (
                Self::FilesApplied,
                Self::Committed | Self::RolledBack | Self::NeedsManual
            ) | (Self::NeedsManual, Self::RolledBack)
        )
    }
}

/// Durable recovery transaction row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryTransaction {
    /// Unique transaction ID.
    pub txn_id: String,
    /// Kind of operation being journaled.
    pub kind: String,
    /// Current state.
    pub state: RecoveryTxnState,
    /// Manifest JSON describing files and hashes.
    pub manifest_json: String,
    /// Unix seconds when the transaction row was created.
    pub created_at: i64,
    /// Unix seconds of the last transition.
    pub updated_at: i64,
}

// ---------------------------------------------------------------------------
// Migrations
// ---------------------------------------------------------------------------

struct Migration {
    version: u32,
    name: &'static str,
    sql: &'static str,
}

const SCHEMA_MIGRATIONS_SQL: &str = "
CREATE TABLE IF NOT EXISTS schema_migrations (
    version INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    checksum TEXT NOT NULL,
    applied_at INTEGER NOT NULL
);
";

const MIGRATION_1_SQL: &str = "
CREATE TABLE workspace_leases (
    lease_id TEXT PRIMARY KEY,
    workspace_id TEXT NOT NULL,
    owner_session_id TEXT NOT NULL,
    owner_run_id TEXT,
    owner_process_id INTEGER NOT NULL,
    boot_id TEXT NOT NULL,
    acquired_at INTEGER NOT NULL,
    heartbeat_at INTEGER NOT NULL,
    state TEXT NOT NULL CHECK (state IN ('active', 'released', 'stale', 'reclaimed'))
);
CREATE UNIQUE INDEX workspace_leases_one_active_per_workspace
    ON workspace_leases(workspace_id) WHERE state = 'active';
CREATE INDEX workspace_leases_workspace_idx ON workspace_leases(workspace_id);

CREATE TABLE attempt_records (
    attempt_id TEXT PRIMARY KEY,
    run_id TEXT NOT NULL,
    tool_call_id TEXT,
    target TEXT NOT NULL,
    class TEXT NOT NULL CHECK (class IN ('safe', 'idempotent', 'non_idempotent', 'unknown')),
    state TEXT NOT NULL CHECK (state IN ('prepared', 'dispatched', 'confirmed', 'outcome_unknown', 'failed')),
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE INDEX attempt_records_run_idx ON attempt_records(run_id);
";

const MIGRATION_2_SQL: &str = "
CREATE TABLE billed_usage (
    request_id TEXT PRIMARY KEY,
    run_id TEXT NOT NULL,
    session_id TEXT NOT NULL,
    provider TEXT NOT NULL,
    model TEXT NOT NULL,
    prompt_tokens INTEGER NOT NULL CHECK (prompt_tokens >= 0),
    completion_tokens INTEGER NOT NULL CHECK (completion_tokens >= 0),
    total_tokens INTEGER NOT NULL CHECK (total_tokens >= 0),
    cost_usd_micros INTEGER NOT NULL CHECK (cost_usd_micros >= 0),
    source TEXT NOT NULL CHECK (source IN ('provider', 'estimated', 'manual')),
    occurred_at INTEGER NOT NULL,
    raw_usage_json TEXT NOT NULL
);
CREATE INDEX billed_usage_session_idx ON billed_usage(session_id);
CREATE TRIGGER billed_usage_reject_update
BEFORE UPDATE ON billed_usage
BEGIN
    SELECT RAISE(ABORT, 'billed_usage is append-only: UPDATE rejected');
END;
CREATE TRIGGER billed_usage_reject_delete
BEFORE DELETE ON billed_usage
BEGIN
    SELECT RAISE(ABORT, 'billed_usage is append-only: DELETE rejected');
END;
";

const MIGRATION_3_SQL: &str = "
CREATE TABLE recovery_transactions (
    txn_id TEXT PRIMARY KEY,
    kind TEXT NOT NULL,
    state TEXT NOT NULL CHECK (state IN (
        'prepared', 'files_staged', 'files_applied', 'committed', 'rolled_back', 'needs_manual'
    )),
    manifest_json TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE INDEX recovery_transactions_state_idx ON recovery_transactions(state);
";

const MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        name: "leases_and_attempts",
        sql: MIGRATION_1_SQL,
    },
    Migration {
        version: 2,
        name: "billed_usage_append_only",
        sql: MIGRATION_2_SQL,
    },
    Migration {
        version: 3,
        name: "recovery_transactions",
        sql: MIGRATION_3_SQL,
    },
];

struct AppliedMigration {
    version: u32,
    name: String,
    checksum: String,
}

fn migration_checksum(migration: &Migration) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut hasher = Sha256::new();
    hasher.update(format!("{}:{}:{}", migration.version, migration.name, migration.sql).as_bytes());
    let digest = hasher.finalize();
    digest
        .iter()
        .fold(String::with_capacity(digest.len() * 2), |mut acc, &byte| {
            acc.push(char::from(HEX[usize::from(byte >> 4)]));
            acc.push(char::from(HEX[usize::from(byte & 0x0f)]));
            acc
        })
}

fn now_unix_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| {
            i64::try_from(duration.as_secs()).unwrap_or(i64::MAX)
        })
}

fn load_or_bootstrap_migrations(conn: &Connection) -> Result<Vec<AppliedMigration>, SqliteError> {
    let exists: i64 = conn.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'schema_migrations'",
        [],
        |row| row.get(0),
    )?;
    if exists == 0 {
        conn.execute_batch(SCHEMA_MIGRATIONS_SQL)?;
        return Ok(Vec::new());
    }
    load_migrations(conn)
}

fn load_migrations(conn: &Connection) -> Result<Vec<AppliedMigration>, SqliteError> {
    let mut statement =
        conn.prepare("SELECT version, name, checksum FROM schema_migrations ORDER BY version ASC")?;
    let rows = statement.query_map([], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
        ))
    })?;
    let mut applied = Vec::new();
    for row in rows {
        let (version, name, checksum) = row?;
        let version = u32::try_from(version).map_err(|_| SqliteError::MigrationHistoryCorrupt {
            reason: format!("invalid migration version {version}"),
        })?;
        applied.push(AppliedMigration {
            version,
            name,
            checksum,
        });
    }
    Ok(applied)
}

fn verify_migration_history(applied: &[AppliedMigration]) -> Result<u32, SqliteError> {
    let mut current = 0_u32;
    for (index, row) in applied.iter().enumerate() {
        if row.version > APP_SCHEMA_VERSION {
            return Err(SqliteError::SchemaTooNew {
                found: row.version,
                supported: APP_SCHEMA_VERSION,
            });
        }
        let expected_version =
            u32::try_from(index + 1).map_err(|_| SqliteError::MigrationHistoryCorrupt {
                reason: format!("unexpected migration index {index}"),
            })?;
        if row.version != expected_version {
            return Err(SqliteError::MigrationHistoryCorrupt {
                reason: format!(
                    "expected migration version {expected_version}, found {}",
                    row.version
                ),
            });
        }
        let migration =
            MIGRATIONS
                .get(index)
                .ok_or_else(|| SqliteError::MigrationHistoryCorrupt {
                    reason: format!("compiled migration {} missing", row.version),
                })?;
        let expected_checksum = migration_checksum(migration);
        if row.checksum != expected_checksum || row.name != migration.name {
            return Err(SqliteError::MigrationChecksumMismatch {
                version: row.version,
                expected: expected_checksum,
                actual: row.checksum.clone(),
            });
        }
        current = row.version;
    }
    Ok(current)
}

fn apply_pending_migrations(conn: &mut Connection, current: u32) -> Result<(), SqliteError> {
    let applied_at = now_unix_secs();
    for migration in MIGRATIONS.iter().filter(|item| item.version > current) {
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute_batch(migration.sql)?;
        tx.execute(
            "INSERT INTO schema_migrations (version, name, checksum, applied_at) \
             VALUES (?1, ?2, ?3, ?4)",
            params![
                i64::from(migration.version),
                migration.name,
                migration_checksum(migration),
                applied_at
            ],
        )?;
        tx.commit()?;
    }
    Ok(())
}

fn integrity_check_conn(conn: &Connection) -> Result<(), SqliteError> {
    let mut statement = conn.prepare("PRAGMA integrity_check")?;
    let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
    let mut results = Vec::new();
    for row in rows {
        results.push(row?);
    }
    if results.len() == 1 && results.first().is_some_and(|value| value.as_str() == "ok") {
        Ok(())
    } else {
        Err(SqliteError::IntegrityCheckFailed {
            details: results.join("; "),
        })
    }
}

fn configure_connection(conn: &Connection, file_backed: bool) -> Result<(), SqliteError> {
    conn.busy_timeout(BUSY_TIMEOUT)?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    conn.pragma_update(None, "secure_delete", "ON")?;
    if file_backed {
        let _mode: String = conn.query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))?;
    }
    Ok(())
}

fn create_parent_dir(path: &Path) -> Result<(), SqliteError> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    Ok(())
}

fn unique_backup_path(path: &Path, from_version: u32) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_millis());
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("openagent.db");
    let mut attempt = 0_u32;
    loop {
        let suffix = if attempt == 0 {
            String::new()
        } else {
            format!("-{attempt}")
        };
        let candidate =
            path.with_file_name(format!("{file_name}.bak-v{from_version}-{stamp}{suffix}"));
        if !candidate.exists() {
            return candidate;
        }
        attempt = attempt.saturating_add(1);
    }
}

fn backup_before_migration(
    conn: &Connection,
    path: &Path,
    from_version: u32,
) -> Result<PathBuf, SqliteError> {
    let _checkpoint: (i64, i64, i64) =
        conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
            ))
        })?;
    let backup_path = unique_backup_path(path, from_version);
    fs::copy(path, &backup_path).map_err(|err| SqliteError::BackupFailed {
        details: format!("copy to {} failed: {err}", backup_path.display()),
    })?;
    let verify = Connection::open(&backup_path)
        .map_err(SqliteError::from)
        .and_then(|conn| integrity_check_conn(&conn));
    if let Err(err) = verify {
        let _ = fs::remove_file(&backup_path);
        return Err(SqliteError::BackupFailed {
            details: format!("backup integrity check failed: {err}"),
        });
    }
    Ok(backup_path)
}

fn restore_backup(path: &Path, backup: &Path) -> Result<(), std::io::Error> {
    for suffix in ["-wal", "-shm"] {
        let mut sidecar = path.as_os_str().to_os_string();
        sidecar.push(suffix);
        match fs::remove_file(PathBuf::from(sidecar)) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(err),
        }
    }
    fs::copy(backup, path)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Store
// ---------------------------------------------------------------------------

/// `SQLite` authority store.
pub struct SqliteStore {
    conn: Connection,
    path: Option<PathBuf>,
    last_migration_backup: Option<PathBuf>,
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

// ---------------------------------------------------------------------------
// Workspace write leases
// ---------------------------------------------------------------------------

fn lease_from_row(row: &Row<'_>) -> rusqlite::Result<WorkspaceWriteLease> {
    let state_text: String = row.get(8)?;
    let state = LeaseState::parse(&state_text).map_err(|err| conversion_err(8, err))?;
    let pid: i64 = row.get(4)?;
    let owner_process_id = u32::try_from(pid).map_err(|_| {
        conversion_err(
            4,
            SqliteError::InvalidStateColumn {
                table: "workspace_leases",
                column: "owner_process_id",
                value: pid.to_string(),
            },
        )
    })?;
    Ok(WorkspaceWriteLease {
        lease_id: row.get(0)?,
        workspace_id: row.get(1)?,
        owner_session_id: row.get(2)?,
        owner_run_id: row.get(3)?,
        owner_process_id,
        boot_id: row.get(5)?,
        acquired_at: row.get(6)?,
        heartbeat_at: row.get(7)?,
        state,
    })
}

fn conversion_err(index: usize, err: SqliteError) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(index, Type::Text, Box::new(err))
}

const LEASE_SELECT: &str = "SELECT lease_id, workspace_id, owner_session_id, owner_run_id, \
    owner_process_id, boot_id, acquired_at, heartbeat_at, state FROM workspace_leases";

fn fetch_lease(
    conn: &Connection,
    lease_id: &str,
) -> Result<Option<WorkspaceWriteLease>, SqliteError> {
    let sql = format!("{LEASE_SELECT} WHERE lease_id = ?1");
    Ok(conn
        .query_row(&sql, params![lease_id], lease_from_row)
        .optional()?)
}

fn fetch_active_lease(
    conn: &Connection,
    workspace_id: &str,
) -> Result<Option<WorkspaceWriteLease>, SqliteError> {
    let sql = format!("{LEASE_SELECT} WHERE workspace_id = ?1 AND state = 'active'");
    Ok(conn
        .query_row(&sql, params![workspace_id], lease_from_row)
        .optional()?)
}

fn lease_id_exists(conn: &Connection, lease_id: &str) -> Result<bool, SqliteError> {
    let count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM workspace_leases WHERE lease_id = ?1",
        params![lease_id],
        |row| row.get(0),
    )?;
    Ok(count > 0)
}

fn insert_active_lease(
    conn: &Connection,
    request: &LeaseRequest,
    now_ts: i64,
) -> Result<WorkspaceWriteLease, SqliteError> {
    if lease_id_exists(conn, &request.lease_id)? {
        return Err(SqliteError::DuplicateLeaseId {
            lease_id: request.lease_id.clone(),
        });
    }
    conn.execute(
        "INSERT INTO workspace_leases (lease_id, workspace_id, owner_session_id, owner_run_id, \
         owner_process_id, boot_id, acquired_at, heartbeat_at, state) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'active')",
        params![
            request.lease_id,
            request.workspace_id,
            request.owner.session_id,
            request.owner.run_id,
            i64::from(request.owner.process_id),
            request.owner.boot_id,
            now_ts,
            now_ts
        ],
    )?;
    Ok(WorkspaceWriteLease {
        lease_id: request.lease_id.clone(),
        workspace_id: request.workspace_id.clone(),
        owner_session_id: request.owner.session_id.clone(),
        owner_run_id: request.owner.run_id.clone(),
        owner_process_id: request.owner.process_id,
        boot_id: request.owner.boot_id.clone(),
        acquired_at: now_ts,
        heartbeat_at: now_ts,
        state: LeaseState::Active,
    })
}

impl SqliteStore {
    /// Acquire the single active write lease for a workspace inside one immediate transaction.
    ///
    /// # Errors
    ///
    /// Returns [`SqliteError::LeaseConflict`] naming the current owner when another active lease
    /// exists, [`SqliteError::DuplicateLeaseId`] when the lease ID was used before, or a
    /// `SQLite` error.
    pub fn acquire_lease(
        &mut self,
        request: &LeaseRequest,
        now_ts: i64,
    ) -> Result<WorkspaceWriteLease, SqliteError> {
        self.with_immediate_transaction(|tx| {
            if let Some(existing) = fetch_active_lease(tx, &request.workspace_id)? {
                return Err(SqliteError::LeaseConflict {
                    workspace_id: request.workspace_id.clone(),
                    lease_id: existing.lease_id,
                    owner_session_id: existing.owner_session_id,
                    owner_run_id: existing.owner_run_id,
                    owner_process_id: existing.owner_process_id,
                });
            }
            insert_active_lease(tx, request, now_ts)
        })
    }

    /// Update the heartbeat of an active lease. Only the recorded owner may heartbeat.
    ///
    /// # Errors
    ///
    /// Returns [`SqliteError::LeaseNotFound`], [`SqliteError::LeaseNotOwned`],
    /// [`SqliteError::LeaseNotActive`], or a `SQLite` error.
    pub fn heartbeat_lease(
        &mut self,
        lease_id: &str,
        owner: &LeaseOwner,
        now_ts: i64,
    ) -> Result<WorkspaceWriteLease, SqliteError> {
        self.with_immediate_transaction(|tx| {
            let Some(lease) = fetch_lease(tx, lease_id)? else {
                return Err(SqliteError::LeaseNotFound {
                    lease_id: lease_id.to_owned(),
                });
            };
            if !owner.matches(&lease) {
                return Err(SqliteError::LeaseNotOwned {
                    lease_id: lease_id.to_owned(),
                });
            }
            if lease.state != LeaseState::Active {
                return Err(SqliteError::LeaseNotActive {
                    lease_id: lease_id.to_owned(),
                    state: lease.state,
                });
            }
            let changed = tx.execute(
                "UPDATE workspace_leases SET heartbeat_at = ?1 \
                 WHERE lease_id = ?2 AND state = 'active' AND owner_session_id = ?3 \
                 AND owner_process_id = ?4 AND boot_id = ?5 AND owner_run_id IS ?6",
                params![
                    now_ts,
                    lease_id,
                    owner.session_id,
                    i64::from(owner.process_id),
                    owner.boot_id,
                    owner.run_id.as_deref()
                ],
            )?;
            if changed != 1 {
                return Err(SqliteError::LeaseNotOwned {
                    lease_id: lease_id.to_owned(),
                });
            }
            fetch_lease(tx, lease_id)?.ok_or_else(|| SqliteError::LeaseNotFound {
                lease_id: lease_id.to_owned(),
            })
        })
    }

    /// Release an active lease. Only the recorded owner may release; releasing an already
    /// released lease by the same owner is idempotent.
    ///
    /// # Errors
    ///
    /// Returns [`SqliteError::LeaseNotFound`], [`SqliteError::LeaseNotOwned`],
    /// [`SqliteError::LeaseNotActive`], or a `SQLite` error.
    pub fn release_lease(&mut self, lease_id: &str, owner: &LeaseOwner) -> Result<(), SqliteError> {
        self.with_immediate_transaction(|tx| {
            let Some(lease) = fetch_lease(tx, lease_id)? else {
                return Err(SqliteError::LeaseNotFound {
                    lease_id: lease_id.to_owned(),
                });
            };
            if !owner.matches(&lease) {
                return Err(SqliteError::LeaseNotOwned {
                    lease_id: lease_id.to_owned(),
                });
            }
            match lease.state {
                LeaseState::Released => Ok(()),
                LeaseState::Active => {
                    let changed = tx.execute(
                        "UPDATE workspace_leases SET state = 'released' \
                         WHERE lease_id = ?1 AND state = 'active' AND owner_session_id = ?2 \
                         AND owner_process_id = ?3 AND boot_id = ?4 AND owner_run_id IS ?5",
                        params![
                            lease_id,
                            owner.session_id,
                            i64::from(owner.process_id),
                            owner.boot_id,
                            owner.run_id.as_deref()
                        ],
                    )?;
                    if changed == 1 {
                        Ok(())
                    } else {
                        Err(SqliteError::LeaseNotOwned {
                            lease_id: lease_id.to_owned(),
                        })
                    }
                }
                LeaseState::Stale | LeaseState::Reclaimed => Err(SqliteError::LeaseNotActive {
                    lease_id: lease_id.to_owned(),
                    state: lease.state,
                }),
            }
        })
    }

    /// Look up the active lease for a workspace.
    ///
    /// # Errors
    ///
    /// Returns a `SQLite` or row conversion error.
    pub fn active_lease(
        &self,
        workspace_id: &str,
    ) -> Result<Option<WorkspaceWriteLease>, SqliteError> {
        fetch_active_lease(&self.conn, workspace_id)
    }

    /// Look up a lease by ID regardless of state.
    ///
    /// # Errors
    ///
    /// Returns a `SQLite` or row conversion error.
    pub fn lease_by_id(&self, lease_id: &str) -> Result<Option<WorkspaceWriteLease>, SqliteError> {
        fetch_lease(&self.conn, lease_id)
    }

    /// Reclaim a stale active lease and acquire a new active lease for `request` in one immediate
    /// transaction.
    ///
    /// Reclaim is refused unless `evidence` proves the owner is not live and the heartbeat is at
    /// least `evidence.min_stale_secs` old. A live owner is never stolen.
    ///
    /// # Errors
    ///
    /// Returns [`SqliteError::NoActiveLease`], [`SqliteError::LeaseNotStale`],
    /// [`SqliteError::DuplicateLeaseId`], or a `SQLite` error.
    pub fn reclaim_stale_lease(
        &mut self,
        request: &LeaseRequest,
        evidence: &LivenessEvidence,
        now_ts: i64,
    ) -> Result<WorkspaceWriteLease, SqliteError> {
        self.with_immediate_transaction(|tx| {
            let Some(existing) = fetch_active_lease(tx, &request.workspace_id)? else {
                return Err(SqliteError::NoActiveLease {
                    workspace_id: request.workspace_id.clone(),
                });
            };
            if evidence.owner_is_live(&existing) {
                return Err(SqliteError::LeaseNotStale {
                    lease_id: existing.lease_id,
                    reason: "owner process is still live".to_owned(),
                });
            }
            let age = now_ts.saturating_sub(existing.heartbeat_at);
            if age < evidence.min_stale_secs {
                return Err(SqliteError::LeaseNotStale {
                    lease_id: existing.lease_id,
                    reason: format!("heartbeat is fresh ({age}s < {}s)", evidence.min_stale_secs),
                });
            }
            let changed = tx.execute(
                "UPDATE workspace_leases SET state = 'reclaimed' \
                 WHERE lease_id = ?1 AND state = 'active'",
                params![existing.lease_id],
            )?;
            if changed != 1 {
                return Err(SqliteError::NoActiveLease {
                    workspace_id: request.workspace_id.clone(),
                });
            }
            insert_active_lease(tx, request, now_ts)
        })
    }
}

// ---------------------------------------------------------------------------
// Attempt records
// ---------------------------------------------------------------------------

const ATTEMPT_SELECT: &str = "SELECT attempt_id, run_id, tool_call_id, target, class, state, \
    created_at, updated_at FROM attempt_records";

fn attempt_from_row(row: &Row<'_>) -> rusqlite::Result<AttemptRecord> {
    let class_text: String = row.get(4)?;
    let class = RetryClass::parse(&class_text).map_err(|err| conversion_err(4, err))?;
    let state_text: String = row.get(5)?;
    let state = AttemptState::parse(&state_text).map_err(|err| conversion_err(5, err))?;
    Ok(AttemptRecord {
        attempt_id: row.get(0)?,
        run_id: row.get(1)?,
        tool_call_id: row.get(2)?,
        target: row.get(3)?,
        class,
        state,
        created_at: row.get(6)?,
        updated_at: row.get(7)?,
    })
}

fn fetch_attempt(
    conn: &Connection,
    attempt_id: &str,
) -> Result<Option<AttemptRecord>, SqliteError> {
    let sql = format!("{ATTEMPT_SELECT} WHERE attempt_id = ?1");
    Ok(conn
        .query_row(&sql, params![attempt_id], attempt_from_row)
        .optional()?)
}

fn transition_attempt_in(
    conn: &Connection,
    attempt_id: &str,
    to: AttemptState,
    now_ts: i64,
) -> Result<AttemptRecord, SqliteError> {
    let Some(existing) = fetch_attempt(conn, attempt_id)? else {
        return Err(SqliteError::AttemptNotFound {
            attempt_id: attempt_id.to_owned(),
        });
    };
    if !existing.state.can_transition_to(to) {
        return Err(SqliteError::InvalidAttemptTransition {
            attempt_id: attempt_id.to_owned(),
            from: existing.state,
            to,
        });
    }
    let changed = conn.execute(
        "UPDATE attempt_records SET state = ?1, updated_at = ?2 \
         WHERE attempt_id = ?3 AND state = ?4",
        params![to.as_str(), now_ts, attempt_id, existing.state.as_str()],
    )?;
    if changed != 1 {
        return Err(SqliteError::InvalidAttemptTransition {
            attempt_id: attempt_id.to_owned(),
            from: existing.state,
            to,
        });
    }
    fetch_attempt(conn, attempt_id)?.ok_or_else(|| SqliteError::AttemptNotFound {
        attempt_id: attempt_id.to_owned(),
    })
}

impl SqliteStore {
    /// Insert a new attempt record. The record must be in [`AttemptState::Prepared`].
    ///
    /// # Errors
    ///
    /// Returns [`SqliteError::InvalidAttemptInitialState`] when the record is not prepared,
    /// [`SqliteError::DuplicateAttemptId`] when the ID exists, or a `SQLite` error.
    pub fn prepare_attempt(&mut self, attempt: &AttemptRecord) -> Result<(), SqliteError> {
        if attempt.state != AttemptState::Prepared {
            return Err(SqliteError::InvalidAttemptInitialState {
                attempt_id: attempt.attempt_id.clone(),
                state: attempt.state,
            });
        }
        self.with_immediate_transaction(|tx| {
            if fetch_attempt(tx, &attempt.attempt_id)?.is_some() {
                return Err(SqliteError::DuplicateAttemptId {
                    attempt_id: attempt.attempt_id.clone(),
                });
            }
            tx.execute(
                "INSERT INTO attempt_records (attempt_id, run_id, tool_call_id, target, class, \
                 state, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, 'prepared', ?6, ?7)",
                params![
                    attempt.attempt_id,
                    attempt.run_id,
                    attempt.tool_call_id,
                    attempt.target,
                    attempt.class.as_str(),
                    attempt.created_at,
                    attempt.updated_at
                ],
            )?;
            Ok(())
        })
    }

    /// Compare-and-swap an attempt state transition.
    ///
    /// Allowed transitions are `Prepared -> Dispatched` and
    /// `Dispatched -> Confirmed | Failed | OutcomeUnknown`.
    ///
    /// # Errors
    ///
    /// Returns [`SqliteError::AttemptNotFound`] or [`SqliteError::InvalidAttemptTransition`].
    pub fn transition_attempt(
        &mut self,
        attempt_id: &str,
        to: AttemptState,
        now_ts: i64,
    ) -> Result<AttemptRecord, SqliteError> {
        self.with_immediate_transaction(|tx| transition_attempt_in(tx, attempt_id, to, now_ts))
    }

    /// Transition an attempt from `Prepared` to `Dispatched`. Must be committed before any bytes
    /// reach the target.
    ///
    /// # Errors
    ///
    /// Returns [`SqliteError::AttemptNotFound`] or [`SqliteError::InvalidAttemptTransition`].
    pub fn dispatch_attempt(
        &mut self,
        attempt_id: &str,
        now_ts: i64,
    ) -> Result<AttemptRecord, SqliteError> {
        self.transition_attempt(attempt_id, AttemptState::Dispatched, now_ts)
    }

    /// Transition an attempt from `Dispatched` to `Confirmed`.
    ///
    /// # Errors
    ///
    /// Returns [`SqliteError::AttemptNotFound`] or [`SqliteError::InvalidAttemptTransition`].
    pub fn confirm_attempt(
        &mut self,
        attempt_id: &str,
        now_ts: i64,
    ) -> Result<AttemptRecord, SqliteError> {
        self.transition_attempt(attempt_id, AttemptState::Confirmed, now_ts)
    }

    /// Transition an attempt from `Dispatched` to `Failed`.
    ///
    /// # Errors
    ///
    /// Returns [`SqliteError::AttemptNotFound`] or [`SqliteError::InvalidAttemptTransition`].
    pub fn fail_attempt(
        &mut self,
        attempt_id: &str,
        now_ts: i64,
    ) -> Result<AttemptRecord, SqliteError> {
        self.transition_attempt(attempt_id, AttemptState::Failed, now_ts)
    }

    /// Transition an attempt from `Dispatched` to `OutcomeUnknown`.
    ///
    /// # Errors
    ///
    /// Returns [`SqliteError::AttemptNotFound`] or [`SqliteError::InvalidAttemptTransition`].
    pub fn mark_attempt_outcome_unknown(
        &mut self,
        attempt_id: &str,
        now_ts: i64,
    ) -> Result<AttemptRecord, SqliteError> {
        self.transition_attempt(attempt_id, AttemptState::OutcomeUnknown, now_ts)
    }

    /// Look up an attempt by ID.
    ///
    /// # Errors
    ///
    /// Returns a `SQLite` or row conversion error.
    pub fn attempt_by_id(&self, attempt_id: &str) -> Result<Option<AttemptRecord>, SqliteError> {
        fetch_attempt(&self.conn, attempt_id)
    }

    /// List attempts for a run in creation order.
    ///
    /// # Errors
    ///
    /// Returns a `SQLite` or row conversion error.
    pub fn attempts_for_run(&self, run_id: &str) -> Result<Vec<AttemptRecord>, SqliteError> {
        let sql =
            format!("{ATTEMPT_SELECT} WHERE run_id = ?1 ORDER BY created_at ASC, attempt_id ASC");
        let mut statement = self.conn.prepare(&sql)?;
        let rows = statement.query_map(params![run_id], attempt_from_row)?;
        let mut attempts = Vec::new();
        for row in rows {
            attempts.push(row?);
        }
        Ok(attempts)
    }
}

// ---------------------------------------------------------------------------
// Billed usage
// ---------------------------------------------------------------------------

const BILLING_SELECT: &str = "SELECT request_id, run_id, session_id, provider, model, \
    prompt_tokens, completion_tokens, total_tokens, cost_usd_micros, source, occurred_at, \
    raw_usage_json FROM billed_usage";

fn billing_from_row(row: &Row<'_>) -> rusqlite::Result<BilledUsage> {
    let source_text: String = row.get(9)?;
    let source = UsageSource::parse(&source_text).map_err(|err| conversion_err(9, err))?;
    Ok(BilledUsage {
        request_id: row.get(0)?,
        run_id: row.get(1)?,
        session_id: row.get(2)?,
        provider: row.get(3)?,
        model: row.get(4)?,
        prompt_tokens: row.get(5)?,
        completion_tokens: row.get(6)?,
        total_tokens: row.get(7)?,
        cost_usd_micros: row.get(8)?,
        source,
        occurred_at: row.get(10)?,
        raw_usage_json: row.get(11)?,
    })
}

fn validate_billed_usage(usage: &BilledUsage) -> Result<(), SqliteError> {
    for (field, value) in [
        ("request_id", usage.request_id.as_str()),
        ("run_id", usage.run_id.as_str()),
        ("session_id", usage.session_id.as_str()),
        ("provider", usage.provider.as_str()),
        ("model", usage.model.as_str()),
    ] {
        if value.is_empty() {
            return Err(SqliteError::InvalidBilledUsage {
                reason: format!("{field} must not be empty"),
            });
        }
    }
    if usage.prompt_tokens < 0 || usage.completion_tokens < 0 || usage.total_tokens < 0 {
        return Err(SqliteError::InvalidBilledUsage {
            reason: "token counts must be non-negative".to_owned(),
        });
    }
    if usage.cost_usd_micros < 0 {
        return Err(SqliteError::InvalidBilledUsage {
            reason: "cost must be non-negative".to_owned(),
        });
    }
    serde_json::from_str::<serde_json::Value>(&usage.raw_usage_json).map_err(|err| {
        SqliteError::InvalidBilledUsage {
            reason: format!("raw_usage_json is not valid JSON: {err}"),
        }
    })?;
    Ok(())
}

fn totals_from_row(row: &Row<'_>) -> rusqlite::Result<BilledTotals> {
    Ok(BilledTotals {
        request_count: row.get(0)?,
        prompt_tokens: row.get(1)?,
        completion_tokens: row.get(2)?,
        total_tokens: row.get(3)?,
        cost_usd_micros: row.get(4)?,
    })
}

impl SqliteStore {
    /// Append a billed usage row. Duplicate `request_id` inserts are ignored idempotently and
    /// return `Ok(false)`; a first insert returns `Ok(true)`.
    ///
    /// # Errors
    ///
    /// Returns [`SqliteError::InvalidBilledUsage`] when fields are invalid or `raw_usage_json`
    /// is not valid JSON, or a `SQLite` error.
    pub fn insert_billed_usage(&mut self, usage: &BilledUsage) -> Result<bool, SqliteError> {
        validate_billed_usage(usage)?;
        let changed = self.conn.execute(
            "INSERT OR IGNORE INTO billed_usage (request_id, run_id, session_id, provider, model, \
             prompt_tokens, completion_tokens, total_tokens, cost_usd_micros, source, occurred_at, \
             raw_usage_json) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                usage.request_id,
                usage.run_id,
                usage.session_id,
                usage.provider,
                usage.model,
                usage.prompt_tokens,
                usage.completion_tokens,
                usage.total_tokens,
                usage.cost_usd_micros,
                usage.source.as_str(),
                usage.occurred_at,
                usage.raw_usage_json
            ],
        )?;
        Ok(changed == 1)
    }

    /// Look up a billed usage row by request ID.
    ///
    /// # Errors
    ///
    /// Returns a `SQLite` or row conversion error.
    pub fn usage_for_request(&self, request_id: &str) -> Result<Option<BilledUsage>, SqliteError> {
        let sql = format!("{BILLING_SELECT} WHERE request_id = ?1");
        Ok(self
            .conn
            .query_row(&sql, params![request_id], billing_from_row)
            .optional()?)
    }

    /// List ledger rows for a session in occurrence order.
    ///
    /// # Errors
    ///
    /// Returns a `SQLite` or row conversion error.
    pub fn usage_rows_for_session(
        &self,
        session_id: &str,
    ) -> Result<Vec<BilledUsage>, SqliteError> {
        let sql = format!(
            "{BILLING_SELECT} WHERE session_id = ?1 ORDER BY occurred_at ASC, request_id ASC"
        );
        let mut statement = self.conn.prepare(&sql)?;
        let rows = statement.query_map(params![session_id], billing_from_row)?;
        let mut usage = Vec::new();
        for row in rows {
            usage.push(row?);
        }
        Ok(usage)
    }

    /// Derive billed totals for a session directly from the append-only ledger.
    ///
    /// # Errors
    ///
    /// Returns a `SQLite` error.
    pub fn usage_totals_for_session(&self, session_id: &str) -> Result<BilledTotals, SqliteError> {
        Ok(self.conn.query_row(
            "SELECT COUNT(*), COALESCE(SUM(prompt_tokens), 0), \
             COALESCE(SUM(completion_tokens), 0), COALESCE(SUM(total_tokens), 0), \
             COALESCE(SUM(cost_usd_micros), 0) FROM billed_usage WHERE session_id = ?1",
            params![session_id],
            totals_from_row,
        )?)
    }

    /// Derive global billed totals directly from the append-only ledger.
    ///
    /// # Errors
    ///
    /// Returns a `SQLite` error.
    pub fn usage_totals_global(&self) -> Result<BilledTotals, SqliteError> {
        Ok(self.conn.query_row(
            "SELECT COUNT(*), COALESCE(SUM(prompt_tokens), 0), \
             COALESCE(SUM(completion_tokens), 0), COALESCE(SUM(total_tokens), 0), \
             COALESCE(SUM(cost_usd_micros), 0) FROM billed_usage",
            [],
            totals_from_row,
        )?)
    }
}

// ---------------------------------------------------------------------------
// Recovery transactions
// ---------------------------------------------------------------------------

const RECOVERY_SELECT: &str = "SELECT txn_id, kind, state, manifest_json, created_at, \
    updated_at FROM recovery_transactions";

fn recovery_from_row(row: &Row<'_>) -> rusqlite::Result<RecoveryTransaction> {
    let state_text: String = row.get(2)?;
    let state = RecoveryTxnState::parse(&state_text).map_err(|err| conversion_err(2, err))?;
    Ok(RecoveryTransaction {
        txn_id: row.get(0)?,
        kind: row.get(1)?,
        state,
        manifest_json: row.get(3)?,
        created_at: row.get(4)?,
        updated_at: row.get(5)?,
    })
}

fn fetch_recovery_txn(
    conn: &Connection,
    txn_id: &str,
) -> Result<Option<RecoveryTransaction>, SqliteError> {
    let sql = format!("{RECOVERY_SELECT} WHERE txn_id = ?1");
    Ok(conn
        .query_row(&sql, params![txn_id], recovery_from_row)
        .optional()?)
}

fn validate_recovery_txn(txn: &RecoveryTransaction) -> Result<(), SqliteError> {
    if txn.txn_id.is_empty() {
        return Err(SqliteError::InvalidRecoveryRecord {
            reason: "txn_id must not be empty".to_owned(),
        });
    }
    if txn.kind.is_empty() {
        return Err(SqliteError::InvalidRecoveryRecord {
            reason: "kind must not be empty".to_owned(),
        });
    }
    serde_json::from_str::<serde_json::Value>(&txn.manifest_json).map_err(|err| {
        SqliteError::InvalidRecoveryRecord {
            reason: format!("manifest_json is not valid JSON: {err}"),
        }
    })?;
    Ok(())
}

fn list_recovery_where(
    conn: &Connection,
    filter_sql: &str,
) -> Result<Vec<RecoveryTransaction>, SqliteError> {
    let sql = format!("{RECOVERY_SELECT} {filter_sql} ORDER BY created_at ASC, txn_id ASC");
    let mut statement = conn.prepare(&sql)?;
    let rows = statement.query_map([], recovery_from_row)?;
    let mut transactions = Vec::new();
    for row in rows {
        transactions.push(row?);
    }
    Ok(transactions)
}

impl SqliteStore {
    /// Insert a new recovery transaction row. The row must be in
    /// [`RecoveryTxnState::Prepared`].
    ///
    /// # Errors
    ///
    /// Returns [`SqliteError::InvalidRecoveryInitialState`],
    /// [`SqliteError::InvalidRecoveryRecord`], [`SqliteError::DuplicateTxnId`], or a `SQLite`
    /// error.
    pub fn insert_recovery_transaction(
        &mut self,
        txn: &RecoveryTransaction,
    ) -> Result<(), SqliteError> {
        validate_recovery_txn(txn)?;
        if txn.state != RecoveryTxnState::Prepared {
            return Err(SqliteError::InvalidRecoveryInitialState { state: txn.state });
        }
        self.with_immediate_transaction(|db_tx| {
            if fetch_recovery_txn(db_tx, &txn.txn_id)?.is_some() {
                return Err(SqliteError::DuplicateTxnId {
                    txn_id: txn.txn_id.clone(),
                });
            }
            db_tx.execute(
                "INSERT INTO recovery_transactions (txn_id, kind, state, manifest_json, \
                 created_at, updated_at) VALUES (?1, ?2, 'prepared', ?3, ?4, ?5)",
                params![
                    txn.txn_id,
                    txn.kind,
                    txn.manifest_json,
                    txn.created_at,
                    txn.updated_at
                ],
            )?;
            Ok(())
        })
    }

    /// Compare-and-swap a recovery transaction from `from` to `to`.
    ///
    /// # Errors
    ///
    /// Returns [`SqliteError::RecoveryTxnNotFound`], [`SqliteError::RecoveryCasConflict`], or
    /// [`SqliteError::InvalidRecoveryTransition`].
    pub fn cas_recovery_transition(
        &mut self,
        txn_id: &str,
        from: RecoveryTxnState,
        to: RecoveryTxnState,
        now_ts: i64,
    ) -> Result<RecoveryTransaction, SqliteError> {
        self.with_immediate_transaction(|db_tx| {
            let Some(existing) = fetch_recovery_txn(db_tx, txn_id)? else {
                return Err(SqliteError::RecoveryTxnNotFound {
                    txn_id: txn_id.to_owned(),
                });
            };
            if existing.state != from {
                return Err(SqliteError::RecoveryCasConflict {
                    txn_id: txn_id.to_owned(),
                    expected: from,
                    actual: existing.state,
                });
            }
            if !from.can_transition_to(to) {
                return Err(SqliteError::InvalidRecoveryTransition {
                    txn_id: txn_id.to_owned(),
                    from,
                    to,
                });
            }
            let changed = db_tx.execute(
                "UPDATE recovery_transactions SET state = ?1, updated_at = ?2 \
                 WHERE txn_id = ?3 AND state = ?4",
                params![to.as_str(), now_ts, txn_id, from.as_str()],
            )?;
            if changed != 1 {
                let actual =
                    fetch_recovery_txn(db_tx, txn_id)?.map_or(existing.state, |row| row.state);
                return Err(SqliteError::RecoveryCasConflict {
                    txn_id: txn_id.to_owned(),
                    expected: from,
                    actual,
                });
            }
            fetch_recovery_txn(db_tx, txn_id)?.ok_or_else(|| SqliteError::RecoveryTxnNotFound {
                txn_id: txn_id.to_owned(),
            })
        })
    }

    /// Commit the final domain update and mark a recovery transaction `Committed` in one
    /// immediate transaction. If either step fails, both are rolled back.
    ///
    /// # Errors
    ///
    /// Returns [`SqliteError::RecoveryTxnNotFound`], [`SqliteError::RecoveryCasConflict`],
    /// [`SqliteError::InvalidRecoveryTransition`], or any error returned by `domain_update`.
    pub fn commit_with_recovery_transaction(
        &mut self,
        txn_id: &str,
        from: RecoveryTxnState,
        now_ts: i64,
        domain_update: impl FnOnce(&Transaction<'_>) -> Result<(), SqliteError>,
    ) -> Result<(), SqliteError> {
        self.with_immediate_transaction(|db_tx| {
            let Some(existing) = fetch_recovery_txn(db_tx, txn_id)? else {
                return Err(SqliteError::RecoveryTxnNotFound {
                    txn_id: txn_id.to_owned(),
                });
            };
            if existing.state != from {
                return Err(SqliteError::RecoveryCasConflict {
                    txn_id: txn_id.to_owned(),
                    expected: from,
                    actual: existing.state,
                });
            }
            if !from.can_transition_to(RecoveryTxnState::Committed) {
                return Err(SqliteError::InvalidRecoveryTransition {
                    txn_id: txn_id.to_owned(),
                    from,
                    to: RecoveryTxnState::Committed,
                });
            }
            let changed = db_tx.execute(
                "UPDATE recovery_transactions SET state = 'committed', updated_at = ?1 \
                 WHERE txn_id = ?2 AND state = ?3",
                params![now_ts, txn_id, from.as_str()],
            )?;
            if changed != 1 {
                let actual =
                    fetch_recovery_txn(db_tx, txn_id)?.map_or(existing.state, |row| row.state);
                return Err(SqliteError::RecoveryCasConflict {
                    txn_id: txn_id.to_owned(),
                    expected: from,
                    actual,
                });
            }
            domain_update(db_tx)?;
            Ok(())
        })
    }

    /// Look up a recovery transaction by ID.
    ///
    /// # Errors
    ///
    /// Returns a `SQLite` or row conversion error.
    pub fn recovery_transaction(
        &self,
        txn_id: &str,
    ) -> Result<Option<RecoveryTransaction>, SqliteError> {
        fetch_recovery_txn(&self.conn, txn_id)
    }

    /// Fetch a recovery transaction and verify it is in `expected` state.
    ///
    /// # Errors
    ///
    /// Returns [`SqliteError::RecoveryTxnNotFound`] or [`SqliteError::RecoveryStateMismatch`].
    pub fn expect_recovery_state(
        &self,
        txn_id: &str,
        expected: RecoveryTxnState,
    ) -> Result<RecoveryTransaction, SqliteError> {
        let Some(txn) = fetch_recovery_txn(&self.conn, txn_id)? else {
            return Err(SqliteError::RecoveryTxnNotFound {
                txn_id: txn_id.to_owned(),
            });
        };
        if txn.state != expected {
            return Err(SqliteError::RecoveryStateMismatch {
                txn_id: txn_id.to_owned(),
                expected,
                actual: txn.state,
            });
        }
        Ok(txn)
    }

    /// List recovery transactions that still need startup reconciliation (`prepared`,
    /// `files_staged`, `files_applied`, `needs_manual`).
    ///
    /// # Errors
    ///
    /// Returns a `SQLite` or row conversion error.
    pub fn list_incomplete_recovery_transactions(
        &self,
    ) -> Result<Vec<RecoveryTransaction>, SqliteError> {
        list_recovery_where(
            &self.conn,
            "WHERE state IN ('prepared', 'files_staged', 'files_applied', 'needs_manual')",
        )
    }

    /// List committed recovery transactions eligible for roll-forward cleanup.
    ///
    /// # Errors
    ///
    /// Returns a `SQLite` or row conversion error.
    pub fn list_committed_recovery_transactions(
        &self,
    ) -> Result<Vec<RecoveryTransaction>, SqliteError> {
        list_recovery_where(&self.conn, "WHERE state = 'committed'")
    }

    /// List recovery transactions in a specific state.
    ///
    /// # Errors
    ///
    /// Returns a `SQLite` or row conversion error.
    pub fn list_recovery_transactions_in_state(
        &self,
        state: RecoveryTxnState,
    ) -> Result<Vec<RecoveryTransaction>, SqliteError> {
        let sql = format!("{RECOVERY_SELECT} WHERE state = ?1 ORDER BY created_at ASC, txn_id ASC");
        let mut statement = self.conn.prepare(&sql)?;
        let rows = statement.query_map(params![state.as_str()], recovery_from_row)?;
        let mut transactions = Vec::new();
        for row in rows {
            transactions.push(row?);
        }
        Ok(transactions)
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::{
        APP_SCHEMA_VERSION, AttemptRecord, AttemptState, BilledUsage, Db, LeaseOwner, LeaseRequest,
        LeaseState, LivenessEvidence, MIGRATIONS, RecoveryTransaction, RecoveryTxnState,
        RetryClass, SCHEMA_MIGRATIONS_SQL, SqliteError, UsageSource, migration_checksum,
    };
    use rusqlite::Connection;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TempDbDir {
        root: PathBuf,
    }

    impl TempDbDir {
        fn new(label: &str) -> Result<Self, SqliteError> {
            let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
            let stamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |duration| duration.as_nanos());
            let root = std::env::temp_dir().join(format!(
                "openagent-db-{label}-{}-{stamp}-{seq}",
                std::process::id()
            ));
            fs::create_dir_all(&root)?;
            Ok(Self { root })
        }

        fn file_path(&self) -> PathBuf {
            self.root.join("authority.sqlite")
        }
    }

    impl Drop for TempDbDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn open_temp(label: &str) -> Result<(TempDbDir, Db), SqliteError> {
        let dir = TempDbDir::new(label)?;
        let db = Db::open(dir.file_path())?;
        Ok((dir, db))
    }

    fn test_failure(reason: &str) -> SqliteError {
        SqliteError::MigrationHistoryCorrupt {
            reason: reason.to_owned(),
        }
    }

    fn owner(session: &str, run: Option<&str>, pid: u32, boot: &str) -> LeaseOwner {
        LeaseOwner {
            session_id: session.to_owned(),
            run_id: run.map(str::to_owned),
            process_id: pid,
            boot_id: boot.to_owned(),
        }
    }

    fn request(lease_id: &str, workspace_id: &str, lease_owner: &LeaseOwner) -> LeaseRequest {
        LeaseRequest {
            lease_id: lease_id.to_owned(),
            workspace_id: workspace_id.to_owned(),
            owner: lease_owner.clone(),
        }
    }

    fn attempt(attempt_id: &str, run_id: &str, class: RetryClass, now_ts: i64) -> AttemptRecord {
        AttemptRecord {
            attempt_id: attempt_id.to_owned(),
            run_id: run_id.to_owned(),
            tool_call_id: Some(format!("tc-{attempt_id}")),
            target: "bash".to_owned(),
            class,
            state: AttemptState::Prepared,
            created_at: now_ts,
            updated_at: now_ts,
        }
    }

    fn billed(
        request_id: &str,
        run_id: &str,
        session_id: &str,
        prompt_tokens: i64,
        completion_tokens: i64,
        cost_usd_micros: i64,
    ) -> BilledUsage {
        BilledUsage {
            request_id: request_id.to_owned(),
            run_id: run_id.to_owned(),
            session_id: session_id.to_owned(),
            provider: "openrouter".to_owned(),
            model: "test-model".to_owned(),
            prompt_tokens,
            completion_tokens,
            total_tokens: prompt_tokens + completion_tokens,
            cost_usd_micros,
            source: UsageSource::Provider,
            occurred_at: 500,
            raw_usage_json: format!(
                r#"{{"prompt_tokens":{prompt_tokens},"completion_tokens":{completion_tokens}}}"#
            ),
        }
    }

    fn recovery_txn(txn_id: &str) -> RecoveryTransaction {
        RecoveryTransaction {
            txn_id: txn_id.to_owned(),
            kind: "apply_review".to_owned(),
            state: RecoveryTxnState::Prepared,
            manifest_json: r#"{"files":[]}"#.to_owned(),
            created_at: 100,
            updated_at: 100,
        }
    }

    fn create_v1_database(path: &Path) -> Result<(), SqliteError> {
        let conn = Connection::open(path)?;
        conn.execute_batch(SCHEMA_MIGRATIONS_SQL)?;
        let migration = MIGRATIONS
            .first()
            .ok_or_else(|| test_failure("missing v1 migration"))?;
        conn.execute_batch(migration.sql)?;
        conn.execute(
            "INSERT INTO schema_migrations (version, name, checksum, applied_at) \
             VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![
                i64::from(migration.version),
                migration.name,
                migration_checksum(migration),
                1_000_i64
            ],
        )?;
        Ok(())
    }

    #[test]
    fn fresh_database_bootstraps_schema_and_pragmas() -> Result<(), SqliteError> {
        let dir = TempDbDir::new("fresh")?;
        let db = Db::open(dir.file_path())?;
        assert_eq!(db.schema_version()?, APP_SCHEMA_VERSION);
        assert!(db.last_migration_backup().is_none());
        assert!(db.path().is_some());
        db.integrity_check()?;
        let foreign_keys: i64 = db
            .conn
            .query_row("PRAGMA foreign_keys", [], |row| row.get(0))?;
        let secure_delete: i64 = db
            .conn
            .query_row("PRAGMA secure_delete", [], |row| row.get(0))?;
        let journal_mode: String = db
            .conn
            .query_row("PRAGMA journal_mode", [], |row| row.get(0))?;
        assert_eq!(foreign_keys, 1);
        assert_eq!(secure_delete, 1);
        assert_eq!(journal_mode, "wal");
        let rows: i64 = db
            .conn
            .query_row("SELECT COUNT(*) FROM schema_migrations", [], |row| {
                row.get(0)
            })?;
        assert_eq!(rows, i64::from(APP_SCHEMA_VERSION));
        Ok(())
    }

    #[test]
    fn migration_v1_to_v3_fixture_backs_up_and_upgrades() -> Result<(), SqliteError> {
        let dir = TempDbDir::new("migrate")?;
        let path = dir.file_path();
        create_v1_database(&path)?;
        let mut db = Db::open(&path)?;
        assert_eq!(db.schema_version()?, APP_SCHEMA_VERSION);
        let backup = db
            .last_migration_backup()
            .ok_or_else(|| test_failure("expected pre-migration backup"))?;
        assert!(backup.exists());
        let backup_conn = Connection::open(backup)?;
        let backup_version: i64 =
            backup_conn.query_row("SELECT MAX(version) FROM schema_migrations", [], |row| {
                row.get(0)
            })?;
        assert_eq!(backup_version, 1);
        let versions = {
            let mut statement = db
                .conn
                .prepare("SELECT version FROM schema_migrations ORDER BY version ASC")?;
            let raw: Vec<i64> = statement
                .query_map([], |row| row.get(0))?
                .collect::<Result<Vec<_>, _>>()?;
            raw.into_iter()
                .map(u32::try_from)
                .collect::<Result<Vec<_>, _>>()
                .map_err(|_| test_failure("invalid version"))?
        };
        assert_eq!(versions, vec![1, 2, 3]);
        // Tables introduced by v1, v2, and v3 are all usable after the upgrade.
        db.acquire_lease(
            &request("lease-1", "ws-1", &owner("s", Some("r"), 1, "b")),
            10,
        )?;
        assert!(db.insert_billed_usage(&billed("req-1", "r", "s", 1, 2, 3))?);
        db.insert_recovery_transaction(&recovery_txn("txn-1"))?;
        Ok(())
    }

    #[test]
    fn newer_schema_is_refused() -> Result<(), SqliteError> {
        let dir = TempDbDir::new("newer")?;
        let path = dir.file_path();
        let conn = Connection::open(&path)?;
        conn.execute_batch(SCHEMA_MIGRATIONS_SQL)?;
        conn.execute(
            "INSERT INTO schema_migrations (version, name, checksum, applied_at) \
             VALUES (4, 'future', 'checksum', 1)",
            [],
        )?;
        drop(conn);
        match Db::open(&path) {
            Err(SqliteError::SchemaTooNew { found, supported }) => {
                assert_eq!(found, 4);
                assert_eq!(supported, APP_SCHEMA_VERSION);
                Ok(())
            }
            Err(other) => Err(test_failure(&format!("unexpected error: {other}"))),
            Ok(_) => Err(test_failure("expected newer schema refusal")),
        }
    }

    #[test]
    fn tampered_migration_checksum_aborts() -> Result<(), SqliteError> {
        let dir = TempDbDir::new("tamper")?;
        let path = dir.file_path();
        {
            let db = Db::open(&path)?;
            db.integrity_check()?;
        }
        let conn = Connection::open(&path)?;
        conn.execute(
            "UPDATE schema_migrations SET checksum = 'deadbeef' WHERE version = 2",
            [],
        )?;
        drop(conn);
        match Db::open(&path) {
            Err(SqliteError::MigrationChecksumMismatch { version, .. }) => {
                assert_eq!(version, 2);
                Ok(())
            }
            Err(other) => Err(test_failure(&format!("unexpected error: {other}"))),
            Ok(_) => Err(test_failure("expected checksum mismatch refusal")),
        }
    }

    #[test]
    fn active_lease_conflict_and_partial_index() -> Result<(), SqliteError> {
        let dir = TempDbDir::new("lease-conflict")?;
        let path = dir.file_path();
        let mut first_db = Db::open(&path)?;
        let mut second_db = Db::open(&path)?;
        let first_owner = owner("sess-a", Some("run-a"), 100, "boot-1");
        let acquired = first_db.acquire_lease(&request("lease-1", "ws-1", &first_owner), 1_000)?;
        assert_eq!(acquired.state, LeaseState::Active);
        assert_eq!(acquired.acquired_at, 1_000);
        assert_eq!(acquired.heartbeat_at, 1_000);
        let second_owner = owner("sess-b", Some("run-b"), 200, "boot-1");
        let conflict = second_db.acquire_lease(&request("lease-2", "ws-1", &second_owner), 1_001);
        match conflict {
            Err(SqliteError::LeaseConflict {
                workspace_id,
                lease_id,
                owner_session_id,
                owner_run_id,
                owner_process_id,
            }) => {
                assert_eq!(workspace_id, "ws-1");
                assert_eq!(lease_id, "lease-1");
                assert_eq!(owner_session_id, "sess-a");
                assert_eq!(owner_run_id.as_deref(), Some("run-a"));
                assert_eq!(owner_process_id, 100);
                let message = SqliteError::LeaseConflict {
                    workspace_id,
                    lease_id,
                    owner_session_id,
                    owner_run_id,
                    owner_process_id,
                }
                .to_string();
                assert!(message.contains("sess-a"));
                assert!(message.contains("read-only"));
            }
            Err(other) => return Err(test_failure(&format!("unexpected error: {other}"))),
            Ok(_) => return Err(test_failure("expected lease conflict")),
        }
        let active = first_db
            .active_lease("ws-1")?
            .ok_or_else(|| test_failure("expected active lease"))?;
        assert_eq!(active.lease_id, "lease-1");
        let raw_insert = first_db.conn.execute(
            "INSERT INTO workspace_leases (lease_id, workspace_id, owner_session_id, \
             owner_run_id, owner_process_id, boot_id, acquired_at, heartbeat_at, state) \
             VALUES ('lease-raw', 'ws-1', 'sess-c', NULL, 300, 'boot-1', 1, 1, 'active')",
            [],
        );
        assert!(raw_insert.is_err());
        Ok(())
    }

    #[test]
    fn lease_heartbeat_and_release_only_by_owner() -> Result<(), SqliteError> {
        let (_dir, mut db) = open_temp("lease-owner")?;
        let lease_owner = owner("sess-a", Some("run-a"), 100, "boot-1");
        let other = owner("sess-b", Some("run-b"), 200, "boot-1");
        db.acquire_lease(&request("lease-1", "ws-1", &lease_owner), 1_000)?;
        match db.heartbeat_lease("lease-1", &other, 1_005) {
            Err(SqliteError::LeaseNotOwned { lease_id }) => assert_eq!(lease_id, "lease-1"),
            Err(other_err) => return Err(test_failure(&format!("unexpected: {other_err}"))),
            Ok(_) => return Err(test_failure("non-owner heartbeat must fail")),
        }
        let heartbeated = db.heartbeat_lease("lease-1", &lease_owner, 1_005)?;
        assert_eq!(heartbeated.heartbeat_at, 1_005);
        assert_eq!(heartbeated.state, LeaseState::Active);
        match db.release_lease("lease-1", &other) {
            Err(SqliteError::LeaseNotOwned { .. }) => {}
            Err(other_err) => return Err(test_failure(&format!("unexpected: {other_err}"))),
            Ok(()) => return Err(test_failure("non-owner release must fail")),
        }
        assert!(db.active_lease("ws-1")?.is_some());
        db.release_lease("lease-1", &lease_owner)?;
        assert!(db.active_lease("ws-1")?.is_none());
        let released = db
            .lease_by_id("lease-1")?
            .ok_or_else(|| test_failure("missing released lease"))?;
        assert_eq!(released.state, LeaseState::Released);
        db.release_lease("lease-1", &lease_owner)?;
        db.acquire_lease(&request("lease-2", "ws-1", &other), 1_010)?;
        assert_eq!(
            db.active_lease("ws-1")?
                .ok_or_else(|| test_failure("missing new lease"))?
                .lease_id,
            "lease-2"
        );
        Ok(())
    }

    #[test]
    fn stale_reclaim_requires_dead_owner_and_old_heartbeat() -> Result<(), SqliteError> {
        let (_dir, mut db) = open_temp("lease-reclaim")?;
        let prior_owner = owner("sess-a", Some("run-a"), 4_242, "boot-a");
        db.acquire_lease(&request("lease-old", "ws-1", &prior_owner), 1_000)?;
        let new_owner = owner("sess-b", Some("run-b"), 5_252, "boot-b");
        let new_request = request("lease-new", "ws-1", &new_owner);
        let live = LivenessEvidence {
            current_boot_id: "boot-a".to_owned(),
            live_process_ids: vec![4_242],
            min_stale_secs: 30,
        };
        match db.reclaim_stale_lease(&new_request, &live, 2_000) {
            Err(SqliteError::LeaseNotStale { lease_id, reason }) => {
                assert_eq!(lease_id, "lease-old");
                assert!(reason.contains("live"));
            }
            Err(other) => return Err(test_failure(&format!("unexpected: {other}"))),
            Ok(_) => return Err(test_failure("live lease must not be stolen")),
        }
        let after_reboot = LivenessEvidence {
            current_boot_id: "boot-b".to_owned(),
            live_process_ids: vec![4_242],
            min_stale_secs: 30,
        };
        match db.reclaim_stale_lease(&new_request, &after_reboot, 1_029) {
            Err(SqliteError::LeaseNotStale { lease_id, reason }) => {
                assert_eq!(lease_id, "lease-old");
                assert!(reason.contains("fresh"));
            }
            Err(other) => return Err(test_failure(&format!("unexpected: {other}"))),
            Ok(_) => return Err(test_failure("fresh heartbeat must not be reclaimed")),
        }
        assert_eq!(
            db.active_lease("ws-1")?
                .ok_or_else(|| test_failure("missing original lease"))?
                .lease_id,
            "lease-old"
        );
        let reclaimed = db.reclaim_stale_lease(&new_request, &after_reboot, 1_030)?;
        assert_eq!(reclaimed.lease_id, "lease-new");
        assert_eq!(reclaimed.state, LeaseState::Active);
        assert_eq!(reclaimed.acquired_at, 1_030);
        assert_eq!(
            db.lease_by_id("lease-old")?
                .ok_or_else(|| test_failure("missing old lease"))?
                .state,
            LeaseState::Reclaimed
        );
        assert_eq!(
            db.active_lease("ws-1")?
                .ok_or_else(|| test_failure("missing reclaimed lease"))?
                .lease_id,
            "lease-new"
        );
        Ok(())
    }

    #[test]
    fn attempt_transitions_and_invalid_guards() -> Result<(), SqliteError> {
        let (_dir, mut db) = open_temp("attempts")?;
        db.prepare_attempt(&attempt("a1", "run-1", RetryClass::NonIdempotent, 100))?;
        let prepared = db
            .attempt_by_id("a1")?
            .ok_or_else(|| test_failure("missing attempt a1"))?;
        assert_eq!(prepared.state, AttemptState::Prepared);
        let dispatched = db.dispatch_attempt("a1", 110)?;
        assert_eq!(dispatched.state, AttemptState::Dispatched);
        assert_eq!(dispatched.updated_at, 110);
        match db.dispatch_attempt("a1", 111) {
            Err(SqliteError::InvalidAttemptTransition { from, to, .. }) => {
                assert_eq!(from, AttemptState::Dispatched);
                assert_eq!(to, AttemptState::Dispatched);
            }
            Err(other) => return Err(test_failure(&format!("unexpected: {other}"))),
            Ok(_) => return Err(test_failure("second dispatch must fail")),
        }
        let confirmed = db.confirm_attempt("a1", 120)?;
        assert_eq!(confirmed.state, AttemptState::Confirmed);
        match db.fail_attempt("a1", 121) {
            Err(SqliteError::InvalidAttemptTransition { from, to, .. }) => {
                assert_eq!(from, AttemptState::Confirmed);
                assert_eq!(to, AttemptState::Failed);
            }
            Err(other) => return Err(test_failure(&format!("unexpected: {other}"))),
            Ok(_) => return Err(test_failure("terminal state must not transition")),
        }
        db.prepare_attempt(&attempt("a2", "run-1", RetryClass::Unknown, 100))?;
        match db.confirm_attempt("a2", 105) {
            Err(SqliteError::InvalidAttemptTransition { from, to, .. }) => {
                assert_eq!(from, AttemptState::Prepared);
                assert_eq!(to, AttemptState::Confirmed);
            }
            Err(other) => return Err(test_failure(&format!("unexpected: {other}"))),
            Ok(_) => return Err(test_failure("prepared -> confirmed must fail")),
        }
        db.dispatch_attempt("a2", 106)?;
        let unknown = db.mark_attempt_outcome_unknown("a2", 107)?;
        assert_eq!(unknown.state, AttemptState::OutcomeUnknown);
        db.prepare_attempt(&attempt("a3", "run-1", RetryClass::Safe, 100))?;
        db.dispatch_attempt("a3", 108)?;
        let failed = db.fail_attempt("a3", 109)?;
        assert_eq!(failed.state, AttemptState::Failed);
        let attempts = db.attempts_for_run("run-1")?;
        assert_eq!(attempts.len(), 3);
        match db.dispatch_attempt("missing", 110) {
            Err(SqliteError::AttemptNotFound { attempt_id }) => assert_eq!(attempt_id, "missing"),
            Err(other) => return Err(test_failure(&format!("unexpected: {other}"))),
            Ok(_) => return Err(test_failure("missing attempt must fail")),
        }
        Ok(())
    }

    #[test]
    fn attempt_retry_policy_flags() -> Result<(), SqliteError> {
        let (_dir, mut db) = open_temp("attempt-retry")?;
        db.prepare_attempt(&attempt("safe", "run-r", RetryClass::Safe, 100))?;
        db.dispatch_attempt("safe", 101)?;
        db.prepare_attempt(&attempt("idem", "run-r", RetryClass::Idempotent, 100))?;
        db.dispatch_attempt("idem", 101)?;
        db.prepare_attempt(&attempt("nonidem", "run-r", RetryClass::NonIdempotent, 100))?;
        db.dispatch_attempt("nonidem", 101)?;
        db.prepare_attempt(&attempt("unknown", "run-r", RetryClass::Unknown, 100))?;
        db.dispatch_attempt("unknown", 101)?;
        db.prepare_attempt(&attempt("outcome", "run-r", RetryClass::Safe, 100))?;
        db.dispatch_attempt("outcome", 101)?;
        db.mark_attempt_outcome_unknown("outcome", 102)?;
        let safe = db
            .attempt_by_id("safe")?
            .ok_or_else(|| test_failure("missing safe attempt"))?;
        let idem = db
            .attempt_by_id("idem")?
            .ok_or_else(|| test_failure("missing idem attempt"))?;
        let nonidem = db
            .attempt_by_id("nonidem")?
            .ok_or_else(|| test_failure("missing nonidem attempt"))?;
        let unknown = db
            .attempt_by_id("unknown")?
            .ok_or_else(|| test_failure("missing unknown attempt"))?;
        let outcome = db
            .attempt_by_id("outcome")?
            .ok_or_else(|| test_failure("missing outcome attempt"))?;
        assert!(safe.allows_automatic_retry(false));
        assert!(!idem.allows_automatic_retry(false));
        assert!(idem.allows_automatic_retry(true));
        assert!(!nonidem.allows_automatic_retry(true));
        assert!(!unknown.allows_automatic_retry(true));
        assert!(!outcome.allows_automatic_retry(true));
        Ok(())
    }

    #[test]
    fn billing_idempotent_and_aggregates() -> Result<(), SqliteError> {
        let (_dir, mut db) = open_temp("billing")?;
        assert!(db.insert_billed_usage(&billed("req-1", "run-1", "sess-a", 10, 5, 150))?);
        assert!(!db.insert_billed_usage(&billed("req-1", "run-1", "sess-a", 10, 5, 150))?);
        assert!(db.insert_billed_usage(&billed("req-2", "run-2", "sess-a", 20, 10, 300))?);
        assert!(db.insert_billed_usage(&billed("req-3", "run-1", "sess-b", 7, 3, 90))?);
        let stored = db
            .usage_for_request("req-1")?
            .ok_or_else(|| test_failure("missing billed usage req-1"))?;
        assert_eq!(stored.prompt_tokens, 10);
        assert_eq!(stored.completion_tokens, 5);
        assert_eq!(stored.total_tokens, 15);
        assert_eq!(stored.source, UsageSource::Provider);
        assert!(stored.raw_usage_json.contains("\"prompt_tokens\":10"));
        let session_rows = db.usage_rows_for_session("sess-a")?;
        assert_eq!(session_rows.len(), 2);
        let session = db.usage_totals_for_session("sess-a")?;
        assert_eq!(session.request_count, 2);
        assert_eq!(session.prompt_tokens, 30);
        assert_eq!(session.completion_tokens, 15);
        assert_eq!(session.total_tokens, 45);
        assert_eq!(session.cost_usd_micros, 450);
        let global = db.usage_totals_global()?;
        assert_eq!(global.request_count, 3);
        assert_eq!(global.total_tokens, 55);
        assert_eq!(global.cost_usd_micros, 540);
        let empty = db.usage_totals_for_session("sess-none")?;
        assert_eq!(empty.request_count, 0);
        assert_eq!(empty.cost_usd_micros, 0);
        let mut invalid = billed("req-bad", "run-1", "sess-a", 1, 1, 1);
        invalid.prompt_tokens = -1;
        match db.insert_billed_usage(&invalid) {
            Err(SqliteError::InvalidBilledUsage { .. }) => {}
            Err(other) => return Err(test_failure(&format!("unexpected: {other}"))),
            Ok(_) => return Err(test_failure("negative tokens must be rejected")),
        }
        let mut invalid_json = billed("req-bad-json", "run-1", "sess-a", 1, 1, 1);
        invalid_json.raw_usage_json = "{not json".to_owned();
        match db.insert_billed_usage(&invalid_json) {
            Err(SqliteError::InvalidBilledUsage { .. }) => {}
            Err(other) => return Err(test_failure(&format!("unexpected: {other}"))),
            Ok(_) => return Err(test_failure("invalid usage json must be rejected")),
        }
        Ok(())
    }

    #[test]
    fn billing_triggers_reject_mutation_and_restore_keeps_totals() -> Result<(), SqliteError> {
        let (_dir, mut db) = open_temp("billing-triggers")?;
        assert!(db.insert_billed_usage(&billed("req-1", "run-1", "sess-a", 10, 5, 150))?);
        assert!(db.insert_billed_usage(&billed("req-2", "run-2", "sess-a", 20, 10, 300))?);
        let before_session = db.usage_totals_for_session("sess-a")?;
        let before_global = db.usage_totals_global()?;
        let update = db.conn.execute(
            "UPDATE billed_usage SET prompt_tokens = 999 WHERE request_id = 'req-1'",
            [],
        );
        match update {
            Err(err) => assert!(err.to_string().contains("append-only")),
            Ok(_) => return Err(test_failure("UPDATE on billed_usage must be rejected")),
        }
        let delete = db
            .conn
            .execute("DELETE FROM billed_usage WHERE request_id = 'req-1'", []);
        match delete {
            Err(err) => assert!(err.to_string().contains("append-only")),
            Ok(_) => return Err(test_failure("DELETE on billed_usage must be rejected")),
        }
        // Restore-style rewrites of non-billing tables and ledger replay leave totals unchanged.
        db.conn.execute("DELETE FROM workspace_leases", [])?;
        db.conn.execute("DELETE FROM attempt_records", [])?;
        db.conn.execute("DELETE FROM recovery_transactions", [])?;
        assert!(!db.insert_billed_usage(&billed("req-1", "run-1", "sess-a", 10, 5, 150))?);
        assert!(!db.insert_billed_usage(&billed("req-2", "run-2", "sess-a", 20, 10, 300))?);
        assert_eq!(db.usage_totals_for_session("sess-a")?, before_session);
        assert_eq!(db.usage_totals_global()?, before_global);
        // A new run appends normally and advances totals.
        assert!(db.insert_billed_usage(&billed("req-3", "run-3", "sess-a", 1, 1, 5))?);
        let after = db.usage_totals_global()?;
        assert_eq!(after.request_count, before_global.request_count + 1);
        assert_eq!(after.total_tokens, before_global.total_tokens + 2);
        assert_eq!(after.cost_usd_micros, before_global.cost_usd_micros + 5);
        Ok(())
    }

    #[test]
    fn recovery_cas_and_duplicate_txn_rejected() -> Result<(), SqliteError> {
        let (_dir, mut db) = open_temp("recovery-cas")?;
        db.insert_recovery_transaction(&recovery_txn("txn-1"))?;
        match db.insert_recovery_transaction(&recovery_txn("txn-1")) {
            Err(SqliteError::DuplicateTxnId { txn_id }) => assert_eq!(txn_id, "txn-1"),
            Err(other) => return Err(test_failure(&format!("unexpected: {other}"))),
            Ok(()) => return Err(test_failure("duplicate txn id must be rejected")),
        }
        let mut bad_initial = recovery_txn("txn-bad");
        bad_initial.state = RecoveryTxnState::FilesStaged;
        match db.insert_recovery_transaction(&bad_initial) {
            Err(SqliteError::InvalidRecoveryInitialState { state }) => {
                assert_eq!(state, RecoveryTxnState::FilesStaged);
            }
            Err(other) => return Err(test_failure(&format!("unexpected: {other}"))),
            Ok(()) => return Err(test_failure("non-prepared insert must be rejected")),
        }
        assert_eq!(
            db.expect_recovery_state("txn-1", RecoveryTxnState::Prepared)?
                .state,
            RecoveryTxnState::Prepared
        );
        match db.expect_recovery_state("txn-1", RecoveryTxnState::FilesApplied) {
            Err(SqliteError::RecoveryStateMismatch { actual, .. }) => {
                assert_eq!(actual, RecoveryTxnState::Prepared);
            }
            Err(other) => return Err(test_failure(&format!("unexpected: {other}"))),
            Ok(_) => return Err(test_failure("state mismatch must be reported")),
        }
        assert_eq!(db.list_incomplete_recovery_transactions()?.len(), 1);
        assert_eq!(db.list_committed_recovery_transactions()?, []);
        db.cas_recovery_transition(
            "txn-1",
            RecoveryTxnState::Prepared,
            RecoveryTxnState::FilesStaged,
            110,
        )?;
        match db.cas_recovery_transition(
            "txn-1",
            RecoveryTxnState::Prepared,
            RecoveryTxnState::FilesApplied,
            111,
        ) {
            Err(SqliteError::RecoveryCasConflict {
                expected, actual, ..
            }) => {
                assert_eq!(expected, RecoveryTxnState::Prepared);
                assert_eq!(actual, RecoveryTxnState::FilesStaged);
            }
            Err(other) => return Err(test_failure(&format!("unexpected: {other}"))),
            Ok(_) => return Err(test_failure("stale CAS must fail")),
        }
        match db.cas_recovery_transition(
            "txn-1",
            RecoveryTxnState::FilesStaged,
            RecoveryTxnState::Committed,
            112,
        ) {
            Err(SqliteError::InvalidRecoveryTransition { .. }) => {}
            Err(other) => return Err(test_failure(&format!("unexpected: {other}"))),
            Ok(_) => return Err(test_failure("invalid transition must fail")),
        }
        db.cas_recovery_transition(
            "txn-1",
            RecoveryTxnState::FilesStaged,
            RecoveryTxnState::FilesApplied,
            120,
        )?;
        assert_eq!(
            db.list_recovery_transactions_in_state(RecoveryTxnState::FilesApplied)?
                .len(),
            1
        );
        db.cas_recovery_transition(
            "txn-1",
            RecoveryTxnState::FilesApplied,
            RecoveryTxnState::Committed,
            130,
        )?;
        assert_eq!(db.list_incomplete_recovery_transactions()?, []);
        assert_eq!(db.list_committed_recovery_transactions()?.len(), 1);
        db.insert_recovery_transaction(&recovery_txn("txn-2"))?;
        db.cas_recovery_transition(
            "txn-2",
            RecoveryTxnState::Prepared,
            RecoveryTxnState::NeedsManual,
            140,
        )?;
        assert_eq!(db.list_incomplete_recovery_transactions()?.len(), 1);
        db.cas_recovery_transition(
            "txn-2",
            RecoveryTxnState::NeedsManual,
            RecoveryTxnState::RolledBack,
            150,
        )?;
        assert_eq!(db.list_incomplete_recovery_transactions()?, []);
        Ok(())
    }

    #[test]
    fn recovery_commit_is_atomic_with_domain_update() -> Result<(), SqliteError> {
        let (_dir, mut db) = open_temp("recovery-commit")?;
        db.prepare_attempt(&attempt("attempt-1", "run-1", RetryClass::Safe, 100))?;
        db.insert_recovery_transaction(&recovery_txn("txn-1"))?;
        db.cas_recovery_transition(
            "txn-1",
            RecoveryTxnState::Prepared,
            RecoveryTxnState::FilesStaged,
            110,
        )?;
        db.cas_recovery_transition(
            "txn-1",
            RecoveryTxnState::FilesStaged,
            RecoveryTxnState::FilesApplied,
            120,
        )?;
        let failed = db.commit_with_recovery_transaction(
            "txn-1",
            RecoveryTxnState::FilesApplied,
            200,
            |tx| {
                tx.execute(
                    "UPDATE attempt_records SET state = 'dispatched', updated_at = 200 \
                     WHERE attempt_id = 'attempt-1'",
                    [],
                )?;
                Err(test_failure("injected domain failure"))
            },
        );
        assert!(failed.is_err());
        assert_eq!(
            db.recovery_transaction("txn-1")?
                .ok_or_else(|| test_failure("missing txn-1"))?
                .state,
            RecoveryTxnState::FilesApplied
        );
        assert_eq!(
            db.attempt_by_id("attempt-1")?
                .ok_or_else(|| test_failure("missing attempt-1"))?
                .state,
            AttemptState::Prepared
        );
        db.commit_with_recovery_transaction("txn-1", RecoveryTxnState::FilesApplied, 210, |tx| {
            tx.execute(
                "UPDATE attempt_records SET state = 'dispatched', updated_at = 210 \
                     WHERE attempt_id = 'attempt-1'",
                [],
            )?;
            Ok(())
        })?;
        assert_eq!(
            db.expect_recovery_state("txn-1", RecoveryTxnState::Committed)?
                .updated_at,
            210
        );
        let updated = db
            .attempt_by_id("attempt-1")?
            .ok_or_else(|| test_failure("missing attempt-1"))?;
        assert_eq!(updated.state, AttemptState::Dispatched);
        assert_eq!(updated.updated_at, 210);
        match db.commit_with_recovery_transaction(
            "txn-1",
            RecoveryTxnState::FilesApplied,
            220,
            |_| Ok(()),
        ) {
            Err(SqliteError::RecoveryCasConflict { actual, .. }) => {
                assert_eq!(actual, RecoveryTxnState::Committed);
            }
            Err(other) => return Err(test_failure(&format!("unexpected: {other}"))),
            Ok(()) => return Err(test_failure("re-commit must fail CAS")),
        }
        Ok(())
    }
}
