//! Process-wide tracing, secret redaction, crash reporting, and diagnostics export.
//!
//! Phase 0.1 of `docs/refactor-plan.md`: rolling file logs in the data
//! directory, spans for startup, runs, provider requests, tool calls, store
//! commands, and recovery, plus a redacted panic report and diagnostics bundle.
//!
//! Every line that reaches a log file passes through [`redact_for_log`], which
//! combines token-pattern redaction from [`crate::secrets::redact_secrets`] with
//! exact-value scrubbing for secrets registered through
//! [`register_redaction_value`] / [`register_redaction_values`]. The secret
//! store registers every credential it loads or writes, so a value that is
//! known to the process never reaches disk in plaintext.

use crate::secrets::{MIN_EXACT_SCRUB_LEN, redact_with_values};
use crate::store::{atomic_write_file, now_ms};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::io::{Read as _, Seek as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock, RwLock};
use tracing_appender::non_blocking::{NonBlocking, WorkerGuard};
use tracing_subscriber::prelude::*;

/// Name of the directory under the data directory that holds rolling log files.
pub const LOG_DIR_NAME: &str = "logs";
/// Prefix of the daily rolling log files (`openagent.log.YYYY-MM-DD`, UTC).
pub const LOG_FILE_PREFIX: &str = "openagent.log";
/// Name of the directory under the data directory that holds panic crash reports.
pub const CRASH_DIR_NAME: &str = "crashes";
/// Name of the directory under the data directory that holds diagnostics exports.
pub const DIAGNOSTICS_DIR_NAME: &str = "diagnostics";
/// Fallback persisted store format version reported in crash reports and diagnostics.
///
/// `store.json` carries no explicit version field; [`crate::db::APP_SCHEMA_VERSION`]
/// is the live `SQLite` schema version registered at startup via
/// [`set_crash_schema_version`].
pub const CURRENT_SCHEMA_VERSION: u32 = 1;
/// Maximum bytes copied from a single log file into a diagnostics bundle.
pub const MAX_DIAGNOSTICS_LOG_FILE_BYTES: u64 = 8 * 1024 * 1024;
/// Maximum bytes copied from all log files into one diagnostics bundle.
pub const MAX_DIAGNOSTICS_LOG_TOTAL_BYTES: u64 = 16 * 1024 * 1024;

const DEFAULT_LOG_LEVEL: &str = "info";
const ENV_TELEMETRY: &str = "OPENAGENT_TELEMETRY";
const ENV_LOG_LEVEL: &str = "OPENAGENT_LOG_LEVEL";

static INSTALLED: OnceLock<InstalledTelemetry> = OnceLock::new();
static PANIC_HOOK_INSTALLED: AtomicBool = AtomicBool::new(false);
static REPORT_COUNTER: AtomicU64 = AtomicU64::new(1);

#[derive(Default)]
struct CrashContext {
    schema_version: Option<u32>,
    active_recovery_transactions: Vec<String>,
}

fn crash_context() -> &'static Mutex<CrashContext> {
    static CONTEXT: OnceLock<Mutex<CrashContext>> = OnceLock::new();
    CONTEXT.get_or_init(|| Mutex::new(CrashContext::default()))
}

fn lock_crash_context() -> std::sync::MutexGuard<'static, CrashContext> {
    match crash_context().lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

/// Registers the live `SQLite` schema version (for example [`crate::db::APP_SCHEMA_VERSION`])
/// reported by the panic hook and by [`export_diagnostics`] when callers pass `0`.
pub fn set_crash_schema_version(version: u32) {
    lock_crash_context().schema_version = Some(version);
}

/// Returns the registered live `SQLite` schema version, if one has been set.
#[must_use]
pub fn crash_schema_version() -> Option<u32> {
    lock_crash_context().schema_version
}

/// Stores the active recovery transaction IDs for panic-hook crash reports and
/// [`export_diagnostics`], redacting each ID before retention.
pub fn set_active_recovery_transactions(txn_ids: Vec<String>) {
    let redacted = txn_ids.into_iter().map(|id| redact_for_log(&id)).collect();
    lock_crash_context().active_recovery_transactions = redacted;
}

/// Returns a cloned snapshot of the registered active recovery transaction IDs.
#[must_use]
pub fn active_recovery_transactions() -> Vec<String> {
    lock_crash_context().active_recovery_transactions.clone()
}

