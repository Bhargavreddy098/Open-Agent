use super::*;
use crate::db::{AttemptExecutionKey, SqliteStore, SqliteWriterHandle};
use crate::freehand::{AttemptDispatchError, prepare_and_dispatch_attempt};
use rusqlite::OpenFlags;
use std::sync::{Arc, Barrier};
use std::thread;
use std::time::Duration;

fn exec_key(
    run_id: &str,
    agent_scope: &str,
    logical_turn_id: i64,
    tc: &str,
) -> AttemptExecutionKey {
    AttemptExecutionKey {
        run_id: run_id.to_owned(),
        agent_scope: agent_scope.to_owned(),
        logical_turn_id,
        tool_call_id: tc.to_owned(),
    }
}

fn count_rows_for_key(
    db: &Db,
    key: &AttemptExecutionKey,
) -> Result<Vec<AttemptRecord>, SqliteError> {
    let all = db.attempts_for_run(&key.run_id)?;
    Ok(all
        .into_iter()
        .filter(|row| {
            row.agent_scope == key.agent_scope
                && row.logical_turn_id == Some(key.logical_turn_id)
                && row.tool_call_id.as_deref() == Some(key.tool_call_id.as_str())
        })
        .collect())
}

#[test]
fn p2_concurrent_claim_and_retry_allows_exactly_one_owner() -> Result<(), SqliteError> {
    let (dir, mut setup_db) = open_temp("p2-concurrent-claim")?;
    let path = dir.file_path();

    for iter in 0_i64..50 {
        let key = exec_key("run-p2", "main", iter + 1, &format!("tc-{iter}"));
        let id_a = format!("att-{iter}-a");
        let id_b = format!("att-{iter}-b");
        let barrier = Arc::new(Barrier::new(2));

        let spawn_claim = |attempt_id: String,
                           owner_name: String,
                           b: Arc<Barrier>,
                           k: AttemptExecutionKey,
                           p: PathBuf| {
            thread::spawn(move || {
                let mut db = Db::open(&p)?;
                b.wait();
                db.claim_fresh_attempt(
                    &k,
                    &attempt_id,
                    &owner_name,
                    "bash",
                    RetryClass::NonIdempotent,
                    None,
                    1_000 + iter,
                )
            })
        };

        let h_a = spawn_claim(
            id_a,
            "worker-a".to_owned(),
            Arc::clone(&barrier),
            key.clone(),
            path.clone(),
        );
        let h_b = spawn_claim(
            id_b,
            "worker-b".to_owned(),
            Arc::clone(&barrier),
            key.clone(),
            path.clone(),
        );

        let res_a = h_a
            .join()
            .map_err(|_| test_failure("claim thread a panicked"))?;
        let res_b = h_b
            .join()
            .map_err(|_| test_failure("claim thread b panicked"))?;

        let (winner, loser_err) = match (res_a, res_b) {
            (Ok(win), Err(err)) | (Err(err), Ok(win)) => (win, err),
            (Ok(_), Ok(_)) => {
                return Err(test_failure("both threads claimed the same execution key"));
            }
            (Err(ea), Err(eb)) => {
                return Err(test_failure(&format!(
                    "expected exactly one winner on iter {iter}, got errs: {ea} | {eb}"
                )));
            }
        };
        assert!(
            matches!(loser_err, SqliteError::AlreadyClaimed { .. }),
            "expected AlreadyClaimed on iter {iter}, got {loser_err}"
        );
        assert_eq!(winner.attempt_seq, 1);
        assert!(winner.is_latest);
        assert_eq!(winner.state, AttemptState::Prepared);
        assert_eq!(winner.dispatch_count, 0);

        let winner_owner = winner
            .claim_owner
            .clone()
            .ok_or_else(|| test_failure("winner missing claim_owner"))?;
        let pre_failed = setup_db.fail_pre_dispatch(
            &winner.attempt_id,
            &winner_owner,
            Some("validation_failed"),
            1_100 + iter,
        )?;
        assert_eq!(pre_failed.state, AttemptState::FailedPreDispatch);
        assert_eq!(pre_failed.claim_owner, None);
        assert_eq!(pre_failed.claimed_at, None);
        assert_eq!(
            pre_failed.outcome_status.as_deref(),
            Some("validation_failed")
        );

        let retry_barrier = Arc::new(Barrier::new(2));
        let spawn_retry = |new_id: String,
                           new_owner: String,
                           prev_id: String,
                           b: Arc<Barrier>,
                           k: AttemptExecutionKey,
                           p: PathBuf| {
            thread::spawn(move || {
                let mut db = Db::open(&p)?;
                b.wait();
                db.retry_failed_pre_dispatch(
                    &k,
                    &prev_id,
                    &new_id,
                    &new_owner,
                    "bash",
                    RetryClass::NonIdempotent,
                    None,
                    1_200 + iter,
                )
            })
        };

        let r_a = spawn_retry(
            format!("att-{iter}-r1"),
            "worker-r1".to_owned(),
            winner.attempt_id.clone(),
            Arc::clone(&retry_barrier),
            key.clone(),
            path.clone(),
        );
        let r_b = spawn_retry(
            format!("att-{iter}-r2"),
            "worker-r2".to_owned(),
            winner.attempt_id.clone(),
            Arc::clone(&retry_barrier),
            key.clone(),
            path.clone(),
        );

        let retry_a = r_a
            .join()
            .map_err(|_| test_failure("retry thread a panicked"))?;
        let retry_b = r_b
            .join()
            .map_err(|_| test_failure("retry thread b panicked"))?;

        let (retry_winner, retry_loser_err) = match (retry_a, retry_b) {
            (Ok(win), Err(err)) | (Err(err), Ok(win)) => (win, err),
            (Ok(_), Ok(_)) => {
                return Err(test_failure("both threads retried the same failed attempt"));
            }
            (Err(ea), Err(eb)) => {
                return Err(test_failure(&format!(
                    "expected exactly one retry winner on iter {iter}, got errs: {ea} | {eb}"
                )));
            }
        };
        assert!(
            matches!(
                retry_loser_err,
                SqliteError::AlreadyClaimed { .. } | SqliteError::NotRetryable { .. }
            ),
            "unexpected retry loser error on iter {iter}: {retry_loser_err}"
        );
        assert_eq!(retry_winner.attempt_seq, 2);
        assert!(retry_winner.is_latest);
        assert_eq!(retry_winner.state, AttemptState::Prepared);
        assert_eq!(retry_winner.dispatch_count, 0);

        let mut rows = count_rows_for_key(&setup_db, &key)?;
        rows.sort_by_key(|row| row.attempt_seq);
        assert_eq!(
            rows.len(),
            2,
            "retry must preserve prior audit row on iter {iter}"
        );
        assert_eq!(rows[0].attempt_seq, 1);
        assert!(!rows[0].is_latest);
        assert_eq!(rows[0].state, AttemptState::FailedPreDispatch);
        assert_eq!(rows[0].claim_owner, None);
        assert_eq!(rows[0].outcome_status.as_deref(), Some("validation_failed"));
        assert_eq!(rows[1].attempt_seq, 2);
        assert!(rows[1].is_latest);
        assert_eq!(rows[1].state, AttemptState::Prepared);
    }
    Ok(())
}

