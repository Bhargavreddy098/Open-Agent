use super::{
    BTreeSet, COPY_BUFFER_BYTES, Digest, ED25519, File, MAX_CHANNEL_LEN, MAX_FILE_NAME_LEN,
    MAX_KEY_ID_LEN, MAX_SIGNED_AT_LEN, MAX_URL_LEN, ManifestSignature, Path, Read, Sha256,
    SignedUpdateManifest, TrustedUpdateKeys, UnparsedPublicKey, UpdateError, UpdateManifest,
    UpdatePolicy, Value, VerifiedUpdate,
};

/// Canonical JSON serialization with sorted object keys and no insignificant whitespace.
pub fn canonical_json_bytes(value: &Value) -> Result<Vec<u8>, UpdateError> {
    let mut out = Vec::new();
    write_canonical_json(value, &mut out)?;
    Ok(out)
}

fn write_canonical_json(value: &Value, out: &mut Vec<u8>) -> Result<(), UpdateError> {
    match value {
        Value::Null => out.extend_from_slice(b"null"),
        Value::Bool(flag) => out.extend_from_slice(if *flag { b"true" } else { b"false" }),
        Value::Number(number) => out.extend_from_slice(number.to_string().as_bytes()),
        Value::String(text) => {
            let encoded = serde_json::to_string(text)
                .map_err(|err| UpdateError::InvalidJson(format!("encode string: {err}")))?;
            out.extend_from_slice(encoded.as_bytes());
        }
        Value::Array(items) => {
            out.push(b'[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(b',');
                }
                write_canonical_json(item, out)?;
            }
            out.push(b']');
        }
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort_unstable();
            out.push(b'{');
            for (index, key) in keys.iter().enumerate() {
                if index > 0 {
                    out.push(b',');
                }
                let encoded_key = serde_json::to_string(key.as_str())
                    .map_err(|err| UpdateError::InvalidJson(format!("encode key: {err}")))?;
                out.extend_from_slice(encoded_key.as_bytes());
                out.push(b':');
                let item = map.get(key.as_str()).ok_or_else(|| {
                    UpdateError::InvalidJson(
                        "missing object key during canonicalization".to_owned(),
                    )
                })?;
                write_canonical_json(item, out)?;
            }
            out.push(b'}');
        }
    }
    Ok(())
}

/// Encodes bytes as lowercase hex.
pub fn hex_encode(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len().saturating_mul(2));
    for &byte in bytes {
        out.push(char::from(DIGITS[usize::from(byte >> 4)]));
        out.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    out
}

/// Decodes a hex string (either case) into bytes.
pub fn hex_decode(raw: &str) -> Result<Vec<u8>, UpdateError> {
    let bytes = raw.as_bytes();
    if bytes.len() % 2 != 0 {
        return Err(UpdateError::InvalidHex(format!(
            "odd hex length {}",
            bytes.len()
        )));
    }
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.chunks_exact(2) {
        let Some(high) = hex_nibble(pair[0]) else {
            return Err(UpdateError::InvalidHex("non-hex character".to_owned()));
        };
        let Some(low) = hex_nibble(pair[1]) else {
            return Err(UpdateError::InvalidHex("non-hex character".to_owned()));
        };
        out.push((high << 4) | low);
    }
    Ok(out)
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Returns the lowercase hex SHA-256 digest of `bytes`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    hex_encode(&digest[..])
}

pub(super) fn validate_channel(channel: &str) -> Result<(), UpdateError> {
    if channel.is_empty() || channel.len() > MAX_CHANNEL_LEN {
        return Err(UpdateError::InvalidManifest(format!(
            "channel must be 1..={MAX_CHANNEL_LEN} characters"
        )));
    }
    if !channel
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
    {
        return Err(UpdateError::InvalidManifest(
            "channel must contain only ASCII letters, digits, '-', '_', or '.'".to_owned(),
        ));
    }
    Ok(())
}

