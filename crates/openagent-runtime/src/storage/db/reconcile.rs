//! Startup and next-turn reconciliation between `transcript.json` and `attempt_records` (`P7`).

use super::types::RetryClass;
use super::writer::ArtifactExists;
use super::{
    AttemptExecutionKey, AttemptRecord, AttemptState, Connection, OptionalExtension, Row,
    SqliteError, SqliteStore, conversion_err, params,
};

const RECONCILE_SELECT: &str = "SELECT attempt_id, run_id, agent_scope, logical_turn_id, \
    tool_call_id, attempt_seq, is_latest, claim_owner, claimed_at, target, class, state, \
    dispatch_count, idempotency_key, outcome_status, created_at, updated_at \
    FROM attempt_records WHERE attempt_id = ?1";

fn row_to_attempt(row: &Row<'_>) -> rusqlite::Result<AttemptRecord> {
    let class_text: String = row.get(10)?;
    let class = RetryClass::parse(&class_text).map_err(|err| conversion_err(10, err))?;
    let state_text: String = row.get(11)?;
    let state = AttemptState::parse(&state_text).map_err(|err| conversion_err(11, err))?;
    let is_latest_int: i64 = row.get(6)?;
    Ok(AttemptRecord {
        attempt_id: row.get(0)?,
        run_id: row.get(1)?,
        agent_scope: row.get(2)?,
        logical_turn_id: row.get(3)?,
        tool_call_id: row.get(4)?,
        attempt_seq: row.get(5)?,
        is_latest: is_latest_int != 0,
        claim_owner: row.get(7)?,
        claimed_at: row.get(8)?,
        target: row.get(9)?,
        class,
        state,
        dispatch_count: row.get(12)?,
        idempotency_key: row.get(13)?,
        outcome_status: row.get(14)?,
        created_at: row.get(15)?,
        updated_at: row.get(16)?,
    })
}

fn fetch_for_reconcile(
    conn: &Connection,
    attempt_id: &str,
) -> Result<Option<AttemptRecord>, SqliteError> {
    Ok(conn
        .query_row(RECONCILE_SELECT, params![attempt_id], row_to_attempt)
        .optional()?)
}

/// Result of attempting to reconcile one durable `attempt_records` row from `transcript.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReconcileOutcome {
    /// All three `P7` fields matched (`attempt_id`, full `ToolExecutionKey`, valid explicit
    /// outcome) and the attempt row was updated to the target state.
    Reconciled {
        /// Reconciled attempt identifier.
        attempt_id: String,
        /// Target state committed to `attempt_records`.
        state: AttemptState,
    },
    /// Attempt was already in a terminal state matching or superseding reconciliation.
    AlreadyTerminal {
        /// Attempt identifier.
        attempt_id: String,
        /// Existing terminal state.
        state: AttemptState,
    },
    /// One or more `P7` triple-match checks failed; `transcript.json` was left untouched and
    /// any still-`Dispatched` row was moved to `OutcomeUnknown`.
    Mismatch {
        /// Attempt identifier referenced by the transcript message.
        attempt_id: String,
        /// Human-readable reason for the mismatch.
        reason: String,
    },
}

/// Structured diagnostic emitted by [`SqliteStore::reconcile_startup_attempts`].
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum ReconcileDiagnostic {
    /// A `Prepared` row (`dispatch_count = 0`) was stranded across a crash and moved to
    /// `failed_pre_dispatch`.
    StrandedPrepared {
        /// Attempt identifier.
        attempt_id: String,
    },
    /// A `Dispatched` row (`dispatch_count >= 1`) lacked confirmation at startup and was moved
    /// to `outcome_unknown` (never auto-retried).
    UnconfirmedDispatched {
        /// Attempt identifier.
        attempt_id: String,
    },
    /// A durable attempt references an artifact ID that [`ArtifactExists`] reported missing.
    ArtifactMissing {
        /// Attempt identifier.
        attempt_id: String,
        /// Missing artifact identifier.
        artifact_id: String,
    },
}

/// Idempotent summary returned by [`SqliteStore::reconcile_startup_attempts`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StartupReconcileReport {
    /// Number of stranded `Prepared` rows transitioned to `failed_pre_dispatch`.
    pub stranded_prepared: usize,
    /// Number of unconfirmed `Dispatched` rows transitioned to `outcome_unknown`.
    pub unconfirmed_dispatched: usize,
    /// Number of referenced artifacts reported missing.
    pub missing_artifacts: usize,
    /// Deterministic diagnostics (sorted).
    pub diagnostics: Vec<ReconcileDiagnostic>,
}

