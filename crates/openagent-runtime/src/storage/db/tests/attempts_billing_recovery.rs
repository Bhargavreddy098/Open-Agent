use super::*;

#[test]
fn attempt_transitions_and_invalid_guards() -> Result<(), SqliteError> {
    let (_dir, mut db) = open_temp("attempts")?;
    db.prepare_attempt(&attempt("a1", "run-1", RetryClass::NonIdempotent, 100))?;
    let prepared = db
        .attempt_by_id("a1")?
        .ok_or_else(|| test_failure("missing attempt a1"))?;
    assert_eq!(prepared.state, AttemptState::Prepared);
    let dispatched = db.dispatch_attempt("a1", 110)?;
    assert_eq!(dispatched.state, AttemptState::Dispatched);
    assert_eq!(dispatched.updated_at, 110);
    match db.dispatch_attempt("a1", 111) {
        Err(SqliteError::InvalidAttemptTransition { from, to, .. }) => {
            assert_eq!(from, AttemptState::Dispatched);
            assert_eq!(to, AttemptState::Dispatched);
        }
        Err(other) => return Err(test_failure(&format!("unexpected: {other}"))),
        Ok(_) => return Err(test_failure("second dispatch must fail")),
    }
    let confirmed = db.confirm_attempt("a1", 120)?;
    assert_eq!(confirmed.state, AttemptState::Confirmed);
    match db.fail_attempt("a1", 121) {
        Err(SqliteError::InvalidAttemptTransition { from, to, .. }) => {
            assert_eq!(from, AttemptState::Confirmed);
            assert_eq!(to, AttemptState::Failed);
        }
        Err(other) => return Err(test_failure(&format!("unexpected: {other}"))),
        Ok(_) => return Err(test_failure("terminal state must not transition")),
    }
    db.prepare_attempt(&attempt("a2", "run-1", RetryClass::Unknown, 100))?;
    match db.confirm_attempt("a2", 105) {
        Err(SqliteError::InvalidAttemptTransition { from, to, .. }) => {
            assert_eq!(from, AttemptState::Prepared);
            assert_eq!(to, AttemptState::Confirmed);
        }
        Err(other) => return Err(test_failure(&format!("unexpected: {other}"))),
        Ok(_) => return Err(test_failure("prepared -> confirmed must fail")),
    }
    db.dispatch_attempt("a2", 106)?;
    let unknown = db.mark_attempt_outcome_unknown("a2", 107)?;
    assert_eq!(unknown.state, AttemptState::OutcomeUnknown);
    db.prepare_attempt(&attempt("a3", "run-1", RetryClass::Safe, 100))?;
    db.dispatch_attempt("a3", 108)?;
    let failed = db.fail_attempt("a3", 109)?;
    assert_eq!(failed.state, AttemptState::Failed);
    let attempts = db.attempts_for_run("run-1")?;
    assert_eq!(attempts.len(), 3);
    match db.dispatch_attempt("missing", 110) {
        Err(SqliteError::AttemptNotFound { attempt_id }) => assert_eq!(attempt_id, "missing"),
        Err(other) => return Err(test_failure(&format!("unexpected: {other}"))),
        Ok(_) => return Err(test_failure("missing attempt must fail")),
    }
    Ok(())
}

