//! Rolling file logging subscriber and redacting non-blocking writer.

use super::redact::redact_for_log;
use super::{LOG_DIR_NAME, LOG_FILE_PREFIX};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime};
use tracing_appender::non_blocking::{NonBlocking, WorkerGuard};
use tracing_subscriber::prelude::*;

/// Maximum retention age in days for local rolling log files (`GRC-5`).
pub const MAX_LOG_RETENTION_DAYS: u64 = 14;
/// Maximum cumulative disk size in bytes for local rolling log files (`64 MiB`, `GRC-5`).
pub const MAX_LOG_DISK_BYTES: u64 = 64 * 1024 * 1024;

/// Numeric token counts recorded on a structured [`TraceEvent`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TraceUsage {
    /// Input/prompt tokens.
    pub input_tokens: u64,
    /// Output/completion tokens.
    pub output_tokens: u64,
    /// Cached input tokens.
    pub cached_input_tokens: u64,
    /// Reasoning tokens.
    pub reasoning_tokens: u64,
}

/// Structured redacted local trace event carrying all 12 correlation fields (`GRC-4`).
///
/// Intentionally omits raw prompts, tool arguments, tool results, authorization headers,
/// and base64 media payloads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TraceEvent {
    /// Owning session identifier.
    pub session_id: String,
    /// Owning run identifier.
    pub run_id: String,
    /// Monotonic logical turn identifier.
    pub logical_turn_id: u64,
    /// Agent execution scope (`"main"` or exact subagent identifier).
    pub agent_scope: String,
    /// Durable attempt identifier.
    pub attempt_id: String,
    /// Optional tool call identifier.
    pub tool_call_id: Option<String>,
    /// Optional provider connection identifier.
    pub connection_id: Option<String>,
    /// Execution phase label.
    pub phase: String,
    /// Optional redacted error class label.
    pub error_class: Option<String>,
    /// Optional recovery decision label.
    pub recovery_decision: Option<String>,
    /// Duration in milliseconds.
    pub duration_ms: u64,
    /// Optional numeric token usage counts.
    pub usage: Option<TraceUsage>,
}

/// Summary returned by [`prune_log_dir`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LogPruneReport {
    /// Number of expired or over-cap log files deleted.
    pub deleted_files: usize,
    /// Total bytes removed from disk.
    pub deleted_bytes: u64,
    /// Remaining cumulative log bytes in the directory.
    pub remaining_bytes: u64,
}

/// Emits a structured redacted local trace event with all 12 correlation fields.
///
/// Every string metadata field is scrubbed via [`redact_for_log`]. Raw prompts,
/// tool arguments, tool results, authorization headers, and base64 payloads are
/// never included.
pub fn emit_trace_event(event: &TraceEvent) {
    let session_id = redact_for_log(&event.session_id);
    let run_id = redact_for_log(&event.run_id);
    let agent_scope = redact_for_log(&event.agent_scope);
    let attempt_id = redact_for_log(&event.attempt_id);
    let tool_call_id = event
        .tool_call_id
        .as_deref()
        .map(redact_for_log)
        .unwrap_or_default();
    let connection_id = event
        .connection_id
        .as_deref()
        .map(redact_for_log)
        .unwrap_or_default();
    let phase = redact_for_log(&event.phase);
    let error_class = event
        .error_class
        .as_deref()
        .map(redact_for_log)
        .unwrap_or_default();
    let recovery_decision = event
        .recovery_decision
        .as_deref()
        .map(redact_for_log)
        .unwrap_or_default();
    let usage = event.usage.unwrap_or_default();
    tracing::info!(
        target: "openagent.trace",
        session_id = %session_id,
        run_id = %run_id,
        logical_turn_id = event.logical_turn_id,
        agent_scope = %agent_scope,
        attempt_id = %attempt_id,
        tool_call_id = %tool_call_id,
        connection_id = %connection_id,
        phase = %phase,
        error_class = %error_class,
        recovery_decision = %recovery_decision,
        duration_ms = event.duration_ms,
        input_tokens = usage.input_tokens,
        output_tokens = usage.output_tokens,
        cached_input_tokens = usage.cached_input_tokens,
        reasoning_tokens = usage.reasoning_tokens,
        "structured trace event"
    );
}