#[test]
fn dispatch_claim_rejects_wrong_owner_and_double_dispatch() -> Result<(), SqliteError> {
    let (_dir, mut db) = open_temp("dispatch-owner")?;
    let key = exec_key("run-owner", "main", 1, "tc-1");
    let claimed = db.claim_fresh_attempt(
        &key,
        "att-owner-1",
        "worker-a",
        "bash",
        RetryClass::NonIdempotent,
        None,
        100,
    )?;
    assert_eq!(claimed.claim_owner.as_deref(), Some("worker-a"));

    assert!(matches!(
        db.claim_dispatch_owner("att-owner-1", "worker-b", 101),
        Err(SqliteError::ClaimOwnershipLost { .. })
    ));
    assert!(matches!(
        db.fail_pre_dispatch("att-owner-1", "worker-b", Some("bad"), 102),
        Err(SqliteError::ClaimOwnershipLost { .. })
    ));

    let still_prepared = db
        .attempt_by_id("att-owner-1")?
        .ok_or_else(|| test_failure("missing att-owner-1"))?;
    assert_eq!(still_prepared.state, AttemptState::Prepared);
    assert_eq!(still_prepared.dispatch_count, 0);

    let dispatched = db.claim_dispatch_owner("att-owner-1", "worker-a", 103)?;
    assert_eq!(dispatched.state, AttemptState::Dispatched);
    assert_eq!(dispatched.dispatch_count, 1);

    assert!(matches!(
        db.claim_dispatch_owner("att-owner-1", "worker-a", 104),
        Err(SqliteError::InvalidAttemptTransition { .. })
    ));
    assert!(matches!(
        db.finalize_attempt(
            "att-owner-1",
            "worker-b",
            AttemptState::Confirmed,
            Some("ok"),
            105
        ),
        Err(SqliteError::ClaimOwnershipLost { .. })
    ));
    assert!(matches!(
        db.finalize_attempt("att-owner-1", "worker-a", AttemptState::Prepared, None, 106),
        Err(SqliteError::InvalidAttemptTransition { .. })
    ));
    assert!(matches!(
        db.finalize_attempt(
            "att-owner-1",
            "worker-a",
            AttemptState::FailedPreDispatch,
            None,
            107
        ),
        Err(SqliteError::InvalidAttemptTransition { .. })
    ));
    assert!(matches!(
        db.finalize_attempt(
            "att-owner-1",
            "worker-a",
            AttemptState::Dispatched,
            None,
            108
        ),
        Err(SqliteError::InvalidAttemptTransition { .. })
    ));

    let confirmed = db.finalize_attempt(
        "att-owner-1",
        "worker-a",
        AttemptState::Confirmed,
        Some("exit_0"),
        109,
    )?;
    assert_eq!(confirmed.state, AttemptState::Confirmed);
    assert_eq!(confirmed.dispatch_count, 1);
    assert_eq!(confirmed.outcome_status.as_deref(), Some("exit_0"));
    Ok(())
}

