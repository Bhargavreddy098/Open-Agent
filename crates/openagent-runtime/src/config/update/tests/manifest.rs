use super::*;
use crate::update::journal::staging_root;

#[test]
fn accepts_valid_signed_manifest() -> Result<(), UpdateError> {
    let key = TestKey::generate("release-2026")?;
    let trusted = keys_map(&[&key]);
    let artifact = b"release-binary-2.0.0";
    let manifest = test_manifest("2.0.0", "1.0.0", "stable", artifact, "app.exe")?;
    let bytes = signed_bytes(&manifest, &[&key])?;
    let current = ReleaseVersion::parse("1.0.0")?;
    let policy = UpdatePolicy::new(&current, "stable").with_rollback_nonce("nonce-1");
    let verified = parse_and_verify(&bytes, &trusted, &policy)?;
    assert_eq!(verified.manifest(), &manifest);
    assert_eq!(verified.verified_key_id(), "release-2026");
    verify_artifact_bytes(verified.manifest(), artifact)?;
    Ok(())
}

#[test]
fn canonical_signed_payload_is_sorted_and_stable() -> Result<(), UpdateError> {
    let artifact = b"abc";
    let manifest = test_manifest("2.0.0", "1.0.0", "stable", artifact, "app.exe")?;
    let payload = manifest.signed_payload()?;
    let text = String::from_utf8(payload.clone())
        .map_err(|err| UpdateError::InvalidJson(err.to_string()))?;
    assert!(text.starts_with("{\"artifact_file_name\":\"app.exe\",\"artifact_sha256\":"));
    let value = parse_json_value(&payload)?;
    assert_eq!(canonical_json_bytes(&value)?, payload);
    let other_key = TestKey::generate("release-2026")?;
    let reparsed = SignedUpdateManifest::parse(&signed_bytes(&manifest, &[&other_key])?)?;
    assert_eq!(reparsed.signed_payload()?, payload);
    Ok(())
}

#[test]
fn rejects_unsigned_and_tampered_manifest() -> Result<(), UpdateError> {
    let key = TestKey::generate("release-2026")?;
    let trusted = keys_map(&[&key]);
    let artifact = b"release-binary-2.0.0";
    let manifest = test_manifest("2.0.0", "1.0.0", "stable", artifact, "app.exe")?;
    let current = ReleaseVersion::parse("1.0.0")?;
    let policy = UpdatePolicy::new(&current, "stable").with_rollback_nonce("nonce-1");

    let unsigned = SignedUpdateManifest {
        manifest: manifest.clone(),
        signatures: Vec::new(),
    };
    assert_eq!(
        verify_signed_manifest(&unsigned, &trusted, &policy),
        Err(UpdateError::UnsignedManifest)
    );

    let bytes = signed_bytes(&manifest, &[&key])?;
    assert!(parse_and_verify(&bytes, &trusted, &policy).is_ok());

    let mut value = parse_json_value(&bytes)?;
    let object = value
        .as_object_mut()
        .ok_or_else(|| UpdateError::InvalidSchema("test manifest is not an object".to_owned()))?;
    object.insert("version".to_owned(), Value::String("9.9.9".to_owned()));
    let tampered = to_json_bytes(&value)?;
    assert!(matches!(
        parse_and_verify(&tampered, &trusted, &policy),
        Err(UpdateError::SignatureVerificationFailed { .. })
    ));

    let mut bad_scheme = parse_json_value(&bytes)?;
    let object = bad_scheme
        .as_object_mut()
        .ok_or_else(|| UpdateError::InvalidSchema("test manifest is not an object".to_owned()))?;
    object.insert("schema_version".to_owned(), Value::from(2));
    let bad_scheme_bytes = to_json_bytes(&bad_scheme)?;
    assert_eq!(
        SignedUpdateManifest::parse(&bad_scheme_bytes),
        Err(UpdateError::UnsupportedSchemaVersion(2))
    );
    Ok(())
}

