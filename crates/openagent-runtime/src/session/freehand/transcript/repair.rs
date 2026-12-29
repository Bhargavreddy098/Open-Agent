//! In-place transcript repair for dangling tool calls, non-destructive quarantine,
//! `P7` startup reconciliation, and untrusted system messages.

use super::super::INTERRUPTED_TOOL_RESULT;
use super::super::lease::now_unix_secs_i64;
use super::super::persistence::{ToolOutcomeKind, read_tool_outcome};
use super::{atomic_write_bytes, unique_timestamped_backup_path};
use crate::db::{AttemptExecutionKey, ReconcileOutcome, SqliteWriterHandle};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Maximum number of diagnostic entries recorded in [`RepairReport`].
pub(crate) const MAX_REPAIR_DIAGNOSTICS: usize = 32;

/// Summary returned by [`repair_transcript_with_store`].
#[derive(Debug, Clone, Default)]
pub(crate) struct RepairReport {
    pub(crate) repaired_dangling_count: usize,
    pub(crate) quarantined_count: usize,
    pub(crate) reconciled_attempts: usize,
    pub(crate) mismatch_count: usize,
    pub(crate) quarantine_path: Option<PathBuf>,
    pub(crate) diagnostics: Vec<String>,
}

impl RepairReport {
    fn push_diag(&mut self, msg: String) {
        if self.diagnostics.len() < MAX_REPAIR_DIAGNOSTICS {
            self.diagnostics.push(msg);
        }
    }
}

fn is_spoofed_interrupted_message(msg: &Value) -> bool {
    let has_outcome = msg
        .get("outcome")
        .and_then(Value::as_str)
        .and_then(ToolOutcomeKind::parse)
        .is_some();
    let has_attempt_id = msg
        .get("attempt_id")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.is_empty());
    let content = msg.get("content").and_then(Value::as_str).unwrap_or("");
    !has_outcome && !has_attempt_id && content.contains(INTERRUPTED_TOOL_RESULT)
}

fn is_real_committed_tool_message(msg: &Value, store: Option<&SqliteWriterHandle>) -> bool {
    let outcome = msg
        .get("outcome")
        .and_then(Value::as_str)
        .and_then(ToolOutcomeKind::parse);
    let Some(ToolOutcomeKind::Confirmed | ToolOutcomeKind::Failed) = outcome else {
        return false;
    };
    let Some(attempt_id) = msg
        .get("attempt_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    else {
        return false;
    };
    if let Some(store) = store {
        let att_id = attempt_id.to_owned();
        if let Ok(Some(row)) = store.exec(move |db| db.attempt_by_id(&att_id)) {
            let key_matches = msg
                .get("run_id")
                .and_then(Value::as_str)
                .is_some_and(|r| r == row.run_id)
                && msg
                    .get("agent_scope")
                    .and_then(Value::as_str)
                    .is_some_and(|s| s == row.agent_scope)
                && msg
                    .get("logical_turn_id")
                    .and_then(Value::as_i64)
                    .is_some_and(|t| row.logical_turn_id == Some(t))
                && msg
                    .get("tool_call_id")
                    .and_then(Value::as_str)
                    .is_some_and(|c| row.tool_call_id.as_deref() == Some(c));
            return row.dispatch_count >= 1 && key_matches;
        }
    }
    store.is_none()
}

fn synthetic_dangling_message(call_id: &str, outcome: ToolOutcomeKind) -> Value {
    json!({
        "role": "tool",
        "tool_call_id": call_id,
        "is_error": true,
        "outcome": outcome.as_str(),
        "content": INTERRUPTED_TOOL_RESULT,
    })
}