#[test]
fn db_lock_or_error_fails_closed_for_non_idempotent_tool() -> Result<(), SqliteError> {
    let (dir, _init_db) = open_temp("lock-fail-closed")?;
    let path = dir.file_path();

    // Case A: read-only SQLite connection fails closed with Storage error.
    let readonly_conn = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let readonly_store = SqliteWriterHandle::from_store(SqliteStore {
        conn: readonly_conn,
        path: Some(path.clone()),
        last_migration_backup: None,
    })?;
    let ro_res = prepare_and_dispatch_attempt(
        Some(&readonly_store),
        "run-ro",
        "main",
        Some(1),
        "tc-ro",
        "bash",
    );
    assert!(
        matches!(ro_res, Err(AttemptDispatchError::Storage { .. })),
        "read-only DB must fail closed with Storage error, got {ro_res:?}"
    );

    // Case B: write-locked SQLite connection fails closed with Storage error.
    let locker = Connection::open(&path)?;
    locker.execute_batch("BEGIN IMMEDIATE;")?;
    let locked_conn = Connection::open(&path)?;
    locked_conn.busy_timeout(Duration::from_millis(50))?;
    let locked_store = SqliteWriterHandle::from_store(SqliteStore {
        conn: locked_conn,
        path: Some(path.clone()),
        last_migration_backup: None,
    })?;
    let lock_res = prepare_and_dispatch_attempt(
        Some(&locked_store),
        "run-lock",
        "main",
        Some(1),
        "tc-lock",
        "bash",
    );
    locker.execute_batch("ROLLBACK;")?;
    assert!(
        matches!(lock_res, Err(AttemptDispatchError::Storage { .. })),
        "locked DB must fail closed with Storage error, got {lock_res:?}"
    );

    // Case C: duplicate execution key fails closed with AlreadyClaimed.
    let writable_store = SqliteWriterHandle::from_store(Db::open(&path)?)?;
    let first = prepare_and_dispatch_attempt(
        Some(&writable_store),
        "run-dup",
        "main",
        Some(1),
        "tc-dup",
        "bash",
    );
    assert!(first.is_ok(), "first keyed claim should succeed: {first:?}");
    let second = prepare_and_dispatch_attempt(
        Some(&writable_store),
        "run-dup",
        "main",
        Some(1),
        "tc-dup",
        "bash",
    );
    assert!(
        matches!(second, Err(AttemptDispatchError::AlreadyClaimed { .. })),
        "duplicate keyed claim must fail closed with AlreadyClaimed, got {second:?}"
    );
    Ok(())
}

