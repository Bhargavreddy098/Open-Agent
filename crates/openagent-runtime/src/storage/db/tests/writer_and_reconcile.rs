use super::*;
use crate::db::migrations::backup_before_migration;
use crate::db::{
    ArtifactExists, AttemptExecutionKey, MAX_SQLITE_WRITER_QUEUE, ReconcileDiagnostic,
    SqliteWriter, restore_operational_backup,
};
use std::collections::BTreeSet;
use std::sync::{Arc, Barrier, mpsc};
use std::thread;
use std::time::{Duration, Instant};

struct FakeArtifacts {
    present: BTreeSet<String>,
}

impl ArtifactExists for FakeArtifacts {
    fn exists(&self, artifact_id: &str) -> bool {
        self.present.contains(artifact_id)
    }
}

fn create_v3_database(path: &Path) -> Result<(), SqliteError> {
    let conn = Connection::open(path)?;
    conn.execute_batch(SCHEMA_MIGRATIONS_SQL)?;
    for migration in MIGRATIONS.iter().filter(|m| m.version <= 3) {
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
    }
    Ok(())
}

#[test]
fn g3_sqlite_writer_serializes_concurrent_main_and_subagent_writes_without_busy()
-> Result<(), SqliteError> {
    let dir = TempDbDir::new("g3-concurrent")?;
    let store = Db::open(dir.file_path())?;
    let writer = SqliteWriter::start(store)?;
    let handle = writer.handle();

    let sync_mode: i64 = handle.exec(|db| {
        Ok(db
            .conn
            .query_row("PRAGMA synchronous", [], |row| row.get(0))?)
    })?;
    assert_eq!(
        sync_mode, 2,
        "file-backed DB must use PRAGMA synchronous = FULL (2)"
    );

    let total_workers = 9; // 1 main + 8 subagents
    let writes_per_worker = 10_i64;
    let barrier = Arc::new(Barrier::new(total_workers));
    let mut threads = Vec::with_capacity(total_workers);

    for worker_idx in 0..total_workers {
        let h = handle.clone();
        let b = Arc::clone(&barrier);
        let scope = if worker_idx == 0 {
            "main".to_owned()
        } else {
            format!("sub-{worker_idx}")
        };
        threads.push(thread::spawn(move || -> Result<(), SqliteError> {
            b.wait();
            for turn in 1..=writes_per_worker {
                let key = AttemptExecutionKey {
                    run_id: "run-g3".to_owned(),
                    agent_scope: scope.clone(),
                    logical_turn_id: turn,
                    tool_call_id: format!("tc-{scope}-{turn}"),
                };
                let att_id = format!("att-{scope}-{turn}");
                let owner_id = format!("w-{scope}-{turn}");
                h.exec(move |db| {
                    db.claim_and_dispatch_fresh_attempt(
                        &key,
                        &att_id,
                        &owner_id,
                        "bash",
                        RetryClass::NonIdempotent,
                        None,
                        100 + turn,
                    )?;
                    Ok(())
                })?;
            }
            Ok(())
        }));
    }

    for t in threads {
        t.join()
            .map_err(|_| test_failure("concurrent writer thread panicked"))??;
    }

    let count: i64 = handle.exec(|db| {
        Ok(db.conn.query_row(
            "SELECT COUNT(*) FROM attempt_records WHERE run_id = 'run-g3'",
            [],
            |row| row.get(0),
        )?)
    })?;
    assert_eq!(
        count,
        i64::try_from(total_workers).unwrap_or(0) * writes_per_worker
    );
    writer.shutdown();
    Ok(())
}

