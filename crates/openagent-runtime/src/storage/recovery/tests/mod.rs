mod crash_recovery;
mod rollback_and_manifest;

use super::{
    RecoveryEngine, RecoveryError, RecoveryFileEntry, RecoveryFileKind, RecoveryManifest,
    RecoveryOutcome, sha256_hex,
};
use crate::db::{RecoveryTransaction, RecoveryTxnState, SqliteError, SqliteStore};
use std::fs;
use std::path::{Path, PathBuf};

pub(super) struct TempRoot {
    root: PathBuf,
    workspace: PathBuf,
    recovery: PathBuf,
}

impl TempRoot {
    fn new(name: &str) -> Result<Self, String> {
        let root =
            std::env::temp_dir().join(format!("openagent-recovery-{}-{name}", std::process::id()));
        let workspace = root.join("workspace");
        let recovery = root.join("recovery");
        fs::create_dir_all(&workspace).map_err(|err| err.to_string())?;
        fs::create_dir_all(&recovery).map_err(|err| err.to_string())?;
        Ok(Self {
            root,
            workspace,
            recovery,
        })
    }
}

impl Drop for TempRoot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

pub(super) fn setup(name: &str) -> Result<(TempRoot, RecoveryEngine), String> {
    let dirs = TempRoot::new(name)?;
    let db = SqliteStore::open_in_memory().map_err(|err| err.to_string())?;
    let engine = RecoveryEngine::new(db, &dirs.workspace, &dirs.recovery);
    Ok((dirs, engine))
}

pub(super) fn write_workspace(
    workspace: &Path,
    relative: &str,
    bytes: &[u8],
) -> Result<(), String> {
    let path = workspace.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|err| err.to_string())?;
    }
    fs::write(&path, bytes).map_err(|err| err.to_string())
}

pub(super) fn read_workspace(workspace: &Path, relative: &str) -> Result<Option<Vec<u8>>, String> {
    match fs::read(workspace.join(relative)) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err.to_string()),
    }
}

pub(super) fn workspace_hash(workspace: &Path, relative: &str) -> Result<Option<String>, String> {
    Ok(read_workspace(workspace, relative)?.map(|bytes| sha256_hex(&bytes)))
}

pub(super) fn txn_state(engine: &RecoveryEngine, txn_id: &str) -> Result<RecoveryTxnState, String> {
    let txn = engine
        .db()
        .recovery_transaction(txn_id)
        .map_err(|err| err.to_string())?
        .ok_or_else(|| format!("missing transaction '{txn_id}'"))?;
    Ok(txn.state)
}

pub(super) fn total_txn_count(engine: &RecoveryEngine) -> Result<usize, String> {
    let incomplete = engine
        .db()
        .list_incomplete_recovery_transactions()
        .map_err(|err| err.to_string())?
        .len();
    let committed = engine
        .db()
        .list_committed_recovery_transactions()
        .map_err(|err| err.to_string())?
        .len();
    let rolled_back = engine
        .db()
        .list_recovery_transactions_in_state(RecoveryTxnState::RolledBack)
        .map_err(|err| err.to_string())?
        .len();
    Ok(incomplete + committed + rolled_back)
}

pub(super) fn txn_dirs_exist(dirs: &TempRoot, txn_id: &str) -> bool {
    dirs.recovery.join("staging").join(txn_id).exists()
        || dirs.recovery.join("backup").join(txn_id).exists()
}
