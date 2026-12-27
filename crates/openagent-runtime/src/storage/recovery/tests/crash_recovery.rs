use super::*;

#[test]
fn crash_after_prepared_rolls_back() -> Result<(), String> {
    let (dirs, mut engine) = setup("prepared")?;
    write_workspace(&dirs.workspace, "notes.txt", b"old\n")?;
    engine
        .begin("txn-prepared", "apply", 100)
        .map_err(|err| err.to_string())?;
    assert_eq!(
        txn_state(&engine, "txn-prepared")?,
        RecoveryTxnState::Prepared
    );

    let report = engine
        .recover_on_startup(200)
        .map_err(|err| err.to_string())?;
    assert_eq!(
        txn_state(&engine, "txn-prepared")?,
        RecoveryTxnState::RolledBack
    );
    assert_eq!(
        read_workspace(&dirs.workspace, "notes.txt")?,
        Some(b"old\n".to_vec())
    );
    assert!(!txn_dirs_exist(&dirs, "txn-prepared"));
    assert!(report.outcomes.iter().any(|outcome| matches!(
        outcome,
        RecoveryOutcome::RolledBack { txn_id } if txn_id == "txn-prepared"
    )));
    Ok(())
}

#[test]
fn crash_after_files_staged_cleans_staging_and_leaves_workspace() -> Result<(), String> {
    let (dirs, mut engine) = setup("files-staged")?;
    write_workspace(&dirs.workspace, "notes.txt", b"old\n")?;
    engine
        .begin("txn-staged", "apply", 100)
        .map_err(|err| err.to_string())?;
    engine
        .stage_write("txn-staged", "notes.txt", b"new\n")
        .map_err(|err| err.to_string())?;
    engine
        .mark_files_staged("txn-staged", 110)
        .map_err(|err| err.to_string())?;
    assert_eq!(
        txn_state(&engine, "txn-staged")?,
        RecoveryTxnState::FilesStaged
    );
    assert!(dirs.recovery.join("staging").join("txn-staged").exists());
    assert_eq!(
        read_workspace(&dirs.workspace, "notes.txt")?,
        Some(b"old\n".to_vec())
    );

    engine
        .recover_on_startup(120)
        .map_err(|err| err.to_string())?;
    assert_eq!(
        txn_state(&engine, "txn-staged")?,
        RecoveryTxnState::RolledBack
    );
    assert_eq!(
        read_workspace(&dirs.workspace, "notes.txt")?,
        Some(b"old\n".to_vec())
    );
    assert!(!txn_dirs_exist(&dirs, "txn-staged"));
    Ok(())
}

#[test]
fn crash_after_files_applied_restores_prior_bytes() -> Result<(), String> {
    let (dirs, mut engine) = setup("files-applied")?;
    let old_bytes = b"old content\n";
    let new_bytes = b"new content\n";
    write_workspace(&dirs.workspace, "notes.txt", old_bytes)?;
    engine
        .begin("txn-applied", "apply", 100)
        .map_err(|err| err.to_string())?;
    engine
        .stage_write("txn-applied", "notes.txt", new_bytes)
        .map_err(|err| err.to_string())?;
    engine
        .mark_files_staged("txn-applied", 110)
        .map_err(|err| err.to_string())?;
    engine
        .apply_files("txn-applied", 120)
        .map_err(|err| err.to_string())?;
    assert_eq!(
        txn_state(&engine, "txn-applied")?,
        RecoveryTxnState::FilesApplied
    );
    assert_eq!(
        read_workspace(&dirs.workspace, "notes.txt")?,
        Some(new_bytes.to_vec())
    );
    assert!(dirs.recovery.join("backup").join("txn-applied").exists());

    engine
        .recover_on_startup(130)
        .map_err(|err| err.to_string())?;
    assert_eq!(
        txn_state(&engine, "txn-applied")?,
        RecoveryTxnState::RolledBack
    );
    let restored = read_workspace(&dirs.workspace, "notes.txt")?
        .ok_or_else(|| "restored file missing".to_owned())?;
    assert_eq!(sha256_hex(&restored), sha256_hex(old_bytes));
    assert!(!txn_dirs_exist(&dirs, "txn-applied"));
    Ok(())
}

#[test]
fn crash_after_commit_cleans_artifacts_and_keeps_committed_bytes() -> Result<(), String> {
    let (dirs, mut engine) = setup("committed")?;
    let new_bytes = b"committed bytes\n";
    write_workspace(&dirs.workspace, "notes.txt", b"old\n")?;
    engine
        .begin("txn-committed", "apply", 100)
        .map_err(|err| err.to_string())?;
    engine
        .stage_write("txn-committed", "notes.txt", new_bytes)
        .map_err(|err| err.to_string())?;
    engine
        .mark_files_staged("txn-committed", 110)
        .map_err(|err| err.to_string())?;
    engine
        .apply_files("txn-committed", 120)
        .map_err(|err| err.to_string())?;
    engine
        .commit("txn-committed", 130, |_tx| Ok(()))
        .map_err(|err| err.to_string())?;
    assert_eq!(
        txn_state(&engine, "txn-committed")?,
        RecoveryTxnState::Committed
    );
    assert!(txn_dirs_exist(&dirs, "txn-committed"));

    engine
        .recover_on_startup(140)
        .map_err(|err| err.to_string())?;
    assert_eq!(
        txn_state(&engine, "txn-committed")?,
        RecoveryTxnState::Committed
    );
    assert_eq!(
        read_workspace(&dirs.workspace, "notes.txt")?,
        Some(new_bytes.to_vec())
    );
    assert!(!txn_dirs_exist(&dirs, "txn-committed"));
    Ok(())
}

