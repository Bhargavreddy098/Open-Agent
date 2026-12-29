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
    let mut candidate = dir.join(format!("{prefix}.{ts}.json"));
    while candidate.exists() {
        let seq = CORRUPT_BACKUP_SEQ.fetch_add(1, Ordering::Relaxed);
        candidate = dir.join(format!("{prefix}.{ts}.{seq}.json"));
    }
    candidate
}

pub(crate) fn backup_corrupt_transcript(path: &Path) -> Result<PathBuf, String> {
    backup_corrupt_transcript_with_rename(
        path,
        |src, dst| std::fs::rename(src, dst),
        std::thread::sleep,
    )
}

pub(crate) fn backup_corrupt_transcript_with_rename<R, S>(
    path: &Path,
    rename_fn: R,
    sleep_fn: S,
) -> Result<PathBuf, String>
where
    R: FnMut(&Path, &Path) -> std::io::Result<()>,
    S: FnMut(std::time::Duration),
{
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    let backup = unique_timestamped_backup_path(dir, "transcript.corrupt");
    crate::store::atomic_copy_file_with_rename(path, &backup, rename_fn, sleep_fn)
        .map_err(|e| format!("Failed to back up corrupt transcript: {e}"))?;
    Ok(backup)
}

pub(crate) const INSTRUCTION_BUNDLE_FILE: &str = "instruction-bundle.json";
pub(crate) const TRANSCRIPT_V1_BACKUP_FILE: &str = "transcript.json.v1.bak";

pub(crate) fn is_transcript_storage_path(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| matches!(name, "transcript.json" | "transcript.json.bak"))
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
    if is_transcript_storage_path(path) {
        let stored = transcript_envelope_for_disk(path, value);
        let bytes = serde_json::to_vec(&stored).map_err(|e| e.to_string())?;
        atomic_write_bytes(path, &bytes)
    } else {
        let text = serde_json::to_string_pretty(value).map_err(|e| e.to_string())?;
        atomic_write_bytes(path, text.as_bytes())
    }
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

