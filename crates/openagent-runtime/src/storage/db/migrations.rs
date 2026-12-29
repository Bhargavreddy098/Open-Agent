use super::{
    APP_SCHEMA_VERSION, BUSY_TIMEOUT, Connection, Digest, Path, PathBuf, Sha256, SqliteError,
    SystemTime, TransactionBehavior, UNIX_EPOCH, fs, params,
};

// ---------------------------------------------------------------------------
// Migrations
// ---------------------------------------------------------------------------

pub(super) struct Migration {
    pub(super) version: u32,
    pub(super) name: &'static str,
    pub(super) sql: &'static str,
}

pub(super) const SCHEMA_MIGRATIONS_SQL: &str = "
CREATE TABLE IF NOT EXISTS schema_migrations (
    version INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    checksum TEXT NOT NULL,
    applied_at INTEGER NOT NULL
);
";

const MIGRATION_1_SQL: &str = "
CREATE TABLE workspace_leases (
    lease_id TEXT PRIMARY KEY,
    workspace_id TEXT NOT NULL,
    owner_session_id TEXT NOT NULL,
    owner_run_id TEXT,
    owner_process_id INTEGER NOT NULL,
    boot_id TEXT NOT NULL,
    acquired_at INTEGER NOT NULL,
    heartbeat_at INTEGER NOT NULL,
    state TEXT NOT NULL CHECK (state IN ('active', 'released', 'stale', 'reclaimed'))
);
CREATE UNIQUE INDEX workspace_leases_one_active_per_workspace
    ON workspace_leases(workspace_id) WHERE state = 'active';
CREATE INDEX workspace_leases_workspace_idx ON workspace_leases(workspace_id);

