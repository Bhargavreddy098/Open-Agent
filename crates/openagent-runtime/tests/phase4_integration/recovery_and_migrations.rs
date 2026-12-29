//! T0-T5 crash injection, P7 reconciliation, and v3->v4 migration upgrade & rollback tests.

use super::support::{
    MockBashExecutor, MockHttpServer, MockResponse, TempDirGuard, finished_outcome,
    load_transcript_messages, ok_executor, run_events, run_with_hooks, unified_config,
    unified_handle,
};
use openagent_protocol::messages::ApiKind;
use openagent_runtime::BashExecResult;
use openagent_runtime::artifacts::{ArtifactScope, ArtifactStore};
use openagent_runtime::db::{
    APP_SCHEMA_VERSION, ArtifactExists, AttemptExecutionKey, AttemptState, ReconcileDiagnostic,
    ReconcileOutcome, RetryClass, SqliteError, SqliteStore, SqliteWriterHandle,
    restore_operational_backup,
};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

struct SetArtifactExists(BTreeSet<String>);

impl ArtifactExists for SetArtifactExists {
    fn exists(&self, artifact_id: &str) -> bool {
        self.0.contains(artifact_id)
    }
}

#[test]
fn b1_crash_injection_t0_through_t5_and_p7_reconciliation() -> Result<(), String> {
    let dir = TempDirGuard::new("crash-t0-t5-p7")?;
    let (ws, ses) = dir.workspace_and_session()?;
    let db_path = dir.path.join("crash.sqlite");
    let writer = SqliteWriterHandle::from_store(
        SqliteStore::open(&db_path).map_err(|e| format!("open db: {e}"))?,
    )
    .map_err(|e| format!("start writer: {e}"))?;
    let handle = unified_handle()?;

    let srv1 = MockHttpServer::start(vec![MockResponse::ok_sse(format!(
        "data: {}\n\ndata: [DONE]\n\n",
        json!({
            "choices": [{
                "index": 0,
                "delta": {
                    "tool_calls": [{
                        "index": 0,
                        "id": "tc_mid_crash",
                        "function": { "name": "bash", "arguments": "{\"command\":\"sleep 5\"}" }
                    }]
                },
                "finish_reason": "tool_calls"
            }]
        })
    ))])?;
    let mut cfg1 = unified_config(
        srv1.base_url.clone(),
        ws.clone(),
        ses.clone(),
        Some(handle.clone()),
        ApiKind::OpenAiChatCompletions,
        true,
    );
    cfg1.run_id = Some("run_crash_t4".to_owned());
    cfg1.sqlite_store = Some(writer.clone());

    let cancel = handle.new_cancel_handle();
    let cancel_exec = cancel.clone();
    let saw_cancel = Arc::new(AtomicBool::new(false));
    let saw_cancel_exec = Arc::clone(&saw_cancel);
    let exec_crash = MockBashExecutor(move |_cmd: &str, flag: &AtomicBool| {
        cancel_exec.cancel();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while !flag.load(Ordering::Acquire) && std::time::Instant::now() < deadline {
            std::thread::yield_now();
        }
        saw_cancel_exec.store(flag.load(Ordering::Acquire), Ordering::Release);
        Ok(BashExecResult {
            output: "partial".to_owned(),
            cancelled: true,
            ..BashExecResult::default()
        })
    });
    let events1 = run_with_hooks(&cfg1, &exec_crash, &cancel, |_, _| {});
    let _ = srv1.finish();
    assert!(saw_cancel.load(Ordering::Acquire));
    let (ok1, _, _) = finished_outcome(&events1)?;
    assert!(!ok1);

    let tx_msgs = load_transcript_messages(&ses.join("transcript.json"))?;
    assert!(
        Value::Array(tx_msgs)
            .to_string()
            .contains("\"outcome\":\"outcome_unknown\"")
    );
    let atts1 = writer
        .exec(|db| db.attempts_for_run("run_crash_t4"))
        .map_err(|e| e.to_string())?;
    assert_eq!(atts1.len(), 1);
    assert_eq!(atts1[0].state, AttemptState::OutcomeUnknown);

    let srv2 = MockHttpServer::start(vec![MockResponse::ok_sse(format!(
        "data: {}\n\ndata: [DONE]\n\n",
        json!({
            "choices": [{ "index": 0, "delta": { "content": "resumed clean" }, "finish_reason": "stop" }]
        })
    ))])?;
    let mut cfg2 = unified_config(
        srv2.base_url.clone(),
        ws.clone(),
        ses,
        Some(handle.clone()),
        ApiKind::OpenAiChatCompletions,
        true,
    );
    cfg2.run_id = Some("run_resume_t5".to_owned());
    cfg2.sqlite_store = Some(writer.clone());
    cfg2.user_prompt = "Continue".to_owned();
    let events2 = run_events(&cfg2, &ok_executor());
    let _ = srv2.finish();
    let (ok2, err2, _) = finished_outcome(&events2)?;
    assert!(ok2, "resume failed: {err2:?}");
    drop(cfg1);
    drop(cfg2);
    drop(writer);
    assert!(handle.shutdown(std::time::Duration::from_secs(5)));

    let mut db = SqliteStore::open(&db_path).map_err(|e| e.to_string())?;
    let k_prep = AttemptExecutionKey {
        run_id: "run_startup".to_owned(),
        agent_scope: "main".to_owned(),
        logical_turn_id: 1,
        tool_call_id: "tc_prep".to_owned(),
    };
    db.claim_fresh_attempt(
        &k_prep,
        "att_prep",
        "w1",
        "bash",
        RetryClass::Safe,
        None,
        10,
    )
    .map_err(|e| e.to_string())?;

    let k_disp = AttemptExecutionKey {
        run_id: "run_startup".to_owned(),
        agent_scope: "main".to_owned(),
        logical_turn_id: 2,
        tool_call_id: "tc_disp".to_owned(),
    };
    db.claim_and_dispatch_fresh_attempt(
        &k_disp,
        "att_disp",
        "w1",
        "bash",
        RetryClass::NonIdempotent,
        None,
        11,
    )
    .map_err(|e| e.to_string())?;

    let bad_key = AttemptExecutionKey {
        logical_turn_id: 99,
        ..k_disp
    };
    let p7_bad = db
        .reconcile_attempt_from_transcript("att_disp", &bad_key, AttemptState::Confirmed, 12)
        .map_err(|e| e.to_string())?;
    assert!(matches!(p7_bad, ReconcileOutcome::Mismatch { .. }));
    assert_eq!(
        db.attempt_by_id("att_disp")
            .map_err(|e| e.to_string())?
            .map(|r| r.state),
        Some(AttemptState::OutcomeUnknown)
    );

    let k_good = AttemptExecutionKey {
        run_id: "run_startup".to_owned(),
        agent_scope: "main".to_owned(),
        logical_turn_id: 3,
        tool_call_id: "tc_good".to_owned(),
    };
    db.claim_and_dispatch_fresh_attempt(
        &k_good,
        "att_good",
        "w1",
        "bash",
        RetryClass::Safe,
        None,
        13,
    )
    .map_err(|e| e.to_string())?;
    let p7_ok = db
        .reconcile_attempt_from_transcript("att_good", &k_good, AttemptState::Confirmed, 14)
        .map_err(|e| e.to_string())?;
    assert!(matches!(
        p7_ok,
        ReconcileOutcome::Reconciled {
            state: AttemptState::Confirmed,
            ..
        }
    ));

    let art_store = ArtifactStore::open(&dir.path).map_err(|e| e.to_string())?;
    let scope = ArtifactScope::new(ws.to_string_lossy(), "sess-art", "main");
    let present = art_store
        .put(&scope, "run_startup", b"present", "text/plain", false, &[])
        .map_err(|e| e.to_string())?;
    let mut existing_ids = BTreeSet::new();
    existing_ids.insert(present.artifact_id.clone());
    let report = db
        .reconcile_startup_attempts(
            &[
                ("att_good".to_owned(), present.artifact_id),
                ("att_good".to_owned(), "art_missing_1".to_owned()),
            ],
            &SetArtifactExists(existing_ids),
            15,
        )
        .map_err(|e| e.to_string())?;
    assert_eq!(report.stranded_prepared, 1);
    assert_eq!(report.missing_artifacts, 1);
    assert!(
        report
            .diagnostics
            .contains(&ReconcileDiagnostic::StrandedPrepared {
                attempt_id: "att_prep".to_owned()
            })
    );
    assert!(
        report
            .diagnostics
            .contains(&ReconcileDiagnostic::ArtifactMissing {
                attempt_id: "att_good".to_owned(),
                artifact_id: "art_missing_1".to_owned()
            })
    );
    Ok(())
}

