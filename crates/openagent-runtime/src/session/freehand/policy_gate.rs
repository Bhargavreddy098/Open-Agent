//! Single-use 6-field approval identity, canonical args digest, and
//! linearizable [`PolicyEpochGate`] coordinating revocation with in-flight
//! cancellation.
//!
//! Lock order (matches `crate::gateway::handle`):
//! `PolicyEpochGate` is a pure-memory leaf lock sitting immediately above
//! `CancelToken::waiters`. Zero locks are held across SQLite or external I/O.

use super::config::FreehandTurnConfig;
use crate::gateway::handle::{CancelHandle, PolicyEpochHandle};
use openagent_protocol::policy::PolicyGeneration;
use openagent_protocol::{PermissionDecision, PermissionId, PermissionResponse, SessionId};
use serde_json::Value;
use sha2::{Digest as _, Sha256};
use std::collections::BTreeMap;
use std::fmt;
use std::time::Instant;

/// Computes the canonical lowercase hex SHA-256 digest of a tool invocation:
/// length-prefixed UTF-8 `tool_name` (`u64` big-endian byte length + UTF-8 bytes)
/// followed by canonical sorted-key JSON serialization of `args` (`HPC-7`).
pub(crate) fn compute_args_digest(tool_name: &str, args: &Value) -> String {
    let mut hasher = Sha256::new();
    let name_bytes = tool_name.as_bytes();
    let len_prefix = u64::try_from(name_bytes.len()).unwrap_or(u64::MAX);
    hasher.update(len_prefix.to_be_bytes());
    hasher.update(name_bytes);
    let canonical = canonicalize_json(args);
    if let Ok(encoded) = serde_json::to_vec(&canonical) {
        hasher.update(encoded);
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

fn canonicalize_json(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let sorted: BTreeMap<&String, Value> =
                map.iter().map(|(k, v)| (k, canonicalize_json(v))).collect();
            let mut out = serde_json::Map::with_capacity(sorted.len());
            for (k, v) in sorted {
                out.insert(k.clone(), v);
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(canonicalize_json).collect()),
        other => other.clone(),
    }
}

/// Complete 6-field identity binding an approval prompt to one tool invocation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ApprovalIdentity {
    pub(crate) request_id: PermissionId,
    pub(crate) session_id: SessionId,
    pub(crate) run_id: String,
    pub(crate) tool_call_id: String,
    pub(crate) args_digest: String,
    pub(crate) policy_generation: PolicyGeneration,
}

/// Outcome of validating a [`PermissionResponse`] against a single-use slot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ApprovalMatch {
    /// Reply matched all 6 identity fields while the policy generation remained live.
    Matched(PermissionDecision),
    /// Slot was already consumed or one or more identity fields were missing/mismatched.
    RejectedStale { reason: String },
    /// Run cancellation occurred before or during approval.
    Cancelled,
    /// Live policy generation was unavailable or no longer matched `pinned`.
    Revoked,
    /// Approval deadline elapsed before a valid reply arrived.
    Expired,
}

/// Single-use approval verification slot bound to one [`ApprovalIdentity`].
///
/// Interactive desktop prompts intentionally pass `expires_at: None` so user
/// decisions do not expire on an arbitrary short timer while waiting for input;
/// prompts remain bounded by run cancellation, live policy-generation
/// revocation, and channel disconnect.
pub(crate) struct PendingApprovalSlot {
    identity: Option<ApprovalIdentity>,
    expires_at: Option<Instant>,
}

impl PendingApprovalSlot {
    /// Creates a fresh pending approval slot with an optional expiry deadline.
    pub(crate) fn new(identity: ApprovalIdentity, expires_at: Option<Instant>) -> Self {
        Self {
            identity: Some(identity),
            expires_at,
        }
    }