/// Restores `transcript_path` from an explicit backup snapshot.
///
/// Retained for explicit user checkpoint restore; automatic post-tool rollback
/// on provider HTTP 400/422 was retired (`R2`).
#[allow(dead_code)]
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::freehand::persistence::{
        IncrementalToolCommitter, ToolMessageMetadata, ToolOutcomeKind,
    };
    use serde_json::json;
    use std::time::Instant;

    struct TempDirGuard(PathBuf);

    impl TempDirGuard {
        fn new(label: &str) -> Result<Self, String> {
            let dir = std::env::temp_dir().join(format!(
                "oa_tx_io_{}_{}_{label}",
                std::process::id(),
                crate::store::new_id("t")
            ));
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            Ok(Self(dir))
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn is_transcript_storage_path_excludes_backup_and_quarantine_files() -> Result<(), String> {
        assert!(is_transcript_storage_path(Path::new("transcript.json")));
        assert!(is_transcript_storage_path(Path::new(
            "/sessions/s1/transcript.json"
        )));
        assert!(is_transcript_storage_path(Path::new("transcript.json.bak")));
        assert!(is_transcript_storage_path(Path::new(
            "/sessions/s1/transcript.json.bak"
        )));

        for excluded in [
            "transcript.pre-compact.1.json",
            "transcript.corrupt.1.json",
            "transcript.quarantine.1.json",
            "transcript.json.v1.bak",
            "instruction-bundle.json",
            "store.json",
        ] {
            assert!(
                !is_transcript_storage_path(Path::new(excluded)),
                "expected {excluded} to be excluded"
            );
        }

        // Cross-restart collision avoidance: loop until a non-existent path is found.
        let dir = TempDirGuard::new("backup_collision")?;
        let ts = unix_timestamp_secs();
        let p0 = dir.path().join(format!("transcript.corrupt.{ts}.json"));
        std::fs::write(&p0, b"existing0").map_err(|e| e.to_string())?;
        let chosen = unique_timestamped_backup_path(dir.path(), "transcript.corrupt");
        assert!(
            !chosen.exists(),
            "must never return an existing backup path"
        );
        std::fs::write(&chosen, b"existing1").map_err(|e| e.to_string())?;
        let chosen2 = unique_timestamped_backup_path(dir.path(), "transcript.corrupt");
        assert!(
            !chosen2.exists() && chosen2 != chosen && chosen2 != p0,
            "collision loop must skip previously created backup paths"
        );
        Ok(())
    }

    #[allow(clippy::case_sensitive_file_extension_comparisons)]
    #[test]
    fn corrupt_backup_uses_atomic_temp_and_rename() -> Result<(), String> {
        let dir = TempDirGuard::new("corrupt_tx_atomic")?;
        let tx_path = dir.path().join("transcript.json");
        std::fs::write(&tx_path, b"{corrupt").map_err(|e| e.to_string())?;

        let mut rename_called = false;
        let err = backup_corrupt_transcript_with_rename(
            &tx_path,
            |src, _dst| {
                rename_called = true;
                assert!(src.exists(), "expected staged temp file before rename");
                Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "injected rename failure",
                ))
            },
            |_| {},
        );
        assert!(
            rename_called,
            "backup_corrupt_transcript must use atomic temp+rename"
        );
        assert!(err.is_err(), "injected rename failure must propagate");
        for entry in std::fs::read_dir(dir.path()).map_err(|e| e.to_string())? {
            let name = entry
                .map_err(|e| e.to_string())?
                .file_name()
                .to_string_lossy()
                .into_owned();
            assert!(
                !name.starts_with("transcript.corrupt."),
                "partial corrupt transcript backup left behind: {name}"
            );
            assert!(!name.ends_with(".tmp"), "leftover temp file found: {name}");
        }
        assert_eq!(
            std::fs::read(&tx_path).map_err(|e| e.to_string())?,
            b"{corrupt"
        );
        Ok(())
    }

    #[test]
    fn persistence_benchmark_10_tool_batch_and_long_path() -> Result<(), String> {
        let dir = TempDirGuard::new("bench")?;
        let (tx_path, _) = transcript_paths(dir.path());
        let mut transcript = json!([
            { "role": "user", "content": "run 10 tools" },
            {
                "role": "assistant",
                "content": null,
                "tool_calls": (0..10).map(|i| json!({
                    "id": format!("call_{i}"),
                    "type": "function",
                    "function": { "name": "bash", "arguments": "{\"cmd\":\"echo hi\"}" }
                })).collect::<Vec<_>>()
            }
        ]);
        let mut committer = IncrementalToolCommitter::new(0, "bundle-bench".to_owned());
        committer.persist_transcript(&tx_path, &transcript)?;

        let mut samples_ms: Vec<f64> = Vec::with_capacity(10);
        for i in 0..10 {
            let call_id = format!("call_{i}");
            let content = format!("output payload for tool {i}: {}", "x".repeat(256));
            let start = Instant::now();
            committer.commit_tool_result(
                &tx_path,
                &mut transcript,
                &call_id,
                &content,
                ToolMessageMetadata {
                    name: "bash",
                    is_error: false,
                    outcome: ToolOutcomeKind::Confirmed,
                    attempt_id: Some("att_bench"),
                    run_id: Some("run_bench"),
                    agent_scope: Some("main"),
                    logical_turn_id: Some(1),
                },
            )?;
            samples_ms.push(start.elapsed().as_secs_f64() * 1000.0);
        }
        samples_ms.sort_by(f64::total_cmp);
        let p50 = samples_ms[samples_ms.len() / 2];
        let p95_idx = ((samples_ms.len() * 95) / 100).min(samples_ms.len() - 1);
        let p95 = samples_ms[p95_idx];
        let raw_bytes = std::fs::read(&tx_path).map_err(|e| e.to_string())?;
        eprintln!(
            "[bench] 10-tool incremental commit p50={p50:.2}ms p95={p95:.2}ms bytes={}",
            raw_bytes.len()
        );
        // Active transcripts must be serialized compactly (no pretty-print indentation).
        let raw_text = std::str::from_utf8(&raw_bytes).map_err(|e| e.to_string())?;
        assert!(
            !raw_text.contains("\n  "),
            "expected compact JSON serialization in persist_transcript"
        );

        // Long path (> 220 chars, within legacy NTFS MAX_PATH 260 budget).
        let mut long_dir = dir.path().to_path_buf();
        while long_dir.join("transcript.json").as_os_str().len() <= 220 {
            long_dir.push("nested_session_segment");
        }
        let long_tx = long_dir.join("transcript.json");
        let path_len = long_tx.as_os_str().len();
        assert!(path_len > 220, "expected path length > 220, got {path_len}");
        let mut long_committer = IncrementalToolCommitter::new(0, "bundle-long".to_owned());
        long_committer.persist_transcript(&long_tx, &transcript)?;
        let reloaded = load_transcript_strict(&long_tx)?;
        assert_eq!(reloaded, transcript);
        eprintln!("[bench] long path commit succeeded (len={path_len})");
        Ok(())
    }

    #[test]
    fn min6_atomic_write_json_uses_compact_json_for_active_transcript() -> Result<(), String> {
        let dir = TempDirGuard::new("min6_compact")?;
        let (tx_path, _) = transcript_paths(dir.path());
        let transcript = json!([
            { "role": "user", "content": "hello compact" }
        ]);
        atomic_write_json(&tx_path, &transcript)?;
        let raw = std::fs::read_to_string(&tx_path).map_err(|e| e.to_string())?;
        assert!(
            !raw.contains("\n  "),
            "active transcript written via atomic_write_json must be compact JSON, got:\n{raw}"
        );
        Ok(())
    }
}
