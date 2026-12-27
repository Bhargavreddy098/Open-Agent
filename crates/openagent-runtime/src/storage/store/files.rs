use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static ID_COUNTER: AtomicU64 = AtomicU64::new(1);
static TMP_COUNTER: AtomicU64 = AtomicU64::new(1);

/// Generates a monotonic epoch-millisecond timestamp.
pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Generates a unique prefixed identifier.
pub fn new_id(prefix: &str) -> String {
    let seq = ID_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("{prefix}_{}_{seq}", now_ms())
}

/// Validates that a session identifier is safe to use as a single directory name.
///
/// Rejects empty or whitespace-only values, path separators (`/` and `\`), parent
/// traversal segments (`..`), drive separators (`:`), null or control characters,
/// and leading or trailing dots or whitespace.
///
/// # Errors
///
/// Returns a descriptive error message when `id` violates any safety constraint.
pub fn validate_session_id(id: &str) -> Result<(), String> {
    if id.is_empty() || id.trim().is_empty() {
        return Err("session ID must not be empty or whitespace-only".to_owned());
    }
    if id.starts_with('.') || id.ends_with('.') || id.trim() != id {
        return Err("session ID must not start or end with a dot or whitespace".to_owned());
    }
    if id.contains("..") {
        return Err("session ID must not contain path traversal ('..')".to_owned());
    }
    if id
        .chars()
        .any(|c| matches!(c, '/' | '\\' | ':' | '\0') || c.is_control())
    {
        return Err(
            "session ID must not contain path separators, ':', or control characters".to_owned(),
        );
    }
    Ok(())
}

/// Atomically writes `bytes` to `path` via a unique temporary file, `sync_all`, and rename.
///
/// Cleans up the temporary file on any write, sync, or rename failure.
///
/// # Errors
///
/// Returns an error if the parent directory cannot be created, the temporary file
/// cannot be created, written, or synced, or the final rename fails.
pub fn atomic_write_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent)
        .map_err(|e| format!("failed to create directory {}: {e}", parent.display()))?;

    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("tmp");
    let pid = std::process::id();

    let (tmp_path, mut file) = create_unique_temp_file(parent, stem, pid)?;
    let write_res = file
        .write_all(bytes)
        .and_then(|()| file.sync_all())
        .map_err(|e| format!("failed to write temp file {}: {e}", tmp_path.display()));
    drop(file);
    if let Err(err) = write_res {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err);
    }

    if let Err(err) = std::fs::rename(&tmp_path, path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(format!(
            "failed to rename {} to {}: {err}",
            tmp_path.display(),
            path.display()
        ));
    }

    Ok(())
}

fn create_unique_temp_file(
    parent: &Path,
    stem: &str,
    pid: u32,
) -> Result<(PathBuf, std::fs::File), String> {
    loop {
        let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let candidate = parent.join(format!("{stem}.{pid}.{seq}.tmp"));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => return Ok((candidate, file)),
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(err) => {
                return Err(format!(
                    "failed to create temp file {}: {err}",
                    candidate.display()
                ));
            }
        }
    }
}

pub(super) fn backup_corrupt_store(data_dir: &Path, path: &Path) -> Result<PathBuf, String> {
    let ts = now_secs();
    let mut backup = data_dir.join(format!("store.corrupt.{ts}.json"));
    if backup.exists() {
        let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        backup = data_dir.join(format!("store.corrupt.{ts}.{seq}.json"));
    }
    std::fs::copy(path, &backup)
        .map_err(|e| format!("failed to copy corrupt store to {}: {e}", backup.display()))?;
    Ok(backup)
}

/// Resolves the default per-user data directory (`%APPDATA%\openagent` on Windows).
pub fn default_data_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    if let Ok(appdata) = std::env::var("APPDATA")
        && !appdata.trim().is_empty()
    {
        return PathBuf::from(appdata).join("openagent");
    }
    if let Ok(home) = std::env::var("HOME")
        && !home.trim().is_empty()
    {
        return PathBuf::from(home).join(".openagent");
    }
    PathBuf::from(".openagent")
}
