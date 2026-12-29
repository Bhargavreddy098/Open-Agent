//! T0-T5 incremental tool-result committer, outcome taxonomy, `pre_bash_node_snapshot`,
//! and `P7` cross-store reconciliation helpers.

use super::config::ToolExecutionKey;
use super::lease::now_unix_secs_i64;
use super::transcript::{
    append_tool_message_with_outcome, atomic_write_bytes, read_transcript_revision,
    repair_untrusted_system_messages, transcript_bundle_id, validate_transcript,
};
use crate::agent::{AgentEvent, HarnessNotice, HarnessNoticeKind};
use crate::db::{AttemptState, SqliteWriterHandle};
use openagent_protocol::SessionId;
use serde_json::Value;
use std::collections::VecDeque;
use std::path::Path;
use std::sync::mpsc::Sender;

/// Canonical outcome label returned by [`read_tool_outcome`] when a legacy tool message has no
/// explicit `outcome` field. Legacy rows are readable and never auto-retryable.
pub(crate) const LEGACY_UNKNOWN_OUTCOME: &str = "legacy_unknown_outcome";

/// Maximum number of unresolved T5 reconciliation entries retained in memory.
pub(crate) const MAX_PENDING_RECONCILIATIONS: usize = 64;

/// Maximum number of individual `OmittedBlock` notices emitted per model response (`M-14`).
pub(crate) const MAX_OMITTED_BLOCK_NOTICES: usize = 20;

/// Canonical Phase-4 tool outcome values persisted on `role: "tool"` messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum ToolOutcomeKind {
    Confirmed,
    Failed,
    Denied,
    Revoked,
    LeaseConflict,
    CancelledBeforeDispatch,
    SkippedGuard,
    ValidationFailed,
    OutcomeUnknown,
}

impl ToolOutcomeKind {
    /// Wire string written to the `outcome` field of a `role: "tool"` message.
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Confirmed => "confirmed",
            Self::Failed => "failed",
            Self::Denied => "denied",
            Self::Revoked => "revoked",
            Self::LeaseConflict => "lease_conflict",
            Self::CancelledBeforeDispatch => "cancelled_before_dispatch",
            Self::SkippedGuard => "skipped_guard",
            Self::ValidationFailed => "validation_failed",
            Self::OutcomeUnknown => "outcome_unknown",
        }
    }

    /// Parses one of the 9 canonical Phase-4 outcome strings.
    pub(crate) fn parse(value: &str) -> Option<Self> {
        match value {
            "confirmed" => Some(Self::Confirmed),
            "failed" => Some(Self::Failed),
            "denied" => Some(Self::Denied),
            "revoked" => Some(Self::Revoked),
            "lease_conflict" => Some(Self::LeaseConflict),
            "cancelled_before_dispatch" => Some(Self::CancelledBeforeDispatch),
            "skipped_guard" => Some(Self::SkippedGuard),
            "validation_failed" => Some(Self::ValidationFailed),
            "outcome_unknown" => Some(Self::OutcomeUnknown),
            _ => None,
        }
    }

    /// Default `is_error` value for this outcome kind.
    pub(crate) const fn is_error_default(self) -> bool {
        !matches!(self, Self::Confirmed)
    }

    /// Maps a persisted Phase-4 transcript outcome to the `P7` reconciled `AttemptState`.
    ///
    /// Per Spec §8 (`P7` crash-consistency matrix): `"confirmed"` and `"failed"` reconcile to
    /// `AttemptState::Confirmed`; every other explicit outcome reconciles conservatively to
    /// `AttemptState::OutcomeUnknown`.
    pub(crate) const fn reconciled_attempt_state(self) -> AttemptState {
        match self {
            Self::Confirmed | Self::Failed => AttemptState::Confirmed,
            Self::Denied
            | Self::Revoked
            | Self::LeaseConflict
            | Self::CancelledBeforeDispatch
            | Self::SkippedGuard
            | Self::ValidationFailed
            | Self::OutcomeUnknown => AttemptState::OutcomeUnknown,
        }
    }
}

