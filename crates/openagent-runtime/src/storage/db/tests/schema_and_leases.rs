use super::*;

fn create_v1_database(path: &Path) -> Result<(), SqliteError> {
    let conn = Connection::open(path)?;
    conn.execute_batch(SCHEMA_MIGRATIONS_SQL)?;
    let migration = MIGRATIONS
        .first()
        .ok_or_else(|| test_failure("missing v1 migration"))?;
    conn.execute_batch(migration.sql)?;
    conn.execute(
        "INSERT INTO schema_migrations (version, name, checksum, applied_at) \
         VALUES (?1, ?2, ?3, ?4)",
        rusqlite::params![
            i64::from(migration.version),
            migration.name,
            migration_checksum(migration),
            1_000_i64
        ],
    )?;
    Ok(())
}

#[test]
fn fresh_database_bootstraps_schema_and_pragmas() -> Result<(), SqliteError> {
    let dir = TempDbDir::new("fresh")?;
    let db = Db::open(dir.file_path())?;
    assert_eq!(db.schema_version()?, APP_SCHEMA_VERSION);
    assert!(db.last_migration_backup().is_none());
    assert!(db.path().is_some());
    db.integrity_check()?;
    let foreign_keys: i64 = db
        .conn
        .query_row("PRAGMA foreign_keys", [], |row| row.get(0))?;
    let secure_delete: i64 = db
        .conn
        .query_row("PRAGMA secure_delete", [], |row| row.get(0))?;
    let journal_mode: String = db
        .conn
        .query_row("PRAGMA journal_mode", [], |row| row.get(0))?;
    let synchronous: i64 = db
        .conn
        .query_row("PRAGMA synchronous", [], |row| row.get(0))?;
    assert_eq!(foreign_keys, 1);
    assert_eq!(secure_delete, 1);
    assert_eq!(journal_mode, "wal");
    assert_eq!(synchronous, 2);
    let rows: i64 = db
        .conn
        .query_row("SELECT COUNT(*) FROM schema_migrations", [], |row| {
            row.get(0)
        })?;
    assert_eq!(rows, i64::from(APP_SCHEMA_VERSION));
    Ok(())
}

#[test]
fn migration_v1_to_v3_fixture_backs_up_and_upgrades() -> Result<(), SqliteError> {
    let dir = TempDbDir::new("migrate")?;
    let path = dir.file_path();
    create_v1_database(&path)?;
    let mut db = Db::open(&path)?;
    assert_eq!(db.schema_version()?, APP_SCHEMA_VERSION);
    let backup = db
        .last_migration_backup()
        .ok_or_else(|| test_failure("expected pre-migration backup"))?;
    assert!(backup.exists());
    let backup_conn = Connection::open(backup)?;
    let backup_version: i64 =
        backup_conn.query_row("SELECT MAX(version) FROM schema_migrations", [], |row| {
            row.get(0)
        })?;
    assert_eq!(backup_version, 1);
    let versions = {
        let mut statement = db
            .conn
            .prepare("SELECT version FROM schema_migrations ORDER BY version ASC")?;
        let raw: Vec<i64> = statement
            .query_map([], |row| row.get(0))?
            .collect::<Result<Vec<_>, _>>()?;
        raw.into_iter()
            .map(u32::try_from)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| test_failure("invalid version"))?
    };
    assert_eq!(versions, vec![1, 2, 3, 4]);
    // Tables introduced by v1, v2, and v3 are all usable after the upgrade.
    db.acquire_lease(
        &request("lease-1", "ws-1", &owner("s", Some("r"), 1, "b")),
        10,
    )?;
    assert!(db.insert_billed_usage(&billed("req-1", "r", "s", 1, 2, 3))?);
    db.insert_recovery_transaction(&recovery_txn("txn-1"))?;
    Ok(())
}

