use super::{
    Connection, OptionalExtension, RecoveryTransaction, RecoveryTxnState, Row, SqliteError,
    SqliteStore, Transaction, conversion_err, params,
};

// ---------------------------------------------------------------------------
// Recovery transactions
// ---------------------------------------------------------------------------

const RECOVERY_SELECT: &str = "SELECT txn_id, kind, state, manifest_json, created_at, \
    updated_at FROM recovery_transactions";

fn recovery_from_row(row: &Row<'_>) -> rusqlite::Result<RecoveryTransaction> {
    let state_text: String = row.get(2)?;
    let state = RecoveryTxnState::parse(&state_text).map_err(|err| conversion_err(2, err))?;
    Ok(RecoveryTransaction {
        txn_id: row.get(0)?,
        kind: row.get(1)?,
        state,
        manifest_json: row.get(3)?,
        created_at: row.get(4)?,
        updated_at: row.get(5)?,
    })
}

fn fetch_recovery_txn(
    conn: &Connection,
    txn_id: &str,
) -> Result<Option<RecoveryTransaction>, SqliteError> {
    let sql = format!("{RECOVERY_SELECT} WHERE txn_id = ?1");
    Ok(conn
        .query_row(&sql, params![txn_id], recovery_from_row)
        .optional()?)
}

fn validate_recovery_txn(txn: &RecoveryTransaction) -> Result<(), SqliteError> {
    if txn.txn_id.is_empty() {
        return Err(SqliteError::InvalidRecoveryRecord {
            reason: "txn_id must not be empty".to_owned(),
        });
    }
    if txn.kind.is_empty() {
        return Err(SqliteError::InvalidRecoveryRecord {
            reason: "kind must not be empty".to_owned(),
        });
    }
    serde_json::from_str::<serde_json::Value>(&txn.manifest_json).map_err(|err| {
        SqliteError::InvalidRecoveryRecord {
            reason: format!("manifest_json is not valid JSON: {err}"),
        }
    })?;
    Ok(())
}

fn list_recovery_where(
    conn: &Connection,
    filter_sql: &str,
) -> Result<Vec<RecoveryTransaction>, SqliteError> {
    let sql = format!("{RECOVERY_SELECT} {filter_sql} ORDER BY created_at ASC, txn_id ASC");
    let mut statement = conn.prepare(&sql)?;
    let rows = statement.query_map([], recovery_from_row)?;
    let mut transactions = Vec::new();
    for row in rows {
        transactions.push(row?);
    }
    Ok(transactions)
}

impl SqliteStore {
    /// Insert a new recovery transaction row. The row must be in
    /// [`RecoveryTxnState::Prepared`].
    ///
    /// # Errors
    ///
    /// Returns [`SqliteError::InvalidRecoveryInitialState`],
    /// [`SqliteError::InvalidRecoveryRecord`], [`SqliteError::DuplicateTxnId`], or a `SQLite`
    /// error.
    pub fn insert_recovery_transaction(
        &mut self,
        txn: &RecoveryTransaction,
    ) -> Result<(), SqliteError> {
        validate_recovery_txn(txn)?;
        if txn.state != RecoveryTxnState::Prepared {
            return Err(SqliteError::InvalidRecoveryInitialState { state: txn.state });
        }
        self.with_immediate_transaction(|db_tx| {
            if fetch_recovery_txn(db_tx, &txn.txn_id)?.is_some() {
                return Err(SqliteError::DuplicateTxnId {
                    txn_id: txn.txn_id.clone(),
                });
            }
            db_tx.execute(
                "INSERT INTO recovery_transactions (txn_id, kind, state, manifest_json, \
                 created_at, updated_at) VALUES (?1, ?2, 'prepared', ?3, ?4, ?5)",
                params![
                    txn.txn_id,
                    txn.kind,
                    txn.manifest_json,
                    txn.created_at,
                    txn.updated_at
                ],
            )?;
            Ok(())
        })
    }

    /// Compare-and-swap a recovery transaction from `from` to `to`.
    ///
    /// # Errors
    ///
    /// Returns [`SqliteError::RecoveryTxnNotFound`], [`SqliteError::RecoveryCasConflict`], or
    /// [`SqliteError::InvalidRecoveryTransition`].
    pub fn cas_recovery_transition(
        &mut self,
        txn_id: &str,
        from: RecoveryTxnState,
        to: RecoveryTxnState,
        now_ts: i64,
    ) -> Result<RecoveryTransaction, SqliteError> {
        self.with_immediate_transaction(|db_tx| {
            let Some(existing) = fetch_recovery_txn(db_tx, txn_id)? else {
                return Err(SqliteError::RecoveryTxnNotFound {
                    txn_id: txn_id.to_owned(),
                });
            };
            if existing.state != from {
                return Err(SqliteError::RecoveryCasConflict {
                    txn_id: txn_id.to_owned(),
                    expected: from,
                    actual: existing.state,
                });
            }
            if !from.can_transition_to(to) {
                return Err(SqliteError::InvalidRecoveryTransition {
                    txn_id: txn_id.to_owned(),
                    from,
                    to,
                });
            }
            let changed = db_tx.execute(
                "UPDATE recovery_transactions SET state = ?1, updated_at = ?2 \
                 WHERE txn_id = ?3 AND state = ?4",
                params![to.as_str(), now_ts, txn_id, from.as_str()],
            )?;
            if changed != 1 {
                let actual =
                    fetch_recovery_txn(db_tx, txn_id)?.map_or(existing.state, |row| row.state);
                return Err(SqliteError::RecoveryCasConflict {
                    txn_id: txn_id.to_owned(),
                    expected: from,
                    actual,
                });
            }
            fetch_recovery_txn(db_tx, txn_id)?.ok_or_else(|| SqliteError::RecoveryTxnNotFound {
                txn_id: txn_id.to_owned(),
            })
        })
    }