CREATE TABLE attempt_records (
    attempt_id TEXT PRIMARY KEY,
    run_id TEXT NOT NULL,
    tool_call_id TEXT,
    target TEXT NOT NULL,
    class TEXT NOT NULL CHECK (class IN ('safe', 'idempotent', 'non_idempotent', 'unknown')),
    state TEXT NOT NULL CHECK (state IN ('prepared', 'dispatched', 'confirmed', 'outcome_unknown', 'failed')),
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE INDEX attempt_records_run_idx ON attempt_records(run_id);
";

const MIGRATION_2_SQL: &str = "
CREATE TABLE billed_usage (
    request_id TEXT PRIMARY KEY,
    run_id TEXT NOT NULL,
    session_id TEXT NOT NULL,
    provider TEXT NOT NULL,
    model TEXT NOT NULL,
    prompt_tokens INTEGER NOT NULL CHECK (prompt_tokens >= 0),
    completion_tokens INTEGER NOT NULL CHECK (completion_tokens >= 0),
    total_tokens INTEGER NOT NULL CHECK (total_tokens >= 0),
    cost_usd_micros INTEGER NOT NULL CHECK (cost_usd_micros >= 0),
    source TEXT NOT NULL CHECK (source IN ('provider', 'estimated', 'manual')),
    occurred_at INTEGER NOT NULL,
    raw_usage_json TEXT NOT NULL
);
CREATE INDEX billed_usage_session_idx ON billed_usage(session_id);
CREATE TRIGGER billed_usage_reject_update
BEFORE UPDATE ON billed_usage
BEGIN
    SELECT RAISE(ABORT, 'billed_usage is append-only: UPDATE rejected');
END;
CREATE TRIGGER billed_usage_reject_delete
BEFORE DELETE ON billed_usage
BEGIN
    SELECT RAISE(ABORT, 'billed_usage is append-only: DELETE rejected');
END;
";

const MIGRATION_3_SQL: &str = "
CREATE TABLE recovery_transactions (
    txn_id TEXT PRIMARY KEY,
    kind TEXT NOT NULL,
    state TEXT NOT NULL CHECK (state IN (
        'prepared', 'files_staged', 'files_applied', 'committed', 'rolled_back', 'needs_manual'
    )),
    manifest_json TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE INDEX recovery_transactions_state_idx ON recovery_transactions(state);
";

const MIGRATION_4_SQL: &str = "
CREATE TABLE attempt_records_new (
    attempt_id      TEXT PRIMARY KEY,
    run_id          TEXT NOT NULL,
    agent_scope     TEXT NOT NULL DEFAULT 'main',
    logical_turn_id INTEGER,
    tool_call_id    TEXT,
    attempt_seq     INTEGER NOT NULL DEFAULT 1 CHECK (attempt_seq >= 1),
    is_latest       INTEGER NOT NULL DEFAULT 1 CHECK (is_latest IN (0, 1)),
    claim_owner     TEXT,
    claimed_at      INTEGER,
    target          TEXT NOT NULL,
    class           TEXT NOT NULL CHECK (class IN ('safe', 'idempotent', 'non_idempotent', 'unknown')),
    state           TEXT NOT NULL CHECK (state IN (
                        'prepared', 'failed_pre_dispatch', 'dispatched',
                        'confirmed', 'outcome_unknown', 'failed'
                    )),
    dispatch_count  INTEGER NOT NULL DEFAULT 0 CHECK (dispatch_count >= 0),
    idempotency_key TEXT,
    outcome_status  TEXT,
    created_at      INTEGER NOT NULL,
    updated_at      INTEGER NOT NULL,
    CHECK (state != 'failed_pre_dispatch' OR dispatch_count = 0),
    CHECK (state NOT IN ('dispatched', 'confirmed', 'outcome_unknown', 'failed') OR dispatch_count >= 1)
);

INSERT INTO attempt_records_new (
    attempt_id, run_id, agent_scope, logical_turn_id, tool_call_id,
    attempt_seq, is_latest, claim_owner, claimed_at,
    target, class, state, dispatch_count, idempotency_key, outcome_status,
    created_at, updated_at
)
SELECT
    attempt_id, run_id, 'main', NULL, tool_call_id,
    1, 1, NULL, NULL,
    target, class, state,
    CASE WHEN state IN ('dispatched', 'confirmed', 'outcome_unknown', 'failed') THEN 1 ELSE 0 END,
    NULL, NULL,
    created_at, updated_at
FROM attempt_records;

DROP TABLE attempt_records;
ALTER TABLE attempt_records_new RENAME TO attempt_records;

CREATE INDEX attempt_records_run_idx ON attempt_records(run_id);

CREATE UNIQUE INDEX attempt_records_exec_key_active_uniq
    ON attempt_records(run_id, agent_scope, logical_turn_id, tool_call_id)
    WHERE logical_turn_id IS NOT NULL AND tool_call_id IS NOT NULL AND is_latest = 1;

CREATE INDEX attempt_records_run_turn_idx
    ON attempt_records(run_id, agent_scope, logical_turn_id);
";

pub(super) const MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        name: "leases_and_attempts",
        sql: MIGRATION_1_SQL,
    },
    Migration {
        version: 2,
        name: "billed_usage_append_only",
        sql: MIGRATION_2_SQL,
    },
    Migration {
        version: 3,
        name: "recovery_transactions",
        sql: MIGRATION_3_SQL,
    },
    Migration {
        version: 4,
        name: "attempt_ledger_v4",
        sql: MIGRATION_4_SQL,
    },
];

pub(super) struct AppliedMigration {
    version: u32,
    name: String,
    checksum: String,
}

pub(super) fn migration_checksum(migration: &Migration) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut hasher = Sha256::new();
    hasher.update(format!("{}:{}:{}", migration.version, migration.name, migration.sql).as_bytes());
    let digest = hasher.finalize();
    digest
        .iter()
        .fold(String::with_capacity(digest.len() * 2), |mut acc, &byte| {
            acc.push(char::from(HEX[usize::from(byte >> 4)]));
            acc.push(char::from(HEX[usize::from(byte & 0x0f)]));
            acc
        })
}

fn now_unix_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| {
            i64::try_from(duration.as_secs()).unwrap_or(i64::MAX)
        })
}