impl SqliteStore {
    /// Extended startup crash reconciliation (`G4`, `GRE-2`, `GRB-6`).
    ///
    /// Transitions stranded `Prepared` (`dispatch_count = 0`) rows to `failed_pre_dispatch`,
    /// transitions unconfirmed `Dispatched` (`dispatch_count >= 1`) rows to `outcome_unknown`,
    /// and verifies referenced artifacts via `artifacts` without deleting or rewriting history.
    /// Safe to run repeatedly (idempotent).
    ///
    /// # Errors
    ///
    /// Returns a `SQLite` error if the transaction or queries fail.
    pub fn reconcile_startup_attempts(
        &mut self,
        artifact_refs: &[(String, String)],
        artifacts: &dyn ArtifactExists,
        now_ts: i64,
    ) -> Result<StartupReconcileReport, SqliteError> {
        let mut report = self.with_immediate_transaction(|tx| {
            let mut prepared_ids = Vec::new();
            {
                let mut stmt = tx.prepare(
                    "SELECT attempt_id FROM attempt_records \
                     WHERE state = 'prepared' AND dispatch_count = 0 AND is_latest = 1 \
                     ORDER BY attempt_id ASC",
                )?;
                let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
                for row in rows {
                    prepared_ids.push(row?);
                }
            }
            let mut dispatched_ids = Vec::new();
            {
                let mut stmt = tx.prepare(
                    "SELECT attempt_id FROM attempt_records \
                     WHERE state = 'dispatched' AND dispatch_count >= 1 AND is_latest = 1 \
                     ORDER BY attempt_id ASC",
                )?;
                let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
                for row in rows {
                    dispatched_ids.push(row?);
                }
            }
            let mut diagnostics = Vec::with_capacity(prepared_ids.len() + dispatched_ids.len());
            for attempt_id in &prepared_ids {
                tx.execute(
                    "UPDATE attempt_records \
                     SET state = 'failed_pre_dispatch', claim_owner = NULL, claimed_at = NULL, \
                         outcome_status = 'stranded_prepared', updated_at = ?1 \
                     WHERE attempt_id = ?2 AND state = 'prepared' AND dispatch_count = 0 \
                           AND is_latest = 1",
                    params![now_ts, attempt_id],
                )?;
                diagnostics.push(ReconcileDiagnostic::StrandedPrepared {
                    attempt_id: attempt_id.clone(),
                });
            }
            for attempt_id in &dispatched_ids {
                tx.execute(
                    "UPDATE attempt_records \
                     SET state = 'outcome_unknown', claim_owner = NULL, claimed_at = NULL, \
                         outcome_status = 'unconfirmed_on_startup', updated_at = ?1 \
                     WHERE attempt_id = ?2 AND state = 'dispatched' AND dispatch_count >= 1 \
                           AND is_latest = 1",
                    params![now_ts, attempt_id],
                )?;
                diagnostics.push(ReconcileDiagnostic::UnconfirmedDispatched {
                    attempt_id: attempt_id.clone(),
                });
            }
            Ok(StartupReconcileReport {
                stranded_prepared: prepared_ids.len(),
                unconfirmed_dispatched: dispatched_ids.len(),
                missing_artifacts: 0,
                diagnostics,
            })
        })?;

        // Check artifact existence outside any SQLite transaction (never hold DB tx over fs I/O).
        let unique_refs: std::collections::BTreeSet<(&str, &str)> = artifact_refs
            .iter()
            .map(|(attempt_id, artifact_id)| (attempt_id.as_str(), artifact_id.as_str()))
            .collect();
        for (attempt_id, artifact_id) in unique_refs {
            if !artifacts.exists(artifact_id) {
                report.missing_artifacts = report.missing_artifacts.saturating_add(1);
                report
                    .diagnostics
                    .push(ReconcileDiagnostic::ArtifactMissing {
                        attempt_id: attempt_id.to_owned(),
                        artifact_id: artifact_id.to_owned(),
                    });
            }
        }
        report.diagnostics.sort();
        Ok(report)
    }

