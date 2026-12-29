use super::SqliteError;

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

    pub(super) fn parse(value: &str) -> Result<Self, SqliteError> {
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
    pub(super) fn matches(&self, lease: &WorkspaceWriteLease) -> bool {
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

    pub(super) fn parse(value: &str) -> Result<Self, SqliteError> {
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
    /// Proven failure before dispatch; nothing reached the target (`dispatch_count == 0`).
    FailedPreDispatch,
    /// Dispatch has started; bytes may have reached the target (`dispatch_count >= 1`).
    Dispatched,
    /// Target confirmed completion (`dispatch_count >= 1`).
    Confirmed,
    /// Outcome is unknown after dispatch and must not be replayed automatically
    /// (`dispatch_count >= 1`).
    OutcomeUnknown,
    /// Executed target reported a confirmed failure (`dispatch_count >= 1`).
    Failed,
}

impl AttemptState {
    /// Database representation of the state.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Prepared => "prepared",
            Self::FailedPreDispatch => "failed_pre_dispatch",
            Self::Dispatched => "dispatched",
            Self::Confirmed => "confirmed",
            Self::OutcomeUnknown => "outcome_unknown",
            Self::Failed => "failed",
        }
    }

    pub(super) fn parse(value: &str) -> Result<Self, SqliteError> {
        match value {
            "prepared" => Ok(Self::Prepared),
            "failed_pre_dispatch" => Ok(Self::FailedPreDispatch),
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

    pub(super) fn can_transition_to(self, next: Self) -> bool {
        matches!(
            (self, next),
            (Self::Prepared, Self::Dispatched | Self::FailedPreDispatch)
                | (
                    Self::Dispatched,
                    Self::Confirmed | Self::Failed | Self::OutcomeUnknown
                )
        )
    }
}

/// Durable execution key identifying a single logical tool invocation inside `attempt_records`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct AttemptExecutionKey {
    /// Owning run identifier.
    pub run_id: String,
    /// Agent scope (`"main"` for top-level runs, or a subagent scope identifier).
    pub agent_scope: String,
    /// Monotonic logical turn identifier within `(run_id, agent_scope)`.
    pub logical_turn_id: i64,
    /// Tool call identifier within the turn.
    pub tool_call_id: String,
}

/// Durable attempt record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttemptRecord {
    /// Unique attempt ID.
    pub attempt_id: String,
    /// Run that owns the attempt.
    pub run_id: String,
    /// Agent scope (`"main"` for top-level runs, or a subagent scope identifier).
    pub agent_scope: String,
    /// Logical turn identifier within the run, or `None` for legacy rows.
    pub logical_turn_id: Option<i64>,
    /// Tool call ID, when the attempt is a tool call.
    pub tool_call_id: Option<String>,
    /// Monotonic retry sequence number for the same execution key (starts at 1).
    pub attempt_seq: i64,
    /// Whether this row is the latest attempt for its execution key.
    pub is_latest: bool,
    /// Worker identifier holding the current pre-dispatch claim, if any.
    pub claim_owner: Option<String>,
    /// Unix seconds when the current claim was acquired, if any.
    pub claimed_at: Option<i64>,
    /// Target tool, MCP server, or provider.
    pub target: String,
    /// Retry classification.
    pub class: RetryClass,
    /// Current state.
    pub state: AttemptState,
    /// Number of times dispatch has been committed for this attempt.
    pub dispatch_count: i64,
    /// Stable idempotency key sent to the target, when available.
    pub idempotency_key: Option<String>,
    /// Machine-readable outcome status (for example `"stranded_prepared"`), if set.
    pub outcome_status: Option<String>,
    /// Unix seconds when the attempt was prepared.
    pub created_at: i64,
    /// Unix seconds of the last transition.
    pub updated_at: i64,
}

impl AttemptRecord {
    /// Whether automatic retry is permitted for this attempt.
    ///
    /// Automatic retry is permitted only for attempts that have not been dispatched
    /// ([`AttemptState::Prepared`] or [`AttemptState::FailedPreDispatch`] with
    /// `dispatch_count == 0`). `Dispatched`, `Confirmed`, `OutcomeUnknown`, and post-dispatch
    /// `Failed` attempts are never replayed automatically, even for [`RetryClass::Safe`].
    #[must_use]
    pub fn allows_automatic_retry(&self, idempotency_supported: bool) -> bool {
        let _ = idempotency_supported;
        match self.state {
            AttemptState::Prepared | AttemptState::FailedPreDispatch => self.dispatch_count == 0,
            AttemptState::Dispatched
            | AttemptState::Confirmed
            | AttemptState::OutcomeUnknown
            | AttemptState::Failed => false,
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

    pub(super) fn parse(value: &str) -> Result<Self, SqliteError> {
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

    pub(super) fn parse(value: &str) -> Result<Self, SqliteError> {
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

    pub(super) fn can_transition_to(self, next: Self) -> bool {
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
