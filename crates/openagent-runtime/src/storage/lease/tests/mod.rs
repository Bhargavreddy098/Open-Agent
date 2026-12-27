mod lifecycle;

use super::*;
use std::sync::{Arc, Barrier};
use std::thread;

pub(super) fn request(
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
