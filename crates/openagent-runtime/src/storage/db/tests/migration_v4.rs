use super::*;
use crate::db::migrations::{integrity_check_conn, restore_backup};

fn create_v3_database(path: &Path) -> Result<Vec<(i64, String, String)>, SqliteError> {
    let conn = Connection::open(path)?;
    conn.execute_batch(SCHEMA_MIGRATIONS_SQL)?;
    let mut recorded = Vec::new();
    for migration in MIGRATIONS.iter().take(3) {
        conn.execute_batch(migration.sql)?;
        let checksum = migration_checksum(migration);
        conn.execute(
            "INSERT INTO schema_migrations (version, name, checksum, applied_at) \
             VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![
                i64::from(migration.version),
                migration.name,
                checksum,
                1_000_i64
            ],
        )?;
        recorded.push((
            i64::from(migration.version),
            migration.name.to_owned(),
            checksum,
        ));
    }
    Ok(recorded)
}

fn read_migration_records(conn: &Connection) -> Result<Vec<(i64, String, String)>, SqliteError> {
    let mut stmt =
        conn.prepare("SELECT version, name, checksum FROM schema_migrations ORDER BY version ASC")?;
    let rows = stmt
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

#[test]
fn migration_v4_preflight_confirms_zero_unexpected_fks_or_triggers() -> Result<(), SqliteError> {
    let dir = TempDbDir::new("v4-preflight")?;
    let path = dir.file_path();
    let _recorded = create_v3_database(&path)?;
    let conn = Connection::open(&path)?;

    let fk_count = {
        let mut stmt = conn.prepare("PRAGMA foreign_key_list('attempt_records')")?;
        stmt.query_map([], |_row| Ok(()))?.count()
    };
    assert_eq!(
        fk_count, 0,
        "attempt_records must have 0 foreign keys in v3"
    );

    let mut explicit_indexes = Vec::new();
    let mut pk_indexes = Vec::new();
    {
        let mut stmt = conn.prepare("PRAGMA index_list('attempt_records')")?;
        for row in stmt.query_map([], |row| {
            Ok((row.get::<_, String>(1)?, row.get::<_, String>(3)?))
        })? {
            let (name, origin) = row?;
            if origin == "pk" {
                pk_indexes.push(name);
            } else {
                explicit_indexes.push(name);
            }
        }
    }
    assert_eq!(
        explicit_indexes,
        vec!["attempt_records_run_idx".to_owned()],
        "unexpected explicit indexes on attempt_records before v4 rebuild"
    );
    assert_eq!(
        pk_indexes.len(),
        1,
        "expected only the single primary-key autoindex, got {pk_indexes:?}"
    );

    let triggers: Vec<String> = {
        let mut stmt = conn.prepare(
            "SELECT name FROM sqlite_master WHERE type = 'trigger' AND tbl_name = 'attempt_records'",
        )?;
        stmt.query_map([], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?
    };
    assert!(
        triggers.is_empty(),
        "unexpected triggers on attempt_records before v4 rebuild: {triggers:?}"
    );
    Ok(())
}

#[test]
fn migration_v3_to_v4_rebuilds_preserves_rows_checksums_and_enforces_checks()
-> Result<(), SqliteError> {
    let dir = TempDbDir::new("v3-to-v4")?;
    let path = dir.file_path();
    let v3_records = create_v3_database(&path)?;
    {
        let conn = Connection::open(&path)?;
        for (id, tc, state) in [
            ("att-prep", Some("tc-1"), "prepared"),
            ("att-disp", Some("tc-2"), "dispatched"),
            ("att-conf", Some("tc-3"), "confirmed"),
            ("att-unk", Some("tc-4"), "outcome_unknown"),
            ("att-fail", Some("tc-5"), "failed"),
            ("att-fail-2", Some("tc-5"), "failed"),
        ] {
            conn.execute(
                "INSERT INTO attempt_records \
                 (attempt_id, run_id, tool_call_id, target, class, state, created_at, updated_at) \
                 VALUES (?1, 'run-legacy', ?2, 'bash', 'safe', ?3, 100, 101)",
                rusqlite::params![id, tc, state],
            )?;
        }
    }

    let db = Db::open(&path)?;
    assert_eq!(db.schema_version()?, 4);
    assert_eq!(APP_SCHEMA_VERSION, 4);
    let backup = db
        .last_migration_backup()
        .ok_or_else(|| test_failure("expected pre-migration backup for v3 -> v4"))?;
    assert!(backup.exists(), "backup file must exist on disk");
    db.integrity_check()?;

    let after_records = read_migration_records(&db.conn)?;
    assert_eq!(after_records.len(), 4);
    assert_eq!(&after_records[..3], v3_records.as_slice());

    let legacy_failed = db
        .attempt_by_id("att-fail")?
        .ok_or_else(|| test_failure("missing legacy failed row"))?;
    assert_eq!(legacy_failed.state, AttemptState::Failed);
    assert_eq!(legacy_failed.dispatch_count, 1);
    assert_eq!(legacy_failed.agent_scope, "main");
    assert_eq!(legacy_failed.logical_turn_id, None);
    assert!(legacy_failed.is_latest);
    assert_eq!(legacy_failed.attempt_seq, 1);

    let legacy_prepared = db
        .attempt_by_id("att-prep")?
        .ok_or_else(|| test_failure("missing legacy prepared row"))?;
    assert_eq!(legacy_prepared.dispatch_count, 0);

    for id in ["att-disp", "att-conf", "att-unk", "att-fail-2"] {
        let row = db
            .attempt_by_id(id)?
            .ok_or_else(|| test_failure(&format!("missing legacy row {id}")))?;
        assert_eq!(
            row.dispatch_count, 1,
            "expected dispatch_count = 1 for {id}"
        );
    }

    let mut indexes = Vec::new();
    {
        let mut stmt = db.conn.prepare("PRAGMA index_list('attempt_records')")?;
        for row in stmt.query_map([], |row| row.get::<_, String>(1))? {
            indexes.push(row?);
        }
    }
    for required in [
        "attempt_records_run_idx",
        "attempt_records_exec_key_active_uniq",
        "attempt_records_run_turn_idx",
    ] {
        assert!(
            indexes.iter().any(|name| name == required),
            "missing required index {required}; found {indexes:?}"
        );
    }

    let bad_class = db.conn.execute(
        "INSERT INTO attempt_records \
         (attempt_id, run_id, target, class, state, dispatch_count, created_at, updated_at) \
         VALUES ('bad-class', 'r1', 'bash', 'bogus', 'prepared', 0, 1, 1)",
        [],
    );
    assert!(
        bad_class.is_err(),
        "invalid class must be rejected by CHECK"
    );

    let bad_pre = db.conn.execute(
        "INSERT INTO attempt_records \
         (attempt_id, run_id, target, class, state, dispatch_count, created_at, updated_at) \
         VALUES ('bad-pre', 'r1', 'bash', 'safe', 'failed_pre_dispatch', 1, 1, 1)",
        [],
    );
    assert!(
        bad_pre.is_err(),
        "failed_pre_dispatch with dispatch_count = 1 must be rejected"
    );

    let bad_disp = db.conn.execute(
        "INSERT INTO attempt_records \
         (attempt_id, run_id, target, class, state, dispatch_count, created_at, updated_at) \
         VALUES ('bad-disp', 'r1', 'bash', 'safe', 'dispatched', 0, 1, 1)",
        [],
    );
    assert!(
        bad_disp.is_err(),
        "dispatched with dispatch_count = 0 must be rejected"
    );

    let bad_fail = db.conn.execute(
        "INSERT INTO attempt_records \
         (attempt_id, run_id, target, class, state, dispatch_count, created_at, updated_at) \
         VALUES ('bad-fail', 'r1', 'bash', 'safe', 'failed', 0, 1, 1)",
        [],
    );
    assert!(
        bad_fail.is_err(),
        "failed with dispatch_count = 0 must be rejected"
    );

    for bad_sql in [
        "INSERT INTO attempt_records (attempt_id, run_id, target, class, state, dispatch_count, created_at, updated_at) VALUES ('bad-neg', 'r1', 'bash', 'safe', 'prepared', -1, 1, 1)",
        "INSERT INTO attempt_records (attempt_id, run_id, target, class, state, dispatch_count, created_at, updated_at) VALUES ('bad-conf', 'r1', 'bash', 'safe', 'confirmed', 0, 1, 1)",
        "INSERT INTO attempt_records (attempt_id, run_id, target, class, state, dispatch_count, created_at, updated_at) VALUES ('bad-unk', 'r1', 'bash', 'safe', 'outcome_unknown', 0, 1, 1)",
        "INSERT INTO attempt_records (attempt_id, run_id, target, class, state, dispatch_count, attempt_seq, created_at, updated_at) VALUES ('bad-seq', 'r1', 'bash', 'safe', 'prepared', 0, 0, 1, 1)",
        "INSERT INTO attempt_records (attempt_id, run_id, target, class, state, dispatch_count, is_latest, created_at, updated_at) VALUES ('bad-lat', 'r1', 'bash', 'safe', 'prepared', 0, 2, 1, 1)",
        "INSERT INTO attempt_records (attempt_id, run_id, target, class, state, dispatch_count, created_at, updated_at) VALUES ('bad-st', 'r1', 'bash', 'safe', 'bogus', 0, 1, 1)",
    ] {
        assert!(
            db.conn.execute(bad_sql, []).is_err(),
            "CHECK constraint must reject: {bad_sql}"
        );
    }

    // Distinct agent_scope and NULL logical_turn_id/tool_call_id never collide.
    for ok_sql in [
        "INSERT INTO attempt_records (attempt_id, run_id, agent_scope, logical_turn_id, tool_call_id, attempt_seq, is_latest, target, class, state, dispatch_count, created_at, updated_at) VALUES ('null-turn-1', 'rn', 'main', NULL, 'tc-n', 1, 1, 'bash', 'safe', 'prepared', 0, 1, 1)",
        "INSERT INTO attempt_records (attempt_id, run_id, agent_scope, logical_turn_id, tool_call_id, attempt_seq, is_latest, target, class, state, dispatch_count, created_at, updated_at) VALUES ('null-turn-2', 'rn', 'main', NULL, 'tc-n', 1, 1, 'bash', 'safe', 'prepared', 0, 1, 1)",
        "INSERT INTO attempt_records (attempt_id, run_id, agent_scope, logical_turn_id, tool_call_id, attempt_seq, is_latest, target, class, state, dispatch_count, created_at, updated_at) VALUES ('null-tc-1', 'rn', 'main', 3, NULL, 1, 1, 'bash', 'safe', 'prepared', 0, 1, 1)",
        "INSERT INTO attempt_records (attempt_id, run_id, agent_scope, logical_turn_id, tool_call_id, attempt_seq, is_latest, target, class, state, dispatch_count, created_at, updated_at) VALUES ('null-tc-2', 'rn', 'main', 3, NULL, 1, 1, 'bash', 'safe', 'prepared', 0, 1, 1)",
        "INSERT INTO attempt_records (attempt_id, run_id, agent_scope, logical_turn_id, tool_call_id, attempt_seq, is_latest, target, class, state, dispatch_count, created_at, updated_at) VALUES ('scope-sub-1', 'run-k', 'sub-1', 7, 'tc-k', 1, 1, 'bash', 'safe', 'prepared', 0, 1, 1)",
    ] {
        db.conn.execute(ok_sql, [])?;
    }

    // Partial unique index rejects duplicate active execution key, allows archived retry rows.
    db.conn.execute(
        "INSERT INTO attempt_records \
         (attempt_id, run_id, agent_scope, logical_turn_id, tool_call_id, attempt_seq, is_latest, \
          target, class, state, dispatch_count, created_at, updated_at) \
         VALUES ('ek-1', 'run-k', 'main', 7, 'tc-k', 1, 1, 'bash', 'safe', 'failed_pre_dispatch', 0, 1, 1)",
        [],
    )?;
    let dup_key = db.conn.execute(
        "INSERT INTO attempt_records \
         (attempt_id, run_id, agent_scope, logical_turn_id, tool_call_id, attempt_seq, is_latest, \
          target, class, state, dispatch_count, created_at, updated_at) \
         VALUES ('ek-dup', 'run-k', 'main', 7, 'tc-k', 2, 1, 'bash', 'safe', 'prepared', 0, 2, 2)",
        [],
    );
    assert!(
        dup_key.is_err(),
        "duplicate active execution key must be rejected"
    );
    db.conn.execute(
        "UPDATE attempt_records SET is_latest = 0 WHERE attempt_id = 'ek-1'",
        [],
    )?;
    db.conn.execute(
        "INSERT INTO attempt_records \
         (attempt_id, run_id, agent_scope, logical_turn_id, tool_call_id, attempt_seq, is_latest, \
          target, class, state, dispatch_count, created_at, updated_at) \
         VALUES ('ek-2', 'run-k', 'main', 7, 'tc-k', 2, 1, 'bash', 'safe', 'prepared', 0, 2, 2)",
        [],
    )?;
    Ok(())
}

#[test]
fn migration_v4_rollback_and_interrupted_recovery_preserve_v3_backup() -> Result<(), SqliteError> {
    let dir = TempDbDir::new("v4-rollback")?;
    let path = dir.file_path();
    let v3_records = create_v3_database(&path)?;
    {
        let conn = Connection::open(&path)?;
        conn.execute(
            "INSERT INTO attempt_records \
             (attempt_id, run_id, tool_call_id, target, class, state, created_at, updated_at) \
             VALUES ('att-keep', 'run-1', 'tc-1', 'bash', 'non_idempotent', 'failed', 10, 11)",
            [],
        )?;
        // Trigger aborts inside the Immediate tx right after MIGRATION_4_SQL runs, forcing rollback.
        conn.execute_batch(
            "CREATE TRIGGER abort_migration_v4 \
             BEFORE INSERT ON schema_migrations \
             WHEN NEW.version = 4 \
             BEGIN \
                 SELECT RAISE(ABORT, 'injected v4 failure'); \
             END;",
        )?;
    }

    let open_err = Db::open(&path);
    assert!(
        open_err.is_err(),
        "migration v4 must fail when trigger aborts"
    );

    // DB remains at v3 with original row, original checksums, and no leftover temp table.
    {
        let conn = Connection::open(&path)?;
        let version: i64 =
            conn.query_row("SELECT MAX(version) FROM schema_migrations", [], |row| {
                row.get(0)
            })?;
        assert_eq!(version, 3);
        assert_eq!(read_migration_records(&conn)?, v3_records);
        let state: String = conn.query_row(
            "SELECT state FROM attempt_records WHERE attempt_id = 'att-keep'",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(state, "failed");
        let leftover: i64 = conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='attempt_records_new'",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(
            leftover, 0,
            "attempt_records_new must be rolled back on migration failure"
        );
    }

    // Find the preserved v3 backup and verify atomic restore recovers a corrupted DB file.
    let backup = fs::read_dir(&dir.root)?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .find(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.contains(".bak-v3-"))
        })
        .ok_or_else(|| test_failure("expected preserved v3 backup file"))?;
    fs::write(&path, b"corrupted database bytes")?;
    restore_backup(&path, &backup)?;
    let recovered_conn = Connection::open(&path)?;
    integrity_check_conn(&recovered_conn)?;
    let version: i64 =
        recovered_conn.query_row("SELECT MAX(version) FROM schema_migrations", [], |row| {
            row.get(0)
        })?;
    assert_eq!(version, 3);
    Ok(())
}

