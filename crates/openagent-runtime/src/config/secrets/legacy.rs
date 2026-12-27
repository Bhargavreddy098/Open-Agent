use super::{
    BTreeMap, DPAPI_MIN_HEADER_LEN, Deserialize, MAX_KEYCHAIN_SECRET_CHARS, Path, Serialize,
};

#[cfg(any(target_os = "windows", test))]
#[derive(Deserialize)]
struct LegacyDpapiEnvelope {
    dpapi: bool,
    payload: String,
}

#[cfg(any(target_os = "windows", test))]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct MigrationMarker {
    pub(super) version: u32,
    pub(super) source_sha256: String,
    pub(super) migrated_count: usize,
    pub(super) completed_at_ms: u64,
}

#[cfg(any(target_os = "windows", test))]
fn decode_base64_char(byte: u8) -> Option<u8> {
    match byte {
        b'A'..=b'Z' => Some(byte - b'A'),
        b'a'..=b'z' => Some(byte - b'a' + 26),
        b'0'..=b'9' => Some(byte - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

#[cfg(any(target_os = "windows", test))]
pub(super) fn decode_base64_strict(input: &str) -> Result<Vec<u8>, String> {
    let bytes = input.as_bytes();
    if bytes.is_empty() {
        return Err("Base64 payload is empty.".to_owned());
    }
    if bytes.len() % 4 != 0 {
        return Err("Base64 payload length is not a multiple of 4.".to_owned());
    }
    let chunk_count = bytes.len() / 4;
    let mut out = Vec::with_capacity(chunk_count * 3);
    for (idx, chunk) in bytes.chunks_exact(4).enumerate() {
        let [b0, b1, b2, b3] = *chunk else {
            return Err("Base64 payload chunk is malformed.".to_owned());
        };
        let is_last = idx + 1 == chunk_count;
        let c0 = decode_base64_char(b0)
            .ok_or_else(|| "Base64 payload contains an invalid character.".to_owned())?;
        let c1 = decode_base64_char(b1)
            .ok_or_else(|| "Base64 payload contains an invalid character.".to_owned())?;
        if b2 == b'=' {
            if !is_last || b3 != b'=' {
                return Err("Base64 payload has misplaced padding.".to_owned());
            }
            if c1 & 0x0F != 0 {
                return Err("Base64 payload has non-canonical padding bits.".to_owned());
            }
            out.push((c0 << 2) | (c1 >> 4));
        } else {
            let c2 = decode_base64_char(b2)
                .ok_or_else(|| "Base64 payload contains an invalid character.".to_owned())?;
            if b3 == b'=' {
                if !is_last {
                    return Err("Base64 payload has misplaced padding.".to_owned());
                }
                if c2 & 0x03 != 0 {
                    return Err("Base64 payload has non-canonical padding bits.".to_owned());
                }
                out.push((c0 << 2) | (c1 >> 4));
                out.push(((c1 & 0x0F) << 4) | (c2 >> 2));
            } else {
                let c3 = decode_base64_char(b3)
                    .ok_or_else(|| "Base64 payload contains an invalid character.".to_owned())?;
                out.push((c0 << 2) | (c1 >> 4));
                out.push(((c1 & 0x0F) << 4) | (c2 >> 2));
                out.push(((c2 & 0x03) << 6) | c3);
            }
        }
    }
    Ok(out)
}

#[cfg(any(target_os = "windows", test))]
pub(super) fn parse_legacy_dpapi_envelope(raw: &[u8]) -> Result<Vec<u8>, String> {
    let envelope: LegacyDpapiEnvelope = serde_json::from_slice(raw)
        .map_err(|_| "Legacy provider-secrets.json envelope is invalid.".to_owned())?;
    if !envelope.dpapi {
        return Err("Legacy provider-secrets.json does not specify dpapi=true.".to_owned());
    }
    if envelope.payload.is_empty() {
        return Err("Legacy provider-secrets.json payload is empty.".to_owned());
    }
    let blob = decode_base64_strict(&envelope.payload)?;
    if blob.len() < DPAPI_MIN_HEADER_LEN {
        return Err("Legacy provider-secrets.json DPAPI blob is too short.".to_owned());
    }
    Ok(blob)
}

#[cfg(any(target_os = "windows", test))]
pub(super) fn parse_decrypted_secret_map(bytes: &[u8]) -> Result<BTreeMap<String, String>, String> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| "Decrypted legacy secret payload is not valid UTF-8.".to_owned())?;
    let raw_map: BTreeMap<String, String> = serde_json::from_str(text)
        .map_err(|_| "Decrypted legacy secret payload is not a JSON string object.".to_owned())?;
    let mut validated = BTreeMap::new();
    for (key, value) in raw_map {
        let clean_key = key.trim();
        if clean_key.is_empty() {
            return Err("Decrypted legacy secret map contains an empty key.".to_owned());
        }
        if clean_key.contains('\n') || clean_key.contains('\r') {
            return Err("Decrypted legacy secret map contains an invalid key.".to_owned());
        }
        let clean_value = value.trim();
        if clean_value.is_empty() {
            continue;
        }
        if clean_value.chars().count() > MAX_KEYCHAIN_SECRET_CHARS {
            return Err(format!(
                "A legacy secret exceeds the OS keychain limit of {MAX_KEYCHAIN_SECRET_CHARS} \
                 characters."
            ));
        }
        validated.insert(clean_key.to_owned(), clean_value.to_owned());
    }
    Ok(validated)
}

#[cfg(any(target_os = "windows", test))]
pub(super) fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    use std::fmt::Write as _;

    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

#[cfg(target_os = "windows")]
pub(super) fn write_migration_backup_and_marker(
    raw_legacy: &[u8],
    backup_path: &Path,
    marker_path: &Path,
    source_sha256: &str,
    migrated_count: usize,
) -> Result<(), String> {
    // Keep the backup strictly DPAPI-encrypted; never write plaintext to disk.
    crate::store::atomic_write_file(backup_path, raw_legacy)
        .map_err(|_| "Could not write encrypted legacy backup file.".to_owned())?;
    let marker = MigrationMarker {
        version: 1,
        source_sha256: source_sha256.to_owned(),
        migrated_count,
        completed_at_ms: crate::store::now_ms(),
    };
    let marker_bytes = serde_json::to_vec_pretty(&marker)
        .map_err(|_| "Could not serialize credentials migration marker.".to_owned())?;
    crate::store::atomic_write_file(marker_path, &marker_bytes)
        .map_err(|_| "Could not write credentials migration marker.".to_owned())?;
    Ok(())
}