    /// Commit the final domain update and mark a recovery transaction `Committed` in one
    /// immediate transaction. If either step fails, both are rolled back.
    ///
    /// # Errors
    ///
    /// Returns [`SqliteError::RecoveryTxnNotFound`], [`SqliteError::RecoveryCasConflict`],
    /// [`SqliteError::InvalidRecoveryTransition`], or any error returned by `domain_update`.
    pub fn commit_with_recovery_transaction(
        &mut self,
        txn_id: &str,
        from: RecoveryTxnState,
        now_ts: i64,
        domain_update: impl FnOnce(&Transaction<'_>) -> Result<(), SqliteError>,
    ) -> Result<(), SqliteError> {
        self.with_immediate_transaction(|db_tx| {
            let Some(existing) = fetch_recovery_txn(db_tx, txn_id)? else {
                return Err(SqliteError::RecoveryTxnNotFound {
                    txn_id: txn_id.to_owned(),
                });
            };
            if existing.state != from {
                return Err(SqliteError::RecoveryCasConflict {
                    txn_id: txn_id.to_owned(),
                    expected: from,
                    actual: existing.state,
                });
            }
            if !from.can_transition_to(RecoveryTxnState::Committed) {
                return Err(SqliteError::InvalidRecoveryTransition {
                    txn_id: txn_id.to_owned(),
                    from,
                    to: RecoveryTxnState::Committed,
                });
            }
            let changed = db_tx.execute(
                "UPDATE recovery_transactions SET state = 'committed', updated_at = ?1 \
                 WHERE txn_id = ?2 AND state = ?3",
                params![now_ts, txn_id, from.as_str()],
            )?;
            if changed != 1 {
                let actual =
                    fetch_recovery_txn(db_tx, txn_id)?.map_or(existing.state, |row| row.state);
                return Err(SqliteError::RecoveryCasConflict {
                    txn_id: txn_id.to_owned(),
                    expected: from,
                    actual,
                });
            }
            domain_update(db_tx)?;
            Ok(())
        })
    }

    /// Look up a recovery transaction by ID.
    ///
    /// # Errors
    ///
    /// Returns a `SQLite` or row conversion error.
    pub fn recovery_transaction(
        &self,
        txn_id: &str,
    ) -> Result<Option<RecoveryTransaction>, SqliteError> {
        fetch_recovery_txn(&self.conn, txn_id)
    }

    /// Fetch a recovery transaction and verify it is in `expected` state.
    ///
    /// # Errors
    ///
    /// Returns [`SqliteError::RecoveryTxnNotFound`] or [`SqliteError::RecoveryStateMismatch`].
    pub fn expect_recovery_state(
        &self,
        txn_id: &str,
        expected: RecoveryTxnState,
    ) -> Result<RecoveryTransaction, SqliteError> {
        let Some(txn) = fetch_recovery_txn(&self.conn, txn_id)? else {
            return Err(SqliteError::RecoveryTxnNotFound {
                txn_id: txn_id.to_owned(),
            });
        };
        if txn.state != expected {
            return Err(SqliteError::RecoveryStateMismatch {
                txn_id: txn_id.to_owned(),
                expected,
                actual: txn.state,
            });
        }
        Ok(txn)
    }

    /// List recovery transactions that still need startup reconciliation (`prepared`,
    /// `files_staged`, `files_applied`, `needs_manual`).
    ///
    /// # Errors
    ///
    /// Returns a `SQLite` or row conversion error.
    pub fn list_incomplete_recovery_transactions(
        &self,
    ) -> Result<Vec<RecoveryTransaction>, SqliteError> {
        list_recovery_where(
            &self.conn,
            "WHERE state IN ('prepared', 'files_staged', 'files_applied', 'needs_manual')",
        )
    }

    /// List committed recovery transactions eligible for roll-forward cleanup.
    ///
    /// # Errors
    ///
    /// Returns a `SQLite` or row conversion error.
    pub fn list_committed_recovery_transactions(
        &self,
    ) -> Result<Vec<RecoveryTransaction>, SqliteError> {
        list_recovery_where(&self.conn, "WHERE state = 'committed'")
    }

    /// List recovery transactions in a specific state.
    ///
    /// # Errors
    ///
    /// Returns a `SQLite` or row conversion error.
    pub fn list_recovery_transactions_in_state(
        &self,
        state: RecoveryTxnState,
    ) -> Result<Vec<RecoveryTransaction>, SqliteError> {
        let sql = format!("{RECOVERY_SELECT} WHERE state = ?1 ORDER BY created_at ASC, txn_id ASC");
        let mut statement = self.conn.prepare(&sql)?;
        let rows = statement.query_map(params![state.as_str()], recovery_from_row)?;
        let mut transactions = Vec::new();
        for row in rows {
            transactions.push(row?);
        }
        Ok(transactions)
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------
