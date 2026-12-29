use super::crash::lock_crash_context;
use super::logging::RedactingWriter;
use super::*;
use crate::store::now_ms;
use std::path::{Path, PathBuf};
use tracing_subscriber::prelude::*;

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
    let text =
        format!("field {secret} token sk-or-v1-abcdef1234567890 bearer abcdefghijklmnopqrstuvwxyz");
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
        guard.active_recovery_transactions = std::mem::take(&mut self.active_recovery_transactions);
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

#[test]
fn imp30_prune_diagnostics_and_crash_ignore_non_log_files_and_symlinks() -> Result<(), String> {
    let dir = temp_dir("imp30-filter")?;
    let log_dir = dir.join(LOG_DIR_NAME);
    std::fs::create_dir_all(&log_dir).map_err(|err| err.to_string())?;
    let non_log = log_dir.join("notes.txt");
    let valid_log = log_dir.join("openagent.log.2026-12-21");
    let outside_secret = dir.join("outside-secret.txt");
    std::fs::write(&non_log, vec![b'n'; 1024]).map_err(|err| err.to_string())?;
    std::fs::write(&valid_log, b"valid log line\n").map_err(|err| err.to_string())?;
    std::fs::write(&outside_secret, b"OUTSIDE_CANARY_999\n").map_err(|err| err.to_string())?;

    let symlink_path = log_dir.join("openagent.log.link");
    #[cfg(unix)]
    let symlink_created = std::os::unix::fs::symlink(&outside_secret, &symlink_path).is_ok();
    #[cfg(windows)]
    let symlink_created =
        std::os::windows::fs::symlink_file(&outside_secret, &symlink_path).is_ok();

    let bundle = export_diagnostics(&dir, &DiagnosticsInput::new("2.0.0", 1))?;
    assert!(
        !bundle.join("logs").join("notes.txt").exists(),
        "non-log file must not be copied into diagnostics bundle"
    );
    if symlink_created {
        assert!(
            !bundle.join("logs").join("openagent.log.link").exists(),
            "symlink must not be copied into diagnostics bundle"
        );
    }

    let newest = crash::newest_log_file(&log_dir);
    assert_eq!(
        newest.as_deref(),
        Some(valid_log.as_path()),
        "newest_log_file must ignore non-log files and symlinks"
    );

    let report = prune_log_dir(
        &log_dir,
        std::time::SystemTime::now() + std::time::Duration::from_secs(3600),
        std::time::Duration::from_secs(1),
        0,
    )?;
    assert!(
        non_log.exists(),
        "prune_log_dir must never delete non-log files"
    );
    assert!(
        !valid_log.exists(),
        "prune_log_dir should delete expired openagent.log.* file"
    );
    assert!(outside_secret.exists(), "symlink target must remain intact");
    assert_eq!(report.deleted_files, 1);

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn imp30_diagnostics_tail_cut_drops_partial_leading_line_and_caps_post_redaction()
-> Result<(), String> {
    let dir = temp_dir("imp30-tail")?;
    let log_dir = dir.join(LOG_DIR_NAME);
    std::fs::create_dir_all(&log_dir).map_err(|err| err.to_string())?;
    let log_name = "openagent.log.boundary";
    let limit = usize::try_from(MAX_DIAGNOSTICS_LOG_FILE_BYTES)
        .map_err(|err| format!("log limit does not fit usize: {err}"))?;

    // Place a line whose secret starts just before the tail-cut offset so naive
    // tail slicing leaves a raw suffix fragment (e.g. `BoundarySecretTail9999`).
    let secret_tail = "BoundarySecretTail9999";
    let full_secret = format!("sk-or-v1-{secret_tail}");
    let prefix_len = 256usize;
    let tail_line = format!("prefix {full_secret} suffix\n");
    let safe_after = "clean trailing line\n";
    let mut content = vec![b'x'; prefix_len];
    content.extend_from_slice(tail_line.as_bytes());
    let pad_len = limit
        .saturating_sub(safe_after.len())
        .saturating_sub(secret_tail.len() + 10);
    content.extend(std::iter::repeat_n(b'y', pad_len));
    content.push(b'\n');
    content.extend_from_slice(safe_after.as_bytes());
    std::fs::write(log_dir.join(log_name), &content).map_err(|err| err.to_string())?;

    let bundle = export_diagnostics(&dir, &DiagnosticsInput::new("2.0.0", 1))?;
    let copied = std::fs::read_to_string(bundle.join("logs").join(log_name))
        .map_err(|err| err.to_string())?;
    assert!(
        !copied.contains(secret_tail),
        "partial leading line after tail cut leaked secret tail fragment"
    );
    assert!(
        copied.len() <= limit,
        "copied log exceeded post-redaction byte budget: {} > {limit}",
        copied.len()
    );
    assert!(copied.contains(safe_after));
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}