#[test]
fn rejects_tampered_artifact_before_staging() -> Result<(), UpdateError> {
    let dir = TestDir::new("artifact")?;
    let key = TestKey::generate("release-2026")?;
    let trusted = keys_map(&[&key]);
    let artifact = b"release-binary-2.0.0";
    let manifest = test_manifest("2.0.0", "1.0.0", "stable", artifact, "app.exe")?;
    let bytes = signed_bytes(&manifest, &[&key])?;
    let current = ReleaseVersion::parse("1.0.0")?;
    let policy = UpdatePolicy::new(&current, "stable").with_rollback_nonce("nonce-1");
    let verified = parse_and_verify(&bytes, &trusted, &policy)?;

    assert!(matches!(
        verify_artifact_bytes(verified.manifest(), b"tampered"),
        Err(UpdateError::ArtifactHashMismatch { .. })
    ));
    assert!(matches!(
        stage_update(&dir.path, &verified, b"tampered"),
        Err(UpdateError::ArtifactHashMismatch { .. })
    ));
    assert!(read_update_journal(&dir.path)?.is_none());
    assert!(read_active_version(&dir.path)?.is_none());
    assert!(!staging_root(&dir.path).exists());

    let source = dir.path.join("download.bin");
    fs::write(&source, b"tampered")?;
    assert!(matches!(
        verify_artifact_file(verified.manifest(), &source),
        Err(UpdateError::ArtifactHashMismatch { .. })
    ));
    assert!(matches!(
        stage_update_from_file(&dir.path, &verified, &source),
        Err(UpdateError::ArtifactHashMismatch { .. })
    ));
    assert!(read_update_journal(&dir.path)?.is_none());
    assert!(!staging_root(&dir.path).exists());
    Ok(())
}

#[test]
fn stages_verified_file() -> Result<(), UpdateError> {
    let dir = TestDir::new("stage-file")?;
    let key = TestKey::generate("release-2026")?;
    let trusted = keys_map(&[&key]);
    let artifact = b"release file bytes";
    let manifest = test_manifest("2.0.0", "1.0.0", "stable", artifact, "app.exe")?;
    let bytes = signed_bytes(&manifest, &[&key])?;
    let current = ReleaseVersion::parse("1.0.0")?;
    let policy = UpdatePolicy::new(&current, "stable").with_rollback_nonce("nonce-1");
    let verified = parse_and_verify(&bytes, &trusted, &policy)?;
    let source = dir.path.join("download.bin");
    fs::write(&source, artifact)?;
    let staged = stage_update_from_file(&dir.path, &verified, &source)?;
    assert_eq!(fs::read(&staged.staged_path)?, artifact.to_vec());
    assert!(read_active_version(&dir.path)?.is_none());
    let journal = read_update_journal(&dir.path)?
        .ok_or_else(|| UpdateError::InvalidJournal("expected journal after staging".to_owned()))?;
    assert_eq!(journal.state, UpdateJournalState::Staged);
    Ok(())
}

#[test]
fn rejects_downgrade() -> Result<(), UpdateError> {
    let key = TestKey::generate("release-2026")?;
    let trusted = keys_map(&[&key]);
    let artifact = b"release-binary";
    let current = ReleaseVersion::parse("2.0.0")?;
    let policy = UpdatePolicy::new(&current, "stable").with_rollback_nonce("nonce-1");
    for target in ["2.0.0", "1.9.9"] {
        let manifest = test_manifest(target, "1.0.0", "stable", artifact, "app.exe")?;
        let bytes = signed_bytes(&manifest, &[&key])?;
        let result = parse_and_verify(&bytes, &trusted, &policy);
        assert_eq!(
            result,
            Err(UpdateError::Downgrade {
                current,
                target: ReleaseVersion::parse(target)?,
            })
        );
    }
    Ok(())
}

#[test]
fn rejects_version_below_minimum_version() -> Result<(), UpdateError> {
    let key = TestKey::generate("release-2026")?;
    let trusted = keys_map(&[&key]);
    let artifact = b"release-binary";
    let manifest = test_manifest("1.5.0", "2.0.0", "stable", artifact, "app.exe")?;
    let bytes = signed_bytes(&manifest, &[&key])?;
    let current = ReleaseVersion::parse("1.0.0")?;
    let policy = UpdatePolicy::new(&current, "stable").with_rollback_nonce("nonce-1");
    assert_eq!(
        parse_and_verify(&bytes, &trusted, &policy),
        Err(UpdateError::BelowMinimumVersion {
            version: ReleaseVersion::parse("1.5.0")?,
            minimum_version: ReleaseVersion::parse("2.0.0")?,
        })
    );
    Ok(())
}

#[test]
fn rejects_wrong_channel() -> Result<(), UpdateError> {
    let key = TestKey::generate("release-2026")?;
    let trusted = keys_map(&[&key]);
    let artifact = b"release-binary";
    let manifest = test_manifest("2.0.0", "1.0.0", "beta", artifact, "app.exe")?;
    let bytes = signed_bytes(&manifest, &[&key])?;
    let current = ReleaseVersion::parse("1.0.0")?;
    let policy = UpdatePolicy::new(&current, "stable").with_rollback_nonce("nonce-1");
    assert_eq!(
        parse_and_verify(&bytes, &trusted, &policy),
        Err(UpdateError::WrongChannel {
            expected: "stable".to_owned(),
            actual: "beta".to_owned(),
        })
    );
    Ok(())
}