#[test]
fn newer_schema_is_refused() -> Result<(), SqliteError> {
    let dir = TempDbDir::new("newer")?;
    let path = dir.file_path();
    let conn = Connection::open(&path)?;
    conn.execute_batch(SCHEMA_MIGRATIONS_SQL)?;
    conn.execute(
        "INSERT INTO schema_migrations (version, name, checksum, applied_at) \
         VALUES (5, 'future', 'checksum', 1)",
        [],
    )?;
    drop(conn);
    match Db::open(&path) {
        Err(SqliteError::SchemaTooNew { found, supported }) => {
            assert_eq!(found, 5);
            assert_eq!(supported, APP_SCHEMA_VERSION);
            Ok(())
        }
        Err(other) => Err(test_failure(&format!("unexpected error: {other}"))),
        Ok(_) => Err(test_failure("expected newer schema refusal")),
    }
}

#[test]
fn tampered_migration_checksum_aborts() -> Result<(), SqliteError> {
    let dir = TempDbDir::new("tamper")?;
    let path = dir.file_path();
    {
        let db = Db::open(&path)?;
        db.integrity_check()?;
    }
    let conn = Connection::open(&path)?;
    conn.execute(
        "UPDATE schema_migrations SET checksum = 'deadbeef' WHERE version = 2",
        [],
    )?;
    drop(conn);
    match Db::open(&path) {
        Err(SqliteError::MigrationChecksumMismatch { version, .. }) => {
            assert_eq!(version, 2);
            Ok(())
        }
        Err(other) => Err(test_failure(&format!("unexpected error: {other}"))),
        Ok(_) => Err(test_failure("expected checksum mismatch refusal")),
    }
}

#[test]
fn active_lease_conflict_and_partial_index() -> Result<(), SqliteError> {
    let dir = TempDbDir::new("lease-conflict")?;
    let path = dir.file_path();
    let mut first_db = Db::open(&path)?;
    let mut second_db = Db::open(&path)?;
    let first_owner = owner("sess-a", Some("run-a"), 100, "boot-1");
    let acquired = first_db.acquire_lease(&request("lease-1", "ws-1", &first_owner), 1_000)?;
    assert_eq!(acquired.state, LeaseState::Active);
    assert_eq!(acquired.acquired_at, 1_000);
    assert_eq!(acquired.heartbeat_at, 1_000);
    let second_owner = owner("sess-b", Some("run-b"), 200, "boot-1");
    let conflict = second_db.acquire_lease(&request("lease-2", "ws-1", &second_owner), 1_001);
    match conflict {
        Err(SqliteError::LeaseConflict {
            workspace_id,
            lease_id,
            owner_session_id,
            owner_run_id,
            owner_process_id,
        }) => {
            assert_eq!(workspace_id, "ws-1");
            assert_eq!(lease_id, "lease-1");
            assert_eq!(owner_session_id, "sess-a");
            assert_eq!(owner_run_id.as_deref(), Some("run-a"));
            assert_eq!(owner_process_id, 100);
            let message = SqliteError::LeaseConflict {
                workspace_id,
                lease_id,
                owner_session_id,
                owner_run_id,
                owner_process_id,
            }
            .to_string();
            assert!(message.contains("sess-a"));
            assert!(message.contains("read-only"));
        }
        Err(other) => return Err(test_failure(&format!("unexpected error: {other}"))),
        Ok(_) => return Err(test_failure("expected lease conflict")),
    }
    let active = first_db
        .active_lease("ws-1")?
        .ok_or_else(|| test_failure("expected active lease"))?;
    assert_eq!(active.lease_id, "lease-1");
    let raw_insert = first_db.conn.execute(
        "INSERT INTO workspace_leases (lease_id, workspace_id, owner_session_id, \
         owner_run_id, owner_process_id, boot_id, acquired_at, heartbeat_at, state) \
         VALUES ('lease-raw', 'ws-1', 'sess-c', NULL, 300, 'boot-1', 1, 1, 'active')",
        [],
    );
    assert!(raw_insert.is_err());
    Ok(())
}