#[test]
fn g3_queued_write_does_not_authorize_t2_dispatch_without_durable_ack() -> Result<(), SqliteError> {
    let (_dir, store) = open_temp("g3-ack")?;
    let writer = SqliteWriter::start(store)?;
    let handle = writer.handle();

    let (started_tx, started_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let h_pause = handle.clone();
    let pauser = thread::spawn(move || {
        h_pause.exec(move |_db| {
            let _ = started_tx.send(());
            let _ = release_rx.recv_timeout(Duration::from_secs(2));
            Ok(())
        })
    });
    started_rx
        .recv_timeout(Duration::from_secs(2))
        .map_err(|_| test_failure("pause job did not start"))?;

    // A T2 attempt dispatch must NOT return until the durable ACK commits on the writer thread.
    let (ack_tx, ack_rx) = mpsc::channel();
    let h_claim = handle.clone();
    let claimer = thread::spawn(move || {
        let key = AttemptExecutionKey {
            run_id: "run-ack".to_owned(),
            agent_scope: "main".to_owned(),
            logical_turn_id: 1,
            tool_call_id: "tc-ack".to_owned(),
        };
        let res = h_claim.exec(move |db| {
            db.claim_and_dispatch_fresh_attempt(
                &key,
                "att-ack",
                "w-ack",
                "bash",
                RetryClass::NonIdempotent,
                None,
                10,
            )
        });
        let _ = ack_tx.send(res.is_ok());
    });
    assert!(
        ack_rx.recv_timeout(Duration::from_millis(120)).is_err(),
        "T2 dispatch must block until durable writer ACK commits"
    );
    let _ = release_tx.send(());
    pauser
        .join()
        .map_err(|_| test_failure("pauser thread panicked"))??;
    claimer
        .join()
        .map_err(|_| test_failure("claimer thread panicked"))?;
    assert_eq!(
        ack_rx.recv_timeout(Duration::from_secs(2)).ok(),
        Some(true),
        "T2 claim must succeed after writer unpauses"
    );

    // An actor panic must transition to WriterStopped and fail closed (never authorize T2!).
    #[allow(clippy::panic)]
    let panic_res: Result<(), SqliteError> = handle.exec(|_db| {
        panic!("simulated writer panic");
    });
    assert!(
        matches!(panic_res, Err(SqliteError::WriterStopped)),
        "actor panic must return SqliteError::WriterStopped, got {panic_res:?}"
    );
    assert!(
        handle.is_stopped(),
        "handle must report stopped after panic"
    );

    let key_after = AttemptExecutionKey {
        run_id: "run-ack".to_owned(),
        agent_scope: "main".to_owned(),
        logical_turn_id: 2,
        tool_call_id: "tc-after-panic".to_owned(),
    };
    let after = handle.exec(move |db| {
        db.claim_and_dispatch_fresh_attempt(
            &key_after,
            "att-after",
            "w-after",
            "bash",
            RetryClass::NonIdempotent,
            None,
            20,
        )
    });
    assert!(
        matches!(after, Err(SqliteError::WriterStopped)),
        "future T2 claim after panic must fail with WriterStopped, got {after:?}"
    );
    writer.shutdown();
    Ok(())
}

#[test]
fn g3_run_lease_guard_drop_never_deadlocks_when_writer_queue_full() -> Result<(), SqliteError> {
    let (_dir, store) = open_temp("g3-queue-full")?;
    let writer = SqliteWriter::start(store)?;
    let handle = writer.handle();

    let lease_owner = owner("sess-full", Some("run-full"), 42, "boot-1");
    let lease_req = request("lease-full", "ws-full", &lease_owner);
    let req_clone = lease_req.clone();
    handle.exec(move |db| {
        db.acquire_lease(&req_clone, 100)?;
        Ok(())
    })?;

    // Pause the writer thread inside a job so queued operations fill MAX_SQLITE_WRITER_QUEUE.
    let (paused_tx, paused_rx) = mpsc::channel();
    let (unpause_tx, unpause_rx) = mpsc::channel();
    let h_pause = handle.clone();
    let pauser = thread::spawn(move || {
        h_pause.exec(move |_db| {
            let _ = paused_tx.send(());
            let _ = unpause_rx.recv_timeout(Duration::from_secs(3));
            Ok(())
        })
    });
    paused_rx
        .recv_timeout(Duration::from_secs(2))
        .map_err(|_| test_failure("writer did not enter paused job"))?;

    // Fill the bounded queue deterministically up to MAX_SQLITE_WRITER_QUEUE.
    let mut fillers = Vec::with_capacity(MAX_SQLITE_WRITER_QUEUE);
    for _ in 0..MAX_SQLITE_WRITER_QUEUE {
        let h_fill = handle.clone();
        fillers.push(thread::spawn(move || {
            let _ = h_fill.exec(|_db| Ok(()));
        }));
    }
    let wait_start = Instant::now();
    while handle.queue_len() < MAX_SQLITE_WRITER_QUEUE {
        assert!(
            wait_start.elapsed() < Duration::from_secs(2),
            "writer queue failed to reach full capacity ({}/{MAX_SQLITE_WRITER_QUEUE})",
            handle.queue_len()
        );
        thread::yield_now();
    }

    // Drop/release must defer into pending_releases without blocking on the full queue.
    let started = Instant::now();
    let (drop_tx, drop_rx) = mpsc::channel();
    let h_drop = handle.clone();
    let owner_drop = lease_owner.clone();
    let dropper = thread::spawn(move || {
        let queued_directly = h_drop.try_release_lease("lease-full".to_owned(), owner_drop);
        let _ = drop_tx.send((queued_directly, started.elapsed()));
    });
    let (queued_directly, elapsed) = drop_rx
        .recv_timeout(Duration::from_millis(500))
        .map_err(|_| test_failure("non-blocking lease release deadlocked under full queue"))?;
    assert!(
        !queued_directly,
        "expected queue to be full so release takes the deferred pending_releases path"
    );
    assert_eq!(
        handle.pending_release_count(),
        1,
        "deferred lease release must be retained in pending_releases while queue is full"
    );
    assert!(
        elapsed < Duration::from_millis(500),
        "non-blocking lease release took too long: {elapsed:?}"
    );
    dropper
        .join()
        .map_err(|_| test_failure("dropper thread panicked"))?;

    // Unpause writer and wait for drain.
    let _ = unpause_tx.send(());
    pauser
        .join()
        .map_err(|_| test_failure("pauser thread panicked"))??;
    for f in fillers {
        let _ = f.join();
    }

    // Flush with a round-trip exec to ensure pending release intent was drained.
    let active = handle.exec(|db| db.active_lease("ws-full"))?;
    assert!(
        active.is_none(),
        "lease must be released via drained pending-release slot after writer unpauses, found {active:?}"
    );
    writer.shutdown();
    Ok(())
}

#[test]
fn g4_corrupt_db_fails_closed_before_pragma_mutation_and_blocks_desktop_mutating_runs()
-> Result<(), SqliteError> {
    let dir = TempDbDir::new("g4-corrupt")?;
    let path = dir.file_path();
    let garbage = b"not-a-valid-sqlite-database-corrupt-header-payload-0123456789abcdef";
    fs::write(&path, garbage)?;
    let before_bytes = fs::read(&path)?;

    let open_res = Db::open(&path);
    assert!(
        matches!(
            open_res,
            Err(SqliteError::IntegrityCheckFailed { .. } | SqliteError::Sqlite(_))
        ),
        "corrupt DB must fail closed on open"
    );

    let after_bytes = fs::read(&path)?;
    assert_eq!(
        before_bytes, after_bytes,
        "corrupt DB bytes must NOT be mutated by PRAGMAs or table creation"
    );
    let mut wal_name = path.as_os_str().to_os_string();
    wal_name.push("-wal");
    let mut shm_name = path.as_os_str().to_os_string();
    shm_name.push("-shm");
    assert!(
        !PathBuf::from(wal_name).exists(),
        "corrupt DB must NOT create a -wal sidecar"
    );
    assert!(
        !PathBuf::from(shm_name).exists(),
        "corrupt DB must NOT create a -shm sidecar"
    );
    Ok(())
}

#[test]
fn g4_startup_reconciliation_handles_reboot_artifact_missing_via_trait_seam_and_idempotency()
-> Result<(), SqliteError> {
    let (_dir, mut db) = open_temp("g4-reconcile")?;
    // Row 1: stranded prepared (dispatch_count = 0)
    db.prepare_attempt(&attempt(
        "att-prep",
        "run-rec",
        RetryClass::NonIdempotent,
        10,
    ))?;
    // Row 2: unconfirmed dispatched (dispatch_count = 1)
    let key = AttemptExecutionKey {
        run_id: "run-rec".to_owned(),
        agent_scope: "main".to_owned(),
        logical_turn_id: 2,
        tool_call_id: "tc-disp".to_owned(),
    };
    db.claim_and_dispatch_fresh_attempt(
        &key,
        "att-disp",
        "w-disp",
        "bash",
        RetryClass::NonIdempotent,
        None,
        20,
    )?;

    let mut present = BTreeSet::new();
    present.insert("present-sha".to_owned());
    let artifacts = FakeArtifacts { present };
    let refs = vec![
        ("att-disp".to_owned(), "missing-sha".to_owned()),
        ("att-disp".to_owned(), "present-sha".to_owned()),
    ];

    let report_one = db.reconcile_startup_attempts(&refs, &artifacts, 100)?;
    assert_eq!(report_one.stranded_prepared, 1);
    assert_eq!(report_one.unconfirmed_dispatched, 1);
    assert_eq!(report_one.missing_artifacts, 1);
    assert!(
        report_one
            .diagnostics
            .contains(&ReconcileDiagnostic::ArtifactMissing {
                attempt_id: "att-disp".to_owned(),
                artifact_id: "missing-sha".to_owned(),
            }),
        "expected ArtifactMissing diagnostic, got {:?}",
        report_one.diagnostics
    );

    let prep_row = db
        .attempt_by_id("att-prep")?
        .ok_or_else(|| test_failure("missing att-prep"))?;
    assert_eq!(prep_row.state, AttemptState::FailedPreDispatch);
    assert_eq!(
        prep_row.outcome_status.as_deref(),
        Some("stranded_prepared")
    );

    let disp_row = db
        .attempt_by_id("att-disp")?
        .ok_or_else(|| test_failure("missing att-disp"))?;
    assert_eq!(disp_row.state, AttemptState::OutcomeUnknown);

    // Second run must be idempotent (0 newly changed rows, identical missing-artifact diagnostic).
    let report_two = db.reconcile_startup_attempts(&refs, &artifacts, 200)?;
    assert_eq!(report_two.stranded_prepared, 0);
    assert_eq!(report_two.unconfirmed_dispatched, 0);
    assert_eq!(report_two.missing_artifacts, 1);
    assert_eq!(
        report_two.diagnostics,
        vec![ReconcileDiagnostic::ArtifactMissing {
            attempt_id: "att-disp".to_owned(),
            artifact_id: "missing-sha".to_owned(),
        }]
    );
    Ok(())
}

#[test]
fn audit_b_operational_rollback_never_restores_stale_pre_migration_backup()
-> Result<(), SqliteError> {
    let dir = TempDbDir::new("audit-b")?;
    let path = dir.file_path();
    create_v3_database(&path)?;

    let mut db = Db::open(&path)?;
    let backup = db
        .last_migration_backup()
        .ok_or_else(|| test_failure("expected v3 pre-migration backup"))?
        .to_path_buf();

    // Commit a newer execution record after the v4 upgrade.
    let key = AttemptExecutionKey {
        run_id: "run-newer".to_owned(),
        agent_scope: "main".to_owned(),
        logical_turn_id: 1,
        tool_call_id: "tc-newer".to_owned(),
    };
    db.claim_and_dispatch_fresh_attempt(
        &key,
        "att-newer",
        "w-newer",
        "bash",
        RetryClass::NonIdempotent,
        None,
        500,
    )?;
    drop(db);

    let rollback_res = restore_operational_backup(&path, &backup);
    assert!(
        matches!(rollback_res, Err(SqliteError::BackupFailed { .. })),
        "operational rollback must refuse restoring stale pre-migration backup, got {rollback_res:?}"
    );

    let reopened = Db::open(&path)?;
    assert_eq!(reopened.schema_version()?, APP_SCHEMA_VERSION);
    assert!(
        reopened.attempt_by_id("att-newer")?.is_some(),
        "newer durable execution record must remain intact after refused operational rollback"
    );
    drop(reopened);

    // Same-version in-place mutation with populated recovery_transactions must be refused
    // via evidence_digest without throwing InvalidColumnIndex.
    let same_dir = TempDbDir::new("audit-b-inplace")?;
    let same_path = same_dir.file_path();
    let same_backup = same_dir.root.join("backup-v4.db");
    {
        let db = Db::open(&same_path)?;
        db.conn.execute(
            "INSERT INTO recovery_transactions (txn_id, kind, state, manifest_json, created_at, updated_at) \
             VALUES ('tx-1', 'compact', 'prepared', '{}', 10, 10)",
            [],
        )?;
        db.conn.execute(
            "INSERT INTO attempt_records (attempt_id, run_id, target, class, state, dispatch_count, created_at, updated_at) \
             VALUES ('a-1', 'r-1', 'bash', 'non_idempotent', 'prepared', 0, 10, 10)",
            [],
        )?;
        db.conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
    }
    fs::copy(&same_path, &same_backup)?;
    {
        let conn = Connection::open(&same_path)?;
        conn.execute(
            "UPDATE attempt_records SET state = 'dispatched', dispatch_count = 1 WHERE attempt_id = 'a-1'",
            [],
        )?;
        conn.execute(
            "UPDATE recovery_transactions SET state = 'committed' WHERE txn_id = 'tx-1'",
            [],
        )?;
    }
    let inplace_err = restore_operational_backup(&same_path, &same_backup);
    let err_text = inplace_err.err().map(|e| e.to_string()).unwrap_or_default();
    assert!(
        err_text.contains("in-place mutations"),
        "expected digest mismatch error for same-second mutation, got: {err_text}"
    );
    Ok(())
}

#[test]
fn grb2_wal_checkpoint_busy_fails_backup_closed() -> Result<(), SqliteError> {
    let dir = TempDbDir::new("grb2-busy")?;
    let path = dir.file_path();
    create_v3_database(&path)?;

    let writer_conn = Connection::open(&path)?;
    writer_conn.busy_timeout(Duration::from_millis(50))?;
    let _mode: String = writer_conn.query_row("PRAGMA journal_mode = WAL", [], |r| r.get(0))?;
    writer_conn.execute(
        "INSERT INTO workspace_leases (lease_id, workspace_id, owner_session_id, owner_run_id, \
         owner_process_id, boot_id, acquired_at, heartbeat_at, state) \
         VALUES ('l-busy', 'ws-busy', 's-busy', NULL, 1, 'b-1', 1, 1, 'released')",
        [],
    )?;

    // Hold an open read transaction on a second connection so wal_checkpoint(TRUNCATE) is busy.
    let reader_conn = Connection::open(&path)?;
    reader_conn.execute_batch("BEGIN;")?;
    let _held: i64 =
        reader_conn.query_row("SELECT COUNT(*) FROM schema_migrations", [], |r| r.get(0))?;

    let backup_res = backup_before_migration(&writer_conn, &path, 3);
    let _ = reader_conn.execute_batch("COMMIT;");

    assert!(
        matches!(backup_res, Err(SqliteError::BackupFailed { .. })),
        "busy WAL checkpoint must fail backup closed, got {backup_res:?}"
    );
    Ok(())
}

#[test]
fn imp12_corrupt_wal_db_fails_integrity_check_before_pragma_mutation() -> Result<(), SqliteError> {
    let dir = TempDbDir::new("imp12-wal-pragma")?;
    let path = dir.file_path();
    {
        let conn = Connection::open(&path)?;
        conn.execute_batch(
            "PRAGMA journal_mode = DELETE; \
             CREATE TABLE filler (id INTEGER PRIMARY KEY, body TEXT NOT NULL);",
        )?;
        for i in 0..40_i64 {
            conn.execute(
                "INSERT INTO filler (id, body) VALUES (?1, ?2)",
                rusqlite::params![i, "x".repeat(400)],
            )?;
        }
    }
    let mut bytes = fs::read(&path)?;
    assert_eq!(
        &bytes[18..20],
        &[1, 1],
        "precondition: fixture DB must start in DELETE journal mode"
    );
    let page_size = u16::from_be_bytes([bytes[16], bytes[17]]) as usize;
    // Corrupt page 2's B-tree header (page type, cell count, cell pointers) so
    // PRAGMA integrity_check deterministically reports corruption.
    let corrupt_start = page_size;
    let corrupt_end = (corrupt_start + 16).min(bytes.len());
    for byte in &mut bytes[corrupt_start..corrupt_end] {
        *byte ^= 0xFF;
    }
    fs::write(&path, &bytes)?;
    let mut wal_path = path.as_os_str().to_os_string();
    wal_path.push("-wal");
    fs::write(Path::new(&wal_path), b"synthetic-wal-sidecar")?;

    let err = Db::open(&path);
    assert!(
        matches!(err, Err(SqliteError::IntegrityCheckFailed { .. }))
            || matches!(
                err,
                Err(SqliteError::Sqlite(ref sq))
                    if sq.sqlite_error_code() == Some(rusqlite::ErrorCode::DatabaseCorrupt)
            ),
        "corrupt DB with -wal sidecar must fail integrity check, got {:?}",
        err.err()
    );
    let after = fs::read(&path)?;
    assert_eq!(
        &after[18..20],
        &[1, 1],
        "corrupt DB journal_mode header bytes must NOT be mutated to WAL before integrity_check"
    );
    Ok(())
}

#[test]
fn min9_restore_operational_backup_rejects_workspace_leases_mutation() -> Result<(), SqliteError> {
    let dir = TempDbDir::new("min9-leases")?;
    let path = dir.file_path();
    let backup = dir.root.join("backup-v4.db");
    {
        let db = Db::open(&path)?;
        db.conn.execute(
            "INSERT INTO workspace_leases (lease_id, workspace_id, owner_session_id, owner_run_id, \
             owner_process_id, boot_id, acquired_at, heartbeat_at, state) \
             VALUES ('l-1', 'ws-1', 's-1', NULL, 100, 'b-1', 10, 10, 'active')",
            [],
        )?;
        db.conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
    }
    fs::copy(&path, &backup)?;
    {
        let conn = Connection::open(&path)?;
        conn.execute(
            "UPDATE workspace_leases SET state = 'released' WHERE lease_id = 'l-1'",
            [],
        )?;
    }
    let res = restore_operational_backup(&path, &backup);
    assert!(
        matches!(res, Err(SqliteError::BackupFailed { .. })),
        "operational rollback must refuse restoring over mutated workspace_leases, got {res:?}"
    );
    Ok(())
}