pub(super) fn validate_artifact_url(url: &str) -> Result<(), UpdateError> {
    if url.is_empty() || url.len() > MAX_URL_LEN {
        return Err(UpdateError::InvalidManifest(format!(
            "artifact_url must be 1..={MAX_URL_LEN} characters"
        )));
    }
    if !url.starts_with("https://") || url.len() <= "https://".len() {
        return Err(UpdateError::InvalidManifest(
            "artifact_url must be an https:// URL".to_owned(),
        ));
    }
    if !url.bytes().all(|byte| byte.is_ascii_graphic()) {
        return Err(UpdateError::InvalidManifest(
            "artifact_url must be printable ASCII without whitespace".to_owned(),
        ));
    }
    Ok(())
}

pub(super) fn validate_artifact_file_name(name: &str) -> Result<(), UpdateError> {
    if name.is_empty() || name.len() > MAX_FILE_NAME_LEN {
        return Err(UpdateError::InvalidManifest(format!(
            "artifact_file_name must be 1..={MAX_FILE_NAME_LEN} characters"
        )));
    }
    if name == "." || name == ".." || name.starts_with('.') || name.ends_with('.') {
        return Err(UpdateError::InvalidManifest(
            "artifact_file_name must be a plain file name".to_owned(),
        ));
    }
    if !name
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'))
    {
        return Err(UpdateError::InvalidManifest(
            "artifact_file_name must contain only ASCII letters, digits, '.', '-', or '_'"
                .to_owned(),
        ));
    }
    if !name.bytes().any(|byte| byte.is_ascii_alphanumeric()) {
        return Err(UpdateError::InvalidManifest(
            "artifact_file_name must contain an alphanumeric character".to_owned(),
        ));
    }
    let stem = name.split('.').next().unwrap_or(name).to_ascii_lowercase();
    if is_reserved_windows_name(&stem) {
        return Err(UpdateError::InvalidManifest(
            "artifact_file_name uses a reserved device name".to_owned(),
        ));
    }
    Ok(())
}

fn is_reserved_windows_name(stem: &str) -> bool {
    matches!(stem, "con" | "prn" | "aux" | "nul")
        || stem
            .strip_prefix("com")
            .or_else(|| stem.strip_prefix("lpt"))
            .is_some_and(|suffix| {
                suffix.len() == 1 && suffix.bytes().all(|b| (b'1'..=b'9').contains(&b))
            })
}

pub(super) fn validate_sha256_hex(raw: &str) -> Result<(), UpdateError> {
    if raw.len() != 64
        || !raw
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err(UpdateError::InvalidManifest(
            "artifact_sha256 must be 64 lowercase hex characters".to_owned(),
        ));
    }
    Ok(())
}

pub(super) fn validate_signed_at(raw: &str) -> Result<(), UpdateError> {
    if raw.is_empty() || raw.len() > MAX_SIGNED_AT_LEN {
        return Err(UpdateError::InvalidManifest(format!(
            "signed_at must be 1..={MAX_SIGNED_AT_LEN} characters"
        )));
    }
    if !raw.bytes().all(|byte| byte.is_ascii_graphic()) {
        return Err(UpdateError::InvalidManifest(
            "signed_at must be printable ASCII without whitespace".to_owned(),
        ));
    }
    Ok(())
}

pub(super) fn validate_key_id(key_id: &str) -> Result<(), UpdateError> {
    if key_id.is_empty() || key_id.len() > MAX_KEY_ID_LEN {
        return Err(UpdateError::InvalidManifest(format!(
            "signature key_id must be 1..={MAX_KEY_ID_LEN} characters"
        )));
    }
    if !key_id.bytes().all(|byte| {
        byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b':' | b'@')
    }) {
        return Err(UpdateError::InvalidManifest(
            "signature key_id contains invalid characters".to_owned(),
        ));
    }
    Ok(())
}

pub(super) fn validate_signatures(signatures: &[ManifestSignature]) -> Result<(), UpdateError> {
    let mut seen = BTreeSet::new();
    for signature in signatures {
        signature.validate()?;
        if !seen.insert(signature.key_id.as_str()) {
            return Err(UpdateError::InvalidManifest(format!(
                "duplicate signature for key `{}`",
                signature.key_id
            )));
        }
    }
    Ok(())
}

