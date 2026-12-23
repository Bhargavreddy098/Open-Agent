//! Workspace write leases for serialized mutation (refactor-plan Phase 3).
//!
//! One exclusive write lease may be held per workspace. Every run or terminal
//! that can mutate a workspace must hold the lease before its first mutating
//! action; read-only sandboxed runs do not need it. Subagents never acquire a
//! second lease: they inherit the parent lease and act under the parent's
//! authority.
//!
//! The manager in this module is an in-memory, deterministic state machine.
//! It owns no clock: every operation takes the current time in milliseconds
//! from the caller, so heartbeat expiry, stale marking, and reclaim can be
//! tested without sleeping. All map access goes through [`std::sync::Mutex`];
//! a poisoned lock is reported as [`LeaseError::Poisoned`] instead of
//! panicking.
//!
//! # State rules
//!
//! - [`LeaseState::Active`] is the held lease. Acquisition by another session
//!   fails with [`LeaseError::Conflict`] naming the current owner. A timed-out
//!   active lease is never silently replaced: reclaiming it requires explicit
//!   dead-owner liveness evidence ([`OwnerLiveness`]) and an elapsed heartbeat
//!   timeout.
//! - [`LeaseState::Released`] is set by the owner's release or by
//!   [`WorkspaceLeaseManager::revoke`] / [`WorkspaceLeaseManager::revoke_workspace`]
//!   when write capability is removed. A released workspace can be acquired
//!   again.
//! - [`LeaseState::Expired`] records an active lease whose heartbeat was
//!   rejected as expired. It still blocks acquisition until reclaimed.
//!   Heartbeats on an expired lease are rejected.
//! - [`LeaseState::Stale`] is recorded by crash recovery once the heartbeat
//!   has lapsed and dead-owner evidence is present. Acquisition still conflicts
//!   until the lease is reclaimed.
//! - [`LeaseState::Reclaimed`] records a completed reclaim after dead-owner
//!   evidence; the workspace can then be acquired by a new owner.
//!
//! Heartbeat timeout alone never proves the owner is dead: a live owner whose
//! heartbeats stopped must not have its lease stolen. Reclaim and stale marking
//! therefore require both an elapsed heartbeat timeout and [`OwnerLiveness`]
//! reporting either a dead owner process or a different boot identifier.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Mutex, MutexGuard};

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

/// Enforces one active workspace write lease at a time.
///
/// All lease records, including released and reclaimed history, are kept in a
/// mutex-protected map keyed by lease identifier. Acquisition, heartbeat,
/// release, stale marking, reclaim, revocation, and subagent inheritance are
/// deterministic functions of the manager state and the caller-supplied time.
#[derive(Debug)]
pub struct WorkspaceLeaseManager {
    leases: Mutex<BTreeMap<String, WorkspaceWriteLease>>,
    heartbeat_timeout_ms: u64,
}

impl WorkspaceLeaseManager {
    /// Creates a manager whose heartbeats expire after `heartbeat_timeout_ms`.
    ///
    /// A heartbeat is expired when `now_ms - heartbeat_at_ms` is strictly
    /// greater than the timeout. A timeout of zero expires any heartbeat whose
    /// timestamp is earlier than the current time.
    pub const fn new(heartbeat_timeout_ms: u64) -> Self {
        Self {
            leases: Mutex::new(BTreeMap::new()),
            heartbeat_timeout_ms,
        }
    }

    /// Returns the configured heartbeat timeout in milliseconds.
    pub const fn heartbeat_timeout_ms(&self) -> u64 {
        self.heartbeat_timeout_ms
    }

    fn lock(&self) -> Result<MutexGuard<'_, BTreeMap<String, WorkspaceWriteLease>>, LeaseError> {
        self.leases.lock().map_err(|_| LeaseError::Poisoned)
    }

    fn timeout_elapsed(&self, lease: &WorkspaceWriteLease, now_ms: u64) -> bool {
        now_ms.saturating_sub(lease.heartbeat_at_ms) > self.heartbeat_timeout_ms
    }

    fn is_blocking(state: LeaseState) -> bool {
        matches!(
            state,
            LeaseState::Active | LeaseState::Stale | LeaseState::Expired
        )
    }

    fn find_blocking_workspace<'a>(
        leases: &'a BTreeMap<String, WorkspaceWriteLease>,
        workspace_id: &str,
    ) -> Option<&'a WorkspaceWriteLease> {
        leases
            .values()
            .find(|lease| lease.workspace_id == workspace_id && Self::is_blocking(lease.state))
    }
}

