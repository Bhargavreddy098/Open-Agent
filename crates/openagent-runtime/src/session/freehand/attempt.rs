//! Tool attempt ledger tracking and provider label normalization.

use super::lease::now_unix_secs_i64;
use crate::agent::normalize_api_base;
use crate::db::{AttemptRecord, AttemptState, RetryClass, SqliteStore};
use crate::store::new_id;
use std::sync::{Arc, Mutex};

pub(super) fn classify_tool_retry_class(tool_name: &str) -> RetryClass {
    if tool_name == "update_plan" {
        RetryClass::Safe
    } else {
        // Conservative default: bash, spawn_subagent, MCP calls, and unknown tools
        // must never be automatically retried after dispatch.
        RetryClass::NonIdempotent
    }
}

pub(super) fn prepare_and_dispatch_attempt(
    store: Option<&Arc<Mutex<SqliteStore>>>,
    run_id: &str,
    tool_call_id: &str,
    target: &str,
) -> Option<String> {
    let store = store?;
    let attempt_id = new_id("att");
    let now_ts = now_unix_secs_i64();
    let record = AttemptRecord {
        attempt_id: attempt_id.clone(),
        run_id: run_id.to_owned(),
        tool_call_id: Some(tool_call_id.to_owned()),
        target: target.to_owned(),
        class: classify_tool_retry_class(target),
        state: AttemptState::Prepared,
        created_at: now_ts,
        updated_at: now_ts,
    };
    let Ok(mut guard) = store.lock() else {
        tracing::warn!(target, "failed to lock SQLite store to prepare attempt");
        return None;
    };
    if let Err(err) = guard.prepare_attempt(&record) {
        tracing::warn!(error = %err, target, "failed to prepare attempt record");
        return None;
    }
    if let Err(err) = guard.dispatch_attempt(&attempt_id, now_ts) {
        tracing::warn!(error = %err, attempt_id = %attempt_id, target, "failed to dispatch attempt record");
        return None;
    }
    Some(attempt_id)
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

pub(super) fn finalize_attempt(
    store: Option<&Arc<Mutex<SqliteStore>>>,
    attempt_id: Option<&str>,
    outcome: AttemptState,
) {
    let (Some(store), Some(attempt_id)) = (store, attempt_id) else {
        return;
    };
    let now_ts = now_unix_secs_i64();
    let Ok(mut guard) = store.lock() else {
        tracing::warn!(
            attempt_id,
            "failed to lock SQLite store to finalize attempt"
        );
        return;
    };
    let res = match outcome {
        AttemptState::Confirmed => guard.confirm_attempt(attempt_id, now_ts),
        AttemptState::Failed => guard.fail_attempt(attempt_id, now_ts),
        AttemptState::OutcomeUnknown => guard.mark_attempt_outcome_unknown(attempt_id, now_ts),
        AttemptState::Prepared | AttemptState::Dispatched => return,
    };
    if let Err(err) = res {
        tracing::warn!(error = %err, attempt_id, "failed to finalize attempt record");
    }
}
