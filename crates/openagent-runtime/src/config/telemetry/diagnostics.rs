//! Bounded, redacted diagnostics bundle export.

use super::crash::{
    REPORT_COUNTER, active_recovery_transactions, crash_schema_version, newest_log_file,
};
use super::logging::{
    is_safe_rolling_log_file, set_private_log_dir_mode, set_private_log_file_mode,
};
use super::redact::redact_for_log;
use super::{
    CURRENT_SCHEMA_VERSION, DIAGNOSTICS_DIR_NAME, LOG_DIR_NAME, MAX_DIAGNOSTICS_LOG_FILE_BYTES,
    MAX_DIAGNOSTICS_LOG_TOTAL_BYTES,
};
use crate::store::{atomic_write_file, now_ms};
use serde::{Deserialize, Serialize};
use std::io::{Read as _, Seek as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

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
        redact_for_log(&format!(
            "failed to create diagnostics directory {}: {err}",
            root.display()
        ))
    })?;
    set_private_log_dir_mode(&root);
    let sequence = REPORT_COUNTER.fetch_add(1, Ordering::Relaxed);
    let bundle = root.join(format!(
        "diagnostics-{}-{}-{sequence}",
        now_ms(),
        std::process::id()
    ));
    std::fs::create_dir_all(&bundle).map_err(|err| {
        redact_for_log(&format!(
            "failed to create diagnostics bundle {}: {err}",
            bundle.display()
        ))
    })?;
    set_private_log_dir_mode(&bundle);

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
    let report_path = bundle.join("report.json");
    let json =
        serde_json::to_string_pretty(&report).map_err(|err| redact_for_log(&err.to_string()))?;
    atomic_write_file(&report_path, json.as_bytes()).map_err(|err| redact_for_log(&err))?;
    set_private_log_file_mode(&report_path);
    Ok(bundle)
}

fn cap_utf8_at_budget(text: &str, max_bytes: usize) -> &str {
    if text.len() <= max_bytes {
        return text;
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    // Prefer trimming at the last newline so a `[REDACTED]` marker or line is not split.
    if let Some(nl) = text[..end].rfind('\n') {
        &text[..=nl]
    } else {
        &text[..end]
    }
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
            return Err(redact_for_log(&format!(
                "failed to read log directory {}: {err}",
                source_dir.display()
            )));
        }
    };
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| is_safe_rolling_log_file(path))
        .collect();
    paths.sort();
    std::fs::create_dir_all(dest_dir).map_err(|err| {
        redact_for_log(&format!(
            "failed to create diagnostics log directory {}: {err}",
            dest_dir.display()
        ))
    })?;
    set_private_log_dir_mode(dest_dir);

    let mut remaining = MAX_DIAGNOSTICS_LOG_TOTAL_BYTES;
    for path in paths {
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let size = std::fs::symlink_metadata(&path)
            .map_err(|err| {
                redact_for_log(&format!(
                    "failed to stat log file {}: {err}",
                    path.display()
                ))
            })?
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
        let (raw_bytes, truncated) = read_log_tail(&path, budget)?;
        let safe_text: std::borrow::Cow<'_, str> = if truncated {
            if let Some(idx) = raw_bytes.iter().position(|&b| b == b'\n') {
                String::from_utf8_lossy(&raw_bytes[idx + 1..])
            } else {
                std::borrow::Cow::Borrowed(
                    "[partial leading log line omitted: no newline boundary within tail budget]\n",
                )
            }
        } else {
            String::from_utf8_lossy(&raw_bytes)
        };
        let redacted = redact_for_log(&safe_text);
        let budget_usize = usize::try_from(budget).unwrap_or(usize::MAX);
        let final_text = cap_utf8_at_budget(&redacted, budget_usize);
        let dest_path = dest_dir.join(name);
        std::fs::write(&dest_path, final_text.as_bytes()).map_err(|err| {
            redact_for_log(&format!(
                "failed to write diagnostics log {}: {err}",
                dest_path.display()
            ))
        })?;
        set_private_log_file_mode(&dest_path);
        let copied_bytes = u64::try_from(final_text.len()).unwrap_or(u64::MAX);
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
        .map_err(|err| redact_for_log(&format!("failed to open {}: {err}", path.display())))?;
    let size = file
        .metadata()
        .map_err(|err| redact_for_log(&format!("failed to stat {}: {err}", path.display())))?
        .len();
    let truncated = size > limit;
    if truncated {
        file.seek(std::io::SeekFrom::Start(size - limit))
            .map_err(|err| redact_for_log(&format!("failed to seek {}: {err}", path.display())))?;
    }
    let mut bytes = Vec::new();
    file.take(limit)
        .read_to_end(&mut bytes)
        .map_err(|err| redact_for_log(&format!("failed to read {}: {err}", path.display())))?;
    Ok((bytes, truncated))
}
