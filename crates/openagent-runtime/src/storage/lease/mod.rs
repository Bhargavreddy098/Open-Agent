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

mod manager;
mod types;

pub use manager::WorkspaceLeaseManager;
pub use types::{
    LeaseError, LeaseRequest, LeaseState, OwnerLiveness, SubagentLease, WorkspaceWriteLease,
};

#[cfg(test)]
mod tests;