/// Verifies that at least one signature validates under a pinned key.
///
/// Unknown key ids are ignored so manifests may carry signatures for keys a
/// client has not pinned yet. Returns the key id of the matching signature.
pub fn verify_manifest_signatures(
    signed: &SignedUpdateManifest,
    trusted_keys: &TrustedUpdateKeys,
) -> Result<String, UpdateError> {
    signed.manifest.validate()?;
    validate_signatures(&signed.signatures)?;
    if signed.signatures.is_empty() {
        return Err(UpdateError::UnsignedManifest);
    }
    let payload = signed.signed_payload()?;
    let mut attempted = Vec::new();
    for signature in &signed.signatures {
        let Some(public_key) = trusted_keys.get(&signature.key_id) else {
            continue;
        };
        attempted.push(signature.key_id.clone());
        let signature_bytes = signature.signature_bytes()?;
        let verifier = UnparsedPublicKey::new(&ED25519, public_key.as_slice());
        if verifier.verify(&payload[..], &signature_bytes[..]).is_ok() {
            return Ok(signature.key_id.clone());
        }
    }
    if attempted.is_empty() {
        Err(UpdateError::NoTrustedSignature)
    } else {
        Err(UpdateError::SignatureVerificationFailed { key_ids: attempted })
    }
}

/// Verifies signatures, channel, version ordering, minimum version, and rollback nonce.
///
/// Signature verification happens before trusting any manifest field for policy
/// checks. Rejects unsigned or tampered manifests, wrong channels, downgrades
/// (`target <= current`), target versions below `minimum_version`, and missing or
/// mismatched rollback nonces when policy requires one.
pub fn verify_signed_manifest(
    signed: &SignedUpdateManifest,
    trusted_keys: &TrustedUpdateKeys,
    policy: &UpdatePolicy<'_>,
) -> Result<VerifiedUpdate, UpdateError> {
    let verified_key_id = verify_manifest_signatures(signed, trusted_keys)?;
    let manifest = &signed.manifest;
    if manifest.channel != policy.channel {
        return Err(UpdateError::WrongChannel {
            expected: policy.channel.to_owned(),
            actual: manifest.channel.clone(),
        });
    }
    if manifest.version <= *policy.current_version {
        return Err(UpdateError::Downgrade {
            current: *policy.current_version,
            target: manifest.version,
        });
    }
    if manifest.version < manifest.minimum_version {
        return Err(UpdateError::BelowMinimumVersion {
            version: manifest.version,
            minimum_version: manifest.minimum_version,
        });
    }
    if let Some(expected) = policy.rollback_nonce {
        match &manifest.rollback_protection {
            Some(protection) if protection.nonce == expected => {}
            Some(protection) => {
                return Err(UpdateError::RollbackNonceMismatch {
                    expected: expected.to_owned(),
                    actual: protection.nonce.clone(),
                });
            }
            None => return Err(UpdateError::RollbackNonceMissing),
        }
    }
    Ok(VerifiedUpdate {
        manifest: manifest.clone(),
        verified_key_id,
    })
}

/// Computes the SHA-256 of `artifact` and requires it to match the manifest hash.
pub fn verify_artifact_bytes(
    manifest: &UpdateManifest,
    artifact: &[u8],
) -> Result<(), UpdateError> {
    let expected = manifest.artifact_sha256_bytes()?;
    let actual = Sha256::digest(artifact);
    if actual[..] != expected[..] {
        return Err(UpdateError::ArtifactHashMismatch {
            expected: hex_encode(&expected),
            actual: hex_encode(&actual[..]),
        });
    }
    Ok(())
}

/// Computes the SHA-256 of the file at `path` and requires it to match the manifest hash.
pub fn verify_artifact_file(manifest: &UpdateManifest, path: &Path) -> Result<(), UpdateError> {
    let expected = manifest.artifact_sha256_bytes()?;
    let actual = compute_file_sha256(path)?;
    if actual != expected {
        return Err(UpdateError::ArtifactHashMismatch {
            expected: hex_encode(&expected),
            actual: hex_encode(&actual),
        });
    }
    Ok(())
}

pub(super) fn compute_file_sha256(path: &Path) -> Result<[u8; 32], UpdateError> {
    let mut file = File::open(path)
        .map_err(|err| UpdateError::Io(format!("failed to open {}: {err}", path.display())))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; COPY_BUFFER_BYTES];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|err| UpdateError::Io(format!("failed to read {}: {err}", path.display())))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    let digest = hasher.finalize();
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest[..]);
    Ok(out)
}