#[test]
fn post_dispatch_uncertainty_cannot_be_retried_sequentially() -> Result<(), SqliteError> {
    let (_dir, mut db) = open_temp("post-dispatch-no-retry")?;

    for (idx, target_state) in [
        AttemptState::Dispatched,
        AttemptState::OutcomeUnknown,
        AttemptState::Confirmed,
        AttemptState::Failed,
    ]
    .into_iter()
    .enumerate()
    {
        let idx_i64 = i64::try_from(idx).unwrap_or(0);
        let key = exec_key("run-post", "main", idx_i64 + 1, &format!("tc-{idx}"));
        let att_id = format!("att-post-{idx}");
        db.claim_fresh_attempt(
            &key,
            &att_id,
            "worker-1",
            "bash",
            RetryClass::NonIdempotent,
            None,
            100,
        )?;
        db.claim_dispatch_owner(&att_id, "worker-1", 101)?;
        if target_state != AttemptState::Dispatched {
            db.finalize_attempt(&att_id, "worker-1", target_state, Some("done"), 102)?;
        }

        let retry = db.retry_failed_pre_dispatch(
            &key,
            &att_id,
            &format!("att-post-retry-{idx}"),
            "worker-2",
            "bash",
            RetryClass::NonIdempotent,
            None,
            103,
        );
        assert!(
            matches!(retry, Err(SqliteError::NotRetryable { .. })),
            "state {target_state:?} must reject sequential retry, got {retry:?}"
        );

        let rows = count_rows_for_key(&db, &key)?;
        assert_eq!(rows.len(), 1);
        assert!(rows[0].is_latest);
        assert_eq!(rows[0].state, target_state);
    }
    Ok(())
}