/// Configuration for [`init_telemetry`].
#[derive(Clone, Debug)]
pub struct TelemetryConfig {
    /// When `false`, [`init_telemetry`] installs no subscriber and writes no files.
    pub enabled: bool,
    /// Optional log directory override; defaults to `<data_dir>/logs`.
    pub log_dir: Option<PathBuf>,
    /// Tracing filter directive such as `info`, `debug`, or `openagent_runtime=debug`.
    pub level: String,
}

impl Default for TelemetryConfig {
    /// Returns [`Self::from_env`], so `OPENAGENT_TELEMETRY` and
    /// `OPENAGENT_LOG_LEVEL` work without extra wiring.
    fn default() -> Self {
        Self::from_env()
    }
}

impl TelemetryConfig {
    /// Returns the built-in defaults (`enabled`, level `info`) ignoring the environment.
    #[must_use]
    pub fn built_in() -> Self {
        Self {
            enabled: true,
            log_dir: None,
            level: DEFAULT_LOG_LEVEL.to_owned(),
        }
    }

    /// Reads `OPENAGENT_TELEMETRY` (`on`/`off`) and `OPENAGENT_LOG_LEVEL` from the process.
    #[must_use]
    pub fn from_env() -> Self {
        let telemetry = std::env::var(ENV_TELEMETRY).ok();
        let level = std::env::var(ENV_LOG_LEVEL).ok();
        Self::from_env_values(telemetry.as_deref(), level.as_deref())
    }

    /// Pure form of [`Self::from_env`] used by tests and callers that already read the environment.
    ///
    /// Unrecognized `OPENAGENT_TELEMETRY` values keep the default (`enabled`).
    /// Empty or whitespace-only log levels keep the default level.
    #[must_use]
    pub fn from_env_values(telemetry: Option<&str>, level: Option<&str>) -> Self {
        let mut config = Self::built_in();
        if let Some(raw) = telemetry {
            match raw.trim().to_ascii_lowercase().as_str() {
                "off" | "0" | "false" | "no" | "disabled" => config.enabled = false,
                "on" | "1" | "true" | "yes" | "enabled" => config.enabled = true,
                _ => {}
            }
        }
        if let Some(raw) = level {
            let trimmed = raw.trim();
            if !trimmed.is_empty() {
                trimmed.clone_into(&mut config.level);
            }
        }
        config
    }
}

/// Handle returned by [`init_telemetry`].
///
/// The background log writer is owned by this module for the process lifetime,
/// so dropping the handle is always safe and never stops logging. Use
/// [`flush_telemetry`] to flush buffered lines and stop the writer at shutdown.
#[derive(Clone, Debug)]
pub struct TelemetryGuard {
    log_dir: Option<PathBuf>,
    init_error: Option<String>,
}

impl TelemetryGuard {
    /// Returns the active log directory, or `None` when telemetry is inactive.
    #[must_use]
    pub fn log_dir(&self) -> Option<&Path> {
        self.log_dir.as_deref()
    }

    /// Returns why the subscriber could not be installed, when installation failed.
    #[must_use]
    pub fn init_error(&self) -> Option<&str> {
        self.init_error.as_deref()
    }

    /// Returns whether a subscriber is active and writing log files.
    #[must_use]
    pub const fn is_enabled(&self) -> bool {
        self.log_dir.is_some()
    }
}

struct InstalledTelemetry {
    log_dir: PathBuf,
    worker: Mutex<Option<WorkerGuard>>,
    init_error: Option<String>,
}

struct InstallOutcome {
    worker: Option<WorkerGuard>,
    error: Option<String>,
}

/// Installs the process-wide file logging subscriber.
///
/// Writes daily rolling logs to `<data_dir>/logs` (or `config.log_dir`) named
/// `openagent.log.YYYY-MM-DD`. Calling this more than once is safe: only the
/// first call installs the subscriber, later calls report the same directory.
/// When `config.enabled` is `false`, nothing is installed and nothing is written.
pub fn init_telemetry(data_dir: &Path, config: &TelemetryConfig) -> TelemetryGuard {
    if !config.enabled {
        return TelemetryGuard {
            log_dir: None,
            init_error: None,
        };
    }
    let log_dir = config
        .log_dir
        .clone()
        .unwrap_or_else(|| data_dir.join(LOG_DIR_NAME));
    let installed = INSTALLED.get_or_init(|| {
        let outcome = install_subscriber(&log_dir, &config.level);
        InstalledTelemetry {
            log_dir: log_dir.clone(),
            worker: Mutex::new(outcome.worker),
            init_error: outcome.error,
        }
    });
    TelemetryGuard {
        log_dir: installed
            .init_error
            .is_none()
            .then(|| installed.log_dir.clone()),
        init_error: installed.init_error.clone(),
    }
}

