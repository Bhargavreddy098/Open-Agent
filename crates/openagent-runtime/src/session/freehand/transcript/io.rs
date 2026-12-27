//! Transcript file paths, atomic v2 envelope I/O, snapshots, and backups.

use super::super::CORRUPT_BACKUP_SEQ;
use crate::store::atomic_write_file;
use openagent_protocol::policy::InstructionBundle;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) fn transcript_paths(session_dir: &Path) -> (PathBuf, PathBuf) {
    (
        session_dir.join("transcript.json"),
        session_dir.join("transcript.json.bak"),
    )
}

pub(crate) fn atomic_write_bytes(path: &Path, bytes: &[u8]) -> Result<(), String> {
    atomic_write_file(path, bytes)
}

pub(crate) fn unix_timestamp_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

pub(crate) fn unique_timestamped_backup_path(dir: &Path, prefix: &str) -> PathBuf {
    let ts = unix_timestamp_secs();
    let candidate = dir.join(format!("{prefix}.{ts}.json"));
    if !candidate.exists() {
        return candidate;
    }
    let seq = CORRUPT_BACKUP_SEQ.fetch_add(1, Ordering::Relaxed);
    dir.join(format!("{prefix}.{ts}.{seq}.json"))
}

pub(crate) fn backup_corrupt_transcript(path: &Path) -> Result<PathBuf, String> {
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    let backup = unique_timestamped_backup_path(dir, "transcript.corrupt");
    std::fs::copy(path, &backup)
        .map_err(|e| format!("Failed to back up corrupt transcript: {e}"))?;
    Ok(backup)
}

pub(crate) const INSTRUCTION_BUNDLE_FILE: &str = "instruction-bundle.json";
pub(crate) const TRANSCRIPT_V1_BACKUP_FILE: &str = "transcript.json.v1.bak";

pub(crate) fn is_transcript_storage_path(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.starts_with("transcript") && name.contains(".json"))
}

pub(crate) fn transcript_bundle_id(path: &Path) -> String {
    let Some(parent) = path.parent() else {
        return "bundle-session".to_owned();
    };
    std::fs::read_to_string(parent.join(INSTRUCTION_BUNDLE_FILE))
        .ok()
        .and_then(|text| serde_json::from_str::<InstructionBundle>(&text).ok())
        .map_or_else(
            || "bundle-session".to_owned(),
            |bundle| bundle.bundle_id().to_owned(),
        )
}

pub(crate) fn read_transcript_revision(path: &Path) -> u64 {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|existing| crate::instructions::transcript_revision(&existing))
        .unwrap_or(0)
}

pub(crate) fn transcript_envelope_for_disk(path: &Path, value: &Value) -> Value {
    if instructions_is_v2(value) {
        return value.clone();
    }
    let previous_revision = read_transcript_revision(path);
    let bundle_id = transcript_bundle_id(path);
    let conversation: Vec<Value> = crate::instructions::transcript_messages(value)
        .unwrap_or(&[])
        .iter()
        .filter(|message| message.get("role").and_then(Value::as_str) != Some("system"))
        .cloned()
        .collect();
    crate::instructions::new_v2_transcript(
        &bundle_id,
        previous_revision.saturating_add(1).max(1),
        &conversation,
    )
}

pub(crate) fn instructions_is_v2(value: &Value) -> bool {
    crate::instructions::is_v2_transcript(value)
}

pub(crate) fn decode_transcript_storage(value: Value, allow_v1: bool) -> Result<Value, String> {
    if crate::instructions::is_v2_transcript(&value) {
        crate::instructions::validate_v2_envelope(&value)?;
        let messages = crate::instructions::transcript_messages(&value)
            .ok_or_else(|| "transcript v2 envelope is missing messages".to_owned())?;
        crate::instructions::validate_conversation_messages(messages)?;
        return Ok(Value::Array(messages.to_vec()));
    }
    if value.is_array() {
        if allow_v1 {
            return Ok(value);
        }
        return Err(
            "transcript.json must be a format v2 envelope; a bare messages array is not accepted"
                .to_owned(),
        );
    }
    Err("transcript is neither a messages array nor a v2 envelope".to_owned())
}

pub(crate) fn atomic_write_json(path: &Path, value: &Value) -> Result<(), String> {
    let stored = if is_transcript_storage_path(path) {
        transcript_envelope_for_disk(path, value)
    } else {
        value.clone()
    };
    let text = serde_json::to_string_pretty(&stored).map_err(|e| e.to_string())?;
    atomic_write_bytes(path, text.as_bytes())
}

#[cfg(test)]
pub(crate) fn load_transcript(path: &Path) -> Result<Value, String> {
    load_transcript_inner(path, true)
}

pub(crate) fn load_transcript_strict(path: &Path) -> Result<Value, String> {
    load_transcript_inner(path, false)
}

fn load_transcript_inner(path: &Path, allow_v1: bool) -> Result<Value, String> {
    let text =
        std::fs::read_to_string(path).map_err(|e| format!("Failed to read transcript: {e}"))?;
    let value: Value =
        serde_json::from_str(&text).map_err(|e| format!("Invalid transcript JSON: {e}"))?;
    decode_transcript_storage(value, allow_v1)
}

pub(crate) fn snapshot_transcript(
    transcript_path: &Path,
    backup_path: &Path,
) -> Result<(), String> {
    let bytes = std::fs::read(transcript_path)
        .map_err(|e| format!("Failed to snapshot transcript: {e}"))?;
    atomic_write_bytes(backup_path, &bytes)
}

pub(crate) fn revert_from_backup(
    transcript_path: &Path,
    backup_path: &Path,
    transcript: &mut Value,
) -> Result<(), String> {
    let bytes =
        std::fs::read(backup_path).map_err(|e| format!("Failed to read transcript backup: {e}"))?;
    let value: Value = serde_json::from_slice(&bytes)
        .map_err(|e| format!("Invalid transcript backup JSON: {e}"))?;
    let value = decode_transcript_storage(value, true)?;
    atomic_write_bytes(transcript_path, &bytes)?;
    *transcript = value;
    Ok(())
}
