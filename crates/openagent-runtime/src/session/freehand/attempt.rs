//! Tool attempt ledger tracking and provider label normalization.

use super::lease::now_unix_secs_i64;
use crate::agent::normalize_api_base;
use crate::db::{AttemptExecutionKey, RetryClass, SqliteError, SqliteWriterHandle};
use crate::store::new_id;
use std::fmt;

/// Owned durable attempt claim granted after committing `Prepared -> Dispatched`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AttemptClaim {
    pub(crate) attempt_id: String,
    pub(crate) claim_owner: String,
    pub(crate) attempt_seq: i64,
    pub(crate) key: AttemptExecutionKey,
}

/// Fail-closed error returned when a tool attempt cannot be claimed or dispatched durably.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AttemptDispatchError {
    AlreadyClaimed { details: String },
    NotRetryable { attempt_id: String, reason: String },
    ClaimLost { attempt_id: String },
    Storage { details: String },
    MissingStore,
    MissingLogicalTurnId,
}

impl fmt::Display for AttemptDispatchError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AlreadyClaimed { details } => {
                write!(formatter, "attempt already claimed: {details}")
            }
            Self::NotRetryable { attempt_id, reason } => {
                write!(
                    formatter,
                    "attempt '{attempt_id}' is not retryable: {reason}"
                )
            }
            Self::ClaimLost { attempt_id } => {
                write!(formatter, "lost claim ownership for attempt '{attempt_id}'")
            }
            Self::Storage { details } => write!(formatter, "attempt ledger error: {details}"),
            Self::MissingStore => write!(formatter, "attempt ledger store is not configured"),
            Self::MissingLogicalTurnId => {
                write!(
                    formatter,
                    "attempt execution key is missing logical_turn_id"
                )
            }
        }
    }
}

impl From<SqliteError> for AttemptDispatchError {
    fn from(err: SqliteError) -> Self {
        match err {
            SqliteError::AlreadyClaimed { .. } => Self::AlreadyClaimed {
                details: err.to_string(),
            },
            SqliteError::NotRetryable { attempt_id, reason } => {
                Self::NotRetryable { attempt_id, reason }
            }
            SqliteError::ClaimOwnershipLost { attempt_id, .. } => Self::ClaimLost { attempt_id },
            other => Self::Storage {
                details: other.to_string(),
            },
        }
    }
}

pub(super) fn classify_tool_retry_class(tool_name: &str) -> RetryClass {
    if matches!(tool_name, "update_plan" | "load_skill") {
        RetryClass::Safe
    } else {
        // Conservative default: bash, spawn_subagent, MCP calls, and unknown tools
        // must never be automatically retried after dispatch.
        RetryClass::NonIdempotent
    }
}

/// Claim a fresh attempt row with a unique `claim_owner` and atomically promote it to
/// `Dispatched` before any external side effect runs.
///
/// When `store` is `Some(...)`, every lock, constraint, or `SQLite` failure returns an `Err`
/// (fail-closed — never silently skipped).
pub(crate) fn prepare_and_dispatch_attempt(
    store: Option<&SqliteWriterHandle>,
    run_id: &str,
    agent_scope: &str,
    logical_turn_id: Option<i64>,
    tool_call_id: &str,
    target: &str,
) -> Result<AttemptClaim, AttemptDispatchError> {
    let store = store.ok_or(AttemptDispatchError::MissingStore)?;
    let turn_id = logical_turn_id
        .filter(|id| *id >= 1)
        .ok_or(AttemptDispatchError::MissingLogicalTurnId)?;
    let attempt_id = new_id("att");
    let claim_owner = new_id("wrk");
    let now_ts = now_unix_secs_i64();
    let class = classify_tool_retry_class(target);
    let key = AttemptExecutionKey {
        run_id: run_id.to_owned(),
        agent_scope: agent_scope.to_owned(),
        logical_turn_id: turn_id,
        tool_call_id: tool_call_id.to_owned(),
    };
    let key_for_db = key.clone();
    let att_for_db = attempt_id.clone();
    let owner_for_db = claim_owner.clone();
    let target_for_db = target.to_owned();
    let dispatched = store.exec(move |db| {
        db.claim_and_dispatch_fresh_attempt(
            &key_for_db,
            &att_for_db,
            &owner_for_db,
            &target_for_db,
            class,
            None,
            now_ts,
        )
    })?;
    Ok(AttemptClaim {
        attempt_id,
        claim_owner,
        attempt_seq: dispatched.attempt_seq,
        key,
    })
}