    /// Reconcile a single `Dispatched` attempt row from an explicit Phase-4 transcript tool
    /// message (`P7`).
    ///
    /// Updates the row **only** when all three match:
    /// 1. `attempt_id` exists in `attempt_records`,
    /// 2. `(run_id, agent_scope, logical_turn_id, tool_call_id)` matches the stored row exactly,
    /// 3. `target_state` was derived from a valid explicit Phase-4 `outcome` field
    ///    (`Confirmed` or `OutcomeUnknown`).
    ///
    /// On any mismatch, logs a critical warning, leaves the transcript untouched, and marks any
    /// still-`Dispatched` row as `OutcomeUnknown`.
    ///
    /// # Errors
    ///
    /// Returns a `SQLite` error if the transaction or update fails.
    pub fn reconcile_attempt_from_transcript(
        &mut self,
        attempt_id: &str,
        key: &AttemptExecutionKey,
        target_state: AttemptState,
        now_ts: i64,
    ) -> Result<ReconcileOutcome, SqliteError> {
        if !matches!(
            target_state,
            AttemptState::Confirmed | AttemptState::OutcomeUnknown
        ) {
            tracing::warn!(
                attempt_id = %attempt_id,
                target = %target_state.as_str(),
                "P7 reconciliation rejected invalid target state"
            );
            return Ok(ReconcileOutcome::Mismatch {
                attempt_id: attempt_id.to_owned(),
                reason: format!(
                    "invalid reconciliation target state '{}'",
                    target_state.as_str()
                ),
            });
        }
        self.with_immediate_transaction(|tx| {
            let Some(row) = fetch_for_reconcile(tx, attempt_id)? else {
                tracing::warn!(
                    attempt_id = %attempt_id,
                    run_id = %key.run_id,
                    tool_call_id = %key.tool_call_id,
                    "P7 reconciliation mismatch: attempt_id not found"
                );
                return Ok(ReconcileOutcome::Mismatch {
                    attempt_id: attempt_id.to_owned(),
                    reason: "attempt_id not found in attempt_records".to_owned(),
                });
            };
            let key_matches = row.run_id == key.run_id
                && row.agent_scope == key.agent_scope
                && row.logical_turn_id == Some(key.logical_turn_id)
                && row.tool_call_id.as_deref() == Some(key.tool_call_id.as_str());
            if !key_matches {
                tracing::warn!(
                    attempt_id = %attempt_id,
                    expected_run = %row.run_id,
                    actual_run = %key.run_id,
                    expected_scope = %row.agent_scope,
                    actual_scope = %key.agent_scope,
                    expected_turn = ?row.logical_turn_id,
                    actual_turn = key.logical_turn_id,
                    expected_call = ?row.tool_call_id,
                    actual_call = %key.tool_call_id,
                    "P7 reconciliation mismatch: execution key mismatch; marking OutcomeUnknown"
                );
                if row.state == AttemptState::Dispatched && row.dispatch_count >= 1 && row.is_latest
                {
                    tx.execute(
                        "UPDATE attempt_records \
                         SET state = 'outcome_unknown', outcome_status = 'reconcile_mismatch', \
                             updated_at = ?1 \
                         WHERE attempt_id = ?2 AND state = 'dispatched' \
                               AND dispatch_count >= 1 AND is_latest = 1",
                        params![now_ts, attempt_id],
                    )?;
                }
                return Ok(ReconcileOutcome::Mismatch {
                    attempt_id: attempt_id.to_owned(),
                    reason: "execution key mismatch between transcript and attempt_records"
                        .to_owned(),
                });
            }
            if matches!(
                row.state,
                AttemptState::Confirmed | AttemptState::Failed | AttemptState::OutcomeUnknown
            ) {
                return Ok(ReconcileOutcome::AlreadyTerminal {
                    attempt_id: attempt_id.to_owned(),
                    state: row.state,
                });
            }
            if row.state != AttemptState::Dispatched || row.dispatch_count < 1 {
                tracing::warn!(
                    attempt_id = %attempt_id,
                    state = %row.state.as_str(),
                    dispatch_count = row.dispatch_count,
                    "P7 reconciliation mismatch: attempt was not dispatched"
                );
                return Ok(ReconcileOutcome::Mismatch {
                    attempt_id: attempt_id.to_owned(),
                    reason: format!(
                        "attempt state '{}' (dispatch_count={}) cannot reconcile from transcript",
                        row.state.as_str(),
                        row.dispatch_count
                    ),
                });
            }
            let changed = tx.execute(
                "UPDATE attempt_records \
                 SET state = ?1, outcome_status = 'reconciled_from_transcript', updated_at = ?2 \
                 WHERE attempt_id = ?3 AND state = 'dispatched' \
                       AND dispatch_count >= 1 AND is_latest = 1",
                params![target_state.as_str(), now_ts, attempt_id],
            )?;
            if changed != 1 {
                return Ok(ReconcileOutcome::Mismatch {
                    attempt_id: attempt_id.to_owned(),
                    reason: "attempt row changed concurrently during reconciliation".to_owned(),
                });
            }
            Ok(ReconcileOutcome::Reconciled {
                attempt_id: attempt_id.to_owned(),
                state: target_state,
            })
        })
    }

    /// Marks a still-`Dispatched` attempt row as `OutcomeUnknown` (`reconcile_mismatch`) when a
    /// transcript message references its `attempt_id` with an invalid outcome or incomplete key
    /// (`P7`). Leaves `transcript.json` untouched.
    ///
    /// # Errors
    ///
    /// Returns a `SQLite` error if the transaction or update fails.
    pub fn mark_reconcile_mismatch_unknown(
        &mut self,
        attempt_id: &str,
        reason: &str,
        now_ts: i64,
    ) -> Result<bool, SqliteError> {
        self.with_immediate_transaction(|tx| {
            let changed = tx.execute(
                "UPDATE attempt_records \
                 SET state = 'outcome_unknown', outcome_status = 'reconcile_mismatch', \
                     updated_at = ?1 \
                 WHERE attempt_id = ?2 AND state = 'dispatched' \
                       AND dispatch_count >= 1 AND is_latest = 1",
                params![now_ts, attempt_id],
            )?;
            if changed > 0 {
                tracing::warn!(
                    attempt_id = %attempt_id,
                    reason = %reason,
                    "P7 reconciliation mismatch marked dispatched row OutcomeUnknown"
                );
            }
            Ok(changed > 0)
        })
    }
}