/// Flushes buffered log lines and stops the background writer.
///
/// Intended for shutdown and tests; log events emitted after this call are
/// silently dropped because the writer thread has exited.
pub fn flush_telemetry() {
    let Some(installed) = INSTALLED.get() else {
        return;
    };
    let mut slot = match installed.worker.lock() {
        Ok(slot) => slot,
        Err(poisoned) => poisoned.into_inner(),
    };
    drop(slot.take());
}

/// Enters an `app_startup` span on the calling thread.
///
/// Keep the returned guard alive for the startup work that should be timed.
pub fn startup_span(app_version: &str) -> tracing::span::EnteredSpan {
    tracing::info_span!("app_startup", version = %app_version).entered()
}

fn install_subscriber(log_dir: &Path, level: &str) -> InstallOutcome {
    if let Err(err) = std::fs::create_dir_all(log_dir) {
        return InstallOutcome {
            worker: None,
            error: Some(format!(
                "failed to create log directory {}: {err}",
                log_dir.display()
            )),
        };
    }
    let appender = tracing_appender::rolling::daily(log_dir, LOG_FILE_PREFIX);
    let (non_blocking, worker) = tracing_appender::non_blocking(appender);
    let filter = match tracing_subscriber::EnvFilter::try_new(level.trim()) {
        Ok(filter) => filter,
        Err(_) => tracing_subscriber::EnvFilter::new(DEFAULT_LOG_LEVEL),
    };
    let fmt_layer = tracing_subscriber::fmt::layer()
        .with_ansi(false)
        .with_writer(move || RedactingWriter::new(non_blocking.clone()));
    let subscriber = tracing_subscriber::registry().with(filter).with(fmt_layer);
    match tracing::subscriber::set_global_default(subscriber) {
        Ok(()) => {
            tracing::info!(log_dir = %log_dir.display(), "file logging initialized");
            InstallOutcome {
                worker: Some(worker),
                error: None,
            }
        }
        Err(err) => InstallOutcome {
            worker: None,
            error: Some(format!("failed to install tracing subscriber: {err}")),
        },
    }
}

/// Buffers one formatted log event, redacts it, then forwards it to the non-blocking writer.
struct RedactingWriter {
    inner: NonBlocking,
    buffer: Vec<u8>,
}

impl RedactingWriter {
    fn new(inner: NonBlocking) -> Self {
        Self {
            inner,
            buffer: Vec::new(),
        }
    }
}

impl std::io::Write for RedactingWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.buffer.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Drop for RedactingWriter {
    fn drop(&mut self) {
        if self.buffer.is_empty() {
            return;
        }
        let text = String::from_utf8_lossy(&self.buffer);
        let redacted = redact_for_log(&text);
        let _ = self.inner.write_all(redacted.as_bytes());
        let _ = self.inner.flush();
    }
}

fn redaction_registry() -> &'static RwLock<BTreeSet<String>> {
    static REGISTRY: OnceLock<RwLock<BTreeSet<String>>> = OnceLock::new();
    REGISTRY.get_or_init(|| RwLock::new(BTreeSet::new()))
}

/// Registers one exact secret value for redaction in every log line and report.
///
/// Values shorter than six characters are ignored because exact scrubbing would
/// redact ordinary prose; token-pattern redaction still applies to them.
pub fn register_redaction_value(value: &str) {
    register_redaction_values([value]);
}

/// Registers several exact secret values for redaction in logs and reports.
pub fn register_redaction_values(values: impl IntoIterator<Item = impl AsRef<str>>) {
    let registry = redaction_registry();
    let mut guard = match registry.write() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    for value in values {
        let trimmed = value.as_ref().trim();
        if trimmed.len() >= MIN_EXACT_SCRUB_LEN {
            guard.insert(trimmed.to_owned());
        }
    }
}

