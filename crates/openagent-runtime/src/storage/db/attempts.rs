use super::{
    AttemptRecord, AttemptState, Connection, OptionalExtension, RetryClass, Row, SqliteError,
    SqliteStore, conversion_err, params,
};

// ---------------------------------------------------------------------------
// Attempt records
// ---------------------------------------------------------------------------

const ATTEMPT_SELECT: &str = "SELECT attempt_id, run_id, tool_call_id, target, class, state, \
    created_at, updated_at FROM attempt_records";

fn attempt_from_row(row: &Row<'_>) -> rusqlite::Result<AttemptRecord> {
    let class_text: String = row.get(4)?;
    let class = RetryClass::parse(&class_text).map_err(|err| conversion_err(4, err))?;
    let state_text: String = row.get(5)?;
    let state = AttemptState::parse(&state_text).map_err(|err| conversion_err(5, err))?;
    Ok(AttemptRecord {
        attempt_id: row.get(0)?,
        run_id: row.get(1)?,
        tool_call_id: row.get(2)?,
        target: row.get(3)?,
        class,
        state,
        created_at: row.get(6)?,
        updated_at: row.get(7)?,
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
    let changed = conn.execute(
        "UPDATE attempt_records SET state = ?1, updated_at = ?2 \
         WHERE attempt_id = ?3 AND state = ?4",
        params![to.as_str(), now_ts, attempt_id, existing.state.as_str()],
    )?;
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
    /// Insert a new attempt record. The record must be in [`AttemptState::Prepared`].
    ///
    /// # Errors
    ///
    /// Returns [`SqliteError::InvalidAttemptInitialState`] when the record is not prepared,
    /// [`SqliteError::DuplicateAttemptId`] when the ID exists, or a `SQLite` error.
    pub fn prepare_attempt(&mut self, attempt: &AttemptRecord) -> Result<(), SqliteError> {
        if attempt.state != AttemptState::Prepared {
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
                "INSERT INTO attempt_records (attempt_id, run_id, tool_call_id, target, class, \
                 state, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, 'prepared', ?6, ?7)",
                params![
                    attempt.attempt_id,
                    attempt.run_id,
                    attempt.tool_call_id,
                    attempt.target,
                    attempt.class.as_str(),
                    attempt.created_at,
                    attempt.updated_at
                ],
            )?;
            Ok(())
        })
    }

    /// Compare-and-swap an attempt state transition.
    ///
    /// Allowed transitions are `Prepared -> Dispatched` and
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