#[test]
fn attempt_state_never_auto_retries_dispatched_or_legacy_failed() {
    let mut rec = attempt("a-safe", "run-1", RetryClass::Safe, 100);
    assert!(rec.allows_automatic_retry(true));
    assert!(rec.allows_automatic_retry(false));

    rec.state = AttemptState::FailedPreDispatch;
    rec.dispatch_count = 0;
    assert!(rec.allows_automatic_retry(false));

    for (state, count) in [
        (AttemptState::Dispatched, 1),
        (AttemptState::Confirmed, 1),
        (AttemptState::OutcomeUnknown, 1),
        (AttemptState::Failed, 1),
    ] {
        rec.state = state;
        rec.dispatch_count = count;
        assert!(
            !rec.allows_automatic_retry(true),
            "{state:?} with dispatch_count={count} must never auto-retry even for RetryClass::Safe"
        );
        assert!(!rec.allows_automatic_retry(false));
    }
}

#[test]
fn db_attempt_transitions_increment_dispatch_count_and_clear_claim() -> Result<(), SqliteError> {
    let mut db = Db::open_in_memory()?;

    let mut bad_initial = attempt("att-bad-count", "run-1", RetryClass::Safe, 10);
    bad_initial.dispatch_count = 1;
    assert!(db.prepare_attempt(&bad_initial).is_err());

    let mut bad_state = attempt("att-bad-state", "run-1", RetryClass::Safe, 10);
    bad_state.state = AttemptState::Dispatched;
    assert!(db.prepare_attempt(&bad_state).is_err());

    let mut pre = attempt("att-pre", "run-1", RetryClass::NonIdempotent, 10);
    pre.claim_owner = Some("worker-1".to_owned());
    pre.claimed_at = Some(10);
    db.prepare_attempt(&pre)?;
    let pre_failed = db.transition_attempt("att-pre", AttemptState::FailedPreDispatch, 11)?;
    assert_eq!(pre_failed.state, AttemptState::FailedPreDispatch);
    assert_eq!(pre_failed.dispatch_count, 0);
    assert_eq!(pre_failed.claim_owner, None);
    assert_eq!(pre_failed.claimed_at, None);

    let active = attempt("att-disp", "run-1", RetryClass::NonIdempotent, 20);
    db.prepare_attempt(&active)?;
    let dispatched = db.dispatch_attempt("att-disp", 21)?;
    assert_eq!(dispatched.state, AttemptState::Dispatched);
    assert_eq!(dispatched.dispatch_count, 1);
    let confirmed = db.confirm_attempt("att-disp", 22)?;
    assert_eq!(confirmed.state, AttemptState::Confirmed);
    assert_eq!(confirmed.dispatch_count, 1);
    Ok(())
}