impl WorkspaceLeaseManager {
    /// Acquires the exclusive write lease for a workspace.
    ///
    /// Acquisition fails with [`LeaseError::Conflict`] when another lease for
    /// the same workspace is active, stale, or expired awaiting reclaim. The
    /// conflict names the blocking owner so the caller can offer to cancel the
    /// owner or run read-only instead of silently queueing.
    pub fn acquire(
        &self,
        request: LeaseRequest,
        now_ms: u64,
    ) -> Result<WorkspaceWriteLease, LeaseError> {
        require_non_empty("lease_id", &request.lease_id)?;
        require_non_empty("workspace_id", &request.workspace_id)?;
        require_non_empty("owner_session_id", &request.owner_session_id)?;
        require_non_empty("owner_run_id", &request.owner_run_id)?;
        require_non_empty("boot_id", &request.boot_id)?;
        let mut leases = self.lock()?;
        if leases.contains_key(&request.lease_id) {
            return Err(LeaseError::DuplicateLeaseId(request.lease_id.clone()));
        }
        if let Some(existing) = Self::find_blocking_workspace(&leases, &request.workspace_id) {
            return Err(LeaseError::Conflict {
                workspace_id: existing.workspace_id.clone(),
                lease_id: existing.lease_id.clone(),
                owner_session_id: existing.owner_session_id.clone(),
                owner_run_id: existing.owner_run_id.clone(),
                owner_process_id: existing.owner_process_id,
                state: existing.state,
            });
        }
        let lease = WorkspaceWriteLease {
            lease_id: request.lease_id.clone(),
            workspace_id: request.workspace_id,
            owner_session_id: request.owner_session_id,
            owner_run_id: request.owner_run_id,
            owner_process_id: request.owner_process_id,
            boot_id: request.boot_id,
            acquired_at_ms: now_ms,
            heartbeat_at_ms: now_ms,
            state: LeaseState::Active,
        };
        leases.insert(request.lease_id, lease.clone());
        Ok(lease)
    }

    /// Records a heartbeat for an active lease owned by the caller.
    ///
    /// Only the owning session and run may heartbeat. A heartbeat on a lease
    /// whose timeout has elapsed transitions it to [`LeaseState::Expired`] and
    /// returns [`LeaseError::HeartbeatExpired`]; it does not renew the lease.
    /// Heartbeats on stale, expired, released, or reclaimed leases are
    /// rejected with [`LeaseError::NotActive`].
    pub fn heartbeat(
        &self,
        lease_id: &str,
        owner_session_id: &str,
        owner_run_id: &str,
        now_ms: u64,
    ) -> Result<WorkspaceWriteLease, LeaseError> {
        let mut leases = self.lock()?;
        let Some(lease) = leases.get_mut(lease_id) else {
            return Err(LeaseError::UnknownLease(lease_id.to_owned()));
        };
        if lease.owner_session_id != owner_session_id || lease.owner_run_id != owner_run_id {
            return Err(LeaseError::NotOwner {
                lease_id: lease_id.to_owned(),
                owner_session_id: owner_session_id.to_owned(),
                owner_run_id: owner_run_id.to_owned(),
            });
        }
        if lease.state != LeaseState::Active {
            return Err(LeaseError::NotActive {
                lease_id: lease_id.to_owned(),
                state: lease.state,
            });
        }
        if self.timeout_elapsed(lease, now_ms) {
            lease.state = LeaseState::Expired;
            let last_heartbeat_ms = lease.heartbeat_at_ms;
            return Err(LeaseError::HeartbeatExpired {
                lease_id: lease_id.to_owned(),
                now_ms,
                last_heartbeat_ms,
            });
        }
        lease.heartbeat_at_ms = lease.heartbeat_at_ms.max(now_ms);
        Ok(lease.clone())
    }