/// Scrubs token patterns and every registered exact secret value from `text`.
#[must_use]
pub fn redact_for_log(text: &str) -> String {
    let registry = redaction_registry();
    let guard = match registry.read() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    let values: Vec<&str> = guard.iter().map(String::as_str).collect();
    redact_with_values(text, &values)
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
    /// Live `SQLite` schema version (from [`set_crash_schema_version`]) or fallback ([`CURRENT_SCHEMA_VERSION`]).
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

/// One capability probe result included in a diagnostics export.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CapabilityProbe {
    /// Stable probe name, for example `sandbox` or `keychain`.
    pub name: String,
    /// Probe status, for example `available`, `unavailable`, or `unsupported`.
    pub status: String,
    /// Optional human-readable detail; redacted before export.
    pub detail: Option<String>,
}

impl CapabilityProbe {
    /// Creates a capability probe result.
    #[must_use]
    pub fn new(name: impl Into<String>, status: impl Into<String>, detail: Option<String>) -> Self {
        Self {
            name: name.into(),
            status: status.into(),
            detail,
        }
    }
}

/// Caller-supplied inputs for [`export_diagnostics`].
#[derive(Clone, Debug)]
pub struct DiagnosticsInput {
    /// Application version.
    pub app_version: String,
    /// Persisted store format version.
    pub schema_version: u32,
    /// Capability probe results collected by the caller.
    pub capability_probes: Vec<CapabilityProbe>,
    /// Database integrity status text supplied by the caller.
    ///
    /// The store is still JSON in Phase 0; Phase 4 replaces this with SQLite
    /// `PRAGMA integrity_check` output.
    pub database_integrity: String,
    /// Active recovery transaction IDs; when empty, [`export_diagnostics`] falls
    /// back to [`active_recovery_transactions`].
    pub active_recovery_transactions: Vec<String>,
    /// Optional log directory override; defaults to `<data_dir>/logs`.
    pub log_dir: Option<PathBuf>,
}

impl DiagnosticsInput {
    /// Creates diagnostics input with empty probes, integrity text, and recovery IDs.
    #[must_use]
    pub fn new(app_version: impl Into<String>, schema_version: u32) -> Self {
        Self {
            app_version: app_version.into(),
            schema_version,
            capability_probes: Vec::new(),
            database_integrity: String::new(),
            active_recovery_transactions: Vec::new(),
            log_dir: None,
        }
    }
}

/// A redacted log file copied into a diagnostics bundle.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CopiedLog {
    /// File name inside the bundle.
    pub name: String,
    /// Size of the source file in bytes.
    pub source_bytes: u64,
    /// Bytes written to the bundle after redaction.
    pub copied_bytes: u64,
    /// Whether only the tail of the source file was copied.
    pub truncated: bool,
}

/// A log file omitted from a diagnostics bundle.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkippedLog {
    /// File name that was skipped.
    pub name: String,
    /// Size of the source file in bytes.
    pub bytes: u64,
    /// Why the file was skipped.
    pub reason: String,
}

/// Report written to `report.json` inside a diagnostics bundle.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticsReport {
    /// Milliseconds since the Unix epoch when the bundle was created.
    pub generated_at_ms: u64,
    /// Application version.
    pub app_version: String,
    /// Persisted store format version.
    pub schema_version: u32,
    /// Process ID that produced the bundle.
    pub process_id: u32,
    /// Directory the logs were copied from.
    pub log_dir: String,
    /// Newest log file path, or the log directory when no file exists yet.
    pub log_path: Option<String>,
    /// Database integrity status text.
    pub database_integrity: String,
    /// Capability probe results.
    pub capability_probes: Vec<CapabilityProbe>,
    /// Active recovery transaction IDs.
    pub active_recovery_transactions: Vec<String>,
    /// Log files copied into the bundle.
    pub copied_logs: Vec<CopiedLog>,
    /// Log files omitted from the bundle.
    pub skipped_logs: Vec<SkippedLog>,
}

