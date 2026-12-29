//! Panic hook installation, live crash context, and redacted crash report serialization.

use super::CRASH_DIR_NAME;
use super::LOG_DIR_NAME;
use super::redact::redact_for_log;
use crate::store::{atomic_write_file, now_ms};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

static PANIC_HOOK_INSTALLED: AtomicBool = AtomicBool::new(false);
pub(super) static REPORT_COUNTER: AtomicU64 = AtomicU64::new(1);

#[derive(Default)]
pub(super) struct CrashContext {
    pub(super) schema_version: Option<u32>,
    pub(super) active_recovery_transactions: Vec<String>,
}

fn crash_context() -> &'static Mutex<CrashContext> {
    static CONTEXT: OnceLock<Mutex<CrashContext>> = OnceLock::new();
    CONTEXT.get_or_init(|| Mutex::new(CrashContext::default()))
}

pub(super) fn lock_crash_context() -> std::sync::MutexGuard<'static, CrashContext> {
    match crash_context().lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

/// Registers the live `SQLite` schema version (for example [`crate::db::APP_SCHEMA_VERSION`])
/// reported by the panic hook and by [`super::export_diagnostics`] when callers pass `0`.
pub fn set_crash_schema_version(version: u32) {
    lock_crash_context().schema_version = Some(version);
}

/// Returns the registered live `SQLite` schema version, if one has been set.
#[must_use]
pub fn crash_schema_version() -> Option<u32> {
    lock_crash_context().schema_version
}

/// Stores the active recovery transaction IDs for panic-hook crash reports and
/// [`super::export_diagnostics`], redacting each ID before retention.
pub fn set_active_recovery_transactions(txn_ids: Vec<String>) {
    let redacted = txn_ids.into_iter().map(|id| redact_for_log(&id)).collect();
    lock_crash_context().active_recovery_transactions = redacted;
}

/// Returns a cloned snapshot of the registered active recovery transaction IDs.
#[must_use]
pub fn active_recovery_transactions() -> Vec<String> {
    lock_crash_context().active_recovery_transactions.clone()
}

/// Panic details captured for [`write_crash_report`].
#[derive(Clone, Debug, Default)]
pub struct CrashDetails {
    /// Panic payload rendered as text.
    pub message: String,
    /// Source location (`file:line:column`) of the panic, when known.
    pub location: Option<String>,
    /// Backtrace text captured in the panic hook, when available.
    pub backtrace: Option<String>,
    /// Active recovery transaction IDs captured via [`set_active_recovery_transactions`].
    pub active_recovery_transactions: Vec<String>,
}

/// Redacted crash report written to `<data_dir>/crashes/`.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CrashReport {
    /// Milliseconds since the Unix epoch when the report was written.
    pub generated_at_ms: u64,
    /// Application version reported by the binary.
    pub app_version: String,
    /// Live `SQLite` schema version (from [`set_crash_schema_version`]) or fallback ([`super::CURRENT_SCHEMA_VERSION`]).
    pub schema_version: u32,
    /// Process ID that panicked.
    pub process_id: u32,
    /// Redacted panic message.
    pub panic_message: String,
    /// Redacted panic source location.
    pub panic_location: Option<String>,
    /// Redacted backtrace text, when captured.
    pub backtrace: Option<String>,
    /// Newest log file path, or the log directory when no file exists yet.
    pub log_path: Option<String>,
    /// Redacted active recovery transaction IDs captured at crash time.
    pub active_recovery_transactions: Vec<String>,
}

/// Installs a panic hook that writes a redacted crash report and chains the previous hook.
///
/// Installs at most once per process; later calls are ignored. The crash report
/// records the application version, live schema version (from
/// [`crash_schema_version`], falling back to `schema_version`), panic
/// message/location, backtrace text when available, the current log path, and
/// active recovery transaction IDs from [`active_recovery_transactions`].
pub fn install_panic_hook(data_dir: &Path, app_version: &str, schema_version: u32) {
    if PANIC_HOOK_INSTALLED.swap(true, Ordering::SeqCst) {
        return;
    }
    let data_dir = data_dir.to_path_buf();
    let app_version = app_version.to_owned();
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let live_schema_version = crash_schema_version().unwrap_or(schema_version);
        let details = CrashDetails {
            message: panic_payload_text(info),
            location: info.location().map(|location| {
                format!(
                    "{}:{}:{}",
                    location.file(),
                    location.line(),
                    location.column()
                )
            }),
            backtrace: Some(std::backtrace::Backtrace::force_capture().to_string()),
            active_recovery_transactions: active_recovery_transactions(),
        };
        let _ = write_crash_report(&data_dir, &app_version, live_schema_version, &details);
        previous(info);
    }));
}

fn panic_payload_text(info: &std::panic::PanicHookInfo<'_>) -> String {
    let payload = info.payload();
    if let Some(text) = payload.downcast_ref::<&str>() {
        (*text).to_owned()
    } else if let Some(text) = payload.downcast_ref::<String>() {
        text.clone()
    } else {
        "non-string panic payload".to_owned()
    }
}

/// Writes a redacted crash report under `<data_dir>/crashes/` and returns its path.
pub fn write_crash_report(
    data_dir: &Path,
    app_version: &str,
    schema_version: u32,
    details: &CrashDetails,
) -> Result<PathBuf, String> {
    let crash_dir = data_dir.join(CRASH_DIR_NAME);
    std::fs::create_dir_all(&crash_dir).map_err(|err| {
        format!(
            "failed to create crash directory {}: {err}",
            crash_dir.display()
        )
    })?;
    let report = CrashReport {
        generated_at_ms: now_ms(),
        app_version: redact_for_log(app_version),
        schema_version,
        process_id: std::process::id(),
        panic_message: redact_for_log(&details.message),
        panic_location: details.location.as_deref().map(redact_for_log),
        backtrace: details.backtrace.as_deref().map(redact_for_log),
        log_path: current_log_path(data_dir)
            .map(|path| redact_for_log(&path.display().to_string())),
        active_recovery_transactions: details
            .active_recovery_transactions
            .iter()
            .map(|id| redact_for_log(id))
            .collect(),
    };
    let json = serde_json::to_string_pretty(&report).map_err(|err| err.to_string())?;
    let sequence = REPORT_COUNTER.fetch_add(1, Ordering::Relaxed);
    let path = crash_dir.join(format!(
        "crash-{}-{}-{sequence}.json",
        now_ms(),
        std::process::id()
    ));
    atomic_write_file(&path, json.as_bytes())?;
    Ok(path)
}

pub(super) fn newest_log_file(log_dir: &Path) -> Option<PathBuf> {
    let entries = std::fs::read_dir(log_dir).ok()?;
    entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| super::logging::is_safe_rolling_log_file(path))
        .max_by_key(|path| {
            std::fs::symlink_metadata(path)
                .and_then(|meta| meta.modified())
                .ok()
        })
}

fn current_log_path(data_dir: &Path) -> Option<PathBuf> {
    let log_dir = data_dir.join(LOG_DIR_NAME);
    if let Some(file) = newest_log_file(&log_dir) {
        return Some(file);
    }
    log_dir.exists().then_some(log_dir)
}
