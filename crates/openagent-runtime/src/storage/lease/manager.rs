use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard};

use super::types::{
    LeaseError, LeaseRequest, LeaseState, OwnerLiveness, SubagentLease, WorkspaceWriteLease,
};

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