/// Creates a timestamped diagnostics directory with `report.json` and redacted log copies.
///
/// Log copies are bounded to [`MAX_DIAGNOSTICS_LOG_FILE_BYTES`] per file and
/// [`MAX_DIAGNOSTICS_LOG_TOTAL_BYTES`] in total; oversized files contribute
/// their newest bytes and are marked `truncated` in the report.
pub fn export_diagnostics(data_dir: &Path, input: &DiagnosticsInput) -> Result<PathBuf, String> {
    let root = data_dir.join(DIAGNOSTICS_DIR_NAME);
    std::fs::create_dir_all(&root).map_err(|err| {
        format!(
            "failed to create diagnostics directory {}: {err}",
            root.display()
        )
    })?;
    let sequence = REPORT_COUNTER.fetch_add(1, Ordering::Relaxed);
    let bundle = root.join(format!(
        "diagnostics-{}-{}-{sequence}",
        now_ms(),
        std::process::id()
    ));
    std::fs::create_dir_all(&bundle).map_err(|err| {
        format!(
            "failed to create diagnostics bundle {}: {err}",
            bundle.display()
        )
    })?;

    let log_dir = input
        .log_dir
        .clone()
        .unwrap_or_else(|| data_dir.join(LOG_DIR_NAME));
    let (copied_logs, skipped_logs) = copy_redacted_logs(&log_dir, &bundle.join("logs"))?;
    let schema_version = if input.schema_version == 0 {
        crash_schema_version().unwrap_or(CURRENT_SCHEMA_VERSION)
    } else {
        input.schema_version
    };
    let recovery_txns: Vec<String> = if input.active_recovery_transactions.is_empty() {
        active_recovery_transactions()
            .into_iter()
            .map(|id| redact_for_log(&id))
            .collect()
    } else {
        input
            .active_recovery_transactions
            .iter()
            .map(|id| redact_for_log(id))
            .collect()
    };
    let report = DiagnosticsReport {
        generated_at_ms: now_ms(),
        app_version: redact_for_log(&input.app_version),
        schema_version,
        process_id: std::process::id(),
        log_dir: redact_for_log(&log_dir.display().to_string()),
        log_path: newest_log_file(&log_dir).map(|path| redact_for_log(&path.display().to_string())),
        database_integrity: redact_for_log(&input.database_integrity),
        capability_probes: input
            .capability_probes
            .iter()
            .map(|probe| CapabilityProbe {
                name: redact_for_log(&probe.name),
                status: redact_for_log(&probe.status),
                detail: probe.detail.as_deref().map(redact_for_log),
            })
            .collect(),
        active_recovery_transactions: recovery_txns,
        copied_logs,
        skipped_logs,
    };
    let json = serde_json::to_string_pretty(&report).map_err(|err| err.to_string())?;
    atomic_write_file(&bundle.join("report.json"), json.as_bytes())?;
    Ok(bundle)
}

fn copy_redacted_logs(
    source_dir: &Path,
    dest_dir: &Path,
) -> Result<(Vec<CopiedLog>, Vec<SkippedLog>), String> {
    let mut copied = Vec::new();
    let mut skipped = Vec::new();
    let entries = match std::fs::read_dir(source_dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok((copied, skipped)),
        Err(err) => {
            return Err(format!(
                "failed to read log directory {}: {err}",
                source_dir.display()
            ));
        }
    };
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_file())
        .collect();
    paths.sort();
    std::fs::create_dir_all(dest_dir).map_err(|err| {
        format!(
            "failed to create diagnostics log directory {}: {err}",
            dest_dir.display()
        )
    })?;

    let mut remaining = MAX_DIAGNOSTICS_LOG_TOTAL_BYTES;
    for path in paths {
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let size = std::fs::metadata(&path)
            .map_err(|err| format!("failed to stat log file {}: {err}", path.display()))?
            .len();
        let budget = size.min(MAX_DIAGNOSTICS_LOG_FILE_BYTES).min(remaining);
        if budget == 0 {
            skipped.push(SkippedLog {
                name: name.to_owned(),
                bytes: size,
                reason: "diagnostics log size budget exhausted".to_owned(),
            });
            continue;
        }
        let (bytes, truncated) = read_log_tail(&path, budget)?;
        let text = String::from_utf8_lossy(&bytes);
        let redacted = redact_for_log(&text);
        std::fs::write(dest_dir.join(name), redacted.as_bytes()).map_err(|err| {
            format!(
                "failed to write diagnostics log {}: {err}",
                dest_dir.join(name).display()
            )
        })?;
        let copied_bytes = u64::try_from(redacted.len()).unwrap_or(u64::MAX);
        remaining = remaining.saturating_sub(copied_bytes);
        copied.push(CopiedLog {
            name: name.to_owned(),
            source_bytes: size,
            copied_bytes,
            truncated,
        });
    }
    Ok((copied, skipped))
}