    /// Releases an active lease owned by the caller.
    ///
    /// Only the owning session and run may release. Releasing an already
    /// released, expired, stale, or reclaimed lease returns
    /// [`LeaseError::NotActive`].
    pub fn release(
        &self,
        lease_id: &str,
        owner_session_id: &str,
        owner_run_id: &str,
    ) -> Result<WorkspaceWriteLease, LeaseError> {
        let mut leases = self.lock()?;
        let Some(lease) = leases.get_mut(lease_id) else {
            return Err(LeaseError::UnknownLease(lease_id.to_owned()));
        };
        if lease.owner_session_id != owner_session_id || lease.owner_run_id != owner_run_id {
            return Err(LeaseError::NotOwner {
                lease_id: lease_id.to_owned(),
                owner_session_id: owner_session_id.to_owned(),
                owner_run_id: owner_run_id.to_owned(),
            });
        }
        if lease.state != LeaseState::Active {
            return Err(LeaseError::NotActive {
                lease_id: lease_id.to_owned(),
                state: lease.state,
            });
        }
        lease.state = LeaseState::Released;
        Ok(lease.clone())
    }

    /// Marks an active or expired lease stale after heartbeat timeout and
    /// explicit dead-owner liveness evidence.
    ///
    /// Marking stale never steals the lease: acquisition still conflicts until
    /// [`Self::reclaim`] is called. A still-fresh heartbeat returns
    /// [`LeaseError::HeartbeatFresh`]; live same-boot evidence returns
    /// [`LeaseError::OwnerAlive`]. Marking an already stale lease is
    /// idempotent.
    pub fn mark_stale(
        &self,
        lease_id: &str,
        evidence: &OwnerLiveness,
        now_ms: u64,
    ) -> Result<WorkspaceWriteLease, LeaseError> {
        let mut leases = self.lock()?;
        let Some(lease) = leases.get_mut(lease_id) else {
            return Err(LeaseError::UnknownLease(lease_id.to_owned()));
        };
        match lease.state {
            LeaseState::Released | LeaseState::Reclaimed => {
                return Err(LeaseError::NotActive {
                    lease_id: lease_id.to_owned(),
                    state: lease.state,
                });
            }
            LeaseState::Stale => return Ok(lease.clone()),
            LeaseState::Active | LeaseState::Expired => {}
        }
        let timeout_satisfied =
            lease.state == LeaseState::Expired || self.timeout_elapsed(lease, now_ms);
        if !timeout_satisfied {
            return Err(LeaseError::HeartbeatFresh {
                lease_id: lease_id.to_owned(),
                now_ms,
                last_heartbeat_ms: lease.heartbeat_at_ms,
            });
        }
        if !evidence.indicates_owner_dead(lease) {
            return Err(LeaseError::OwnerAlive {
                lease_id: lease_id.to_owned(),
            });
        }
        lease.state = LeaseState::Stale;
        Ok(lease.clone())
    }

    /// Reclaims a lease after heartbeat timeout and explicit dead-owner
    /// liveness evidence.
    ///
    /// Reclaim requires both conditions: a fresh heartbeat returns
    /// [`LeaseError::HeartbeatFresh`] even when the evidence says the process
    /// is dead, and live same-boot evidence returns [`LeaseError::OwnerAlive`]
    /// even when the heartbeat has lapsed. A live lease is never stolen.
    pub fn reclaim(
        &self,
        lease_id: &str,
        evidence: &OwnerLiveness,
        now_ms: u64,
    ) -> Result<WorkspaceWriteLease, LeaseError> {
        let mut leases = self.lock()?;
        let Some(lease) = leases.get_mut(lease_id) else {
            return Err(LeaseError::UnknownLease(lease_id.to_owned()));
        };
        match lease.state {
            LeaseState::Released | LeaseState::Reclaimed => {
                return Err(LeaseError::NotActive {
                    lease_id: lease_id.to_owned(),
                    state: lease.state,
                });
            }
            LeaseState::Active | LeaseState::Expired | LeaseState::Stale => {}
        }
        let timeout_satisfied = matches!(lease.state, LeaseState::Expired | LeaseState::Stale)
            || self.timeout_elapsed(lease, now_ms);
        if !timeout_satisfied {
            return Err(LeaseError::HeartbeatFresh {
                lease_id: lease_id.to_owned(),
                now_ms,
                last_heartbeat_ms: lease.heartbeat_at_ms,
            });
        }
        if !evidence.indicates_owner_dead(lease) {
            return Err(LeaseError::OwnerAlive {
                lease_id: lease_id.to_owned(),
            });
        }
        lease.state = LeaseState::Reclaimed;
        Ok(lease.clone())
    }

