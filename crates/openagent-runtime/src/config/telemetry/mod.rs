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

mod crash;
mod diagnostics;
mod logging;
mod redact;

#[cfg(test)]
mod tests;

pub use crash::{
    CrashDetails, CrashReport, active_recovery_transactions, crash_schema_version,
    install_panic_hook, set_active_recovery_transactions, set_crash_schema_version,
    write_crash_report,
};
pub use diagnostics::{
    CapabilityProbe, CopiedLog, DiagnosticsInput, DiagnosticsReport, SkippedLog, export_diagnostics,
};
pub use logging::{
    LogPruneReport, MAX_LOG_DISK_BYTES, MAX_LOG_RETENTION_DAYS, TelemetryConfig, TelemetryGuard,
    TraceEvent, TraceUsage, emit_trace_event, flush_telemetry, init_telemetry, prune_log_dir,
    startup_span,
};
pub use redact::{redact_for_log, register_redaction_value, register_redaction_values};
pub(crate) use redact::{registered_redaction_values, registered_short_redaction_values};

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