fn seed_v3_database(path: &std::path::Path) -> Result<(), String> {
    let conn = Connection::open(path).map_err(|e| format!("open v3: {e}"))?;
    let m1 = "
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
    let m2 = "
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
    let m3 = "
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
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_migrations (\
         version INTEGER PRIMARY KEY, name TEXT NOT NULL, checksum TEXT NOT NULL, applied_at INTEGER NOT NULL);",
    )
    .map_err(|e| e.to_string())?;
    for (ver, name, sql) in [
        (1_i64, "leases_and_attempts", m1),
        (2_i64, "billed_usage_append_only", m2),
        (3_i64, "recovery_transactions", m3),
    ] {
        conn.execute_batch(sql).map_err(|e| e.to_string())?;
        let digest = Sha256::digest(format!("{ver}:{name}:{sql}").as_bytes());
        let mut hex = String::with_capacity(64);
        for b in digest {
            use std::fmt::Write as _;
            let _ = write!(hex, "{b:02x}");
        }
        conn.execute(
            "INSERT INTO schema_migrations (version, name, checksum, applied_at) VALUES (?1, ?2, ?3, 1000)",
            params![ver, name, hex],
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[test]
fn b1_v3_to_v4_migration_upgrade_and_rollback() -> Result<(), String> {
    let dir = TempDirGuard::new("v3-v4-migration")?;

    let upgrade_path = dir.path.join("upgrade.db");
    seed_v3_database(&upgrade_path)?;
    {
        let conn = Connection::open(&upgrade_path).map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT INTO attempt_records (attempt_id, run_id, tool_call_id, target, class, state, created_at, updated_at) \
             VALUES ('att_v3_1', 'run_v3', 'tc_1', 'bash', 'safe', 'confirmed', 100, 101)",
            [],
        )
        .map_err(|e| e.to_string())?;
    }
    let db = SqliteStore::open(&upgrade_path).map_err(|e| format!("upgrade open: {e}"))?;
    assert_eq!(
        db.schema_version().map_err(|e| e.to_string())?,
        APP_SCHEMA_VERSION
    );
    let backup = db
        .last_migration_backup()
        .ok_or_else(|| "missing pre-migration backup".to_owned())?
        .to_path_buf();
    assert!(backup.exists());
    let upgraded_row = db
        .attempt_by_id("att_v3_1")
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "missing upgraded row".to_owned())?;
    assert_eq!(upgraded_row.agent_scope, "main");
    assert_eq!(upgraded_row.dispatch_count, 1);
    drop(db);
    assert!(
        matches!(
            restore_operational_backup(&upgrade_path, &backup),
            Err(SqliteError::BackupFailed { .. })
        ),
        "restore_operational_backup must refuse silently downgrading v4 DB to v3 backup"
    );

    let rollback_path = dir.path.join("rollback.db");
    seed_v3_database(&rollback_path)?;
    {
        let conn = Connection::open(&rollback_path).map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT INTO attempt_records (attempt_id, run_id, tool_call_id, target, class, state, created_at, updated_at) \
             VALUES ('att_keep', 'run_rb', 'tc_rb', 'bash', 'non_idempotent', 'failed', 10, 11)",
            [],
        )
        .map_err(|e| e.to_string())?;
        conn.execute_batch(
            "CREATE TRIGGER abort_v4 BEFORE INSERT ON schema_migrations WHEN NEW.version = 4 \
             BEGIN SELECT RAISE(ABORT, 'injected v4 failure'); END;",
        )
        .map_err(|e| e.to_string())?;
    }
    assert!(SqliteStore::open(&rollback_path).is_err());
    let v3_conn = Connection::open(&rollback_path).map_err(|e| e.to_string())?;
    let ver: i64 = v3_conn
        .query_row("SELECT MAX(version) FROM schema_migrations", [], |r| {
            r.get(0)
        })
        .map_err(|e| e.to_string())?;
    assert_eq!(ver, 3, "failed v4 migration must roll back to v3");
    let kept_state: String = v3_conn
        .query_row(
            "SELECT state FROM attempt_records WHERE attempt_id = 'att_keep'",
            [],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    assert_eq!(kept_state, "failed");
    drop(v3_conn);

    let v3_bak = std::fs::read_dir(&dir.path)
        .map_err(|e| e.to_string())?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .find(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("rollback.db.bak-v3-"))
        })
        .ok_or_else(|| "missing rollback.db v3 backup".to_owned())?;
    std::fs::remove_file(&rollback_path).map_err(|e| e.to_string())?;
    restore_operational_backup(&rollback_path, &v3_bak).map_err(|e| e.to_string())?;
    assert!(rollback_path.exists());
    Ok(())
}
