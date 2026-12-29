use super::{
    AttemptExecutionKey, AttemptRecord, AttemptState, Connection, OptionalExtension, RetryClass,
    Row, SqliteError, SqliteStore, conversion_err, params,
};

// ---------------------------------------------------------------------------
// Attempt records
// ---------------------------------------------------------------------------

const SQLITE_CONSTRAINT_PRIMARYKEY: i32 = 1555;
const SQLITE_CONSTRAINT_UNIQUE: i32 = 2067;

const ATTEMPT_SELECT: &str = "SELECT attempt_id, run_id, agent_scope, logical_turn_id, \
    tool_call_id, attempt_seq, is_latest, claim_owner, claimed_at, target, class, state, \
    dispatch_count, idempotency_key, outcome_status, created_at, updated_at \
    FROM attempt_records";

fn attempt_from_row(row: &Row<'_>) -> rusqlite::Result<AttemptRecord> {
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

fn fetch_attempt(
    conn: &Connection,
    attempt_id: &str,
) -> Result<Option<AttemptRecord>, SqliteError> {
    let sql = format!("{ATTEMPT_SELECT} WHERE attempt_id = ?1");
    Ok(conn
        .query_row(&sql, params![attempt_id], attempt_from_row)
        .optional()?)
}

fn validate_non_empty(field: &'static str, value: &str) -> Result<(), SqliteError> {
    if value.trim().is_empty() {
        return Err(SqliteError::InvalidAttemptInput {
            field,
            reason: "must not be empty or whitespace",
        });
    }
    Ok(())
}

fn validate_execution_key(key: &AttemptExecutionKey) -> Result<(), SqliteError> {
    validate_non_empty("run_id", &key.run_id)?;
    validate_non_empty("agent_scope", &key.agent_scope)?;
    validate_non_empty("tool_call_id", &key.tool_call_id)?;
    if key.logical_turn_id < 1 {
        return Err(SqliteError::InvalidAttemptInput {
            field: "logical_turn_id",
            reason: "must be >= 1",
        });
    }
    Ok(())
}

fn map_claim_insert_error(
    err: rusqlite::Error,
    key: &AttemptExecutionKey,
    attempt_id: &str,
) -> SqliteError {
    if let rusqlite::Error::SqliteFailure(ref ffi_err, ref msg) = err
        && ffi_err.code == rusqlite::ErrorCode::ConstraintViolation
    {
        let text = msg.as_deref().unwrap_or("");
        if ffi_err.extended_code == SQLITE_CONSTRAINT_PRIMARYKEY
            || text.contains("attempt_records.attempt_id")
        {
            return SqliteError::DuplicateAttemptId {
                attempt_id: attempt_id.to_owned(),
            };
        }
        let matches_exec_key = text.contains("attempt_records_exec_key_active_uniq")
            || (text.contains("attempt_records.run_id")
                && text.contains("attempt_records.agent_scope")
                && text.contains("attempt_records.logical_turn_id")
                && text.contains("attempt_records.tool_call_id"));
        if matches_exec_key || (ffi_err.extended_code == SQLITE_CONSTRAINT_UNIQUE && msg.is_none())
        {
            return SqliteError::AlreadyClaimed {
                run_id: key.run_id.clone(),
                agent_scope: key.agent_scope.clone(),
                logical_turn_id: key.logical_turn_id,
                tool_call_id: key.tool_call_id.clone(),
            };
        }
    }
    SqliteError::Sqlite(err)
}

#[allow(clippy::too_many_arguments)]
fn insert_claimed_attempt_in(
    conn: &Connection,
    key: &AttemptExecutionKey,
    attempt_id: &str,
    attempt_seq: i64,
    claim_owner: &str,
    target: &str,
    class: RetryClass,
    idempotency_key: Option<&str>,
    now_ts: i64,
) -> Result<AttemptRecord, SqliteError> {
    conn.execute(
        "INSERT INTO attempt_records ( \
             attempt_id, run_id, agent_scope, logical_turn_id, tool_call_id, \
             attempt_seq, is_latest, claim_owner, claimed_at, target, class, state, \
             dispatch_count, idempotency_key, outcome_status, created_at, updated_at \
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 1, ?7, ?8, ?9, ?10, 'prepared', 0, ?11, NULL, ?8, ?8)",
        params![
            attempt_id,
            key.run_id,
            key.agent_scope,
            key.logical_turn_id,
            key.tool_call_id,
            attempt_seq,
            claim_owner,
            now_ts,
            target,
            class.as_str(),
            idempotency_key
        ],
    )
    .map_err(|err| map_claim_insert_error(err, key, attempt_id))?;
    fetch_attempt(conn, attempt_id)?.ok_or_else(|| SqliteError::AttemptNotFound {
        attempt_id: attempt_id.to_owned(),
    })
}

fn owned_cas_failure(
    conn: &Connection,
    attempt_id: &str,
    claim_owner: &str,
    expected_from: AttemptState,
    to: AttemptState,
) -> Result<SqliteError, SqliteError> {
    let Some(existing) = fetch_attempt(conn, attempt_id)? else {
        return Ok(SqliteError::AttemptNotFound {
            attempt_id: attempt_id.to_owned(),
        });
    };
    let dispatch_ok = match expected_from {
        AttemptState::Prepared => existing.dispatch_count == 0,
        AttemptState::Dispatched => existing.dispatch_count >= 1,
        _ => true,
    };
    if existing.state != expected_from || !dispatch_ok {
        return Ok(SqliteError::InvalidAttemptTransition {
            attempt_id: attempt_id.to_owned(),
            from: existing.state,
            to,
        });
    }
    Ok(SqliteError::ClaimOwnershipLost {
        attempt_id: attempt_id.to_owned(),
        claim_owner: claim_owner.to_owned(),
    })
}

fn transition_attempt_in(
    conn: &Connection,
    attempt_id: &str,
    to: AttemptState,
    now_ts: i64,
) -> Result<AttemptRecord, SqliteError> {
    let Some(existing) = fetch_attempt(conn, attempt_id)? else {
        return Err(SqliteError::AttemptNotFound {
            attempt_id: attempt_id.to_owned(),
        });
    };
    if !existing.state.can_transition_to(to) {
        return Err(SqliteError::InvalidAttemptTransition {
            attempt_id: attempt_id.to_owned(),
            from: existing.state,
            to,
        });
    }
    let changed = match to {
        AttemptState::Dispatched => conn.execute(
            "UPDATE attempt_records \
             SET state = ?1, dispatch_count = dispatch_count + 1, updated_at = ?2 \
             WHERE attempt_id = ?3 AND state = ?4 AND dispatch_count = 0",
            params![to.as_str(), now_ts, attempt_id, existing.state.as_str()],
        )?,
        AttemptState::FailedPreDispatch => conn.execute(
            "UPDATE attempt_records \
             SET state = ?1, claim_owner = NULL, claimed_at = NULL, updated_at = ?2 \
             WHERE attempt_id = ?3 AND state = ?4 AND dispatch_count = 0",
            params![to.as_str(), now_ts, attempt_id, existing.state.as_str()],
        )?,
        AttemptState::Confirmed | AttemptState::Failed | AttemptState::OutcomeUnknown => conn
            .execute(
                "UPDATE attempt_records \
                 SET state = ?1, updated_at = ?2 \
                 WHERE attempt_id = ?3 AND state = ?4 AND dispatch_count >= 1",
                params![to.as_str(), now_ts, attempt_id, existing.state.as_str()],
            )?,
        AttemptState::Prepared => 0,
    };
    if changed != 1 {
        return Err(SqliteError::InvalidAttemptTransition {
            attempt_id: attempt_id.to_owned(),
            from: existing.state,
            to,
        });
    }
    fetch_attempt(conn, attempt_id)?.ok_or_else(|| SqliteError::AttemptNotFound {
        attempt_id: attempt_id.to_owned(),
    })
}

impl SqliteStore {
    /// Atomically claim a fresh `attempt_seq = 1` execution row in `Prepared` state.
    ///
    /// Maps active execution-key `UNIQUE` conflicts to [`SqliteError::AlreadyClaimed`].
    ///
    /// # Errors
    ///
    /// Returns [`SqliteError::AlreadyClaimed`], [`SqliteError::DuplicateAttemptId`], or a
    /// `SQLite` error.
    #[allow(clippy::too_many_arguments)]
    pub fn claim_fresh_attempt(
        &mut self,
        key: &AttemptExecutionKey,
        attempt_id: &str,
        claim_owner: &str,
        target: &str,
        class: RetryClass,
        idempotency_key: Option<&str>,
        now_ts: i64,
    ) -> Result<AttemptRecord, SqliteError> {
        validate_execution_key(key)?;
        validate_non_empty("attempt_id", attempt_id)?;
        validate_non_empty("claim_owner", claim_owner)?;
        validate_non_empty("target", target)?;
        self.with_immediate_transaction(|tx| {
            insert_claimed_attempt_in(
                tx,
                key,
                attempt_id,
                1,
                claim_owner,
                target,
                class,
                idempotency_key,
                now_ts,
            )
        })
    }

    /// Atomically claim a fresh `attempt_seq = 1` row and promote it to `Dispatched`
    /// (`dispatch_count = 1`) inside a single immediate transaction so no stranded `Prepared`
    /// row can remain if dispatch promotion fails.
    ///
    /// # Errors
    ///
    /// Returns [`SqliteError::InvalidAttemptInput`], [`SqliteError::AlreadyClaimed`],
    /// [`SqliteError::DuplicateAttemptId`], or a `SQLite` error.
    #[allow(clippy::too_many_arguments)]
    pub fn claim_and_dispatch_fresh_attempt(
        &mut self,
        key: &AttemptExecutionKey,
        attempt_id: &str,
        claim_owner: &str,
        target: &str,
        class: RetryClass,
        idempotency_key: Option<&str>,
        now_ts: i64,
    ) -> Result<AttemptRecord, SqliteError> {
        validate_execution_key(key)?;
        validate_non_empty("attempt_id", attempt_id)?;
        validate_non_empty("claim_owner", claim_owner)?;
        validate_non_empty("target", target)?;
        self.with_immediate_transaction(|tx| {
            insert_claimed_attempt_in(
                tx,
                key,
                attempt_id,
                1,
                claim_owner,
                target,
                class,
                idempotency_key,
                now_ts,
            )?;
            let changed = tx.execute(
                "UPDATE attempt_records \
                 SET state = 'dispatched', dispatch_count = dispatch_count + 1, updated_at = ?1 \
                 WHERE attempt_id = ?2 AND claim_owner = ?3 AND state = 'prepared' \
                       AND dispatch_count = 0 AND is_latest = 1",
                params![now_ts, attempt_id, claim_owner],
            )?;
            if changed != 1 {
                return Err(owned_cas_failure(
                    tx,
                    attempt_id,
                    claim_owner,
                    AttemptState::Prepared,
                    AttemptState::Dispatched,
                )?);
            }
            fetch_attempt(tx, attempt_id)?.ok_or_else(|| SqliteError::AttemptNotFound {
                attempt_id: attempt_id.to_owned(),
            })
        })
    }

    /// Record a proven pre-dispatch failure for the owning worker, releasing `claim_owner`.
    ///
    /// # Errors
    ///
    /// Returns [`SqliteError::AttemptNotFound`], [`SqliteError::ClaimOwnershipLost`],
    /// [`SqliteError::InvalidAttemptTransition`], or a `SQLite` error.
    pub fn fail_pre_dispatch(
        &mut self,
        attempt_id: &str,
        claim_owner: &str,
        outcome_status: Option<&str>,
        now_ts: i64,
    ) -> Result<AttemptRecord, SqliteError> {
        self.with_immediate_transaction(|tx| {
            let changed = tx.execute(
                "UPDATE attempt_records \
                 SET state = 'failed_pre_dispatch', claim_owner = NULL, claimed_at = NULL, \
                     outcome_status = ?1, updated_at = ?2 \
                 WHERE attempt_id = ?3 AND claim_owner = ?4 AND state = 'prepared' \
                       AND dispatch_count = 0 AND is_latest = 1",
                params![outcome_status, now_ts, attempt_id, claim_owner],
            )?;
            if changed != 1 {
                return Err(owned_cas_failure(
                    tx,
                    attempt_id,
                    claim_owner,
                    AttemptState::Prepared,
                    AttemptState::FailedPreDispatch,
                )?);
            }
            fetch_attempt(tx, attempt_id)?.ok_or_else(|| SqliteError::AttemptNotFound {
                attempt_id: attempt_id.to_owned(),
            })
        })
    }

    /// Atomically archive a proven `FailedPreDispatch` row (`is_latest = 0`) and insert a new
    /// `Prepared` retry row with `attempt_seq = prev_seq + 1` inside one immediate transaction.
    ///
    /// Post-dispatch states (`Dispatched`, `OutcomeUnknown`, `Confirmed`, `Failed`) and active
    /// `Prepared` rows are rejected with [`SqliteError::NotRetryable`].
    ///
    /// # Errors
    ///
    /// Returns [`SqliteError::AttemptNotFound`], [`SqliteError::NotRetryable`],
    /// [`SqliteError::AlreadyClaimed`], [`SqliteError::DuplicateAttemptId`], or a `SQLite` error.
    #[allow(clippy::too_many_arguments)]
    pub fn retry_failed_pre_dispatch(
        &mut self,
        key: &AttemptExecutionKey,
        prev_attempt_id: &str,
        new_attempt_id: &str,
        new_claim_owner: &str,
        target: &str,
        class: RetryClass,
        idempotency_key: Option<&str>,
        now_ts: i64,
    ) -> Result<AttemptRecord, SqliteError> {
        validate_execution_key(key)?;
        validate_non_empty("prev_attempt_id", prev_attempt_id)?;
        validate_non_empty("new_attempt_id", new_attempt_id)?;
        validate_non_empty("new_claim_owner", new_claim_owner)?;
        validate_non_empty("target", target)?;
        self.with_immediate_transaction(|tx| {
            let Some(prev) = fetch_attempt(tx, prev_attempt_id)? else {
                return Err(SqliteError::AttemptNotFound {
                    attempt_id: prev_attempt_id.to_owned(),
                });
            };
            let key_matches = prev.run_id == key.run_id
                && prev.agent_scope == key.agent_scope
                && prev.logical_turn_id == Some(key.logical_turn_id)
                && prev.tool_call_id.as_deref() == Some(key.tool_call_id.as_str());
            if !key_matches {
                return Err(SqliteError::NotRetryable {
                    attempt_id: prev_attempt_id.to_owned(),
                    reason: "execution key does not match prior attempt".to_owned(),
                });
            }
            if prev.state != AttemptState::FailedPreDispatch || prev.dispatch_count != 0 {
                return Err(SqliteError::NotRetryable {
                    attempt_id: prev_attempt_id.to_owned(),
                    reason: format!(
                        "state '{}' with dispatch_count {} cannot be retried",
                        prev.state.as_str(),
                        prev.dispatch_count
                    ),
                });
            }
            let archived = tx.execute(
                "UPDATE attempt_records \
                 SET is_latest = 0, updated_at = ?1 \
                 WHERE attempt_id = ?2 AND run_id = ?3 AND agent_scope = ?4 \
                       AND logical_turn_id = ?5 AND tool_call_id = ?6 \
                       AND state = 'failed_pre_dispatch' AND dispatch_count = 0 AND is_latest = 1",
                params![
                    now_ts,
                    prev_attempt_id,
                    key.run_id,
                    key.agent_scope,
                    key.logical_turn_id,
                    key.tool_call_id
                ],
            )?;
            if archived != 1 {
                return Err(SqliteError::NotRetryable {
                    attempt_id: prev_attempt_id.to_owned(),
                    reason: "prior attempt is no longer the latest failed_pre_dispatch row"
                        .to_owned(),
                });
            }
            let next_seq =
                prev.attempt_seq
                    .checked_add(1)
                    .ok_or_else(|| SqliteError::NotRetryable {
                        attempt_id: prev_attempt_id.to_owned(),
                        reason: "attempt sequence overflow".to_owned(),
                    })?;
            insert_claimed_attempt_in(
                tx,
                key,
                new_attempt_id,
                next_seq,
                new_claim_owner,
                target,
                class,
                idempotency_key,
                now_ts,
            )
        })
    }

    /// Atomically promote the owning worker's `Prepared` row to `Dispatched` (`dispatch_count = 1`).
    ///
    /// Exactly one caller can succeed per attempt; any mismatch or repeat fails closed.
    ///
    /// # Errors
    ///
    /// Returns [`SqliteError::AttemptNotFound`], [`SqliteError::ClaimOwnershipLost`],
    /// [`SqliteError::InvalidAttemptTransition`], or a `SQLite` error.
    pub fn claim_dispatch_owner(
        &mut self,
        attempt_id: &str,
        claim_owner: &str,
        now_ts: i64,
    ) -> Result<AttemptRecord, SqliteError> {
        self.with_immediate_transaction(|tx| {
            let changed = tx.execute(
                "UPDATE attempt_records \
                 SET state = 'dispatched', dispatch_count = dispatch_count + 1, updated_at = ?1 \
                 WHERE attempt_id = ?2 AND claim_owner = ?3 AND state = 'prepared' \
                       AND dispatch_count = 0 AND is_latest = 1",
                params![now_ts, attempt_id, claim_owner],
            )?;
            if changed != 1 {
                return Err(owned_cas_failure(
                    tx,
                    attempt_id,
                    claim_owner,
                    AttemptState::Prepared,
                    AttemptState::Dispatched,
                )?);
            }
            fetch_attempt(tx, attempt_id)?.ok_or_else(|| SqliteError::AttemptNotFound {
                attempt_id: attempt_id.to_owned(),
            })
        })
    }

    /// Finalize a dispatched attempt owned by `claim_owner` into `Confirmed`, `Failed`, or
    /// `OutcomeUnknown`.
    ///
    /// # Errors
    ///
    /// Returns [`SqliteError::AttemptNotFound`], [`SqliteError::ClaimOwnershipLost`],
    /// [`SqliteError::InvalidAttemptTransition`], or a `SQLite` error.
    pub fn finalize_attempt(
        &mut self,
        attempt_id: &str,
        claim_owner: &str,
        to: AttemptState,
        outcome_status: Option<&str>,
        now_ts: i64,
    ) -> Result<AttemptRecord, SqliteError> {
        self.with_immediate_transaction(|tx| {
            if !matches!(
                to,
                AttemptState::Confirmed | AttemptState::Failed | AttemptState::OutcomeUnknown
            ) {
                let existing =
                    fetch_attempt(tx, attempt_id)?.ok_or_else(|| SqliteError::AttemptNotFound {
                        attempt_id: attempt_id.to_owned(),
                    })?;
                return Err(SqliteError::InvalidAttemptTransition {
                    attempt_id: attempt_id.to_owned(),
                    from: existing.state,
                    to,
                });
            }
            let changed = tx.execute(
                "UPDATE attempt_records \
                 SET state = ?1, outcome_status = ?2, updated_at = ?3 \
                 WHERE attempt_id = ?4 AND claim_owner = ?5 AND state = 'dispatched' \
                       AND dispatch_count >= 1 AND is_latest = 1",
                params![to.as_str(), outcome_status, now_ts, attempt_id, claim_owner],
            )?;
            if changed != 1 {
                return Err(owned_cas_failure(
                    tx,
                    attempt_id,
                    claim_owner,
                    AttemptState::Dispatched,
                    to,
                )?);
            }
            fetch_attempt(tx, attempt_id)?.ok_or_else(|| SqliteError::AttemptNotFound {
                attempt_id: attempt_id.to_owned(),
            })
        })
    }

    /// Reclaim orphaned `Prepared` (`dispatch_count == 0`, `is_latest == 1`) rows owned by dead
    /// workers to `FailedPreDispatch` (`outcome_status = 'stranded_prepared'`), freeing the active
    /// execution-key index without claiming dispatch. Never touches `Dispatched` rows.
    ///
    /// # Errors
    ///
    /// Returns a `SQLite` error if the transaction or update fails.
    pub fn reclaim_stranded_prepared(
        &mut self,
        dead_owners: &[String],
        now_ts: i64,
    ) -> Result<usize, SqliteError> {
        if dead_owners.is_empty() {
            return Ok(0);
        }
        self.with_immediate_transaction(|tx| {
            let mut total = 0_usize;
            for owner in dead_owners {
                let changed = tx.execute(
                    "UPDATE attempt_records \
                     SET state = 'failed_pre_dispatch', claim_owner = NULL, claimed_at = NULL, \
                         outcome_status = 'stranded_prepared', updated_at = ?1 \
                     WHERE state = 'prepared' AND dispatch_count = 0 AND is_latest = 1 \
                           AND claim_owner IS NOT NULL AND claim_owner = ?2",
                    params![now_ts, owner],
                )?;
                total = total.saturating_add(changed);
            }
            Ok(total)
        })
    }

    /// Insert a new attempt record. The record must be in [`AttemptState::Prepared`] with
    /// `dispatch_count == 0`.
    ///
    /// # Errors
    ///
    /// Returns [`SqliteError::InvalidAttemptInitialState`] when the record is not prepared,
    /// [`SqliteError::DuplicateAttemptId`] when the ID exists, or a `SQLite` error.
    pub fn prepare_attempt(&mut self, attempt: &AttemptRecord) -> Result<(), SqliteError> {
        if attempt.state != AttemptState::Prepared || attempt.dispatch_count != 0 {
            return Err(SqliteError::InvalidAttemptInitialState {
                attempt_id: attempt.attempt_id.clone(),
                state: attempt.state,
            });
        }
        self.with_immediate_transaction(|tx| {
            if fetch_attempt(tx, &attempt.attempt_id)?.is_some() {
                return Err(SqliteError::DuplicateAttemptId {
                    attempt_id: attempt.attempt_id.clone(),
                });
            }
            tx.execute(
                "INSERT INTO attempt_records ( \
                     attempt_id, run_id, agent_scope, logical_turn_id, tool_call_id, \
                     attempt_seq, is_latest, claim_owner, claimed_at, target, class, state, \
                     dispatch_count, idempotency_key, outcome_status, created_at, updated_at \
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 'prepared', 0, ?12, ?13, ?14, ?15)",
                params![
                    attempt.attempt_id,
                    attempt.run_id,
                    attempt.agent_scope,
                    attempt.logical_turn_id,
                    attempt.tool_call_id,
                    attempt.attempt_seq,
                    i64::from(attempt.is_latest),
                    attempt.claim_owner,
                    attempt.claimed_at,
                    attempt.target,
                    attempt.class.as_str(),
                    attempt.idempotency_key,
                    attempt.outcome_status,
                    attempt.created_at,
                    attempt.updated_at
                ],
            )
            .map_err(|err| {
                if let (Some(logical_turn_id), Some(tool_call_id)) =
                    (attempt.logical_turn_id, attempt.tool_call_id.as_deref())
                {
                    let key = AttemptExecutionKey {
                        run_id: attempt.run_id.clone(),
                        agent_scope: attempt.agent_scope.clone(),
                        logical_turn_id,
                        tool_call_id: tool_call_id.to_owned(),
                    };
                    map_claim_insert_error(err, &key, &attempt.attempt_id)
                } else {
                    SqliteError::Sqlite(err)
                }
            })?;
            Ok(())
        })
    }

    /// Compare-and-swap an attempt state transition.
    ///
    /// Allowed transitions are `Prepared -> Dispatched | FailedPreDispatch` and
    /// `Dispatched -> Confirmed | Failed | OutcomeUnknown`.
    ///
    /// # Errors
    ///
    /// Returns [`SqliteError::AttemptNotFound`] or [`SqliteError::InvalidAttemptTransition`].
    pub fn transition_attempt(
        &mut self,
        attempt_id: &str,
        to: AttemptState,
        now_ts: i64,
    ) -> Result<AttemptRecord, SqliteError> {
        self.with_immediate_transaction(|tx| transition_attempt_in(tx, attempt_id, to, now_ts))
    }

    /// Transition an attempt from `Prepared` to `Dispatched`. Must be committed before any bytes
    /// reach the target.
    ///
    /// # Errors
    ///
    /// Returns [`SqliteError::AttemptNotFound`] or [`SqliteError::InvalidAttemptTransition`].
    pub fn dispatch_attempt(
        &mut self,
        attempt_id: &str,
        now_ts: i64,
    ) -> Result<AttemptRecord, SqliteError> {
        self.transition_attempt(attempt_id, AttemptState::Dispatched, now_ts)
    }

    /// Transition an attempt from `Dispatched` to `Confirmed`.
    ///
    /// # Errors
    ///
    /// Returns [`SqliteError::AttemptNotFound`] or [`SqliteError::InvalidAttemptTransition`].
    pub fn confirm_attempt(
        &mut self,
        attempt_id: &str,
        now_ts: i64,
    ) -> Result<AttemptRecord, SqliteError> {
        self.transition_attempt(attempt_id, AttemptState::Confirmed, now_ts)
    }

    /// Transition an attempt from `Dispatched` to `Failed`.
    ///
    /// # Errors
    ///
    /// Returns [`SqliteError::AttemptNotFound`] or [`SqliteError::InvalidAttemptTransition`].
    pub fn fail_attempt(
        &mut self,
        attempt_id: &str,
        now_ts: i64,
    ) -> Result<AttemptRecord, SqliteError> {
        self.transition_attempt(attempt_id, AttemptState::Failed, now_ts)
    }

    /// Transition an attempt from `Dispatched` to `OutcomeUnknown`.
    ///
    /// # Errors
    ///
    /// Returns [`SqliteError::AttemptNotFound`] or [`SqliteError::InvalidAttemptTransition`].
    pub fn mark_attempt_outcome_unknown(
        &mut self,
        attempt_id: &str,
        now_ts: i64,
    ) -> Result<AttemptRecord, SqliteError> {
        self.transition_attempt(attempt_id, AttemptState::OutcomeUnknown, now_ts)
    }

    /// Look up an attempt by ID.
    ///
    /// # Errors
    ///
    /// Returns a `SQLite` or row conversion error.
    pub fn attempt_by_id(&self, attempt_id: &str) -> Result<Option<AttemptRecord>, SqliteError> {
        fetch_attempt(&self.conn, attempt_id)
    }

    /// List attempts for a run in creation order.
    ///
    /// # Errors
    ///
    /// Returns a `SQLite` or row conversion error.
    pub fn attempts_for_run(&self, run_id: &str) -> Result<Vec<AttemptRecord>, SqliteError> {
        let sql =
            format!("{ATTEMPT_SELECT} WHERE run_id = ?1 ORDER BY created_at ASC, attempt_id ASC");
        let mut statement = self.conn.prepare(&sql)?;
        let rows = statement.query_map(params![run_id], attempt_from_row)?;
        let mut attempts = Vec::new();
        for row in rows {
            attempts.push(row?);
        }
        Ok(attempts)
    }
}
