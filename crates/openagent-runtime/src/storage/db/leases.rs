use super::{
    Connection, LeaseOwner, LeaseRequest, LeaseState, LivenessEvidence, OptionalExtension, Row,
    SqliteError, SqliteStore, Type, WorkspaceWriteLease, params,
};

// ---------------------------------------------------------------------------
// Workspace write leases
// ---------------------------------------------------------------------------

fn lease_from_row(row: &Row<'_>) -> rusqlite::Result<WorkspaceWriteLease> {
    let state_text: String = row.get(8)?;
    let state = LeaseState::parse(&state_text).map_err(|err| conversion_err(8, err))?;
    let pid: i64 = row.get(4)?;
    let owner_process_id = u32::try_from(pid).map_err(|_| {
        conversion_err(
            4,
            SqliteError::InvalidStateColumn {
                table: "workspace_leases",
                column: "owner_process_id",
                value: pid.to_string(),
            },
        )
    })?;
    Ok(WorkspaceWriteLease {
        lease_id: row.get(0)?,
        workspace_id: row.get(1)?,
        owner_session_id: row.get(2)?,
        owner_run_id: row.get(3)?,
        owner_process_id,
        boot_id: row.get(5)?,
        acquired_at: row.get(6)?,
        heartbeat_at: row.get(7)?,
        state,
    })
}

pub(super) fn conversion_err(index: usize, err: SqliteError) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(index, Type::Text, Box::new(err))
}

const LEASE_SELECT: &str = "SELECT lease_id, workspace_id, owner_session_id, owner_run_id, \
    owner_process_id, boot_id, acquired_at, heartbeat_at, state FROM workspace_leases";

fn fetch_lease(
    conn: &Connection,
    lease_id: &str,
) -> Result<Option<WorkspaceWriteLease>, SqliteError> {
    let sql = format!("{LEASE_SELECT} WHERE lease_id = ?1");
    Ok(conn
        .query_row(&sql, params![lease_id], lease_from_row)
        .optional()?)
}

fn fetch_active_lease(
    conn: &Connection,
    workspace_id: &str,
) -> Result<Option<WorkspaceWriteLease>, SqliteError> {
    let sql = format!("{LEASE_SELECT} WHERE workspace_id = ?1 AND state = 'active'");
    Ok(conn
        .query_row(&sql, params![workspace_id], lease_from_row)
        .optional()?)
}

fn lease_id_exists(conn: &Connection, lease_id: &str) -> Result<bool, SqliteError> {
    let count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM workspace_leases WHERE lease_id = ?1",
        params![lease_id],
        |row| row.get(0),
    )?;
    Ok(count > 0)
}

fn insert_active_lease(
    conn: &Connection,
    request: &LeaseRequest,
    now_ts: i64,
) -> Result<WorkspaceWriteLease, SqliteError> {
    if lease_id_exists(conn, &request.lease_id)? {
        return Err(SqliteError::DuplicateLeaseId {
            lease_id: request.lease_id.clone(),
        });
    }
    conn.execute(
        "INSERT INTO workspace_leases (lease_id, workspace_id, owner_session_id, owner_run_id, \
         owner_process_id, boot_id, acquired_at, heartbeat_at, state) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'active')",
        params![
            request.lease_id,
            request.workspace_id,
            request.owner.session_id,
            request.owner.run_id,
            i64::from(request.owner.process_id),
            request.owner.boot_id,
            now_ts,
            now_ts
        ],
    )?;
    Ok(WorkspaceWriteLease {
        lease_id: request.lease_id.clone(),
        workspace_id: request.workspace_id.clone(),
        owner_session_id: request.owner.session_id.clone(),
        owner_run_id: request.owner.run_id.clone(),
        owner_process_id: request.owner.process_id,
        boot_id: request.owner.boot_id.clone(),
        acquired_at: now_ts,
        heartbeat_at: now_ts,
        state: LeaseState::Active,
    })
}

impl SqliteStore {
    /// Acquire the single active write lease for a workspace inside one immediate transaction.
    ///
    /// # Errors
    ///
    /// Returns [`SqliteError::LeaseConflict`] naming the current owner when another active lease
    /// exists, [`SqliteError::DuplicateLeaseId`] when the lease ID was used before, or a
    /// `SQLite` error.
    pub fn acquire_lease(
        &mut self,
        request: &LeaseRequest,
        now_ts: i64,
    ) -> Result<WorkspaceWriteLease, SqliteError> {
        self.with_immediate_transaction(|tx| {
            if let Some(existing) = fetch_active_lease(tx, &request.workspace_id)? {
                return Err(SqliteError::LeaseConflict {
                    workspace_id: request.workspace_id.clone(),
                    lease_id: existing.lease_id,
                    owner_session_id: existing.owner_session_id,
                    owner_run_id: existing.owner_run_id,
                    owner_process_id: existing.owner_process_id,
                });
            }
            insert_active_lease(tx, request, now_ts)
        })
    }

