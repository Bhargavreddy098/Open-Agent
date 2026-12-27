//! Exclusive workspace write lease RAII guard and acquisition helper.

use super::config::FreehandTurnConfig;
use crate::db::{LeaseOwner, LeaseRequest, SqliteError, SqliteStore};
use crate::store::{new_id, now_ms};
use openagent_protocol::SessionId;
use openagent_protocol::policy::WorkspaceRoot;
use std::path::Path;
use std::sync::{Arc, Mutex};

/// Converts [`now_ms`] to Unix seconds for `db.rs` lease and attempt timestamps.
pub(super) fn now_unix_secs_i64() -> i64 {
    i64::try_from(now_ms() / 1000).unwrap_or(i64::MAX)
}

/// Normalizes a workspace path into the canonical lease key used across runs.
///
/// Uses [`WorkspaceRoot::new`] when valid and lowercases on Windows so casing
/// variants of the same directory contend on the same write lease.
pub(super) fn normalize_lease_workspace_id(workspace_root: &Path) -> String {
    let raw = WorkspaceRoot::new(workspace_root).map_or_else(
        |_| workspace_root.to_string_lossy().into_owned(),
        |root| root.as_str().to_owned(),
    );
    if cfg!(windows) {
        raw.to_lowercase()
    } else {
        raw
    }
}

/// RAII guard for one run's exclusive workspace write lease.
///
/// Acquired lazily on the first mutating action (mutating `bash`, write-mode
/// `spawn_subagent`, or MCP call) when `config.sqlite_store` is configured.
/// Subagents inherit the parent's guard rather than calling `acquire_lease`
/// again. Dropping the guard releases the lease; errors during unwind are
/// ignored.
pub(super) struct RunLeaseGuard {
    store: Arc<Mutex<SqliteStore>>,
    lease_id: String,
    owner: LeaseOwner,
}

impl RunLeaseGuard {
    pub(super) fn acquire(
        store: &Arc<Mutex<SqliteStore>>,
        workspace_root: &Path,
        session_id: &SessionId,
        run_id: &str,
        boot_id: Option<&str>,
    ) -> Result<Self, String> {
        let lease_id = new_id("lease");
        let owner = LeaseOwner {
            session_id: session_id.as_str().to_owned(),
            run_id: Some(run_id.to_owned()),
            process_id: std::process::id(),
            boot_id: boot_id.unwrap_or("default-boot").to_owned(),
        };
        let request = LeaseRequest {
            lease_id: lease_id.clone(),
            workspace_id: normalize_lease_workspace_id(workspace_root),
            owner: owner.clone(),
        };
        let now_ts = now_unix_secs_i64();
        let acquire_result = store
            .lock()
            .map_err(|_| "Failed to lock SQLite store for workspace write lease.".to_owned())?
            .acquire_lease(&request, now_ts);
        match acquire_result {
            Ok(_) => Ok(Self {
                store: Arc::clone(store),
                lease_id,
                owner,
            }),
            Err(SqliteError::LeaseConflict {
                workspace_id,
                lease_id,
                owner_session_id,
                owner_run_id,
                ..
            }) => {
                let run_label = owner_run_id.as_deref().unwrap_or("none");
                Err(format!(
                    "Workspace `{workspace_id}` write lease `{lease_id}` is already held by session `{owner_session_id}` (run `{run_label}`). Cancel the owning run or run in read-only mode."
                ))
            }
            Err(err) => Err(format!("Failed to acquire workspace write lease: {err}")),
        }
    }

    pub(super) fn heartbeat(&self) {
        if let Ok(mut guard) = self.store.lock() {
            let _ = guard.heartbeat_lease(&self.lease_id, &self.owner, now_unix_secs_i64());
        }
    }
}

impl Drop for RunLeaseGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.store.lock() {
            let _ = guard.release_lease(&self.lease_id, &self.owner);
        }
    }
}

pub(super) fn ensure_run_lease(
    lease_guard: &mut Option<RunLeaseGuard>,
    config: &FreehandTurnConfig,
    run_id: &str,
) -> Result<(), String> {
    let Some(store) = config.sqlite_store.as_ref() else {
        return Ok(());
    };
    if let Some(guard) = lease_guard.as_ref() {
        guard.heartbeat();
        return Ok(());
    }
    let acquired = RunLeaseGuard::acquire(
        store,
        &config.workspace_root,
        &config.session_id,
        run_id,
        config.boot_id.as_deref(),
    )?;
    *lease_guard = Some(acquired);
    Ok(())
}