#[test]
fn restore_backup_preserves_wal_sidecars_when_target_rename_fails() -> Result<(), SqliteError> {
    let dir = TempDbDir::new("restore-stash")?;
    let path = dir.file_path();
    let backup = dir.root.join("backup.db");
    let db = Db::open(&path)?;
    drop(db);
    fs::copy(&path, &backup)?;

    let wal_path = dir.root.join("openagent.db-wal");
    fs::write(&wal_path, b"wal-sentinel")?;

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::fs::OpenOptionsExt as _;
        // Open with share_mode(0) so Windows denies rename/delete deterministically.
        let held = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(0)
            .open(&path)?;
        let res = restore_backup(&path, &backup);
        assert!(
            res.is_err(),
            "rename must fail while target is exclusively held"
        );
        assert_eq!(
            fs::read(&wal_path)?,
            b"wal-sentinel",
            "WAL sidecar must be restored if rename fails"
        );
        drop(held);
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = restore_backup(&path, &backup);
    }
    Ok(())
}

#[test]
fn min9_migration_v4_preflight_rejects_unexpected_trigger_before_drop() -> Result<(), SqliteError> {
    let dir = TempDbDir::new("min9-trigger")?;
    let path = dir.file_path();
    let _recorded = create_v3_database(&path)?;
    {
        let conn = Connection::open(&path)?;
        conn.execute_batch(
            "CREATE TRIGGER unexpected_attempt_trigger AFTER INSERT ON attempt_records \
             BEGIN SELECT 1; END;",
        )?;
    }
    let res = Db::open(&path);
    assert!(
        matches!(res, Err(SqliteError::MigrationHistoryCorrupt { .. })),
        "migration v4 preflight must reject unexpected triggers before DROP TABLE, got {:?}",
        res.err()
    );
    let conn = Connection::open(&path)?;
    let count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'trigger' AND name = 'unexpected_attempt_trigger'",
        [],
        |r| r.get(0),
    )?;
    assert_eq!(count, 1, "original trigger/table must remain untouched");
    Ok(())
}

#[test]
fn min9_prepare_attempt_maps_unique_violation_to_already_claimed() -> Result<(), SqliteError> {
    let (_dir, mut db) = open_temp("min9-unique")?;
    let mut first = attempt("att-u1", "run-u", RetryClass::NonIdempotent, 10);
    first.agent_scope = "main".to_owned();
    first.logical_turn_id = Some(1);
    first.tool_call_id = Some("tc-u".to_owned());
    db.prepare_attempt(&first)?;

    let mut dup = attempt("att-u2", "run-u", RetryClass::NonIdempotent, 11);
    dup.agent_scope = "main".to_owned();
    dup.logical_turn_id = Some(1);
    dup.tool_call_id = Some("tc-u".to_owned());
    let err = db.prepare_attempt(&dup);
    assert!(
        matches!(err, Err(SqliteError::AlreadyClaimed { .. })),
        "expected AlreadyClaimed for duplicate active execution key in prepare_attempt, got {err:?}"
    );
    Ok(())
}