pub(super) fn load_or_bootstrap_migrations(
    conn: &Connection,
) -> Result<Vec<AppliedMigration>, SqliteError> {
    let exists: i64 = conn.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'schema_migrations'",
        [],
        |row| row.get(0),
    )?;
    if exists == 0 {
        conn.execute_batch(SCHEMA_MIGRATIONS_SQL)?;
        return Ok(Vec::new());
    }
    load_migrations(conn)
}

fn load_migrations(conn: &Connection) -> Result<Vec<AppliedMigration>, SqliteError> {
    let mut statement =
        conn.prepare("SELECT version, name, checksum FROM schema_migrations ORDER BY version ASC")?;
    let rows = statement.query_map([], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
        ))
    })?;
    let mut applied = Vec::new();
    for row in rows {
        let (version, name, checksum) = row?;
        let version = u32::try_from(version).map_err(|_| SqliteError::MigrationHistoryCorrupt {
            reason: format!("invalid migration version {version}"),
        })?;
        applied.push(AppliedMigration {
            version,
            name,
            checksum,
        });
    }
    Ok(applied)
}

pub(super) fn verify_migration_history(applied: &[AppliedMigration]) -> Result<u32, SqliteError> {
    let mut current = 0_u32;
    for (index, row) in applied.iter().enumerate() {
        if row.version > APP_SCHEMA_VERSION {
            return Err(SqliteError::SchemaTooNew {
                found: row.version,
                supported: APP_SCHEMA_VERSION,
            });
        }
        let expected_version =
            u32::try_from(index + 1).map_err(|_| SqliteError::MigrationHistoryCorrupt {
                reason: format!("unexpected migration index {index}"),
            })?;
        if row.version != expected_version {
            return Err(SqliteError::MigrationHistoryCorrupt {
                reason: format!(
                    "expected migration version {expected_version}, found {}",
                    row.version
                ),
            });
        }
        let migration =
            MIGRATIONS
                .get(index)
                .ok_or_else(|| SqliteError::MigrationHistoryCorrupt {
                    reason: format!("compiled migration {} missing", row.version),
                })?;
        let expected_checksum = migration_checksum(migration);
        if row.checksum != expected_checksum || row.name != migration.name {
            return Err(SqliteError::MigrationChecksumMismatch {
                version: row.version,
                expected: expected_checksum,
                actual: row.checksum.clone(),
            });
        }
        current = row.version;
    }
    Ok(current)
}

fn preflight_migration_v4(conn: &Connection) -> Result<(), SqliteError> {
    if !table_exists(conn, "attempt_records")? {
        return Ok(());
    }
    let fk_count: usize = {
        let mut stmt = conn.prepare("PRAGMA foreign_key_list('attempt_records')")?;
        stmt.query_map([], |_row| Ok(()))?.count()
    };
    if fk_count > 0 {
        return Err(SqliteError::MigrationHistoryCorrupt {
            reason: format!(
                "migration v4 preflight failed: attempt_records has {fk_count} unexpected foreign key(s)"
            ),
        });
    }
    let triggers: Vec<String> = {
        let mut stmt = conn.prepare(
            "SELECT name FROM sqlite_master WHERE type = 'trigger' AND tbl_name = 'attempt_records'",
        )?;
        stmt.query_map([], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?
    };
    if !triggers.is_empty() {
        return Err(SqliteError::MigrationHistoryCorrupt {
            reason: format!(
                "migration v4 preflight failed: attempt_records has unexpected trigger(s): {}",
                triggers.join(", ")
            ),
        });
    }
    Ok(())
}

pub(super) fn apply_pending_migrations(
    conn: &mut Connection,
    current: u32,
) -> Result<(), SqliteError> {
    let applied_at = now_unix_secs();
    for migration in MIGRATIONS.iter().filter(|item| item.version > current) {
        if migration.version == 4 {
            preflight_migration_v4(conn)?;
        }
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute_batch(migration.sql)?;
        tx.execute(
            "INSERT INTO schema_migrations (version, name, checksum, applied_at) \
             VALUES (?1, ?2, ?3, ?4)",
            params![
                i64::from(migration.version),
                migration.name,
                migration_checksum(migration),
                applied_at
            ],
        )?;
        tx.commit()?;
    }
    Ok(())
}

pub(super) fn integrity_check_conn(conn: &Connection) -> Result<(), SqliteError> {
    let mut statement = conn.prepare("PRAGMA integrity_check")?;
    let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
    let mut results = Vec::new();
    for row in rows {
        results.push(row?);
    }
    if results.len() == 1 && results.first().is_some_and(|value| value.as_str() == "ok") {
        Ok(())
    } else {
        Err(SqliteError::IntegrityCheckFailed {
            details: results.join("; "),
        })
    }
}

pub(super) fn configure_connection(
    conn: &Connection,
    file_backed: bool,
) -> Result<(), SqliteError> {
    conn.busy_timeout(BUSY_TIMEOUT)?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    conn.pragma_update(None, "secure_delete", "ON")?;
    if file_backed {
        let _mode: String = conn.query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))?;
        conn.pragma_update(None, "synchronous", "FULL")?;
    }
    Ok(())
}