#[test]
fn attempt_retry_policy_flags() -> Result<(), SqliteError> {
    let (_dir, mut db) = open_temp("attempt-retry")?;
    db.prepare_attempt(&attempt("safe", "run-r", RetryClass::Safe, 100))?;
    db.dispatch_attempt("safe", 101)?;
    db.prepare_attempt(&attempt("idem", "run-r", RetryClass::Idempotent, 100))?;
    db.dispatch_attempt("idem", 101)?;
    db.prepare_attempt(&attempt("nonidem", "run-r", RetryClass::NonIdempotent, 100))?;
    db.dispatch_attempt("nonidem", 101)?;
    db.prepare_attempt(&attempt("unknown", "run-r", RetryClass::Unknown, 100))?;
    db.dispatch_attempt("unknown", 101)?;
    db.prepare_attempt(&attempt("outcome", "run-r", RetryClass::Safe, 100))?;
    db.dispatch_attempt("outcome", 101)?;
    db.mark_attempt_outcome_unknown("outcome", 102)?;
    let safe = db
        .attempt_by_id("safe")?
        .ok_or_else(|| test_failure("missing safe attempt"))?;
    let idem = db
        .attempt_by_id("idem")?
        .ok_or_else(|| test_failure("missing idem attempt"))?;
    let nonidem = db
        .attempt_by_id("nonidem")?
        .ok_or_else(|| test_failure("missing nonidem attempt"))?;
    let unknown = db
        .attempt_by_id("unknown")?
        .ok_or_else(|| test_failure("missing unknown attempt"))?;
    let outcome = db
        .attempt_by_id("outcome")?
        .ok_or_else(|| test_failure("missing outcome attempt"))?;
    let prep = attempt("prep", "run-r", RetryClass::NonIdempotent, 100);
    assert!(prep.allows_automatic_retry(false));
    let mut pre_fail = attempt("pre-fail", "run-r", RetryClass::NonIdempotent, 100);
    pre_fail.state = AttemptState::FailedPreDispatch;
    assert!(pre_fail.allows_automatic_retry(false));
    assert!(!safe.allows_automatic_retry(true));
    assert!(!safe.allows_automatic_retry(false));
    assert!(!idem.allows_automatic_retry(false));
    assert!(!idem.allows_automatic_retry(true));
    assert!(!nonidem.allows_automatic_retry(true));
    assert!(!unknown.allows_automatic_retry(true));
    assert!(!outcome.allows_automatic_retry(true));
    Ok(())
}

#[test]
fn billing_idempotent_and_aggregates() -> Result<(), SqliteError> {
    let (_dir, mut db) = open_temp("billing")?;
    assert!(db.insert_billed_usage(&billed("req-1", "run-1", "sess-a", 10, 5, 150))?);
    assert!(!db.insert_billed_usage(&billed("req-1", "run-1", "sess-a", 10, 5, 150))?);
    assert!(db.insert_billed_usage(&billed("req-2", "run-2", "sess-a", 20, 10, 300))?);
    assert!(db.insert_billed_usage(&billed("req-3", "run-1", "sess-b", 7, 3, 90))?);
    let stored = db
        .usage_for_request("req-1")?
        .ok_or_else(|| test_failure("missing billed usage req-1"))?;
    assert_eq!(stored.prompt_tokens, 10);
    assert_eq!(stored.completion_tokens, 5);
    assert_eq!(stored.total_tokens, 15);
    assert_eq!(stored.source, UsageSource::Provider);
    assert!(stored.raw_usage_json.contains("\"prompt_tokens\":10"));
    let session_rows = db.usage_rows_for_session("sess-a")?;
    assert_eq!(session_rows.len(), 2);
    let session = db.usage_totals_for_session("sess-a")?;
    assert_eq!(session.request_count, 2);
    assert_eq!(session.prompt_tokens, 30);
    assert_eq!(session.completion_tokens, 15);
    assert_eq!(session.total_tokens, 45);
    assert_eq!(session.cost_usd_micros, 450);
    let global = db.usage_totals_global()?;
    assert_eq!(global.request_count, 3);
    assert_eq!(global.total_tokens, 55);
    assert_eq!(global.cost_usd_micros, 540);
    let empty = db.usage_totals_for_session("sess-none")?;
    assert_eq!(empty.request_count, 0);
    assert_eq!(empty.cost_usd_micros, 0);
    let mut invalid = billed("req-bad", "run-1", "sess-a", 1, 1, 1);
    invalid.prompt_tokens = -1;
    match db.insert_billed_usage(&invalid) {
        Err(SqliteError::InvalidBilledUsage { .. }) => {}
        Err(other) => return Err(test_failure(&format!("unexpected: {other}"))),
        Ok(_) => return Err(test_failure("negative tokens must be rejected")),
    }
    let mut invalid_json = billed("req-bad-json", "run-1", "sess-a", 1, 1, 1);
    invalid_json.raw_usage_json = "{not json".to_owned();
    match db.insert_billed_usage(&invalid_json) {
        Err(SqliteError::InvalidBilledUsage { .. }) => {}
        Err(other) => return Err(test_failure(&format!("unexpected: {other}"))),
        Ok(_) => return Err(test_failure("invalid usage json must be rejected")),
    }
    Ok(())
}