#[cfg(unix)]
pub(super) fn set_private_log_dir_mode(path: &Path) {
    use std::os::unix::fs::PermissionsExt as _;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700));
}

#[cfg(not(unix))]
pub(super) fn set_private_log_dir_mode(_path: &Path) {
    // On Windows, %APPDATA%\openagent\logs inherits the per-user profile ACL.
}

#[cfg(unix)]
pub(super) fn set_private_log_file_mode(path: &Path) {
    use std::os::unix::fs::PermissionsExt as _;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
}

#[cfg(not(unix))]
pub(super) fn set_private_log_file_mode(_path: &Path) {}

/// Returns `true` only when `path` is a regular, non-symlink, non-reparse-point
/// rolling log file matching `openagent.log.*`.
pub(super) fn is_safe_rolling_log_file(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    if !name.starts_with("openagent.log.") {
        return false;
    }
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    let ft = meta.file_type();
    if ft.is_symlink() || !ft.is_file() {
        return false;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt as _;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
            return false;
        }
    }
    true
}

/// Deletes log files older than `max_age` and oldest-first beyond `max_bytes`.
///
/// On Unix, tightens directory permissions to `0o700` and file permissions to `0o600`.
/// On Windows, `%APPDATA%\openagent\logs` inherits the per-user profile ACL.
///
/// # Errors
///
/// Returns a redacted error string if the directory cannot be scanned or pruned.
pub fn prune_log_dir(
    dir: &Path,
    now: SystemTime,
    max_age: Duration,
    max_bytes: u64,
) -> Result<LogPruneReport, String> {
    if !dir.exists() {
        return Ok(LogPruneReport::default());
    }
    set_private_log_dir_mode(dir);
    let entries = std::fs::read_dir(dir)
        .map_err(|err| redact_for_log(&format!("failed to read log directory: {err}")))?;
    let mut files: Vec<(SystemTime, PathBuf, u64)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !is_safe_rolling_log_file(&path) {
            continue;
        }
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        let mtime = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        files.push((mtime, path, meta.len()));
    }
    // Sort oldest-first with deterministic path tie-breaker.
    files.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

    let mut report = LogPruneReport::default();
    let mut surviving: Vec<(SystemTime, PathBuf, u64)> = Vec::with_capacity(files.len());
    for (mtime, path, len) in files {
        let age = now.duration_since(mtime).unwrap_or(Duration::ZERO);
        if age > max_age && std::fs::remove_file(&path).is_ok() {
            report.deleted_files = report.deleted_files.saturating_add(1);
            report.deleted_bytes = report.deleted_bytes.saturating_add(len);
            continue;
        }
        surviving.push((mtime, path, len));
    }
    let mut total_bytes: u64 = surviving
        .iter()
        .map(|(_, _, len)| *len)
        .fold(0u64, u64::saturating_add);
    for (_, path, len) in surviving {
        if total_bytes > max_bytes && std::fs::remove_file(&path).is_ok() {
            report.deleted_files = report.deleted_files.saturating_add(1);
            report.deleted_bytes = report.deleted_bytes.saturating_add(len);
            total_bytes = total_bytes.saturating_sub(len);
        } else {
            set_private_log_file_mode(&path);
        }
    }
    report.remaining_bytes = total_bytes;
    Ok(report)
}

const DEFAULT_LOG_LEVEL: &str = "info";
const ENV_TELEMETRY: &str = "OPENAGENT_TELEMETRY";
const ENV_LOG_LEVEL: &str = "OPENAGENT_LOG_LEVEL";

static INSTALLED: OnceLock<InstalledTelemetry> = OnceLock::new();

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
    let _ = prune_log_dir(
        log_dir,
        SystemTime::now(),
        Duration::from_secs(MAX_LOG_RETENTION_DAYS * 86_400),
        MAX_LOG_DISK_BYTES,
    );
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
pub(super) struct RedactingWriter {
    inner: NonBlocking,
    buffer: Vec<u8>,
}

impl RedactingWriter {
    pub(super) fn new(inner: NonBlocking) -> Self {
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