/// Explicit machine-readable metadata persisted on a Phase-4 `role: "tool"` message.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ToolMessageMetadata<'a> {
    pub(crate) name: &'a str,
    pub(crate) is_error: bool,
    pub(crate) outcome: ToolOutcomeKind,
    pub(crate) attempt_id: Option<&'a str>,
    pub(crate) run_id: Option<&'a str>,
    pub(crate) agent_scope: Option<&'a str>,
    pub(crate) logical_turn_id: Option<i64>,
}

/// Scrubs tool result text for persistence without mutating protected cryptographic metadata.
///
/// # Errors
///
/// Returns a redacted error string if secret material appears inside protected crypto metadata.
pub(crate) fn scrub_tool_result_for_persistence(
    content: &str,
    extra_secrets: &[String],
) -> Result<String, String> {
    match crate::secrets::protect_outbound_text(content, extra_secrets, true) {
        crate::secrets::SecretProtectionOutcome::Scrubbed { text, .. } => Ok(text),
        crate::secrets::SecretProtectionOutcome::BlockOutbound { reason } => Err(reason),
    }
}

/// Reads the `outcome` field from a `role: "tool"` JSON message, returning
/// [`LEGACY_UNKNOWN_OUTCOME`] when absent.
pub(crate) fn read_tool_outcome(msg: &Value) -> &str {
    msg.get("outcome")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(LEGACY_UNKNOWN_OUTCOME)
}

/// Returns the next monotonic `logical_turn_id` (`>= 1`) above any recorded in `transcript` or
/// `attempt_records` for `run_id`.
pub(crate) fn initial_logical_turn_id(
    transcript: &Value,
    store: Option<&SqliteWriterHandle>,
    run_id: &str,
) -> i64 {
    let transcript_max = transcript
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| m.get("logical_turn_id").and_then(Value::as_i64))
        .max()
        .unwrap_or(0);
    let sqlite_max = store
        .and_then(|s| {
            let rid = run_id.to_owned();
            s.exec(move |db| db.attempts_for_run(&rid)).ok()
        })
        .into_iter()
        .flatten()
        .filter_map(|row| row.logical_turn_id)
        .max()
        .unwrap_or(0);
    transcript_max.max(sqlite_max).saturating_add(1).max(1)
}

/// Converts an `i64` logical turn ID (`>= 1`) to `ToolExecutionKey`.
pub(crate) fn make_execution_key(
    run_id: &str,
    agent_scope: &str,
    logical_turn_id: i64,
    tool_call_id: &str,
) -> ToolExecutionKey {
    ToolExecutionKey {
        run_id: run_id.to_owned(),
        agent_scope: agent_scope.to_owned(),
        logical_turn_id: u64::try_from(logical_turn_id.max(1)).unwrap_or(1),
        tool_call_id: tool_call_id.to_owned(),
    }
}

/// Unresolved cross-store reconciliation record created when T4 succeeded and T5 failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PendingReconciliation {
    pub(crate) attempt_id: String,
    pub(crate) key: ToolExecutionKey,
    pub(crate) expected_outcome: ToolOutcomeKind,
}

/// Snapshot of committed non-system nodes in exact order and pre-bash file bytes (`HPB-6`).
#[derive(Debug, Clone)]
pub(crate) struct PreBashNodeSnapshot {
    pub(crate) committed_tool_nodes: Vec<(String, Value)>,
    pub(crate) assistant_tool_calls: Vec<(String, Value)>,
    pub(crate) raw_pre_bash_bytes: Vec<u8>,
}

/// Result of validating and repairing an on-disk `transcript.json` after a `bash` call.
pub(crate) enum PostBashVerifyOutcome {
    Accepted {
        value: Value,
        modified: bool,
        system_messages_repaired: bool,
    },
    TamperReverted {
        restored: Value,
        reason: String,
    },
}