    /// Revokes one lease when write capability is removed.
    ///
    /// Revocation releases the lease record so no further heartbeat or write
    /// can use it; a future acquisition under a policy that restores write
    /// capability can proceed. Revoking an already released or reclaimed lease
    /// returns [`LeaseError::NotActive`].
    pub fn revoke(&self, lease_id: &str) -> Result<WorkspaceWriteLease, LeaseError> {
        let mut leases = self.lock()?;
        let Some(lease) = leases.get_mut(lease_id) else {
            return Err(LeaseError::UnknownLease(lease_id.to_owned()));
        };
        match lease.state {
            LeaseState::Active | LeaseState::Expired | LeaseState::Stale => {
                lease.state = LeaseState::Released;
                Ok(lease.clone())
            }
            LeaseState::Released | LeaseState::Reclaimed => Err(LeaseError::NotActive {
                lease_id: lease_id.to_owned(),
                state: lease.state,
            }),
        }
    }

    /// Revokes every active, stale, or expired lease for `workspace_id`.
    ///
    /// Used when trust or policy changes remove write capability for the
    /// workspace. Returns the revoked lease records; an unleased workspace
    /// returns an empty vector.
    pub fn revoke_workspace(
        &self,
        workspace_id: &str,
    ) -> Result<Vec<WorkspaceWriteLease>, LeaseError> {
        let mut leases = self.lock()?;
        let mut revoked = Vec::new();
        for lease in leases.values_mut() {
            if lease.workspace_id == workspace_id
                && matches!(
                    lease.state,
                    LeaseState::Active | LeaseState::Expired | LeaseState::Stale
                )
            {
                lease.state = LeaseState::Released;
                revoked.push(lease.clone());
            }
        }
        Ok(revoked)
    }

    /// Inherits the parent run's lease for a subagent without acquiring a new
    /// lease.
    ///
    /// The parent lease must be active and its heartbeat must not have lapsed.
    /// No second lease record is created; the parent remains the owner for
    /// heartbeats and release. A subagent never calls [`Self::acquire`] for a
    /// workspace its parent already holds.
    pub fn inherit_subagent(
        &self,
        parent_lease_id: &str,
        subagent_run_id: &str,
        now_ms: u64,
    ) -> Result<SubagentLease, LeaseError> {
        require_non_empty("subagent_run_id", subagent_run_id)?;
        let leases = self.lock()?;
        let Some(parent) = leases.get(parent_lease_id) else {
            return Err(LeaseError::UnknownLease(parent_lease_id.to_owned()));
        };
        if parent.state != LeaseState::Active {
            return Err(LeaseError::NotActive {
                lease_id: parent_lease_id.to_owned(),
                state: parent.state,
            });
        }
        if self.timeout_elapsed(parent, now_ms) {
            return Err(LeaseError::HeartbeatExpired {
                lease_id: parent_lease_id.to_owned(),
                now_ms,
                last_heartbeat_ms: parent.heartbeat_at_ms,
            });
        }
        Ok(SubagentLease {
            lease: parent.clone(),
            parent_run_id: parent.owner_run_id.clone(),
            subagent_run_id: subagent_run_id.to_owned(),
        })
    }

    /// Returns a lease record by identifier.
    pub fn get(&self, lease_id: &str) -> Result<Option<WorkspaceWriteLease>, LeaseError> {
        let leases = self.lock()?;
        Ok(leases.get(lease_id).cloned())
    }

    /// Returns the lease currently blocking acquisition for `workspace_id`.
    ///
    /// This includes active, stale, and expired leases awaiting reclaim, and
    /// is used by the UI to show the write lease owner per workspace.
    pub fn lease_for_workspace(
        &self,
        workspace_id: &str,
    ) -> Result<Option<WorkspaceWriteLease>, LeaseError> {
        let leases = self.lock()?;
        Ok(Self::find_blocking_workspace(&leases, workspace_id).cloned())
    }