    /// Update the heartbeat of an active lease. Only the recorded owner may heartbeat.
    ///
    /// # Errors
    ///
    /// Returns [`SqliteError::LeaseNotFound`], [`SqliteError::LeaseNotOwned`],
    /// [`SqliteError::LeaseNotActive`], or a `SQLite` error.
    pub fn heartbeat_lease(
        &mut self,
        lease_id: &str,
        owner: &LeaseOwner,
        now_ts: i64,
    ) -> Result<WorkspaceWriteLease, SqliteError> {
        self.with_immediate_transaction(|tx| {
            let Some(lease) = fetch_lease(tx, lease_id)? else {
                return Err(SqliteError::LeaseNotFound {
                    lease_id: lease_id.to_owned(),
                });
            };
            if !owner.matches(&lease) {
                return Err(SqliteError::LeaseNotOwned {
                    lease_id: lease_id.to_owned(),
                });
            }
            if lease.state != LeaseState::Active {
                return Err(SqliteError::LeaseNotActive {
                    lease_id: lease_id.to_owned(),
                    state: lease.state,
                });
            }
            let changed = tx.execute(
                "UPDATE workspace_leases SET heartbeat_at = ?1 \
                 WHERE lease_id = ?2 AND state = 'active' AND owner_session_id = ?3 \
                 AND owner_process_id = ?4 AND boot_id = ?5 AND owner_run_id IS ?6",
                params![
                    now_ts,
                    lease_id,
                    owner.session_id,
                    i64::from(owner.process_id),
                    owner.boot_id,
                    owner.run_id.as_deref()
                ],
            )?;
            if changed != 1 {
                return Err(SqliteError::LeaseNotOwned {
                    lease_id: lease_id.to_owned(),
                });
            }
            fetch_lease(tx, lease_id)?.ok_or_else(|| SqliteError::LeaseNotFound {
                lease_id: lease_id.to_owned(),
            })
        })
    }

    /// Release an active lease. Only the recorded owner may release; releasing an already
    /// released lease by the same owner is idempotent.
    ///
    /// # Errors
    ///
    /// Returns [`SqliteError::LeaseNotFound`], [`SqliteError::LeaseNotOwned`],
    /// [`SqliteError::LeaseNotActive`], or a `SQLite` error.
    pub fn release_lease(&mut self, lease_id: &str, owner: &LeaseOwner) -> Result<(), SqliteError> {
        self.with_immediate_transaction(|tx| {
            let Some(lease) = fetch_lease(tx, lease_id)? else {
                return Err(SqliteError::LeaseNotFound {
                    lease_id: lease_id.to_owned(),
                });
            };
            if !owner.matches(&lease) {
                return Err(SqliteError::LeaseNotOwned {
                    lease_id: lease_id.to_owned(),
                });
            }
            match lease.state {
                LeaseState::Released => Ok(()),
                LeaseState::Active => {
                    let changed = tx.execute(
                        "UPDATE workspace_leases SET state = 'released' \
                         WHERE lease_id = ?1 AND state = 'active' AND owner_session_id = ?2 \
                         AND owner_process_id = ?3 AND boot_id = ?4 AND owner_run_id IS ?5",
                        params![
                            lease_id,
                            owner.session_id,
                            i64::from(owner.process_id),
                            owner.boot_id,
                            owner.run_id.as_deref()
                        ],
                    )?;
                    if changed == 1 {
                        Ok(())
                    } else {
                        Err(SqliteError::LeaseNotOwned {
                            lease_id: lease_id.to_owned(),
                        })
                    }
                }
                LeaseState::Stale | LeaseState::Reclaimed => Err(SqliteError::LeaseNotActive {
                    lease_id: lease_id.to_owned(),
                    state: lease.state,
                }),
            }
        })
    }

    /// Look up the active lease for a workspace.
    ///
    /// # Errors
    ///
    /// Returns a `SQLite` or row conversion error.
    pub fn active_lease(
        &self,
        workspace_id: &str,
    ) -> Result<Option<WorkspaceWriteLease>, SqliteError> {
        fetch_active_lease(&self.conn, workspace_id)
    }

    /// Look up a lease by ID regardless of state.
    ///
    /// # Errors
    ///
    /// Returns a `SQLite` or row conversion error.
    pub fn lease_by_id(&self, lease_id: &str) -> Result<Option<WorkspaceWriteLease>, SqliteError> {
        fetch_lease(&self.conn, lease_id)
    }

    /// Reclaim a stale active lease and acquire a new active lease for `request` in one immediate
    /// transaction.
    ///
    /// Reclaim is refused unless `evidence` proves the owner is not live and the heartbeat is at
    /// least `evidence.min_stale_secs` old. A live owner is never stolen.
    ///
    /// # Errors
    ///
    /// Returns [`SqliteError::NoActiveLease`], [`SqliteError::LeaseNotStale`],
    /// [`SqliteError::DuplicateLeaseId`], or a `SQLite` error.
    pub fn reclaim_stale_lease(
        &mut self,
        request: &LeaseRequest,
        evidence: &LivenessEvidence,
        now_ts: i64,
    ) -> Result<WorkspaceWriteLease, SqliteError> {
        self.with_immediate_transaction(|tx| {
            let Some(existing) = fetch_active_lease(tx, &request.workspace_id)? else {
                return Err(SqliteError::NoActiveLease {
                    workspace_id: request.workspace_id.clone(),
                });
            };
            if evidence.owner_is_live(&existing) {
                return Err(SqliteError::LeaseNotStale {
                    lease_id: existing.lease_id,
                    reason: "owner process is still live".to_owned(),
                });
            }
            let age = now_ts.saturating_sub(existing.heartbeat_at);
            if age < evidence.min_stale_secs {
                return Err(SqliteError::LeaseNotStale {
                    lease_id: existing.lease_id,
                    reason: format!("heartbeat is fresh ({age}s < {}s)", evidence.min_stale_secs),
                });
            }
            let changed = tx.execute(
                "UPDATE workspace_leases SET state = 'reclaimed' \
                 WHERE lease_id = ?1 AND state = 'active'",
                params![existing.lease_id],
            )?;
            if changed != 1 {
                return Err(SqliteError::NoActiveLease {
                    workspace_id: request.workspace_id.clone(),
                });
            }
            insert_active_lease(tx, request, now_ts)
        })
    }
}