#[test]
fn billing_triggers_reject_mutation_and_restore_keeps_totals() -> Result<(), SqliteError> {
    let (_dir, mut db) = open_temp("billing-triggers")?;
    assert!(db.insert_billed_usage(&billed("req-1", "run-1", "sess-a", 10, 5, 150))?);
    assert!(db.insert_billed_usage(&billed("req-2", "run-2", "sess-a", 20, 10, 300))?);
    let before_session = db.usage_totals_for_session("sess-a")?;
    let before_global = db.usage_totals_global()?;
    let update = db.conn.execute(
        "UPDATE billed_usage SET prompt_tokens = 999 WHERE request_id = 'req-1'",
        [],
    );
    match update {
        Err(err) => assert!(err.to_string().contains("append-only")),
        Ok(_) => return Err(test_failure("UPDATE on billed_usage must be rejected")),
    }
    let delete = db
        .conn
        .execute("DELETE FROM billed_usage WHERE request_id = 'req-1'", []);
    match delete {
        Err(err) => assert!(err.to_string().contains("append-only")),
        Ok(_) => return Err(test_failure("DELETE on billed_usage must be rejected")),
    }
    // Restore-style rewrites of non-billing tables and ledger replay leave totals unchanged.
    db.conn.execute("DELETE FROM workspace_leases", [])?;
    db.conn.execute("DELETE FROM attempt_records", [])?;
    db.conn.execute("DELETE FROM recovery_transactions", [])?;
    assert!(!db.insert_billed_usage(&billed("req-1", "run-1", "sess-a", 10, 5, 150))?);
    assert!(!db.insert_billed_usage(&billed("req-2", "run-2", "sess-a", 20, 10, 300))?);
    assert_eq!(db.usage_totals_for_session("sess-a")?, before_session);
    assert_eq!(db.usage_totals_global()?, before_global);
    // A new run appends normally and advances totals.
    assert!(db.insert_billed_usage(&billed("req-3", "run-3", "sess-a", 1, 1, 5))?);
    let after = db.usage_totals_global()?;
    assert_eq!(after.request_count, before_global.request_count + 1);
    assert_eq!(after.total_tokens, before_global.total_tokens + 2);
    assert_eq!(after.cost_usd_micros, before_global.cost_usd_micros + 5);
    Ok(())
}

#[test]
fn recovery_cas_and_duplicate_txn_rejected() -> Result<(), SqliteError> {
    let (_dir, mut db) = open_temp("recovery-cas")?;
    db.insert_recovery_transaction(&recovery_txn("txn-1"))?;
    match db.insert_recovery_transaction(&recovery_txn("txn-1")) {
        Err(SqliteError::DuplicateTxnId { txn_id }) => assert_eq!(txn_id, "txn-1"),
        Err(other) => return Err(test_failure(&format!("unexpected: {other}"))),
        Ok(()) => return Err(test_failure("duplicate txn id must be rejected")),
    }
    let mut bad_initial = recovery_txn("txn-bad");
    bad_initial.state = RecoveryTxnState::FilesStaged;
    match db.insert_recovery_transaction(&bad_initial) {
        Err(SqliteError::InvalidRecoveryInitialState { state }) => {
            assert_eq!(state, RecoveryTxnState::FilesStaged);
        }
        Err(other) => return Err(test_failure(&format!("unexpected: {other}"))),
        Ok(()) => return Err(test_failure("non-prepared insert must be rejected")),
    }
    assert_eq!(
        db.expect_recovery_state("txn-1", RecoveryTxnState::Prepared)?
            .state,
        RecoveryTxnState::Prepared
    );
    match db.expect_recovery_state("txn-1", RecoveryTxnState::FilesApplied) {
        Err(SqliteError::RecoveryStateMismatch { actual, .. }) => {
            assert_eq!(actual, RecoveryTxnState::Prepared);
        }
        Err(other) => return Err(test_failure(&format!("unexpected: {other}"))),
        Ok(_) => return Err(test_failure("state mismatch must be reported")),
    }
    assert_eq!(db.list_incomplete_recovery_transactions()?.len(), 1);
    assert_eq!(db.list_committed_recovery_transactions()?, []);
    db.cas_recovery_transition(
        "txn-1",
        RecoveryTxnState::Prepared,
        RecoveryTxnState::FilesStaged,
        110,
    )?;
    match db.cas_recovery_transition(
        "txn-1",
        RecoveryTxnState::Prepared,
        RecoveryTxnState::FilesApplied,
        111,
    ) {
        Err(SqliteError::RecoveryCasConflict {
            expected, actual, ..
        }) => {
            assert_eq!(expected, RecoveryTxnState::Prepared);
            assert_eq!(actual, RecoveryTxnState::FilesStaged);
        }
        Err(other) => return Err(test_failure(&format!("unexpected: {other}"))),
        Ok(_) => return Err(test_failure("stale CAS must fail")),
    }
    match db.cas_recovery_transition(
        "txn-1",
        RecoveryTxnState::FilesStaged,
        RecoveryTxnState::Committed,
        112,
    ) {
        Err(SqliteError::InvalidRecoveryTransition { .. }) => {}
        Err(other) => return Err(test_failure(&format!("unexpected: {other}"))),
        Ok(_) => return Err(test_failure("invalid transition must fail")),
    }
    db.cas_recovery_transition(
        "txn-1",
        RecoveryTxnState::FilesStaged,
        RecoveryTxnState::FilesApplied,
        120,
    )?;
    assert_eq!(
        db.list_recovery_transactions_in_state(RecoveryTxnState::FilesApplied)?
            .len(),
        1
    );
    db.cas_recovery_transition(
        "txn-1",
        RecoveryTxnState::FilesApplied,
        RecoveryTxnState::Committed,
        130,
    )?;
    assert_eq!(db.list_incomplete_recovery_transactions()?, []);
    assert_eq!(db.list_committed_recovery_transactions()?.len(), 1);
    db.insert_recovery_transaction(&recovery_txn("txn-2"))?;
    db.cas_recovery_transition(
        "txn-2",
        RecoveryTxnState::Prepared,
        RecoveryTxnState::NeedsManual,
        140,
    )?;
    assert_eq!(db.list_incomplete_recovery_transactions()?.len(), 1);
    db.cas_recovery_transition(
        "txn-2",
        RecoveryTxnState::NeedsManual,
        RecoveryTxnState::RolledBack,
        150,
    )?;
    assert_eq!(db.list_incomplete_recovery_transactions()?, []);
    Ok(())
}

