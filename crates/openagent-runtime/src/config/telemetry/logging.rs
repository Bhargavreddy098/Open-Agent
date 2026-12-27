//! Rolling file logging subscriber and redacting non-blocking writer.

use super::redact::redact_for_log;
use super::{LOG_DIR_NAME, LOG_FILE_PREFIX};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use tracing_appender::non_blocking::{NonBlocking, WorkerGuard};
use tracing_subscriber::prelude::*;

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