#[test]
fn lease_heartbeat_and_release_only_by_owner() -> Result<(), SqliteError> {
    let (_dir, mut db) = open_temp("lease-owner")?;
    let lease_owner = owner("sess-a", Some("run-a"), 100, "boot-1");
    let other = owner("sess-b", Some("run-b"), 200, "boot-1");
    db.acquire_lease(&request("lease-1", "ws-1", &lease_owner), 1_000)?;
    match db.heartbeat_lease("lease-1", &other, 1_005) {
        Err(SqliteError::LeaseNotOwned { lease_id }) => assert_eq!(lease_id, "lease-1"),
        Err(other_err) => return Err(test_failure(&format!("unexpected: {other_err}"))),
        Ok(_) => return Err(test_failure("non-owner heartbeat must fail")),
    }
    let heartbeated = db.heartbeat_lease("lease-1", &lease_owner, 1_005)?;
    assert_eq!(heartbeated.heartbeat_at, 1_005);
    assert_eq!(heartbeated.state, LeaseState::Active);
    match db.release_lease("lease-1", &other) {
        Err(SqliteError::LeaseNotOwned { .. }) => {}
        Err(other_err) => return Err(test_failure(&format!("unexpected: {other_err}"))),
        Ok(()) => return Err(test_failure("non-owner release must fail")),
    }
    assert!(db.active_lease("ws-1")?.is_some());
    db.release_lease("lease-1", &lease_owner)?;
    assert!(db.active_lease("ws-1")?.is_none());
    let released = db
        .lease_by_id("lease-1")?
        .ok_or_else(|| test_failure("missing released lease"))?;
    assert_eq!(released.state, LeaseState::Released);
    db.release_lease("lease-1", &lease_owner)?;
    db.acquire_lease(&request("lease-2", "ws-1", &other), 1_010)?;
    assert_eq!(
        db.active_lease("ws-1")?
            .ok_or_else(|| test_failure("missing new lease"))?
            .lease_id,
        "lease-2"
    );
    Ok(())
}

#[test]
fn stale_reclaim_requires_dead_owner_and_old_heartbeat() -> Result<(), SqliteError> {
    let (_dir, mut db) = open_temp("lease-reclaim")?;
    let prior_owner = owner("sess-a", Some("run-a"), 4_242, "boot-a");
    db.acquire_lease(&request("lease-old", "ws-1", &prior_owner), 1_000)?;
    let new_owner = owner("sess-b", Some("run-b"), 5_252, "boot-b");
    let new_request = request("lease-new", "ws-1", &new_owner);
    let live = LivenessEvidence {
        current_boot_id: "boot-a".to_owned(),
        live_process_ids: vec![4_242],
        min_stale_secs: 30,
    };
    match db.reclaim_stale_lease(&new_request, &live, 2_000) {
        Err(SqliteError::LeaseNotStale { lease_id, reason }) => {
            assert_eq!(lease_id, "lease-old");
            assert!(reason.contains("live"));
        }
        Err(other) => return Err(test_failure(&format!("unexpected: {other}"))),
        Ok(_) => return Err(test_failure("live lease must not be stolen")),
    }
    let after_reboot = LivenessEvidence {
        current_boot_id: "boot-b".to_owned(),
        live_process_ids: vec![4_242],
        min_stale_secs: 30,
    };
    match db.reclaim_stale_lease(&new_request, &after_reboot, 1_029) {
        Err(SqliteError::LeaseNotStale { lease_id, reason }) => {
            assert_eq!(lease_id, "lease-old");
            assert!(reason.contains("fresh"));
        }
        Err(other) => return Err(test_failure(&format!("unexpected: {other}"))),
        Ok(_) => return Err(test_failure("fresh heartbeat must not be reclaimed")),
    }
    assert_eq!(
        db.active_lease("ws-1")?
            .ok_or_else(|| test_failure("missing original lease"))?
            .lease_id,
        "lease-old"
    );
    let reclaimed = db.reclaim_stale_lease(&new_request, &after_reboot, 1_030)?;
    assert_eq!(reclaimed.lease_id, "lease-new");
    assert_eq!(reclaimed.state, LeaseState::Active);
    assert_eq!(reclaimed.acquired_at, 1_030);
    assert_eq!(
        db.lease_by_id("lease-old")?
            .ok_or_else(|| test_failure("missing old lease"))?
            .state,
        LeaseState::Reclaimed
    );
    assert_eq!(
        db.active_lease("ws-1")?
            .ok_or_else(|| test_failure("missing reclaimed lease"))?
            .lease_id,
        "lease-new"
    );
    Ok(())
}