#[test]
fn recovery_commit_is_atomic_with_domain_update() -> Result<(), SqliteError> {
    let (_dir, mut db) = open_temp("recovery-commit")?;
    db.prepare_attempt(&attempt("attempt-1", "run-1", RetryClass::Safe, 100))?;
    db.insert_recovery_transaction(&recovery_txn("txn-1"))?;
    db.cas_recovery_transition(
        "txn-1",
        RecoveryTxnState::Prepared,
        RecoveryTxnState::FilesStaged,
        110,
    )?;
    db.cas_recovery_transition(
        "txn-1",
        RecoveryTxnState::FilesStaged,
        RecoveryTxnState::FilesApplied,
        120,
    )?;
    let failed =
        db.commit_with_recovery_transaction("txn-1", RecoveryTxnState::FilesApplied, 200, |tx| {
            tx.execute(
                "UPDATE attempt_records SET state = 'dispatched', dispatch_count = 1, updated_at = 200 \
                 WHERE attempt_id = 'attempt-1'",
                [],
            )?;
            Err(test_failure("injected domain failure"))
        });
    assert!(failed.is_err());
    assert_eq!(
        db.recovery_transaction("txn-1")?
            .ok_or_else(|| test_failure("missing txn-1"))?
            .state,
        RecoveryTxnState::FilesApplied
    );
    assert_eq!(
        db.attempt_by_id("attempt-1")?
            .ok_or_else(|| test_failure("missing attempt-1"))?
            .state,
        AttemptState::Prepared
    );
    db.commit_with_recovery_transaction("txn-1", RecoveryTxnState::FilesApplied, 210, |tx| {
        tx.execute(
            "UPDATE attempt_records SET state = 'dispatched', dispatch_count = 1, updated_at = 210 \
                 WHERE attempt_id = 'attempt-1'",
            [],
        )?;
        Ok(())
    })?;
    assert_eq!(
        db.expect_recovery_state("txn-1", RecoveryTxnState::Committed)?
            .updated_at,
        210
    );
    let updated = db
        .attempt_by_id("attempt-1")?
        .ok_or_else(|| test_failure("missing attempt-1"))?;
    assert_eq!(updated.state, AttemptState::Dispatched);
    assert_eq!(updated.updated_at, 210);
    match db
        .commit_with_recovery_transaction("txn-1", RecoveryTxnState::FilesApplied, 220, |_| Ok(()))
    {
        Err(SqliteError::RecoveryCasConflict { actual, .. }) => {
            assert_eq!(actual, RecoveryTxnState::Committed);
        }
        Err(other) => return Err(test_failure(&format!("unexpected: {other}"))),
        Ok(()) => return Err(test_failure("re-commit must fail CAS")),
    }
    Ok(())
}