fn reconcile_message_against_store(
    msg: &Value,
    store: &SqliteWriterHandle,
    report: &mut RepairReport,
    now_ts: i64,
) {
    let Some(attempt_id) = msg
        .get("attempt_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    else {
        return;
    };
    let outcome_str = read_tool_outcome(msg);
    if outcome_str == super::super::persistence::LEGACY_UNKNOWN_OUTCOME {
        return;
    }
    let Some(outcome) = ToolOutcomeKind::parse(outcome_str) else {
        let diag = format!("attempt `{attempt_id}` has invalid outcome `{outcome_str}`");
        let att_id = attempt_id.to_owned();
        let diag_for_db = diag.clone();
        let _ = store.exec(move |db| {
            let _ = db.mark_reconcile_mismatch_unknown(&att_id, &diag_for_db, now_ts)?;
            Ok(())
        });
        report.mismatch_count = report.mismatch_count.saturating_add(1);
        report.push_diag(diag);
        return;
    };
    let (Some(run_id), Some(agent_scope), Some(logical_turn_id), Some(tool_call_id)) = (
        msg.get("run_id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty()),
        msg.get("agent_scope")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty()),
        msg.get("logical_turn_id")
            .and_then(Value::as_i64)
            .filter(|n| *n >= 1),
        msg.get("tool_call_id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty()),
    ) else {
        let diag =
            format!("attempt `{attempt_id}` missing full execution key on transcript message");
        let att_id = attempt_id.to_owned();
        let diag_for_db = diag.clone();
        let _ = store.exec(move |db| {
            let _ = db.mark_reconcile_mismatch_unknown(&att_id, &diag_for_db, now_ts)?;
            Ok(())
        });
        report.mismatch_count = report.mismatch_count.saturating_add(1);
        report.push_diag(diag);
        return;
    };
    let key = AttemptExecutionKey {
        run_id: run_id.to_owned(),
        agent_scope: agent_scope.to_owned(),
        logical_turn_id,
        tool_call_id: tool_call_id.to_owned(),
    };
    let target = outcome.reconciled_attempt_state();
    let att_id = attempt_id.to_owned();
    match store.exec(move |db| db.reconcile_attempt_from_transcript(&att_id, &key, target, now_ts))
    {
        Ok(ReconcileOutcome::Reconciled { .. }) => {
            report.reconciled_attempts = report.reconciled_attempts.saturating_add(1);
        }
        Ok(ReconcileOutcome::AlreadyTerminal { .. }) => {}
        Ok(ReconcileOutcome::Mismatch { reason, .. }) => {
            report.mismatch_count = report.mismatch_count.saturating_add(1);
            report.push_diag(format!("reconcile mismatch for `{attempt_id}`: {reason}"));
        }
        Err(err) => {
            report.mismatch_count = report.mismatch_count.saturating_add(1);
            report.push_diag(format!("reconcile error for `{attempt_id}`: {err}"));
        }
    }
}

fn flush_pending_dangling(
    pending_ids: &mut Vec<String>,
    out: &mut Vec<Value>,
    report: &mut RepairReport,
    store: Option<&SqliteWriterHandle>,
) {
    for id in pending_ids.drain(..) {
        let outcome = if store.is_some() {
            ToolOutcomeKind::OutcomeUnknown
        } else {
            ToolOutcomeKind::CancelledBeforeDispatch
        };
        out.push(synthetic_dangling_message(&id, outcome));
        report.repaired_dangling_count = report.repaired_dangling_count.saturating_add(1);
    }
}

/// Non-destructive startup repair and `P7` reconciliation.
///
/// Quarantines orphan and duplicate `role: "tool"` messages and duplicate `assistant.tool_calls`
/// IDs into `transcript.quarantine.<ts>.json` via atomic write. Spoofed `INTERRUPTED_TOOL_RESULT`
/// text can never preempt a real committed result carrying `outcome` (`confirmed`/`failed`) and
/// `attempt_id`.
///
/// # Errors
///
/// Returns an error if writing the quarantine file fails.
pub(crate) fn repair_transcript_with_store(
    transcript: &mut Value,
    session_dir: &Path,
    store: Option<&SqliteWriterHandle>,
) -> Result<RepairReport, String> {
    let mut report = RepairReport::default();
    let Some(messages) = transcript.as_array_mut() else {
        return Ok(report);
    };
    let mut repaired: Vec<Value> = Vec::with_capacity(messages.len());
    let mut quarantined: Vec<Value> = Vec::new();
    let mut pending_ids: Vec<String> = Vec::new();
    let mut answered_positions: std::collections::BTreeMap<String, usize> =
        std::collections::BTreeMap::new();

    for mut msg in messages.drain(..) {
        let role = msg.get("role").and_then(Value::as_str);
        if role == Some("tool") {
            let Some(call_id) = msg
                .get("tool_call_id")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
            else {
                quarantined.push(json!({ "reason": "missing_tool_call_id", "message": msg }));
                report.push_diag("quarantined tool message missing tool_call_id".to_owned());
                continue;
            };
            if let Some(pos) = pending_ids.iter().position(|id| id == &call_id) {
                pending_ids.remove(pos);
                answered_positions.insert(call_id, repaired.len());
                repaired.push(msg);
            } else if let Some(&existing_pos) = answered_positions.get(&call_id) {
                let existing_real = is_real_committed_tool_message(&repaired[existing_pos], store);
                let existing_spoofed = is_spoofed_interrupted_message(&repaired[existing_pos]);
                let incoming_real = is_real_committed_tool_message(&msg, store);
                if incoming_real && (!existing_real || existing_spoofed) {
                    let old = std::mem::replace(&mut repaired[existing_pos], msg);
                    quarantined.push(json!({
                        "reason": "spoofed_or_synthetic_preempted_by_real",
                        "message": old
                    }));
                    report.push_diag(format!(
                        "quarantined duplicate/spoofed tool message for `{call_id}` in favor of real committed result"
                    ));
                } else {
                    quarantined.push(json!({ "reason": "duplicate_tool_result", "message": msg }));
                    report.push_diag(format!(
                        "quarantined duplicate tool message for `{call_id}`"
                    ));
                }
            } else {
                quarantined.push(json!({ "reason": "orphan_tool_result", "message": msg }));
                report.push_diag(format!("quarantined orphan tool message `{call_id}`"));
            }
            continue;
        }
        if !pending_ids.is_empty() {
            flush_pending_dangling(&mut pending_ids, &mut repaired, &mut report, store);
        }
        answered_positions.clear();
        if role == Some("assistant")
            && let Some(calls) = msg.get_mut("tool_calls").and_then(Value::as_array_mut)
        {
            let mut seen_ids = BTreeSet::new();
            let mut kept_calls = Vec::with_capacity(calls.len());
            for call in calls.drain(..) {
                let id_opt = call
                    .get("id")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
                if let Some(id) = id_opt {
                    if seen_ids.insert(id.clone()) {
                        pending_ids.push(id);
                        kept_calls.push(call);
                    } else {
                        quarantined.push(json!({
                            "reason": "duplicate_assistant_tool_call_id",
                            "tool_call": call
                        }));
                        report.push_diag(format!(
                            "quarantined duplicate assistant tool_call id `{id}`"
                        ));
                    }
                } else {
                    kept_calls.push(call);
                }
            }
            *calls = kept_calls;
        }
        repaired.push(msg);
    }
    if !pending_ids.is_empty() {
        flush_pending_dangling(&mut pending_ids, &mut repaired, &mut report, store);
    }

    if let Some(store) = store {
        let now_ts = now_unix_secs_i64();
        for msg in &repaired {
            if msg.get("role").and_then(Value::as_str) == Some("tool") {
                reconcile_message_against_store(msg, store, &mut report, now_ts);
            }
        }
    }

    report.quarantined_count = quarantined.len();
    if !quarantined.is_empty() {
        let qpath = unique_timestamped_backup_path(session_dir, "transcript.quarantine");
        let payload = json!({
            "quarantined": quarantined,
            "diagnostics": report.diagnostics,
        });
        let bytes = serde_json::to_vec_pretty(&payload).map_err(|e| e.to_string())?;
        atomic_write_bytes(&qpath, &bytes)?;
        report.quarantine_path = Some(qpath);
    }

    *messages = repaired;
    Ok(report)
}

/// Inserts synthetic interrupted `tool` messages for any unanswered `assistant.tool_calls`
/// in `transcript`, preserving prior conversation history instead of discarding it.
///
/// Pure fallback used when no session directory or `SQLite` store is available. Never
/// overwrites existing `tool` messages carrying explicit `outcome` + `attempt_id`.
///
/// Returns the number of dangling tool calls repaired.
pub fn repair_dangling_tool_calls(transcript: &mut Value) -> usize {
    let Some(messages) = transcript.as_array_mut() else {
        return 0;
    };
    let mut repaired = Vec::with_capacity(messages.len());
    let mut pending_ids: Vec<String> = Vec::new();
    let mut repaired_count = 0usize;

    for msg in messages.drain(..) {
        let role = msg.get("role").and_then(Value::as_str);
        if role == Some("tool") {
            if let Some(call_id) = msg.get("tool_call_id").and_then(Value::as_str)
                && let Some(pos) = pending_ids.iter().position(|id| id == call_id)
            {
                pending_ids.remove(pos);
            }
            repaired.push(msg);
            continue;
        }
        if !pending_ids.is_empty() {
            for id in pending_ids.drain(..) {
                repaired.push(synthetic_dangling_message(
                    &id,
                    ToolOutcomeKind::OutcomeUnknown,
                ));
                repaired_count = repaired_count.saturating_add(1);
            }
        }
        if role == Some("assistant")
            && let Some(calls) = msg.get("tool_calls").and_then(Value::as_array)
        {
            for call in calls {
                if let Some(id) = call
                    .get("id")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                {
                    pending_ids.push(id.to_owned());
                }
            }
        }
        repaired.push(msg);
    }
    if !pending_ids.is_empty() {
        for id in pending_ids.drain(..) {
            repaired.push(synthetic_dangling_message(
                &id,
                ToolOutcomeKind::OutcomeUnknown,
            ));
            repaired_count = repaired_count.saturating_add(1);
        }
    }
    *messages = repaired;
    repaired_count
}

/// Restores the harness-trusted system messages into a model-edited transcript,
/// returning `true` when the edit added, removed, modified, or relocated them.
pub(crate) fn repair_untrusted_system_messages(trusted: &Value, edited: &mut Value) -> bool {
    let Some(edited_messages) = edited.as_array() else {
        return false;
    };
    let is_system = |message: &Value| message.get("role").and_then(Value::as_str) == Some("system");
    let trusted_system: Vec<Value> = trusted.as_array().map_or_else(Vec::new, |messages| {
        messages.iter().filter(|m| is_system(m)).cloned().collect()
    });
    let leading_count = edited_messages.iter().take_while(|m| is_system(m)).count();
    let system_region_trusted = leading_count == trusted_system.len()
        && edited_messages[..leading_count]
            .iter()
            .zip(trusted_system.iter())
            .all(|(edited_msg, trusted_msg)| edited_msg == trusted_msg)
        && !edited_messages.iter().skip(leading_count).any(is_system);
    if system_region_trusted {
        return false;
    }
    let Some(edited_messages) = edited.as_array_mut() else {
        return false;
    };
    let rebuilt: Vec<Value> = trusted_system
        .into_iter()
        .chain(edited_messages.iter().filter(|m| !is_system(m)).cloned())
        .collect();
    *edited_messages = rebuilt;
    true
}