    /// Returns every lease record, including released and reclaimed history.
    pub fn leases(&self) -> Result<Vec<WorkspaceWriteLease>, LeaseError> {
        let leases = self.lock()?;
        Ok(leases.values().cloned().collect())
    }
}

fn require_non_empty(field: &'static str, value: &str) -> Result<(), LeaseError> {
    if value.trim().is_empty() {
        return Err(LeaseError::InvalidRequest(format!(
            "{field} must not be empty"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Barrier};
    use std::thread;

    fn request(
        lease_id: &str,
        workspace_id: &str,
        owner_session_id: &str,
        owner_run_id: &str,
    ) -> LeaseRequest {
        LeaseRequest::new(
            lease_id,
            workspace_id,
            owner_session_id,
            owner_run_id,
            4_242,
            "boot-a",
        )
    }

    #[test]
    fn concurrent_acquisition_allows_one_writer_and_names_owner() -> Result<(), String> {
        let manager = Arc::new(WorkspaceLeaseManager::new(1_000));
        let barrier = Arc::new(Barrier::new(2));
        let mut handles = Vec::new();
        for index in 0..2 {
            let manager = Arc::clone(&manager);
            let barrier = Arc::clone(&barrier);
            handles.push(thread::spawn(move || {
                let _ = barrier.wait();
                manager.acquire(
                    request(
                        &format!("lease-{index}"),
                        "ws-shared",
                        &format!("session-{index}"),
                        &format!("run-{index}"),
                    ),
                    10,
                )
            }));
        }
        let mut winners = Vec::new();
        let mut conflicts = Vec::new();
        for handle in handles {
            match handle
                .join()
                .map_err(|_| "acquisition thread panicked".to_owned())?
            {
                Ok(lease) => winners.push(lease),
                Err(error) => conflicts.push(error),
            }
        }
        assert_eq!(winners.len(), 1);
        assert_eq!(conflicts.len(), 1);
        let winner = winners.first().ok_or("expected one winner")?;
        let conflict = conflicts.first().ok_or("expected one conflict")?;
        assert_eq!(winner.state, LeaseState::Active);
        let message = conflict.to_string();
        assert!(message.contains(&winner.owner_session_id));
        assert!(message.contains(&winner.owner_run_id));
        match conflict {
            LeaseError::Conflict {
                workspace_id,
                lease_id,
                owner_session_id,
                owner_run_id,
                owner_process_id,
                state,
            } => {
                assert_eq!(workspace_id, "ws-shared");
                assert_eq!(lease_id, &winner.lease_id);
                assert_eq!(owner_session_id, &winner.owner_session_id);
                assert_eq!(owner_run_id, &winner.owner_run_id);
                assert_eq!(*owner_process_id, winner.owner_process_id);
                assert_eq!(*state, LeaseState::Active);
            }
            other => return Err(format!("expected conflict, got {other:?}")),
        }
        let blocking = manager
            .lease_for_workspace("ws-shared")
            .map_err(|error| error.to_string())?
            .ok_or("expected blocking lease")?;
        assert_eq!(blocking.lease_id, winner.lease_id);
        Ok(())
    }

    #[test]
    fn heartbeat_is_owner_only_and_expires_after_timeout() -> Result<(), String> {
        let manager = WorkspaceLeaseManager::new(100);
        let lease = manager
            .acquire(request("lease-1", "ws-1", "session-1", "run-1"), 1_000)
            .map_err(|error| error.to_string())?;
        assert_eq!(lease.heartbeat_at_ms, 1_000);

        let not_owner = manager.heartbeat("lease-1", "session-2", "run-1", 1_050);
        assert!(matches!(
            not_owner,
            Err(LeaseError::NotOwner {
                ref owner_session_id,
                ..
            }) if owner_session_id == "session-2"
        ));

        let renewed = manager
            .heartbeat("lease-1", "session-1", "run-1", 1_050)
            .map_err(|error| error.to_string())?;
        assert_eq!(renewed.heartbeat_at_ms, 1_050);
        assert_eq!(renewed.state, LeaseState::Active);

        let at_limit = manager
            .heartbeat("lease-1", "session-1", "run-1", 1_150)
            .map_err(|error| error.to_string())?;
        assert_eq!(at_limit.heartbeat_at_ms, 1_150);
        assert_eq!(at_limit.state, LeaseState::Active);

        let expired = manager.heartbeat("lease-1", "session-1", "run-1", 1_251);
        assert!(matches!(
            expired,
            Err(LeaseError::HeartbeatExpired {
                ref lease_id,
                now_ms: 1_251,
                last_heartbeat_ms: 1_150,
            }) if lease_id == "lease-1"
        ));
        let stored = manager
            .get("lease-1")
            .map_err(|error| error.to_string())?
            .ok_or("lease missing")?;
        assert_eq!(stored.state, LeaseState::Expired);

        let after_expiry = manager.heartbeat("lease-1", "session-1", "run-1", 1_260);
        assert!(matches!(
            after_expiry,
            Err(LeaseError::NotActive {
                state: LeaseState::Expired,
                ..
            })
        ));
        Ok(())
    }

    #[test]
    fn reclaim_requires_timeout_and_dead_owner_evidence() -> Result<(), String> {
        let manager = WorkspaceLeaseManager::new(100);
        manager
            .acquire(request("lease-1", "ws-1", "session-1", "run-1"), 0)
            .map_err(|error| error.to_string())?;

        let dead_early = OwnerLiveness::new("boot-a", false);
        let early = manager.reclaim("lease-1", &dead_early, 50);
        assert!(matches!(
            early,
            Err(LeaseError::HeartbeatFresh {
                now_ms: 50,
                last_heartbeat_ms: 0,
                ..
            })
        ));

        let alive = OwnerLiveness::new("boot-a", true);
        let still_alive = manager.reclaim("lease-1", &alive, 150);
        assert!(matches!(still_alive, Err(LeaseError::OwnerAlive { .. })));
        let stored = manager
            .get("lease-1")
            .map_err(|error| error.to_string())?
            .ok_or("lease missing")?;
        assert_eq!(stored.state, LeaseState::Active);

        let conflict = manager.acquire(request("lease-2", "ws-1", "session-2", "run-2"), 150);
        assert!(matches!(conflict, Err(LeaseError::Conflict { .. })));

        let dead = OwnerLiveness::new("boot-a", false);
        let reclaimed = manager
            .reclaim("lease-1", &dead, 150)
            .map_err(|error| error.to_string())?;
        assert_eq!(reclaimed.state, LeaseState::Reclaimed);
        assert_eq!(reclaimed.lease_id, "lease-1");

        let next = manager
            .acquire(request("lease-2", "ws-1", "session-2", "run-2"), 160)
            .map_err(|error| error.to_string())?;
        assert_eq!(next.state, LeaseState::Active);
        Ok(())
    }

    #[test]
    fn live_lease_is_never_stolen_after_heartbeat_lapses() -> Result<(), String> {
        let manager = WorkspaceLeaseManager::new(100);
        manager
            .acquire(request("lease-1", "ws-1", "session-1", "run-1"), 0)
            .map_err(|error| error.to_string())?;
        let alive_same_boot = OwnerLiveness::new("boot-a", true);
        let result = manager.reclaim("lease-1", &alive_same_boot, 500);
        assert!(matches!(result, Err(LeaseError::OwnerAlive { .. })));
        let stored = manager
            .get("lease-1")
            .map_err(|error| error.to_string())?
            .ok_or("lease missing")?;
        assert_eq!(stored.state, LeaseState::Active);
        assert_eq!(stored.owner_session_id, "session-1");

        let conflict = manager.acquire(request("lease-2", "ws-1", "session-2", "run-2"), 500);
        assert!(matches!(
            conflict,
            Err(LeaseError::Conflict {
                ref owner_session_id,
                ..
            }) if owner_session_id == "session-1"
        ));

        let rebooted_but_alive = OwnerLiveness::new("boot-b", true);
        let reclaimed = manager
            .reclaim("lease-1", &rebooted_but_alive, 500)
            .map_err(|error| error.to_string())?;
        assert_eq!(reclaimed.state, LeaseState::Reclaimed);
        Ok(())
    }

    #[test]
    fn release_is_owner_only_and_allows_next_acquisition() -> Result<(), String> {
        let manager = WorkspaceLeaseManager::new(1_000);
        manager
            .acquire(request("lease-1", "ws-1", "session-1", "run-1"), 0)
            .map_err(|error| error.to_string())?;

        let wrong_session = manager.release("lease-1", "session-2", "run-1");
        assert!(matches!(wrong_session, Err(LeaseError::NotOwner { .. })));
        let wrong_run = manager.release("lease-1", "session-1", "run-2");
        assert!(matches!(wrong_run, Err(LeaseError::NotOwner { .. })));
        let stored = manager
            .get("lease-1")
            .map_err(|error| error.to_string())?
            .ok_or("lease missing")?;
        assert_eq!(stored.state, LeaseState::Active);

        let released = manager
            .release("lease-1", "session-1", "run-1")
            .map_err(|error| error.to_string())?;
        assert_eq!(released.state, LeaseState::Released);
        let second_release = manager.release("lease-1", "session-1", "run-1");
        assert!(matches!(
            second_release,
            Err(LeaseError::NotActive {
                state: LeaseState::Released,
                ..
            })
        ));
        let heartbeat_after = manager.heartbeat("lease-1", "session-1", "run-1", 10);
        assert!(matches!(heartbeat_after, Err(LeaseError::NotActive { .. })));

        let next = manager
            .acquire(request("lease-2", "ws-1", "session-2", "run-2"), 20)
            .map_err(|error| error.to_string())?;
        assert_eq!(next.state, LeaseState::Active);
        assert_eq!(next.owner_session_id, "session-2");
        Ok(())
    }

    #[test]
    fn subagent_inherits_parent_lease_without_new_acquisition() -> Result<(), String> {
        let manager = WorkspaceLeaseManager::new(1_000);
        let parent = manager
            .acquire(
                request("lease-parent", "ws-1", "session-1", "run-parent"),
                0,
            )
            .map_err(|error| error.to_string())?;
        let inherited = manager
            .inherit_subagent("lease-parent", "run-child", 10)
            .map_err(|error| error.to_string())?;
        assert_eq!(inherited.lease.lease_id, parent.lease_id);
        assert_eq!(inherited.lease.owner_run_id, "run-parent");
        assert_eq!(inherited.parent_run_id, "run-parent");
        assert_eq!(inherited.subagent_run_id, "run-child");
        assert_eq!(
            manager.leases().map_err(|error| error.to_string())?.len(),
            1
        );
        assert_eq!(
            manager
                .lease_for_workspace("ws-1")
                .map_err(|error| error.to_string())?
                .map(|lease| lease.lease_id),
            Some("lease-parent".to_owned())
        );

        let second = manager.acquire(request("lease-other", "ws-1", "session-2", "run-child"), 20);
        assert!(matches!(
            second,
            Err(LeaseError::Conflict {
                ref owner_session_id,
                ..
            }) if owner_session_id == "session-1"
        ));

        let expired_inherit = manager.inherit_subagent("lease-parent", "run-late", 2_000);
        assert!(matches!(
            expired_inherit,
            Err(LeaseError::HeartbeatExpired { .. })
        ));

        manager
            .release("lease-parent", "session-1", "run-parent")
            .map_err(|error| error.to_string())?;
        let after_release = manager.inherit_subagent("lease-parent", "run-child", 2_000);
        assert!(matches!(
            after_release,
            Err(LeaseError::NotActive {
                state: LeaseState::Released,
                ..
            })
        ));
        Ok(())
    }

    #[test]
    fn revoke_releases_lease_when_write_capability_is_removed() -> Result<(), String> {
        let manager = WorkspaceLeaseManager::new(1_000);
        manager
            .acquire(request("lease-1", "ws-1", "session-1", "run-1"), 0)
            .map_err(|error| error.to_string())?;
        let revoked = manager
            .revoke("lease-1")
            .map_err(|error| error.to_string())?;
        assert_eq!(revoked.state, LeaseState::Released);
        let heartbeat = manager.heartbeat("lease-1", "session-1", "run-1", 10);
        assert!(matches!(heartbeat, Err(LeaseError::NotActive { .. })));

        manager
            .acquire(request("lease-2", "ws-1", "session-2", "run-2"), 20)
            .map_err(|error| error.to_string())?;
        let revoked_workspace = manager
            .revoke_workspace("ws-1")
            .map_err(|error| error.to_string())?;
        assert_eq!(revoked_workspace.len(), 1);
        assert_eq!(revoked_workspace[0].lease_id, "lease-2");
        assert_eq!(revoked_workspace[0].state, LeaseState::Released);
        assert!(
            manager
                .lease_for_workspace("ws-1")
                .map_err(|error| error.to_string())?
                .is_none()
        );
        let next = manager
            .acquire(request("lease-3", "ws-1", "session-3", "run-3"), 30)
            .map_err(|error| error.to_string())?;
        assert_eq!(next.state, LeaseState::Active);
        Ok(())
    }

    #[test]
    fn mark_stale_requires_evidence_and_blocks_until_reclaimed() -> Result<(), String> {
        let manager = WorkspaceLeaseManager::new(100);
        manager
            .acquire(request("lease-1", "ws-1", "session-1", "run-1"), 0)
            .map_err(|error| error.to_string())?;
        let dead = OwnerLiveness::new("boot-a", false);
        let early = manager.mark_stale("lease-1", &dead, 10);
        assert!(matches!(early, Err(LeaseError::HeartbeatFresh { .. })));
        let alive = OwnerLiveness::new("boot-a", true);
        let live = manager.mark_stale("lease-1", &alive, 200);
        assert!(matches!(live, Err(LeaseError::OwnerAlive { .. })));
        let stale = manager
            .mark_stale("lease-1", &dead, 200)
            .map_err(|error| error.to_string())?;
        assert_eq!(stale.state, LeaseState::Stale);
        let again = manager
            .mark_stale("lease-1", &dead, 200)
            .map_err(|error| error.to_string())?;
        assert_eq!(again.state, LeaseState::Stale);

        let blocked = manager.acquire(request("lease-2", "ws-1", "session-2", "run-2"), 210);
        assert!(matches!(
            blocked,
            Err(LeaseError::Conflict {
                state: LeaseState::Stale,
                ..
            })
        ));
        let heartbeat = manager.heartbeat("lease-1", "session-1", "run-1", 210);
        assert!(matches!(
            heartbeat,
            Err(LeaseError::NotActive {
                state: LeaseState::Stale,
                ..
            })
        ));
        let stolen = manager.reclaim("lease-1", &alive, 210);
        assert!(matches!(stolen, Err(LeaseError::OwnerAlive { .. })));
        let reclaimed = manager
            .reclaim("lease-1", &dead, 210)
            .map_err(|error| error.to_string())?;
        assert_eq!(reclaimed.state, LeaseState::Reclaimed);
        let next = manager
            .acquire(request("lease-2", "ws-1", "session-2", "run-2"), 220)
            .map_err(|error| error.to_string())?;
        assert_eq!(next.state, LeaseState::Active);
        Ok(())
    }

    #[test]
    fn validates_request_fields_and_duplicate_ids() -> Result<(), String> {
        let manager = WorkspaceLeaseManager::new(100);
        let empty = manager.acquire(request("", "ws-1", "session-1", "run-1"), 0);
        assert!(matches!(empty, Err(LeaseError::InvalidRequest(_))));
        manager
            .acquire(request("lease-1", "ws-1", "session-1", "run-1"), 0)
            .map_err(|error| error.to_string())?;
        let duplicate = manager.acquire(request("lease-1", "ws-2", "session-2", "run-2"), 1);
        assert!(matches!(duplicate, Err(LeaseError::DuplicateLeaseId(_))));
        let unknown = manager.release("missing", "session-1", "run-1");
        assert!(matches!(unknown, Err(LeaseError::UnknownLease(_))));
        let empty_subagent = manager.inherit_subagent("lease-1", "  ", 1);
        assert!(matches!(empty_subagent, Err(LeaseError::InvalidRequest(_))));
        Ok(())
    }
}