#[test]
fn stranded_prepared_row_reclaimed_to_failed_pre_dispatch_on_startup() -> Result<(), SqliteError> {
    let (_dir, mut db) = open_temp("stranded-prepared")?;
    let strand_key = exec_key("run-strand", "main", 1, "tc-strand");
    let live_key = exec_key("run-strand", "main", 2, "tc-live");
    let disp_key = exec_key("run-strand", "main", 3, "tc-disp");

    db.claim_fresh_attempt(
        &strand_key,
        "att-strand",
        "dead-worker",
        "bash",
        RetryClass::NonIdempotent,
        None,
        100,
    )?;
    db.claim_fresh_attempt(
        &live_key,
        "att-live",
        "live-worker",
        "bash",
        RetryClass::NonIdempotent,
        None,
        100,
    )?;
    db.claim_fresh_attempt(
        &disp_key,
        "att-disp",
        "dead-worker",
        "bash",
        RetryClass::NonIdempotent,
        None,
        100,
    )?;
    db.claim_dispatch_owner("att-disp", "dead-worker", 101)?;

    assert_eq!(db.reclaim_stranded_prepared(&[], 200)?, 0);
    let reclaimed = db.reclaim_stranded_prepared(&["dead-worker".to_owned()], 200)?;
    assert_eq!(
        reclaimed, 1,
        "must reclaim only prepared rows owned by dead workers"
    );

    let stranded = db
        .attempt_by_id("att-strand")?
        .ok_or_else(|| test_failure("missing att-strand"))?;
    assert_eq!(stranded.state, AttemptState::FailedPreDispatch);
    assert_eq!(
        stranded.outcome_status.as_deref(),
        Some("stranded_prepared")
    );
    assert_eq!(stranded.claim_owner, None);
    assert_eq!(stranded.claimed_at, None);
    assert_eq!(stranded.dispatch_count, 0);
    assert_eq!(stranded.updated_at, 200);

    let live = db
        .attempt_by_id("att-live")?
        .ok_or_else(|| test_failure("missing att-live"))?;
    assert_eq!(live.state, AttemptState::Prepared);
    assert_eq!(live.claim_owner.as_deref(), Some("live-worker"));

    let dispatched = db
        .attempt_by_id("att-disp")?
        .ok_or_else(|| test_failure("missing att-disp"))?;
    assert_eq!(dispatched.state, AttemptState::Dispatched);
    assert_eq!(dispatched.dispatch_count, 1);

    // Unique index is freed for audit-preserving retry.
    let retried = db.retry_failed_pre_dispatch(
        &strand_key,
        "att-strand",
        "att-strand-retry",
        "live-worker",
        "bash",
        RetryClass::NonIdempotent,
        None,
        201,
    )?;
    assert_eq!(retried.attempt_seq, 2);
    assert!(retried.is_latest);
    assert_eq!(retried.state, AttemptState::Prepared);
    assert_eq!(retried.claim_owner.as_deref(), Some("live-worker"));
    Ok(())
}

#[test]
fn claim_validates_identifiers_and_dispatches_atomically() -> Result<(), SqliteError> {
    let mut db = Db::open_in_memory()?;
    let valid_key = AttemptExecutionKey {
        run_id: "run-v".to_owned(),
        agent_scope: "main".to_owned(),
        logical_turn_id: 1,
        tool_call_id: "tc-v".to_owned(),
    };
    let bad_empty_scope = AttemptExecutionKey {
        agent_scope: "   ".to_owned(),
        ..valid_key.clone()
    };
    assert!(matches!(
        db.claim_fresh_attempt(
            &bad_empty_scope,
            "a1",
            "w1",
            "bash",
            RetryClass::Safe,
            None,
            1
        ),
        Err(SqliteError::InvalidAttemptInput {
            field: "agent_scope",
            ..
        })
    ));
    assert!(matches!(
        db.claim_fresh_attempt(&valid_key, "a1", " ", "bash", RetryClass::Safe, None, 1),
        Err(SqliteError::InvalidAttemptInput {
            field: "claim_owner",
            ..
        })
    ));
    let bad_turn = AttemptExecutionKey {
        logical_turn_id: 0,
        ..valid_key.clone()
    };
    assert!(matches!(
        db.claim_and_dispatch_fresh_attempt(
            &bad_turn,
            "a1",
            "w1",
            "bash",
            RetryClass::Safe,
            None,
            1
        ),
        Err(SqliteError::InvalidAttemptInput {
            field: "logical_turn_id",
            ..
        })
    ));

    let dispatched = db.claim_and_dispatch_fresh_attempt(
        &valid_key,
        "a-atomic",
        "w-atomic",
        "bash",
        RetryClass::NonIdempotent,
        None,
        10,
    )?;
    assert_eq!(dispatched.state, AttemptState::Dispatched);
    assert_eq!(dispatched.dispatch_count, 1);

    let dup = db.claim_and_dispatch_fresh_attempt(
        &valid_key,
        "a-atomic-2",
        "w-other",
        "bash",
        RetryClass::NonIdempotent,
        None,
        11,
    );
    assert!(matches!(dup, Err(SqliteError::AlreadyClaimed { .. })));
    Ok(())
}
