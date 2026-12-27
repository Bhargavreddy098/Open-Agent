use super::*;

#[test]
fn duplicate_txn_id_is_rejected() -> Result<(), String> {
    let (_dirs, mut engine) = setup("duplicate")?;
    engine
        .begin("txn-dup", "apply", 100)
        .map_err(|err| err.to_string())?;
    let error = engine
        .begin("txn-dup", "apply", 101)
        .err()
        .ok_or_else(|| "duplicate txn id should fail".to_owned())?;
    match error {
        RecoveryError::Db(SqliteError::DuplicateTxnId { txn_id }) => {
            assert_eq!(txn_id, "txn-dup");
        }
        other => return Err(format!("unexpected duplicate error: {other}")),
    }
    assert_eq!(txn_state(&engine, "txn-dup")?, RecoveryTxnState::Prepared);

    engine
        .recover_on_startup(102)
        .map_err(|err| err.to_string())?;
    assert_eq!(txn_state(&engine, "txn-dup")?, RecoveryTxnState::RolledBack);
    let reused = engine
        .begin("txn-dup", "apply", 103)
        .err()
        .ok_or_else(|| "reused txn id should fail".to_owned())?;
    assert!(matches!(
        reused,
        RecoveryError::Db(SqliteError::DuplicateTxnId { .. })
    ));
    Ok(())
}

#[test]
fn rollback_removes_created_file_and_restores_deleted_file() -> Result<(), String> {
    let (dirs, mut engine) = setup("create-delete")?;
    let obsolete_bytes = b"keep me intact\n";
    write_workspace(&dirs.workspace, "obsolete.txt", obsolete_bytes)?;
    assert_eq!(read_workspace(&dirs.workspace, "created.txt")?, None);

    engine
        .begin("txn-files", "apply", 100)
        .map_err(|err| err.to_string())?;
    engine
        .stage_write("txn-files", "created.txt", b"fresh file\n")
        .map_err(|err| err.to_string())?;
    engine
        .stage_delete("txn-files", "obsolete.txt")
        .map_err(|err| err.to_string())?;
    engine
        .mark_files_staged("txn-files", 110)
        .map_err(|err| err.to_string())?;
    engine
        .apply_files("txn-files", 120)
        .map_err(|err| err.to_string())?;
    assert_eq!(
        read_workspace(&dirs.workspace, "created.txt")?,
        Some(b"fresh file\n".to_vec())
    );
    assert_eq!(read_workspace(&dirs.workspace, "obsolete.txt")?, None);

    let outcome = engine
        .rollback("txn-files", 130)
        .map_err(|err| err.to_string())?;
    assert_eq!(
        outcome,
        RecoveryOutcome::RolledBack {
            txn_id: "txn-files".to_owned()
        }
    );
    assert_eq!(
        txn_state(&engine, "txn-files")?,
        RecoveryTxnState::RolledBack
    );
    assert_eq!(read_workspace(&dirs.workspace, "created.txt")?, None);
    let restored = read_workspace(&dirs.workspace, "obsolete.txt")?
        .ok_or_else(|| "deleted file was not restored".to_owned())?;
    assert_eq!(sha256_hex(&restored), sha256_hex(obsolete_bytes));
    assert!(!txn_dirs_exist(&dirs, "txn-files"));
    Ok(())
}

#[test]
fn manifest_rejects_invalid_paths() {
    let invalid_paths = [
        "",
        "/absolute.txt",
        "\\rooted.txt",
        "\\\\server\\share\\file.txt",
        "//server/share/file.txt",
        "C:/drive.txt",
        "C:drive.txt",
        "a/../escape.txt",
        "./dot.txt",
        "a/./b.txt",
        "a//b.txt",
        "dir/",
        "bad\0path.txt",
        "a:b.txt",
    ];
    for path in invalid_paths {
        let manifest = RecoveryManifest {
            files: vec![RecoveryFileEntry {
                path: path.to_owned(),
                kind: RecoveryFileKind::Write,
                before_sha256: None,
                after_sha256: Some(sha256_hex(b"data")),
                staged_name: Some("0000.staged".to_owned()),
                backup_name: None,
            }],
        };
        assert!(
            manifest.validate().is_err(),
            "path '{path}' should be rejected"
        );
    }
    let valid = RecoveryManifest {
        files: vec![RecoveryFileEntry {
            path: "dir/sub/file.txt".to_owned(),
            kind: RecoveryFileKind::Write,
            before_sha256: None,
            after_sha256: Some(sha256_hex(b"data")),
            staged_name: Some("0000.staged".to_owned()),
            backup_name: None,
        }],
    };
    assert!(valid.validate().is_ok());
}

#[test]
fn invalid_stored_manifest_is_rejected_on_load() -> Result<(), String> {
    let (_dirs, mut engine) = setup("invalid-manifest")?;
    let manifest = RecoveryManifest {
        files: vec![RecoveryFileEntry {
            path: "../escape.txt".to_owned(),
            kind: RecoveryFileKind::Write,
            before_sha256: None,
            after_sha256: Some(sha256_hex(b"data")),
            staged_name: Some("0000.staged".to_owned()),
            backup_name: None,
        }],
    };
    let json = serde_json::to_string(&manifest).map_err(|err| err.to_string())?;
    let txn = RecoveryTransaction {
        txn_id: "txn-invalid".to_owned(),
        kind: "apply".to_owned(),
        state: RecoveryTxnState::Prepared,
        manifest_json: json,
        created_at: 100,
        updated_at: 100,
    };
    engine
        .db_mut()
        .insert_recovery_transaction(&txn)
        .map_err(|err| err.to_string())?;
    let result = engine.recover_on_startup(110);
    assert!(result.is_err());
    assert_eq!(
        txn_state(&engine, "txn-invalid")?,
        RecoveryTxnState::Prepared
    );
    Ok(())
}