fn read_log_tail(path: &Path, limit: u64) -> Result<(Vec<u8>, bool), String> {
    let mut file = std::fs::File::open(path)
        .map_err(|err| format!("failed to open {}: {err}", path.display()))?;
    let size = file
        .metadata()
        .map_err(|err| format!("failed to stat {}: {err}", path.display()))?
        .len();
    let truncated = size > limit;
    if truncated {
        file.seek(std::io::SeekFrom::Start(size - limit))
            .map_err(|err| format!("failed to seek {}: {err}", path.display()))?;
    }
    let mut bytes = Vec::new();
    file.take(limit)
        .read_to_end(&mut bytes)
        .map_err(|err| format!("failed to read {}: {err}", path.display()))?;
    Ok((bytes, truncated))
}

fn newest_log_file(log_dir: &Path) -> Option<PathBuf> {
    let entries = std::fs::read_dir(log_dir).ok()?;
    entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_file())
        .max_by_key(|path| {
            std::fs::metadata(path)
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

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(label: &str) -> Result<PathBuf, String> {
        let dir = std::env::temp_dir().join(format!(
            "openagent-telemetry-{}-{}-{label}",
            std::process::id(),
            now_ms()
        ));
        std::fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
        Ok(dir)
    }

    fn read_log_files(dir: &Path) -> Result<String, String> {
        let mut paths: Vec<PathBuf> = std::fs::read_dir(dir)
            .map_err(|err| format!("failed to read {}: {err}", dir.display()))?
            .flatten()
            .map(|entry| entry.path())
            .collect();
        paths.sort();
        let mut text = String::new();
        for path in paths {
            if path.is_file() {
                text.push_str(
                    &std::fs::read_to_string(&path)
                        .map_err(|err| format!("failed to read {}: {err}", path.display()))?,
                );
            }
        }
        Ok(text)
    }

    #[test]
    fn telemetry_config_reads_env_overrides() {
        let off = TelemetryConfig::from_env_values(Some("off"), Some("debug"));
        assert!(!off.enabled);
        assert_eq!(off.level, "debug");

        let on = TelemetryConfig::from_env_values(Some("ON"), None);
        assert!(on.enabled);
        assert_eq!(on.level, "info");

        let unknown = TelemetryConfig::from_env_values(Some("sometimes"), Some("   "));
        assert!(unknown.enabled);
        assert_eq!(unknown.level, "info");
    }

    #[test]
    fn telemetry_redact_for_log_scrubs_registered_and_pattern_secrets() {
        let secret = "telemetry-unit-canary-value-17";
        register_redaction_value(secret);
        let text = format!(
            "field {secret} token sk-or-v1-abcdef1234567890 bearer abcdefghijklmnopqrstuvwxyz"
        );
        let redacted = redact_for_log(&text);
        assert!(
            !redacted.contains(secret),
            "registered secret leaked: {redacted}"
        );
        assert!(
            !redacted.contains("abcdef1234567890"),
            "token leaked: {redacted}"
        );
        assert!(
            !redacted.contains("abcdefghijklmnopqrstuvwxyz"),
            "bearer token leaked: {redacted}"
        );
        assert!(redacted.contains("[REDACTED]"));
    }

    #[test]
    fn telemetry_ignores_short_registered_values() {
        register_redaction_value("abc");
        assert_eq!(redact_for_log("abc stays readable"), "abc stays readable");
    }

    #[test]
    fn telemetry_log_files_redact_registered_and_pattern_secrets() -> Result<(), String> {
        let dir = temp_dir("canary")?;
        let log_dir = dir.join(LOG_DIR_NAME);
        std::fs::create_dir_all(&log_dir).map_err(|err| err.to_string())?;
        let secret = "telemetry-file-canary-value-42";
        let token = "sk-or-v1-canary0123456789abcdef";
        let bearer = "abcdefghijklmnopqrstuvwxyz012345";
        register_redaction_value(secret);

        let appender = tracing_appender::rolling::daily(&log_dir, LOG_FILE_PREFIX);
        let (non_blocking, worker_guard) = tracing_appender::non_blocking(appender);
        let subscriber = tracing_subscriber::registry().with(
            tracing_subscriber::fmt::layer()
                .with_ansi(false)
                .with_writer(move || RedactingWriter::new(non_blocking.clone())),
        );
        tracing::subscriber::with_default(subscriber, || {
            tracing::info!(canary = %secret, "registered secret in a field");
            tracing::warn!("pattern token {token} and bearer {bearer}");
        });
        drop(worker_guard);

        let logs = read_log_files(&log_dir)?;
        assert!(
            logs.contains("[REDACTED]"),
            "expected redaction marker in logs: {logs}"
        );
        assert!(!logs.contains(secret), "registered secret leaked: {logs}");
        assert!(!logs.contains(token), "token leaked: {logs}");
        assert!(!logs.contains(bearer), "bearer token leaked: {logs}");
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn telemetry_init_is_idempotent_and_writes_logs() -> Result<(), String> {
        let dir = temp_dir("init")?;
        let config = TelemetryConfig {
            enabled: true,
            log_dir: None,
            level: "info".to_owned(),
        };
        let first = init_telemetry(&dir, &config);
        let second = init_telemetry(&dir, &config);
        if let Some(error) = first.init_error() {
            return Err(format!("telemetry init failed: {error}"));
        }
        assert!(first.is_enabled());
        assert_eq!(first.log_dir(), second.log_dir());
        tracing::info!("telemetry idempotency canary line");
        flush_telemetry();
        let logs = read_log_files(&dir.join(LOG_DIR_NAME))?;
        assert!(
            logs.contains("telemetry idempotency canary line"),
            "expected log line in {logs}"
        );
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn telemetry_disabled_writes_nothing() -> Result<(), String> {
        let dir = temp_dir("disabled")?;
        let config = TelemetryConfig {
            enabled: false,
            log_dir: None,
            level: "info".to_owned(),
        };
        let guard = init_telemetry(&dir, &config);
        assert!(!guard.is_enabled());
        assert!(guard.log_dir().is_none());
        assert!(!dir.join(LOG_DIR_NAME).exists());
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn telemetry_crash_report_redacts_secrets_and_records_fields() -> Result<(), String> {
        let dir = temp_dir("crash")?;
        let secret = "crash-report-canary-9876";
        register_redaction_value(secret);
        let details = CrashDetails {
            message: format!("panicked with {secret} and ghp_abcdefghijklmnop1234"),
            location: Some("src/main.rs:42:7".to_owned()),
            backtrace: Some(format!("frame with {secret}")),
            active_recovery_transactions: Vec::new(),
        };
        let path = write_crash_report(&dir, "2.0.0", CURRENT_SCHEMA_VERSION, &details)?;
        let raw = std::fs::read_to_string(&path).map_err(|err| err.to_string())?;
        assert!(!raw.contains(secret), "secret leaked: {raw}");
        assert!(
            !raw.contains("ghp_abcdefghijklmnop1234"),
            "token leaked: {raw}"
        );
        assert!(raw.contains("\"appVersion\": \"2.0.0\""));
        assert!(raw.contains("\"schemaVersion\": 1"));
        assert!(raw.contains("\"activeRecoveryTransactions\": []"));
        assert!(raw.contains("[REDACTED]"));
        assert!(path.starts_with(dir.join(CRASH_DIR_NAME)));
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn telemetry_diagnostics_export_copies_redacted_logs_and_report() -> Result<(), String> {
        let dir = temp_dir("diagnostics")?;
        let secret = "diagnostics-canary-123456";
        register_redaction_value(secret);
        let log_dir = dir.join(LOG_DIR_NAME);
        std::fs::create_dir_all(&log_dir).map_err(|err| err.to_string())?;
        let log_name = "openagent.log.2026-12-21";
        std::fs::write(
            log_dir.join(log_name),
            format!("line with {secret} and sk-or-v1-abcdef1234567890\n"),
        )
        .map_err(|err| err.to_string())?;

        let mut input = DiagnosticsInput::new("2.0.0", CURRENT_SCHEMA_VERSION);
        input.database_integrity = "store.json parsed".to_owned();
        input.capability_probes = vec![CapabilityProbe::new(
            "sandbox",
            "unsupported",
            Some(format!("no backend with {secret}")),
        )];
        let bundle = export_diagnostics(&dir, &input)?;
        let report =
            std::fs::read_to_string(bundle.join("report.json")).map_err(|err| err.to_string())?;
        assert!(report.contains("\"appVersion\": \"2.0.0\""));
        assert!(report.contains("\"schemaVersion\": 1"));
        assert!(report.contains("\"databaseIntegrity\": \"store.json parsed\""));
        assert!(report.contains("\"name\": \"sandbox\""));
        assert!(report.contains("\"status\": \"unsupported\""));
        assert!(
            !report.contains(secret),
            "secret leaked into report: {report}"
        );
        assert!(!report.contains("abcdef1234567890"));

        let copied = std::fs::read_to_string(bundle.join("logs").join(log_name))
            .map_err(|err| err.to_string())?;
        assert!(copied.contains("[REDACTED]"));
        assert!(
            !copied.contains(secret),
            "secret leaked into log copy: {copied}"
        );
        assert!(!copied.contains("abcdef1234567890"));
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn telemetry_diagnostics_export_truncates_oversized_logs() -> Result<(), String> {
        let dir = temp_dir("diagnostics-big")?;
        let log_dir = dir.join(LOG_DIR_NAME);
        std::fs::create_dir_all(&log_dir).map_err(|err| err.to_string())?;
        let log_name = "openagent.log.big";
        let limit = usize::try_from(MAX_DIAGNOSTICS_LOG_FILE_BYTES)
            .map_err(|err| format!("log limit does not fit usize: {err}"))?;
        let bytes = vec![b'a'; limit + 1024];
        std::fs::write(log_dir.join(log_name), &bytes).map_err(|err| err.to_string())?;

        let bundle = export_diagnostics(&dir, &DiagnosticsInput::new("2.0.0", 1))?;
        let report =
            std::fs::read_to_string(bundle.join("report.json")).map_err(|err| err.to_string())?;
        assert!(report.contains("\"truncated\": true"));
        let copied =
            std::fs::metadata(bundle.join("logs").join(log_name)).map_err(|err| err.to_string())?;
        assert!(copied.len() <= MAX_DIAGNOSTICS_LOG_FILE_BYTES);
        assert!(copied.len() > 0);
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    struct CrashContextRestore {
        schema_version: Option<u32>,
        active_recovery_transactions: Vec<String>,
    }

    impl CrashContextRestore {
        fn capture() -> Self {
            let guard = lock_crash_context();
            Self {
                schema_version: guard.schema_version,
                active_recovery_transactions: guard.active_recovery_transactions.clone(),
            }
        }
    }

    impl Drop for CrashContextRestore {
        fn drop(&mut self) {
            let mut guard = lock_crash_context();
            guard.schema_version = self.schema_version;
            guard.active_recovery_transactions =
                std::mem::take(&mut self.active_recovery_transactions);
        }
    }

    #[test]
    fn telemetry_crash_report_uses_registered_schema_and_recovery_txns() -> Result<(), String> {
        let _restore = CrashContextRestore::capture();
        let dir = temp_dir("crash-live-context")?;
        let secret = "recovery-txn-canary-7412";
        register_redaction_value(secret);

        let live_schema = crate::db::APP_SCHEMA_VERSION;
        set_crash_schema_version(live_schema);
        set_active_recovery_transactions(vec![
            "txn-live-001".to_owned(),
            format!("txn-secret-{secret}"),
        ]);

        assert_eq!(crash_schema_version(), Some(live_schema));
        let txns = active_recovery_transactions();
        assert_eq!(txns.len(), 2);
        assert_eq!(txns[0], "txn-live-001");
        assert!(txns[1].contains("[REDACTED]"));
        assert!(!txns[1].contains(secret), "secret leaked into snapshot");

        let details = CrashDetails {
            message: "panic with live context".to_owned(),
            location: Some("src/lib.rs:10:1".to_owned()),
            backtrace: None,
            active_recovery_transactions: txns,
        };
        let crash_path = write_crash_report(
            &dir,
            "2.0.0",
            crash_schema_version().unwrap_or(CURRENT_SCHEMA_VERSION),
            &details,
        )?;
        let crash_raw = std::fs::read_to_string(&crash_path).map_err(|err| err.to_string())?;
        assert!(crash_raw.contains(&format!("\"schemaVersion\": {live_schema}")));
        assert!(crash_raw.contains("\"txn-live-001\""));
        assert!(crash_raw.contains("[REDACTED]"));
        assert!(!crash_raw.contains(secret), "secret leaked into crash JSON");

        let bundle = export_diagnostics(&dir, &DiagnosticsInput::new("2.0.0", 0))?;
        let report_raw =
            std::fs::read_to_string(bundle.join("report.json")).map_err(|err| err.to_string())?;
        assert!(report_raw.contains(&format!("\"schemaVersion\": {live_schema}")));
        assert!(report_raw.contains("\"txn-live-001\""));
        assert!(report_raw.contains("[REDACTED]"));
        assert!(
            !report_raw.contains(secret),
            "secret leaked into diagnostics report"
        );

        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }
}
