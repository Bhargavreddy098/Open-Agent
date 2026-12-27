use serde::{Deserialize, Serialize};
use std::fmt;

/// Lifecycle state of a workspace write lease.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LeaseState {
    /// The lease is held by its owner.
    Active,
    /// The owner or an explicit revocation released the lease.
    Released,
    /// A heartbeat was rejected as expired or the lease was revoked.
    Expired,
    /// Dead-owner evidence was recorded after heartbeat expiry; awaiting reclaim.
    Stale,
    /// A stale or expired lease was reclaimed with dead-owner evidence.
    Reclaimed,
}

impl LeaseState {
    /// Returns the stable lowercase label used in diagnostics and messages.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Released => "released",
            Self::Expired => "expired",
            Self::Stale => "stale",
            Self::Reclaimed => "reclaimed",
        }
    }

    /// Returns `true` only for [`LeaseState::Active`].
    pub const fn is_active(self) -> bool {
        matches!(self, Self::Active)
    }

    /// Returns `true` when the lease no longer blocks workspace acquisition.
    pub const fn is_terminal(self) -> bool {
        matches!(self, Self::Released | Self::Reclaimed)
    }
}

impl fmt::Display for LeaseState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// A persisted workspace write lease record.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceWriteLease {
    /// Unique lease identifier.
    pub lease_id: String,
    /// Workspace this lease serializes.
    pub workspace_id: String,
    /// Session that owns the lease.
    pub owner_session_id: String,
    /// Run that owns the lease.
    pub owner_run_id: String,
    /// Process identifier of the owning process.
    pub owner_process_id: u32,
    /// Boot identifier of the machine that acquired the lease.
    pub boot_id: String,
    /// Time the lease was acquired, in epoch milliseconds.
    pub acquired_at_ms: u64,
    /// Time of the last accepted heartbeat, in epoch milliseconds.
    pub heartbeat_at_ms: u64,
    /// Current lifecycle state.
    pub state: LeaseState,
}

/// Inputs required to acquire a new workspace write lease.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LeaseRequest {
    /// Unique identifier for the new lease.
    pub lease_id: String,
    /// Workspace to serialize.
    pub workspace_id: String,
    /// Session that will own the lease.
    pub owner_session_id: String,
    /// Run that will own the lease.
    pub owner_run_id: String,
    /// Process identifier of the owning process.
    pub owner_process_id: u32,
    /// Boot identifier of the acquiring machine.
    pub boot_id: String,
}

impl LeaseRequest {
    /// Builds a lease acquisition request.
    pub fn new(
        lease_id: impl Into<String>,
        workspace_id: impl Into<String>,
        owner_session_id: impl Into<String>,
        owner_run_id: impl Into<String>,
        owner_process_id: u32,
        boot_id: impl Into<String>,
    ) -> Self {
        Self {
            lease_id: lease_id.into(),
            workspace_id: workspace_id.into(),
            owner_session_id: owner_session_id.into(),
            owner_run_id: owner_run_id.into(),
            owner_process_id,
            boot_id: boot_id.into(),
        }
    }
}

/// Explicit owner liveness evidence supplied by a crash-recovery probe.
///
/// The caller probes the recorded owner process and the current boot
/// identifier. A different boot identifier proves the owning process cannot
/// still be running even if a process with the same identifier exists now. A
/// same-boot process that is reported alive never permits stealing the lease.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnerLiveness {
    /// Boot identifier observed by the recovery probe.
    pub observed_boot_id: String,
    /// Whether the recorded owner process identifier is alive on that boot.
    pub process_alive: bool,
}

impl OwnerLiveness {
    /// Creates liveness evidence for an owner process probe.
    pub fn new(observed_boot_id: impl Into<String>, process_alive: bool) -> Self {
        Self {
            observed_boot_id: observed_boot_id.into(),
            process_alive,
        }
    }

    /// Returns `true` only when the evidence proves the owning process is gone.
    pub fn indicates_owner_dead(&self, lease: &WorkspaceWriteLease) -> bool {
        self.observed_boot_id != lease.boot_id || !self.process_alive
    }
}