pub(super) fn create_parent_dir(path: &Path) -> Result<(), SqliteError> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    Ok(())
}

fn unique_backup_path(path: &Path, from_version: u32) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_millis());
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("openagent.db");
    let mut attempt = 0_u32;
    loop {
        let suffix = if attempt == 0 {
            String::new()
        } else {
            format!("-{attempt}")
        };
        let candidate =
            path.with_file_name(format!("{file_name}.bak-v{from_version}-{stamp}{suffix}"));
        if !candidate.exists() {
            return candidate;
        }
        attempt = attempt.saturating_add(1);
    }
}

fn remove_wal_sidecars(path: &Path) -> Result<(), std::io::Error> {
    for suffix in ["-wal", "-shm"] {
        let mut sidecar = path.as_os_str().to_os_string();
        sidecar.push(suffix);
        match fs::remove_file(PathBuf::from(sidecar)) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(err),
        }
    }
    Ok(())
}

fn create_staged_temp_path(
    target: &Path,
    tag: &str,
) -> Result<(PathBuf, fs::File), std::io::Error> {
    static TMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let parent = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let file_name = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("openagent.db");
    let pid = std::process::id();
    loop {
        let seq = TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let candidate = parent.join(format!("{file_name}.{tag}.{pid}.{seq}.tmp"));
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => return Ok((candidate, file)),
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(err) => return Err(err),
        }
    }
}

fn stage_synced_copy(src: &Path, dst: &Path, tag: &str) -> Result<PathBuf, std::io::Error> {
    let mut reader = fs::File::open(src)?;
    let (tmp_path, mut writer) = create_staged_temp_path(dst, tag)?;
    let copy_result = std::io::copy(&mut reader, &mut writer).and_then(|_| writer.sync_all());
    drop(writer);
    drop(reader);
    if let Err(err) = copy_result {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    Ok(tmp_path)
}

pub(super) fn backup_before_migration(
    conn: &Connection,
    path: &Path,
    from_version: u32,
) -> Result<PathBuf, SqliteError> {
    let checkpoint: (i64, i64, i64) =
        conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
            ))
        })?;
    if checkpoint.0 != 0 {
        return Err(SqliteError::BackupFailed {
            details: format!(
                "WAL checkpoint busy ({}) before migration from v{from_version}",
                checkpoint.0
            ),
        });
    }
    let backup_path = unique_backup_path(path, from_version);
    let tmp_path =
        stage_synced_copy(path, &backup_path, "bak").map_err(|err| SqliteError::BackupFailed {
            details: format!("stage backup for {} failed: {err}", backup_path.display()),
        })?;
    if let Err(err) = crate::store::retry_windows_rename(
        || fs::rename(&tmp_path, &backup_path),
        std::thread::sleep,
    ) {
        let _ = fs::remove_file(&tmp_path);
        return Err(SqliteError::BackupFailed {
            details: format!("rename backup to {} failed: {err}", backup_path.display()),
        });
    }
    let verify = Connection::open(&backup_path)
        .map_err(SqliteError::from)
        .and_then(|backup_conn| integrity_check_conn(&backup_conn));
    let _ = remove_wal_sidecars(&backup_path);
    if let Err(err) = verify {
        let _ = fs::remove_file(&backup_path);
        return Err(SqliteError::BackupFailed {
            details: format!("backup integrity check failed: {err}"),
        });
    }
    Ok(backup_path)
}

