use super::super::{LeaseError, LeaseState, OwnerLiveness, WorkspaceLeaseManager};
use super::request;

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