/// Lease authority inherited by a subagent run from its parent run.
///
/// The inherited lease keeps the parent's lease identifier and owner. It never
/// inserts a second lease record, and the parent remains responsible for
/// heartbeats and release.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubagentLease {
    /// Parent lease record, unchanged.
    pub lease: WorkspaceWriteLease,
    /// Run that originally acquired the lease.
    pub parent_run_id: String,
    /// Subagent run that inherited the lease.
    pub subagent_run_id: String,
}

/// Errors returned by the workspace lease manager.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LeaseError {
    /// The manager mutex was poisoned by a previous panic.
    Poisoned,
    /// A required request field was empty.
    InvalidRequest(String),
    /// A lease identifier was reused while a record already exists.
    DuplicateLeaseId(String),
    /// The requested lease identifier is unknown.
    UnknownLease(String),
    /// The workspace already has a blocking lease naming its owner.
    Conflict {
        /// Workspace that is already leased.
        workspace_id: String,
        /// Identifier of the blocking lease.
        lease_id: String,
        /// Session that owns the blocking lease.
        owner_session_id: String,
        /// Run that owns the blocking lease.
        owner_run_id: String,
        /// Process that owns the blocking lease.
        owner_process_id: u32,
        /// State of the blocking lease.
        state: LeaseState,
    },
    /// The caller is not the recorded lease owner.
    NotOwner {
        /// Lease that rejected the operation.
        lease_id: String,
        /// Session identifier supplied by the caller.
        owner_session_id: String,
        /// Run identifier supplied by the caller.
        owner_run_id: String,
    },
    /// The lease is not in a state that allows the operation.
    NotActive {
        /// Lease that rejected the operation.
        lease_id: String,
        /// Current lease state.
        state: LeaseState,
    },
    /// The heartbeat timeout has elapsed.
    HeartbeatExpired {
        /// Lease whose heartbeat lapsed.
        lease_id: String,
        /// Current time in epoch milliseconds.
        now_ms: u64,
        /// Time of the last accepted heartbeat.
        last_heartbeat_ms: u64,
    },
    /// The heartbeat timeout has not elapsed yet.
    HeartbeatFresh {
        /// Lease whose heartbeat is still fresh.
        lease_id: String,
        /// Current time in epoch milliseconds.
        now_ms: u64,
        /// Time of the last accepted heartbeat.
        last_heartbeat_ms: u64,
    },
    /// Liveness evidence reports the owner is still alive on the same boot.
    OwnerAlive {
        /// Lease that was not reclaimed.
        lease_id: String,
    },
}

impl fmt::Display for LeaseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Poisoned => f.write_str("workspace lease manager lock was poisoned"),
            Self::InvalidRequest(message) => write!(f, "invalid lease request: {message}"),
            Self::DuplicateLeaseId(lease_id) => {
                write!(f, "lease `{lease_id}` already exists")
            }
            Self::UnknownLease(lease_id) => write!(f, "unknown lease `{lease_id}`"),
            Self::Conflict {
                workspace_id,
                lease_id,
                owner_session_id,
                owner_run_id,
                owner_process_id,
                state,
            } => write!(
                f,
                "workspace `{workspace_id}` write lease `{lease_id}` is held by session \
                 `{owner_session_id}` (run `{owner_run_id}`, process {owner_process_id}, \
                 state {state})"
            ),
            Self::NotOwner {
                lease_id,
                owner_session_id,
                owner_run_id,
            } => write!(
                f,
                "lease `{lease_id}` is not owned by session `{owner_session_id}` \
                 (run `{owner_run_id}`)"
            ),
            Self::NotActive { lease_id, state } => {
                write!(f, "lease `{lease_id}` is not active (state {state})")
            }
            Self::HeartbeatExpired {
                lease_id,
                now_ms,
                last_heartbeat_ms,
            } => write!(
                f,
                "lease `{lease_id}` heartbeat expired at {now_ms} ms \
                 (last heartbeat {last_heartbeat_ms} ms)"
            ),
            Self::HeartbeatFresh {
                lease_id,
                now_ms,
                last_heartbeat_ms,
            } => write!(
                f,
                "lease `{lease_id}` heartbeat is still fresh at {now_ms} ms \
                 (last heartbeat {last_heartbeat_ms} ms)"
            ),
            Self::OwnerAlive { lease_id } => {
                write!(
                    f,
                    "lease `{lease_id}` owner is still alive on the same boot"
                )
            }
        }
    }
}

impl std::error::Error for LeaseError {}