fn sidecar_path(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

fn stash_wal_sidecars(path: &Path) -> Result<Vec<(PathBuf, PathBuf)>, std::io::Error> {
    let mut stashed = Vec::new();
    for suffix in ["-wal", "-shm"] {
        let orig = sidecar_path(path, suffix);
        if !orig.exists() {
            continue;
        }
        let stash = sidecar_path(path, &format!("{suffix}.restore-stash"));
        if let Err(err) =
            crate::store::retry_windows_rename(|| fs::rename(&orig, &stash), std::thread::sleep)
        {
            if err.kind() == std::io::ErrorKind::NotFound {
                continue;
            }
            for (prev_orig, prev_stash) in stashed.into_iter().rev() {
                let _ = crate::store::retry_windows_rename(
                    || fs::rename(&prev_stash, &prev_orig),
                    std::thread::sleep,
                );
            }
            return Err(err);
        }
        stashed.push((orig, stash));
    }
    Ok(stashed)
}

pub(super) fn restore_backup(path: &Path, backup: &Path) -> Result<(), std::io::Error> {
    let tmp_path = stage_synced_copy(backup, path, "restore")?;
    let verify_staged = Connection::open(&tmp_path)
        .map_err(SqliteError::from)
        .and_then(|staged_conn| integrity_check_conn(&staged_conn));
    let _ = remove_wal_sidecars(&tmp_path);
    if let Err(err) = verify_staged {
        let _ = fs::remove_file(&tmp_path);
        return Err(std::io::Error::other(format!(
            "staged backup integrity check failed: {err}"
        )));
    }
    // Move WAL/SHM sidecars aside (do not delete) until `rename` succeeds so a
    // failed Windows sharing-violation rename never loses uncheckpointed frames.
    let stashed = match stash_wal_sidecars(path) {
        Ok(list) => list,
        Err(err) => {
            let _ = fs::remove_file(&tmp_path);
            return Err(err);
        }
    };
    if let Err(err) =
        crate::store::retry_windows_rename(|| fs::rename(&tmp_path, path), std::thread::sleep)
    {
        for (orig, stash) in stashed.into_iter().rev() {
            let _ = crate::store::retry_windows_rename(
                || fs::rename(&stash, &orig),
                std::thread::sleep,
            );
        }
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    for (_orig, stash) in stashed {
        let _ = fs::remove_file(&stash);
    }
    let restored_conn = Connection::open(path).map_err(std::io::Error::other)?;
    integrity_check_conn(&restored_conn)
        .map_err(|err| std::io::Error::other(format!("restored DB integrity check failed: {err}")))
}

fn table_exists(conn: &Connection, table: &str) -> Result<bool, SqliteError> {
    let count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
        params![table],
        |row| row.get(0),
    )?;
    Ok(count > 0)
}

fn schema_version_ro(conn: &Connection) -> Result<u32, SqliteError> {
    if !table_exists(conn, "schema_migrations")? {
        return Ok(0);
    }
    let version: i64 = conn.query_row(
        "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
        [],
        |row| row.get(0),
    )?;
    u32::try_from(version).map_err(|_| SqliteError::MigrationHistoryCorrupt {
        reason: format!("invalid schema version {version}"),
    })
}

fn table_evidence_stats(
    conn: &Connection,
    table: &str,
    ts_column: &str,
) -> Result<(i64, i64), SqliteError> {
    if !table_exists(conn, table)? {
        return Ok((0, 0));
    }
    let sql = format!("SELECT COUNT(*), COALESCE(MAX({ts_column}), 0) FROM {table}");
    Ok(conn.query_row(&sql, [], |row| Ok((row.get(0)?, row.get(1)?)))?)
}

fn evidence_digest(conn: &Connection, schema_version: u32) -> Result<[u8; 32], SqliteError> {
    let mut hasher = Sha256::new();
    let attempt_sql = if schema_version >= 4 {
        "SELECT attempt_id, state, dispatch_count, updated_at FROM attempt_records ORDER BY attempt_id"
    } else {
        "SELECT attempt_id, state, 0, updated_at FROM attempt_records ORDER BY attempt_id"
    };
    for (table, sql) in [
        ("attempt_records", attempt_sql),
        (
            "billed_usage",
            "SELECT request_id, total_tokens, cost_usd_micros, occurred_at FROM billed_usage ORDER BY request_id",
        ),
        (
            "recovery_transactions",
            "SELECT txn_id, state, LENGTH(manifest_json), updated_at FROM recovery_transactions ORDER BY txn_id",
        ),
        (
            "workspace_leases",
            "SELECT lease_id, state, owner_process_id, heartbeat_at FROM workspace_leases ORDER BY lease_id",
        ),
    ] {
        if !table_exists(conn, table)? {
            hasher.update(b"<missing>");
            continue;
        }
        let mut stmt = conn.prepare(sql)?;
        let rows = stmt.query_map([], |row| {
            let c0: String = row.get(0)?;
            let c1 = match row.get_ref(1)? {
                rusqlite::types::ValueRef::Text(bytes) => {
                    String::from_utf8_lossy(bytes).into_owned()
                }
                rusqlite::types::ValueRef::Integer(n) => n.to_string(),
                _ => String::new(),
            };
            let c2: i64 = row.get(2)?;
            let c3: i64 = row.get(3)?;
            Ok(format!("{c0}|{c1}|{c2}|{c3}\n"))
        })?;
        for row in rows {
            hasher.update(row?.as_bytes());
        }
    }
    Ok(hasher.finalize().into())
}

/// Guarded operational rollback helper (`Audit B`).
///
/// Refuses to restore a pre-migration backup over a database that already has a higher schema
/// version, newer durable execution evidence, or in-place mutations (`attempt_records`,
/// `billed_usage`, or `recovery_transactions`).
///
/// # Errors
///
/// Returns [`SqliteError::BackupFailed`] when operational rollback is refused or fails.
pub fn restore_operational_backup(path: &Path, backup: &Path) -> Result<(), SqliteError> {
    if path.exists() {
        let current =
            Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let backup_conn =
            Connection::open_with_flags(backup, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let current_ver = schema_version_ro(&current)?;
        let backup_ver = schema_version_ro(&backup_conn)?;
        if backup_ver < current_ver {
            return Err(SqliteError::BackupFailed {
                details: format!(
                    "refusing operational rollback from schema v{current_ver} to older backup \
                     v{backup_ver}; pre-migration backups apply only to failed migrations"
                ),
            });
        }
        for (table, ts_col) in [
            ("attempt_records", "updated_at"),
            ("billed_usage", "occurred_at"),
            ("recovery_transactions", "updated_at"),
            ("workspace_leases", "heartbeat_at"),
        ] {
            let (cur_count, cur_max_ts) = table_evidence_stats(&current, table, ts_col)?;
            let (bak_count, bak_max_ts) = table_evidence_stats(&backup_conn, table, ts_col)?;
            if cur_count > bak_count || cur_max_ts > bak_max_ts {
                return Err(SqliteError::BackupFailed {
                    details: format!(
                        "refusing operational rollback over newer durable evidence in {table} \
                         (current count={cur_count}/ts={cur_max_ts}, backup \
                         count={bak_count}/ts={bak_max_ts})"
                    ),
                });
            }
        }
        let cur_digest = evidence_digest(&current, current_ver)?;
        let bak_digest = evidence_digest(&backup_conn, backup_ver)?;
        if cur_digest != bak_digest {
            return Err(SqliteError::BackupFailed {
                details: "refusing operational rollback: current database contains in-place \
                          mutations differing from backup"
                    .to_owned(),
            });
        }
        // Drop both read-only handles BEFORE `restore_backup` renames over `path` on Windows.
        drop(current);
        drop(backup_conn);
    }
    restore_backup(path, backup).map_err(SqliteError::Io)
}
