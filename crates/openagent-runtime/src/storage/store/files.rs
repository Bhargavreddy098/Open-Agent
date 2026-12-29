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

const WINDOWS_RENAME_BACKOFF_MS: [u64; 5] = [5, 15, 30, 60, 120];

fn is_transient_windows_rename_error(err: &std::io::Error) -> bool {
    cfg!(windows) && matches!(err.raw_os_error(), Some(5 | 32 | 33))
}

/// Atomically writes `bytes` to `path` via a unique temporary file, `sync_all`, and rename.
///
/// Retries transient Windows rename contention (`ERROR_ACCESS_DENIED` = 5,
/// `ERROR_SHARING_VIOLATION` = 32, `ERROR_LOCK_VIOLATION` = 33) with bounded backoff
/// (`[5, 15, 30, 60, 120]` ms plus bounded 0..=4 ms jitter) before removing the temporary
/// file on final failure.
///
/// On Unix, syncs the parent directory after rename. On Windows/NTFS, `file.sync_all()`
/// (`FlushFileBuffers`) flushes the staged temporary file before rename; Win32 does not
/// expose a general directory-entry fsync here, so metadata durability after power loss
/// relies on NTFS journaling rather than a directory `sync_all()`.
///
/// # Errors
///
/// Returns an error if the parent directory cannot be created, the temporary file
/// cannot be created, written, or synced, the final rename fails, or (on Unix) syncing
/// the parent directory fails.
pub fn atomic_write_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    atomic_write_file_with_rename(
        path,
        bytes,
        |src, dst| std::fs::rename(src, dst),
        std::thread::sleep,
    )
}

/// Retries a rename closure on transient Windows sharing/access/lock errors
/// (`raw_os_error() == Some(5 | 32 | 33)`) with bounded backoff and jitter.
///
/// # Errors
///
/// Returns the first non-transient error immediately, or the final error once retries
/// are exhausted.
pub(crate) fn retry_windows_rename<R, S>(mut rename_fn: R, mut sleep_fn: S) -> std::io::Result<()>
where
    R: FnMut() -> std::io::Result<()>,
    S: FnMut(std::time::Duration),
{
    let jitter_seed = u64::from(std::process::id());
    for (attempt, &base_ms) in WINDOWS_RENAME_BACKOFF_MS.iter().enumerate() {
        match rename_fn() {
            Ok(()) => return Ok(()),
            Err(err) if is_transient_windows_rename_error(&err) => {
                let offset = u64::try_from(attempt).unwrap_or(0);
                let jitter_ms = jitter_seed.wrapping_add(offset) % 5;
                sleep_fn(std::time::Duration::from_millis(base_ms + jitter_ms));
            }
            Err(err) => return Err(err),
        }
    }
    rename_fn()
}

/// Renames `src` to `dst`, retrying only transient Windows sharing/access/lock errors
/// (`raw_os_error() == Some(5 | 32 | 33)`) without unlinking `src` between attempts.
///
/// # Errors
///
/// Returns the first non-transient error immediately, or the final error once retries
/// are exhausted.
pub(crate) fn rename_with_windows_retry<R, S>(
    src: &Path,
    dst: &Path,
    mut rename_fn: R,
    sleep_fn: S,
) -> std::io::Result<()>
where
    R: FnMut(&Path, &Path) -> std::io::Result<()>,
    S: FnMut(std::time::Duration),
{
    retry_windows_rename(|| rename_fn(src, dst), sleep_fn)
}

#[cfg(unix)]
fn sync_parent_dir(parent: &Path) -> Result<(), String> {
    let dir = std::fs::File::open(parent)
        .map_err(|e| format!("failed to open parent directory {}: {e}", parent.display()))?;
    dir.sync_all()
        .map_err(|e| format!("failed to sync parent directory {}: {e}", parent.display()))
}

pub(crate) fn atomic_write_file_with_rename<R, S>(
    path: &Path,
    bytes: &[u8],
    rename_fn: R,
    sleep_fn: S,
) -> Result<(), String>
where
    R: FnMut(&Path, &Path) -> std::io::Result<()>,
    S: FnMut(std::time::Duration),
{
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

    if let Err(err) = rename_with_windows_retry(&tmp_path, path, rename_fn, sleep_fn) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(format!(
            "failed to rename {} to {}: {err}",
            tmp_path.display(),
            path.display()
        ));
    }

    #[cfg(unix)]
    sync_parent_dir(parent)?;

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

/// Atomically copies `src` to `dst` by streaming into a sibling temp file, calling `sync_all()`,
/// and renaming via [`rename_with_windows_retry`]. Avoids buffering large corrupt files in RAM.
pub(crate) fn atomic_copy_file_with_rename<R, S>(
    src: &Path,
    dst: &Path,
    rename_fn: R,
    sleep_fn: S,
) -> Result<(), String>
where
    R: FnMut(&Path, &Path) -> std::io::Result<()>,
    S: FnMut(std::time::Duration),
{
    let parent = dst.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent)
        .map_err(|e| format!("failed to create directory {}: {e}", parent.display()))?;

    let stem = dst
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("tmp");
    let pid = std::process::id();

    let mut reader =
        std::fs::File::open(src).map_err(|e| format!("failed to open {}: {e}", src.display()))?;
    let (tmp_path, mut writer) = create_unique_temp_file(parent, stem, pid)?;
    let copy_res = std::io::copy(&mut reader, &mut writer)
        .and_then(|_| writer.sync_all())
        .map_err(|e| format!("failed to write temp file {}: {e}", tmp_path.display()));
    drop(writer);
    drop(reader);
    if let Err(err) = copy_res {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err);
    }

    if let Err(err) = rename_with_windows_retry(&tmp_path, dst, rename_fn, sleep_fn) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(format!(
            "failed to rename {} to {}: {err}",
            tmp_path.display(),
            dst.display()
        ));
    }

    #[cfg(unix)]
    sync_parent_dir(parent)?;

    Ok(())
}

pub(super) fn backup_corrupt_store(data_dir: &Path, path: &Path) -> Result<PathBuf, String> {
    backup_corrupt_store_with_rename(
        data_dir,
        path,
        |src, dst| std::fs::rename(src, dst),
        std::thread::sleep,
    )
}

pub(super) fn backup_corrupt_store_with_rename<R, S>(
    data_dir: &Path,
    path: &Path,
    rename_fn: R,
    sleep_fn: S,
) -> Result<PathBuf, String>
where
    R: FnMut(&Path, &Path) -> std::io::Result<()>,
    S: FnMut(std::time::Duration),
{
    let ts = now_secs();
    let mut backup = data_dir.join(format!("store.corrupt.{ts}.json"));
    while backup.exists() {
        let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        backup = data_dir.join(format!("store.corrupt.{ts}.{seq}.json"));
    }
    atomic_copy_file_with_rename(path, &backup, rename_fn, sleep_fn).map_err(|e| {
        format!(
            "failed to back up corrupt store to {}: {e}",
            backup.display()
        )
    })?;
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