#[test]
fn external_edit_after_apply_moves_to_needs_manual_and_preserves_files() -> Result<(), String> {
    let (dirs, mut engine) = setup("external-edit")?;
    write_workspace(&dirs.workspace, "notes.txt", b"old notes\n")?;
    write_workspace(&dirs.workspace, "other.txt", b"old other\n")?;
    engine
        .begin("txn-external", "apply", 100)
        .map_err(|err| err.to_string())?;
    engine
        .stage_write("txn-external", "notes.txt", b"new notes\n")
        .map_err(|err| err.to_string())?;
    engine
        .stage_write("txn-external", "other.txt", b"new other\n")
        .map_err(|err| err.to_string())?;
    engine
        .mark_files_staged("txn-external", 110)
        .map_err(|err| err.to_string())?;
    engine
        .apply_files("txn-external", 120)
        .map_err(|err| err.to_string())?;

    write_workspace(&dirs.workspace, "notes.txt", b"external edit\n")?;
    let report = engine
        .recover_on_startup(130)
        .map_err(|err| err.to_string())?;
    assert_eq!(
        txn_state(&engine, "txn-external")?,
        RecoveryTxnState::NeedsManual
    );
    assert_eq!(
        read_workspace(&dirs.workspace, "notes.txt")?,
        Some(b"external edit\n".to_vec())
    );
    assert_eq!(
        read_workspace(&dirs.workspace, "other.txt")?,
        Some(b"new other\n".to_vec())
    );
    assert!(txn_dirs_exist(&dirs, "txn-external"));
    assert!(report.outcomes.iter().any(|outcome| matches!(
        outcome,
        RecoveryOutcome::NeedsManual { txn_id, .. } if txn_id == "txn-external"
    )));

    let second = engine
        .recover_on_startup(140)
        .map_err(|err| err.to_string())?;
    assert_eq!(
        txn_state(&engine, "txn-external")?,
        RecoveryTxnState::NeedsManual
    );
    assert_eq!(
        read_workspace(&dirs.workspace, "notes.txt")?,
        Some(b"external edit\n".to_vec())
    );
    assert_eq!(
        read_workspace(&dirs.workspace, "other.txt")?,
        Some(b"new other\n".to_vec())
    );
    assert!(second.outcomes.iter().any(|outcome| matches!(
        outcome,
        RecoveryOutcome::AlreadyNeedsManual { txn_id } if txn_id == "txn-external"
    )));
    Ok(())
}

#[test]
fn recovery_is_idempotent() -> Result<(), String> {
    let (dirs, mut engine) = setup("idempotent")?;
    write_workspace(&dirs.workspace, "notes.txt", b"old\n")?;
    engine
        .begin("txn-rollback", "apply", 100)
        .map_err(|err| err.to_string())?;
    engine
        .stage_write("txn-rollback", "notes.txt", b"new\n")
        .map_err(|err| err.to_string())?;
    engine
        .mark_files_staged("txn-rollback", 110)
        .map_err(|err| err.to_string())?;
    engine
        .apply_files("txn-rollback", 120)
        .map_err(|err| err.to_string())?;

    engine
        .begin("txn-commit", "apply", 101)
        .map_err(|err| err.to_string())?;
    engine
        .stage_write("txn-commit", "created.txt", b"committed\n")
        .map_err(|err| err.to_string())?;
    engine
        .mark_files_staged("txn-commit", 111)
        .map_err(|err| err.to_string())?;
    engine
        .apply_files("txn-commit", 121)
        .map_err(|err| err.to_string())?;
    engine
        .commit("txn-commit", 131, |_tx| Ok(()))
        .map_err(|err| err.to_string())?;

    engine
        .recover_on_startup(200)
        .map_err(|err| err.to_string())?;
    let notes_after_first = workspace_hash(&dirs.workspace, "notes.txt")?;
    let created_after_first = workspace_hash(&dirs.workspace, "created.txt")?;
    let count_after_first = total_txn_count(&engine)?;
    let rollback_row_first = engine
        .db()
        .recovery_transaction("txn-rollback")
        .map_err(|err| err.to_string())?;
    let commit_row_first = engine
        .db()
        .recovery_transaction("txn-commit")
        .map_err(|err| err.to_string())?;

    assert_eq!(notes_after_first, Some(sha256_hex(b"old\n")));
    assert_eq!(created_after_first, Some(sha256_hex(b"committed\n")));
    assert_eq!(
        txn_state(&engine, "txn-rollback")?,
        RecoveryTxnState::RolledBack
    );
    assert_eq!(
        txn_state(&engine, "txn-commit")?,
        RecoveryTxnState::Committed
    );

    engine
        .recover_on_startup(300)
        .map_err(|err| err.to_string())?;
    assert_eq!(
        workspace_hash(&dirs.workspace, "notes.txt")?,
        notes_after_first
    );
    assert_eq!(
        workspace_hash(&dirs.workspace, "created.txt")?,
        created_after_first
    );
    assert_eq!(total_txn_count(&engine)?, count_after_first);
    assert_eq!(
        engine
            .db()
            .recovery_transaction("txn-rollback")
            .map_err(|err| err.to_string())?,
        rollback_row_first
    );
    assert_eq!(
        engine
            .db()
            .recovery_transaction("txn-commit")
            .map_err(|err| err.to_string())?,
        commit_row_first
    );
    assert_eq!(count_after_first, 2);
    Ok(())
}