/// Captures all committed non-system `role: "tool"` nodes and `assistant.tool_calls` nodes in
/// exact order, plus exact pre-bash `transcript.json` bytes (`HPB-6`).
pub(crate) fn capture_pre_bash_node_snapshot(
    transcript_path: &Path,
    transcript: &Value,
) -> Result<PreBashNodeSnapshot, String> {
    let raw_pre_bash_bytes = std::fs::read(transcript_path)
        .map_err(|e| format!("Failed to snapshot pre-bash transcript bytes: {e}"))?;
    let mut committed_tool_nodes = Vec::new();
    let mut assistant_tool_calls = Vec::new();
    if let Some(messages) = transcript.as_array() {
        for msg in messages {
            match msg.get("role").and_then(Value::as_str) {
                Some("tool") => {
                    if let Some(call_id) = msg
                        .get("tool_call_id")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                    {
                        committed_tool_nodes.push((call_id.to_owned(), msg.clone()));
                    }
                }
                Some("assistant") => {
                    if let Some(calls) = msg.get("tool_calls").and_then(Value::as_array) {
                        for call in calls {
                            if let Some(id) = call
                                .get("id")
                                .and_then(Value::as_str)
                                .filter(|s| !s.is_empty())
                            {
                                assistant_tool_calls.push((id.to_owned(), call.clone()));
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
    Ok(PreBashNodeSnapshot {
        committed_tool_nodes,
        assistant_tool_calls,
        raw_pre_bash_bytes,
    })
}

fn find_tampered_node(snapshot: &PreBashNodeSnapshot, candidate: &Value) -> Option<String> {
    let mut seen_tools = std::collections::BTreeSet::new();
    let mut seen_calls = std::collections::BTreeSet::new();
    let mut current_tools: Vec<(&str, &Value)> = Vec::new();
    let mut current_calls: Vec<(&str, &Value)> = Vec::new();
    if let Some(messages) = candidate.as_array() {
        for msg in messages {
            match msg.get("role").and_then(Value::as_str) {
                Some("tool") => {
                    if let Some(call_id) = msg
                        .get("tool_call_id")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                    {
                        if !seen_tools.insert(call_id) {
                            return Some(format!(
                                "duplicate tool result `{call_id}` injected during bash"
                            ));
                        }
                        current_tools.push((call_id, msg));
                    }
                }
                Some("assistant") => {
                    if let Some(calls) = msg.get("tool_calls").and_then(Value::as_array) {
                        for call in calls {
                            if let Some(id) = call
                                .get("id")
                                .and_then(Value::as_str)
                                .filter(|s| !s.is_empty())
                            {
                                if !seen_calls.insert(id) {
                                    return Some(format!(
                                        "duplicate assistant tool_call `{id}` injected during bash"
                                    ));
                                }
                                current_calls.push((id, call));
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
    if current_tools.len() < snapshot.committed_tool_nodes.len() {
        return Some("committed tool result was removed during bash".to_owned());
    }
    for (idx, (saved_id, saved_val)) in snapshot.committed_tool_nodes.iter().enumerate() {
        match current_tools.get(idx) {
            Some((curr_id, curr_val))
                if *curr_id == saved_id.as_str() && *curr_val == saved_val => {}
            Some((curr_id, _)) if *curr_id != saved_id.as_str() => {
                return Some(format!(
                    "committed tool result `{saved_id}` was reordered or replaced by `{curr_id}` during bash"
                ));
            }
            Some(_) => {
                return Some(format!(
                    "committed tool result `{saved_id}` was modified during bash"
                ));
            }
            None => {
                return Some(format!(
                    "committed tool result `{saved_id}` was removed during bash"
                ));
            }
        }
    }
    if current_calls.len() < snapshot.assistant_tool_calls.len() {
        return Some("committed assistant tool_call was removed during bash".to_owned());
    }
    for (idx, (saved_id, saved_val)) in snapshot.assistant_tool_calls.iter().enumerate() {
        match current_calls.get(idx) {
            Some((curr_id, curr_val))
                if *curr_id == saved_id.as_str() && *curr_val == saved_val => {}
            Some((curr_id, _)) if *curr_id != saved_id.as_str() => {
                return Some(format!(
                    "committed assistant tool_call `{saved_id}` was reordered or replaced by `{curr_id}` during bash"
                ));
            }
            Some(_) => {
                return Some(format!(
                    "committed assistant tool_call `{saved_id}` was modified during bash"
                ));
            }
            None => {
                return Some(format!(
                    "committed assistant tool_call `{saved_id}` was removed during bash"
                ));
            }
        }
    }
    None
}

/// Validates a post-bash transcript against schema and `snapshot` (`HPB-6`).
///
/// Explicitly whitelists `repair_untrusted_system_messages` (`M7`) and persists security repairs
/// immediately to disk. On any tamper of committed `role: "tool"` / `assistant.tool_calls` nodes
/// (or schema error), reverts to `snapshot.raw_pre_bash_bytes`.
pub(crate) fn verify_and_restore_post_bash_snapshot(
    transcript_path: &Path,
    committer: &mut IncrementalToolCommitter,
    snapshot: &PreBashNodeSnapshot,
    pre_bash_transcript: &Value,
    candidate_result: Result<Value, String>,
    call_id: &str,
) -> Result<PostBashVerifyOutcome, String> {
    let mut system_messages_repaired = false;
    let checked = candidate_result.and_then(|mut value| {
        validate_transcript(&value, Some(call_id))?;
        system_messages_repaired =
            repair_untrusted_system_messages(pre_bash_transcript, &mut value);
        if let Some(reason) = find_tampered_node(snapshot, &value) {
            return Err(reason);
        }
        Ok(value)
    });
    match checked {
        Ok(value) => {
            if system_messages_repaired {
                // M7: Persist security repair immediately to disk.
                committer.persist_transcript(transcript_path, &value)?;
            } else if value != *pre_bash_transcript {
                committer.refresh_cache_from_disk(transcript_path);
            }
            let modified = value != *pre_bash_transcript;
            Ok(PostBashVerifyOutcome::Accepted {
                value,
                modified,
                system_messages_repaired,
            })
        }
        Err(reason) => {
            atomic_write_bytes(transcript_path, &snapshot.raw_pre_bash_bytes)?;
            committer.refresh_cache_from_disk(transcript_path);
            Ok(PostBashVerifyOutcome::TamperReverted {
                restored: pre_bash_transcript.clone(),
                reason,
            })
        }
    }
}

/// Cached v2 envelope committer implementing T0-T5 incremental tool durability.
#[derive(Debug, Clone)]
pub(crate) struct IncrementalToolCommitter {
    revision: u64,
    bundle_id: String,
    pending_reconciliations: VecDeque<PendingReconciliation>,
    reconciliation_overflow_locked: bool,
}

impl IncrementalToolCommitter {
    /// Creates a committer seeded with the current transcript revision and instruction bundle ID.
    pub(crate) fn new(revision: u64, bundle_id: String) -> Self {
        Self {
            revision,
            bundle_id,
            pending_reconciliations: VecDeque::new(),
            reconciliation_overflow_locked: false,
        }
    }

    #[cfg(test)]
    pub(crate) fn pending_reconciliations(&self) -> &VecDeque<PendingReconciliation> {
        &self.pending_reconciliations
    }

    /// Refreshes the cached `(revision, bundle_id)` from disk (only after bash self-edit or
    /// compaction).
    pub(crate) fn refresh_cache_from_disk(&mut self, transcript_path: &Path) {
        self.revision = read_transcript_revision(transcript_path).max(self.revision);
        self.bundle_id = transcript_bundle_id(transcript_path);
    }

    /// Returns `true` when an unresolved T5 failure blocks re-dispatch of `key` (or when
    /// unresolved pending reconciliations overflowed the bounded cap and failed closed).
    pub(crate) fn blocks_key(&self, key: &ToolExecutionKey) -> bool {
        self.reconciliation_overflow_locked
            || self
                .pending_reconciliations
                .iter()
                .any(|entry| &entry.key == key)
    }

    /// Records a bounded `PendingReconciliation` entry and emits a
    /// [`HarnessNoticeKind::CrossStoreReconciliationPending`] event.
    ///
    /// Never silently evicts unresolved blocked keys: once [`MAX_PENDING_RECONCILIATIONS`] is
    /// reached, sets `reconciliation_overflow_locked = true` so subsequent dispatches fail closed
    /// until startup reconciliation clears the backlog.
    pub(crate) fn record_pending_reconciliation(
        &mut self,
        events: &Sender<AgentEvent>,
        _session_id: &SessionId,
        _model: &str,
        pending: PendingReconciliation,
    ) {
        let message = format!(
            "Cross-store reconciliation pending for attempt `{}` ({}): transcript outcome `{}` preserved; re-dispatch blocked.",
            pending.attempt_id,
            pending.key.tool_call_id,
            pending.expected_outcome.as_str()
        );
        if self.pending_reconciliations.len() >= MAX_PENDING_RECONCILIATIONS {
            self.reconciliation_overflow_locked = true;
            tracing::warn!(
                attempt_id = %pending.attempt_id,
                cap = MAX_PENDING_RECONCILIATIONS,
                "pending reconciliation cap reached; locking further dispatches fail-closed"
            );
        } else {
            self.pending_reconciliations.push_back(pending);
        }
        let _ = events.send(AgentEvent::HarnessNotice(HarnessNotice {
            kind: HarnessNoticeKind::CrossStoreReconciliationPending,
            message,
        }));
    }

    /// Atomically persists the current in-memory transcript using cached `(revision, bundle_id)`.
    pub(crate) fn persist_transcript(
        &mut self,
        transcript_path: &Path,
        transcript: &Value,
    ) -> Result<(), String> {
        let next_revision = self.revision.saturating_add(1).max(1);
        let conversation: Vec<Value> = crate::instructions::transcript_messages(transcript)
            .unwrap_or(&[])
            .iter()
            .filter(|m| m.get("role").and_then(Value::as_str) != Some("system"))
            .cloned()
            .collect();
        let envelope =
            crate::instructions::new_v2_transcript(&self.bundle_id, next_revision, &conversation);
        let bytes = serde_json::to_vec(&envelope).map_err(|e| e.to_string())?;
        atomic_write_bytes(transcript_path, &bytes)?;
        self.revision = next_revision;
        Ok(())
    }

    /// Appends a tool result with explicit Phase-4 metadata and commits it atomically to disk
    /// (T4). Stops immediately on write error without losing the in-memory revision invariant.
    ///
    /// **Audit C publication order:** callers storing large tool outputs as artifacts MUST publish
    /// the content-addressed blob and ownership index durably **before** invoking this T4
    /// transcript commit (see `super::artifacts::persist_artifact_then_commit`), and T5 `SQLite`
    /// finalization runs strictly **after** T4 succeeds. A crash between artifact publish and T4
    /// therefore leaves only a GC-able orphan blob, never a dangling reference.
    pub(crate) fn commit_tool_result(
        &mut self,
        transcript_path: &Path,
        transcript: &mut Value,
        call_id: &str,
        content: &str,
        meta: ToolMessageMetadata<'_>,
    ) -> Result<(), String> {
        let scrubbed = scrub_tool_result_for_persistence(content, &[])?;
        append_tool_message_with_outcome(transcript, call_id, &scrubbed, meta)?;
        self.persist_transcript(transcript_path, transcript)
    }

    /// Performs T5 SQLite finalization after T4 has already durably committed `transcript.json`.
    /// On lock or storage error, preserves the transcript outcome, records a
    /// [`PendingReconciliation`], emits `CrossStoreReconciliationPending`, and blocks re-dispatch
    /// of the same [`ToolExecutionKey`].
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn finalize_or_record_t5(
        &mut self,
        store: Option<&SqliteWriterHandle>,
        attempt_id: &str,
        claim_owner: &str,
        target_state: AttemptState,
        key: ToolExecutionKey,
        expected_outcome: ToolOutcomeKind,
        events: &Sender<AgentEvent>,
        session_id: &SessionId,
        model: &str,
    ) {
        let Some(store) = store else {
            return;
        };
        if !matches!(
            target_state,
            AttemptState::Confirmed | AttemptState::Failed | AttemptState::OutcomeUnknown
        ) {
            return;
        }
        let now_ts = now_unix_secs_i64();
        let att_id = attempt_id.to_owned();
        let owner = claim_owner.to_owned();
        let res = store.exec(move |db| {
            db.finalize_attempt(&att_id, &owner, target_state, None, now_ts)?;
            Ok(())
        });
        if let Err(err) = res {
            tracing::warn!(
                error = %err,
                attempt_id = %attempt_id,
                "T5 SQLite finalization failed after T4 transcript commit; recording pending reconciliation"
            );
            self.record_pending_reconciliation(
                events,
                session_id,
                model,
                PendingReconciliation {
                    attempt_id: attempt_id.to_owned(),
                    key,
                    expected_outcome,
                },
            );
        }
    }
}