/// Owned durable attempt claim granted after committing `Prepared` (`dispatch_count = 0`).
/// Must be promoted via [`dispatch_prepared_attempt`] before writing external bytes, or
/// finalized via [`fail_prepared_attempt`] when preparation fails pre-write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PreparedAttempt {
    pub(crate) attempt_id: String,
    pub(crate) claim_owner: String,
    pub(crate) attempt_seq: i64,
    pub(crate) key: AttemptExecutionKey,
}

/// Claim a fresh attempt row in `Prepared` state (`dispatch_count = 0`) without
/// advancing it to `Dispatched`. Used by two-phase MCP dispatch (`IMP-13`).
pub(crate) fn prepare_fresh_attempt(
    store: Option<&SqliteWriterHandle>,
    run_id: &str,
    agent_scope: &str,
    logical_turn_id: Option<i64>,
    tool_call_id: &str,
    target: &str,
) -> Result<PreparedAttempt, AttemptDispatchError> {
    let store = store.ok_or(AttemptDispatchError::MissingStore)?;
    let turn_id = logical_turn_id
        .filter(|id| *id >= 1)
        .ok_or(AttemptDispatchError::MissingLogicalTurnId)?;
    let attempt_id = new_id("att");
    let claim_owner = new_id("wrk");
    let now_ts = now_unix_secs_i64();
    let class = classify_tool_retry_class(target);
    let key = AttemptExecutionKey {
        run_id: run_id.to_owned(),
        agent_scope: agent_scope.to_owned(),
        logical_turn_id: turn_id,
        tool_call_id: tool_call_id.to_owned(),
    };
    let key_for_db = key.clone();
    let att_for_db = attempt_id.clone();
    let owner_for_db = claim_owner.clone();
    let target_for_db = target.to_owned();
    let prepared = store.exec(move |db| {
        db.claim_fresh_attempt(
            &key_for_db,
            &att_for_db,
            &owner_for_db,
            &target_for_db,
            class,
            None,
            now_ts,
        )
    })?;
    Ok(PreparedAttempt {
        attempt_id,
        claim_owner,
        attempt_seq: prepared.attempt_seq,
        key,
    })
}

/// Promote a [`PreparedAttempt`] (`Prepared`, `dispatch_count = 0`) to
/// `Dispatched` (`dispatch_count = 1`) strictly before writing external bytes.
pub(crate) fn dispatch_prepared_attempt(
    store: &SqliteWriterHandle,
    prepared: PreparedAttempt,
) -> Result<AttemptClaim, AttemptDispatchError> {
    let now_ts = now_unix_secs_i64();
    let att_id = prepared.attempt_id.clone();
    let owner = prepared.claim_owner.clone();
    let dispatched = store.exec(move |db| db.claim_dispatch_owner(&att_id, &owner, now_ts))?;
    Ok(AttemptClaim {
        attempt_id: prepared.attempt_id,
        claim_owner: prepared.claim_owner,
        attempt_seq: dispatched.attempt_seq,
        key: prepared.key,
    })
}

/// Record a proven pre-dispatch failure for a [`PreparedAttempt`], keeping
/// `dispatch_count = 0` and transitioning `Prepared -> FailedPreDispatch`.
pub(crate) fn fail_prepared_attempt(
    store: Option<&SqliteWriterHandle>,
    prepared: &PreparedAttempt,
    reason: &str,
) {
    let Some(store) = store else {
        return;
    };
    let now_ts = now_unix_secs_i64();
    let att_id = prepared.attempt_id.clone();
    let owner = prepared.claim_owner.clone();
    let status = reason.to_owned();
    if let Err(err) =
        store.exec(move |db| db.fail_pre_dispatch(&att_id, &owner, Some(&status), now_ts))
    {
        tracing::warn!(
            attempt_id = %prepared.attempt_id,
            error = %err,
            "failed to mark MCP attempt as failed_pre_dispatch"
        );
    }
}

pub(super) fn provider_label_from_base_url(base_url: &str) -> String {
    let normalized = normalize_api_base(base_url);
    let without_scheme = normalized
        .split_once("://")
        .map_or(normalized.as_str(), |(_, rest)| rest);
    let authority = without_scheme
        .split(['/', '?', '#'])
        .next()
        .unwrap_or(without_scheme);
    let host = authority
        .rsplit_once('@')
        .map_or(authority, |(_, after)| after)
        .trim();
    if host.is_empty() {
        "unknown".to_owned()
    } else {
        host.to_owned()
    }
}
