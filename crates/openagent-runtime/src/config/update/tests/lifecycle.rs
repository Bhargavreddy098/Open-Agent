use super::*;

#[test]
fn rejects_missing_or_mismatched_rollback_nonce() -> Result<(), UpdateError> {
    let key = TestKey::generate("release-2026")?;
    let trusted = keys_map(&[&key]);
    let artifact = b"release-binary";
    let manifest = test_manifest("2.0.0", "1.0.0", "stable", artifact, "app.exe")?;
    let bytes = signed_bytes(&manifest, &[&key])?;
    let current = ReleaseVersion::parse("1.0.0")?;
    let wrong_nonce = UpdatePolicy::new(&current, "stable").with_rollback_nonce("nonce-2");
    assert_eq!(
        parse_and_verify(&bytes, &trusted, &wrong_nonce),
        Err(UpdateError::RollbackNonceMismatch {
            expected: "nonce-2".to_owned(),
            actual: "nonce-1".to_owned(),
        })
    );

    let mut without_nonce = manifest;
    without_nonce.rollback_protection = None;
    let bytes = signed_bytes(&without_nonce, &[&key])?;
    let required = UpdatePolicy::new(&current, "stable").with_rollback_nonce("nonce-1");
    assert_eq!(
        parse_and_verify(&bytes, &trusted, &required),
        Err(UpdateError::RollbackNonceMissing)
    );
    assert!(parse_and_verify(&bytes, &trusted, &UpdatePolicy::new(&current, "stable")).is_ok());
    Ok(())
}

#[test]
fn accepts_overlapping_rotation_signatures_and_rejects_retired_key() -> Result<(), UpdateError> {
    let old_key = TestKey::generate("release-2025")?;
    let new_key = TestKey::generate("release-2026")?;
    let artifact = b"release-binary-2.0.0";
    let manifest = test_manifest("2.0.0", "1.0.0", "stable", artifact, "app.exe")?;
    let overlapping = signed_bytes(&manifest, &[&new_key, &old_key])?;
    let old_only = signed_bytes(&manifest, &[&old_key])?;
    let current = ReleaseVersion::parse("1.0.0")?;
    let policy = UpdatePolicy::new(&current, "stable").with_rollback_nonce("nonce-1");

    let old_keys = keys_map(&[&old_key]);
    let new_keys = keys_map(&[&new_key]);
    let both_keys = keys_map(&[&old_key, &new_key]);

    let via_old = parse_and_verify(&overlapping, &old_keys, &policy)?;
    assert_eq!(via_old.verified_key_id(), "release-2025");
    let via_new = parse_and_verify(&overlapping, &new_keys, &policy)?;
    assert_eq!(via_new.verified_key_id(), "release-2026");
    let via_both = parse_and_verify(&overlapping, &both_keys, &policy)?;
    assert_eq!(via_both.verified_key_id(), "release-2026");

    assert!(parse_and_verify(&old_only, &old_keys, &policy).is_ok());
    assert_eq!(
        parse_and_verify(&old_only, &new_keys, &policy).map(|_| ()),
        Err(UpdateError::NoTrustedSignature)
    );
    assert!(parse_and_verify(&overlapping, &new_keys, &policy).is_ok());
    Ok(())
}

#[test]
fn interrupted_staging_leaves_active_version_unchanged() -> Result<(), UpdateError> {
    let dir = TestDir::new("interrupted-staging")?;
    let key = TestKey::generate("release-2026")?;
    let trusted = keys_map(&[&key]);
    let artifact_v1 = b"version-one-binary";
    let manifest_v1 = test_manifest("1.0.0", "1.0.0", "stable", artifact_v1, "app.exe")?;
    let bytes_v1 = signed_bytes(&manifest_v1, &[&key])?;
    let zero = ReleaseVersion::parse("0.9.0")?;
    let policy_v1 = UpdatePolicy::new(&zero, "stable").with_rollback_nonce("nonce-1");
    let verified_v1 = parse_and_verify(&bytes_v1, &trusted, &policy_v1)?;
    stage_update(&dir.path, &verified_v1, artifact_v1)?;
    let active_v1 = activate_staged_update(&dir.path)?;
    assert_eq!(active_v1.version, ReleaseVersion::parse("1.0.0")?);
    assert_eq!(
        fs::read(active_artifact_path(&dir.path, &active_v1)?)?,
        artifact_v1.to_vec()
    );
    assert!(read_update_journal(&dir.path)?.is_none());

    let artifact_v2 = b"version-two-binary";
    let manifest_v2 = test_manifest("2.0.0", "1.0.0", "stable", artifact_v2, "app.exe")?;
    let bytes_v2 = signed_bytes(&manifest_v2, &[&key])?;
    let current = ReleaseVersion::parse("1.0.0")?;
    let policy_v2 = UpdatePolicy::new(&current, "stable").with_rollback_nonce("nonce-1");
    let verified_v2 = parse_and_verify(&bytes_v2, &trusted, &policy_v2)?;
    let staged_v2 = stage_update(&dir.path, &verified_v2, artifact_v2)?;
    assert_eq!(read_active_version(&dir.path)?, Some(active_v1.clone()));
    let journal = read_update_journal(&dir.path)?
        .ok_or_else(|| UpdateError::InvalidJournal("expected staged journal".to_owned()))?;
    assert_eq!(journal.state, UpdateJournalState::Staged);

    let report = recover_update(&dir.path)?;
    assert_eq!(
        report,
        UpdateRecoveryReport::RolledBackStaging {
            target_version: ReleaseVersion::parse("2.0.0")?,
        }
    );
    assert_eq!(read_active_version(&dir.path)?, Some(active_v1.clone()));
    assert!(!staged_v2.staged_path.exists());
    assert!(read_update_journal(&dir.path)?.is_none());
    assert_eq!(
        fs::read(active_artifact_path(&dir.path, &active_v1)?)?,
        artifact_v1.to_vec()
    );
    Ok(())
}

