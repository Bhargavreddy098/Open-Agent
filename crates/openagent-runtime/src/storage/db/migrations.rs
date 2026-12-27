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

pub(super) fn apply_pending_migrations(
    conn: &mut Connection,
    current: u32,
) -> Result<(), SqliteError> {
    let applied_at = now_unix_secs();
    for migration in MIGRATIONS.iter().filter(|item| item.version > current) {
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

pub(super) fn backup_before_migration(
    conn: &Connection,
    path: &Path,
    from_version: u32,
) -> Result<PathBuf, SqliteError> {
    let _checkpoint: (i64, i64, i64) =
        conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
            ))
        })?;
    let backup_path = unique_backup_path(path, from_version);
    fs::copy(path, &backup_path).map_err(|err| SqliteError::BackupFailed {
        details: format!("copy to {} failed: {err}", backup_path.display()),
    })?;
    let verify = Connection::open(&backup_path)
        .map_err(SqliteError::from)
        .and_then(|conn| integrity_check_conn(&conn));
    if let Err(err) = verify {
        let _ = fs::remove_file(&backup_path);
        return Err(SqliteError::BackupFailed {
            details: format!("backup integrity check failed: {err}"),
        });
    }
    Ok(backup_path)
}

pub(super) fn restore_backup(path: &Path, backup: &Path) -> Result<(), std::io::Error> {
    for suffix in ["-wal", "-shm"] {
        let mut sidecar = path.as_os_str().to_os_string();
        sidecar.push(suffix);
        match fs::remove_file(PathBuf::from(sidecar)) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(err),
        }
    }
    fs::copy(backup, path)?;
    Ok(())
}