    /// Consumes the slot (single-use) and verifies `response` against all 6
    /// identity fields, cancellation state, expiry, and `live_generation`.
    ///
    /// Fails closed on any missing (`None`) or mismatched field, on missing
    /// `live_generation`, and on any attempt to reuse a consumed slot.
    pub(crate) fn take_and_verify(
        &mut self,
        response: &PermissionResponse,
        live_generation: Option<PolicyGeneration>,
        cancelled: bool,
    ) -> ApprovalMatch {
        let Some(identity) = self.identity.take() else {
            return ApprovalMatch::RejectedStale {
                reason: "approval slot already consumed".to_owned(),
            };
        };
        if cancelled {
            return ApprovalMatch::Cancelled;
        }
        if let Some(deadline) = self.expires_at
            && Instant::now() >= deadline
        {
            return ApprovalMatch::Expired;
        }
        match live_generation {
            Some(live) if live == identity.policy_generation => {}
            _ => return ApprovalMatch::Revoked,
        }
        if response.policy_generation != Some(identity.policy_generation) {
            return ApprovalMatch::RejectedStale {
                reason: "policy generation missing or mismatched".to_owned(),
            };
        }
        if response.request_id.as_ref() != Some(&identity.request_id) {
            return ApprovalMatch::RejectedStale {
                reason: "request_id missing or mismatched".to_owned(),
            };
        }
        if response.session_id.as_ref() != Some(&identity.session_id) {
            return ApprovalMatch::RejectedStale {
                reason: "session_id missing or mismatched".to_owned(),
            };
        }
        if response.run_id.as_deref() != Some(identity.run_id.as_str()) {
            return ApprovalMatch::RejectedStale {
                reason: "run_id missing or mismatched".to_owned(),
            };
        }
        if response.tool_call_id.as_deref() != Some(identity.tool_call_id.as_str()) {
            return ApprovalMatch::RejectedStale {
                reason: "tool_call_id missing or mismatched".to_owned(),
            };
        }
        if response.args_digest.as_deref() != Some(identity.args_digest.as_str()) {
            return ApprovalMatch::RejectedStale {
                reason: "args_digest missing or mismatched".to_owned(),
            };
        }
        ApprovalMatch::Matched(response.decision)
    }
}

/// Error returned when [`PolicyEpochGate::authorize_and_enter`] rejects entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RevokedError {
    pub(crate) live_generation: PolicyGeneration,
}

impl fmt::Display for RevokedError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "policy revoked (live generation {})",
            self.live_generation.value()
        )
    }
}

impl std::error::Error for RevokedError {}

/// RAII ticket keeping a worker's [`CancelHandle`] registered inside
/// [`PolicyEpochGate`] for the duration of an authorized external dispatch.
pub(crate) struct AuthorizationTicket {
    handle: PolicyEpochHandle,
    ticket_id: u64,
}

impl Drop for AuthorizationTicket {
    fn drop(&mut self) {
        self.handle.unregister(self.ticket_id);
    }
}

/// Pure-memory linearization gate wrapping [`PolicyEpochHandle`].
///
/// Guarantees that after [`Self::bump_policy_generation`] returns, zero new
/// [`AuthorizationTicket`]s are issued for superseded generations and every
/// ticket already registered receives `cancel_no_unwind()` outside the lock.
///
/// **Audit A note:** Because the gate lock is released before blocking OS
/// syscalls (`CreateProcessW` / `pipe_write`), a worker preempted between
/// releasing the gate and entering the syscall may still start the syscall
/// after `bump_policy_generation` returns; its registered `CancelHandle` is
/// already cancelled so teardown runs immediately once entered.
#[derive(Clone)]
pub(crate) struct PolicyEpochGate {
    handle: PolicyEpochHandle,
}

impl PolicyEpochGate {
    /// Creates a gate initialized to `initial`.
    #[cfg(test)]
    pub(crate) fn new(initial: PolicyGeneration) -> Self {
        Self {
            handle: PolicyEpochHandle::new(initial),
        }
    }

    /// Wraps an existing shared [`PolicyEpochHandle`].
    pub(crate) fn from_handle(handle: PolicyEpochHandle) -> Self {
        Self { handle }
    }

    /// Returns a clone of the underlying shared handle.
    #[cfg(test)]
    pub(crate) fn handle(&self) -> PolicyEpochHandle {
        self.handle.clone()
    }

    /// Returns the currently live policy generation.
    pub(crate) fn live_generation(&self) -> PolicyGeneration {
        self.handle.live_generation()
    }

    /// Under the leaf gate lock, verifies `live_generation == pinned_gen` and
    /// `!ticket_cancel.is_cancelled()`, registers `ticket_cancel`, and drops
    /// the lock before returning.
    pub(crate) fn authorize_and_enter(
        &self,
        pinned_gen: PolicyGeneration,
        ticket_cancel: &CancelHandle,
    ) -> Result<AuthorizationTicket, RevokedError> {
        let ticket_id = self
            .handle
            .register_if_current(pinned_gen, ticket_cancel.token().clone())
            .map_err(|live_generation| RevokedError { live_generation })?;
        Ok(AuthorizationTicket {
            handle: self.handle.clone(),
            ticket_id,
        })
    }

    /// Increments the policy generation, drains all registered ticket tokens,
    /// releases the gate lock, and calls `cancel_no_unwind()` on each token.
    #[cfg(test)]
    pub(crate) fn bump_policy_generation(&self) -> u64 {
        self.handle.bump_and_cancel_all().value()
    }
}

/// Constructs a [`PolicyEpochGate`] from `config.policy_epoch`, if configured.
pub(crate) fn policy_gate_from_config(config: &FreehandTurnConfig) -> Option<PolicyEpochGate> {
    config
        .policy_epoch
        .clone()
        .map(PolicyEpochGate::from_handle)
}