#[test]
fn interrupted_activation_rolls_back_and_recovery_is_idempotent() -> Result<(), UpdateError> {
    let dir = TestDir::new("interrupted-activation")?;
    let key = TestKey::generate("release-2026")?;
    let trusted = keys_map(&[&key]);
    let artifact_v1 = b"version-one-binary";
    let manifest_v1 = test_manifest("1.0.0", "1.0.0", "stable", artifact_v1, "app.exe")?;
    let bytes_v1 = signed_bytes(&manifest_v1, &[&key])?;
    let zero = ReleaseVersion::parse("0.9.0")?;
    let policy_v1 = UpdatePolicy::new(&zero, "stable").with_rollback_nonce("nonce-1");
    let verified_v1 = parse_and_verify(&bytes_v1, &trusted, &policy_v1)?;
    stage_update(&dir.path, &verified_v1, artifact_v1)?;
    let active_v1 = activate_staged_update(&dir.path)?;

    let artifact_v2 = b"version-two-binary";
    let manifest_v2 = test_manifest("2.0.0", "1.0.0", "stable", artifact_v2, "app.exe")?;
    let bytes_v2 = signed_bytes(&manifest_v2, &[&key])?;
    let current = ReleaseVersion::parse("1.0.0")?;
    let policy_v2 = UpdatePolicy::new(&current, "stable").with_rollback_nonce("nonce-1");
    let verified_v2 = parse_and_verify(&bytes_v2, &trusted, &policy_v2)?;
    stage_update(&dir.path, &verified_v2, artifact_v2)?;

    let mut journal = read_update_journal(&dir.path)?
        .ok_or_else(|| UpdateError::InvalidJournal("expected staged journal".to_owned()))?;
    journal.state = UpdateJournalState::Activating;
    write_journal(&dir.path, &journal)?;
    let target = ReleaseVersion::parse("2.0.0")?;
    let partial_dir = version_dir(&dir.path, &target);
    fs::create_dir_all(&partial_dir)?;
    fs::write(partial_dir.join("app.exe"), b"partial")?;
    let crashed_active = ActiveVersionRecord {
        schema_version: UPDATE_STATE_SCHEMA_VERSION,
        version: target,
        artifact_file_name: "app.exe".to_owned(),
        artifact_sha256: sha256_hex(b"partial"),
    };
    write_active_record(&dir.path, &crashed_active)?;

    assert_eq!(
        recover_update(&dir.path)?,
        UpdateRecoveryReport::RolledBackActivation {
            target_version: ReleaseVersion::parse("2.0.0")?,
            restored_version: Some(ReleaseVersion::parse("1.0.0")?),
        }
    );
    assert_eq!(read_active_version(&dir.path)?, Some(active_v1.clone()));
    assert!(!partial_dir.exists());
    assert!(!staging_version_dir(&dir.path, &ReleaseVersion::parse("2.0.0")?).exists());
    assert!(read_update_journal(&dir.path)?.is_none());
    assert_eq!(
        fs::read(active_artifact_path(&dir.path, &active_v1)?)?,
        artifact_v1.to_vec()
    );

    assert_eq!(recover_update(&dir.path)?, UpdateRecoveryReport::NoJournal);
    assert_eq!(recover_update(&dir.path)?, UpdateRecoveryReport::NoJournal);
    assert_eq!(read_active_version(&dir.path)?, Some(active_v1));
    Ok(())
}

#[test]
fn recovery_completes_activated_cleanup_idempotently() -> Result<(), UpdateError> {
    let dir = TestDir::new("activated-cleanup")?;
    let artifact_v2 = b"version-two-binary";
    let target = ReleaseVersion::parse("2.0.0")?;
    let record = ActiveVersionRecord {
        schema_version: UPDATE_STATE_SCHEMA_VERSION,
        version: target,
        artifact_file_name: "app.exe".to_owned(),
        artifact_sha256: sha256_hex(artifact_v2),
    };
    write_active_record(&dir.path, &record)?;
    let staging_dir = staging_version_dir(&dir.path, &target);
    fs::create_dir_all(&staging_dir)?;
    fs::write(staging_dir.join("app.exe"), artifact_v2)?;
    let journal = UpdateJournal {
        schema_version: UPDATE_STATE_SCHEMA_VERSION,
        state: UpdateJournalState::Activated,
        target_version: target,
        artifact_file_name: "app.exe".to_owned(),
        artifact_sha256: sha256_hex(artifact_v2),
        previous_active: None,
    };
    write_journal(&dir.path, &journal)?;

    assert_eq!(
        recover_update(&dir.path)?,
        UpdateRecoveryReport::CompletedActivationCleanup {
            active_version: Some(target),
        }
    );
    assert!(!staging_dir.exists());
    assert!(read_update_journal(&dir.path)?.is_none());
    assert_eq!(read_active_version(&dir.path)?, Some(record));
    assert_eq!(recover_update(&dir.path)?, UpdateRecoveryReport::NoJournal);
    Ok(())
}
