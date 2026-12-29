//! Startup integrity checks, billing clamps, automation formatting, and small helpers.

use super::{AUTOMATION_NOTICE_MAX_CHARS, AUTOMATION_SUMMARY_MAX_CHARS, AUTOMATION_TIMEOUT_SECS};
use openagent_protocol::policy::WorkspaceRoot;
use openagent_protocol::{
    AutomationId, AutomationKind, AutomationTask, ChatMessage, MAX_SESSION_SUBAGENTS, SessionId,
    SessionUsage, SubagentRecord, ToolStatus,
};
use openagent_runtime::artifacts::ArtifactStore;
use openagent_runtime::db::{
    ArtifactExists, BilledTotals, ReconcileDiagnostic, RecoveryTxnState, SqliteStore, SqliteWriter,
    SqliteWriterHandle,
};
use openagent_runtime::process_service::{ProcessError, ProcessOutcome};
use openagent_runtime::{
    LocalStore, instructions, now_ms, redact_with_values, telemetry, validate_transcript,
};
use std::collections::BTreeMap;
use std::path::Path;

struct NoopArtifacts;

impl ArtifactExists for NoopArtifacts {
    fn exists(&self, _artifact_id: &str) -> bool {
        false
    }
}

fn format_reconcile_diagnostic(diag: &ReconcileDiagnostic) -> String {
    match diag {
        ReconcileDiagnostic::StrandedPrepared { attempt_id } => format!(
            "Startup reconciliation moved stranded prepared attempt '{attempt_id}' to failed_pre_dispatch."
        ),
        ReconcileDiagnostic::UnconfirmedDispatched { attempt_id } => format!(
            "Startup reconciliation marked unconfirmed dispatched attempt '{attempt_id}' as outcome_unknown."
        ),
        ReconcileDiagnostic::ArtifactMissing {
            attempt_id,
            artifact_id,
        } => format!(
            "Startup reconciliation detected missing artifact '{artifact_id}' for attempt '{attempt_id}'."
        ),
    }
}

const MAX_RECONCILE_TRANSCRIPTS: usize = 256;
const MAX_RECONCILE_TRANSCRIPT_BYTES: u64 = 8 * 1024 * 1024;
const MAX_RECONCILE_ARTIFACT_REFS: usize = 4096;

fn is_non_symlink_file(path: &Path) -> bool {
    std::fs::symlink_metadata(path)
        .is_ok_and(|meta| !meta.file_type().is_symlink() && meta.is_file())
}

fn is_non_symlink_dir(path: &Path) -> bool {
    std::fs::symlink_metadata(path)
        .is_ok_and(|meta| !meta.file_type().is_symlink() && meta.is_dir())
}

fn is_sha256_hex(candidate: &str) -> bool {
    candidate.len() == 64
        && candidate
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn extract_artifact_ids_from_text(text: &str, out: &mut Vec<String>) {
    let mut rest = text;
    while let Some(pos) = rest.find("artifact_id") {
        rest = &rest[pos + "artifact_id".len()..];
        let trimmed = rest.trim_start_matches(['"', '\'', ' ', '=', ':']);
        if trimmed.len() >= 64 {
            let candidate = &trimmed[..64];
            let boundary_ok = trimmed
                .as_bytes()
                .get(64)
                .is_none_or(|b| !b.is_ascii_hexdigit());
            if boundary_ok && is_sha256_hex(candidate) {
                out.push(candidate.to_owned());
                rest = &trimmed[64..];
            }
        }
    }
}

fn collect_refs_from_transcript(path: &Path, out: &mut Vec<(String, String)>) {
    if out.len() >= MAX_RECONCILE_ARTIFACT_REFS || !is_non_symlink_file(path) {
        return;
    }
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return;
    };
    if meta.len() > MAX_RECONCILE_TRANSCRIPT_BYTES {
        return;
    }
    let Ok(bytes) = std::fs::read(path) else {
        return;
    };
    let Ok(parsed) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return;
    };
    let messages = instructions::transcript_messages(&parsed).unwrap_or(&[]);
    for msg in messages {
        if out.len() >= MAX_RECONCILE_ARTIFACT_REFS {
            return;
        }
        let Some(attempt_id) = msg
            .get("attempt_id")
            .and_then(serde_json::Value::as_str)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let mut ids = Vec::new();
        if let Some(direct) = msg.get("artifact_id").and_then(serde_json::Value::as_str)
            && is_sha256_hex(direct)
        {
            ids.push(direct.to_owned());
        }
        if let Some(content) = msg.get("content").and_then(serde_json::Value::as_str) {
            extract_artifact_ids_from_text(content, &mut ids);
        } else if let Some(parts) = msg.get("content").and_then(serde_json::Value::as_array) {
            for part in parts {
                if let Some(text) = part.get("text").and_then(serde_json::Value::as_str) {
                    extract_artifact_ids_from_text(text, &mut ids);
                }
            }
        }
        for artifact_id in ids {
            if out.len() >= MAX_RECONCILE_ARTIFACT_REFS {
                return;
            }
            out.push((attempt_id.to_owned(), artifact_id));
        }
    }
}

fn collect_referenced_artifacts(data_dir: &Path) -> Vec<(String, String)> {
    let freehand_dir = data_dir.join("freehand");
    if !is_non_symlink_dir(&freehand_dir) {
        return Vec::new();
    }
    let Ok(sessions) = std::fs::read_dir(&freehand_dir) else {
        return Vec::new();
    };
    let mut refs = Vec::new();
    let mut scanned = 0_usize;
    for session_entry in sessions.flatten() {
        if scanned >= MAX_RECONCILE_TRANSCRIPTS || refs.len() >= MAX_RECONCILE_ARTIFACT_REFS {
            break;
        }
        let session_path = session_entry.path();
        if !is_non_symlink_dir(&session_path) {
            continue;
        }
        let tx_path = session_path.join("transcript.json");
        if tx_path.exists() {
            collect_refs_from_transcript(&tx_path, &mut refs);
            scanned = scanned.saturating_add(1);
        }
        let subagents_dir = session_path.join("subagents");
        if !is_non_symlink_dir(&subagents_dir) {
            continue;
        }
        let Ok(subagents) = std::fs::read_dir(&subagents_dir) else {
            continue;
        };
        for sub_entry in subagents.flatten() {
            if scanned >= MAX_RECONCILE_TRANSCRIPTS || refs.len() >= MAX_RECONCILE_ARTIFACT_REFS {
                break;
            }
            let sub_path = sub_entry.path();
            if !is_non_symlink_dir(&sub_path) {
                continue;
            }
            let sub_tx = sub_path.join("transcript.json");
            if sub_tx.exists() {
                collect_refs_from_transcript(&sub_tx, &mut refs);
                scanned = scanned.saturating_add(1);
            }
        }
    }
    refs
}

fn reconcile_startup_attempts_on_boot(
    db: &mut SqliteStore,
    sqlite_path: &Path,
    startup_warnings: &mut Vec<String>,
) {
    let data_dir = sqlite_path.parent().unwrap_or_else(|| Path::new("."));
    let artifacts_storage = match ArtifactStore::open(data_dir) {
        Ok(store) => Some(store),
        Err(err) => {
            startup_warnings.push(format!(
                "Failed to open artifact store for startup reconciliation: {err}"
            ));
            None
        }
    };
    let noop = NoopArtifacts;
    let artifacts: &dyn ArtifactExists = match artifacts_storage.as_ref() {
        Some(store) => store,
        None => &noop,
    };
    let artifact_refs = collect_referenced_artifacts(data_dir);
    match db.reconcile_startup_attempts(&artifact_refs, artifacts, now_unix_secs()) {
        Ok(report) => {
            for diag in &report.diagnostics {
                startup_warnings.push(format_reconcile_diagnostic(diag));
            }
        }
        Err(err) => {
            startup_warnings.push(format!(
                "Startup attempt reconciliation failed for openagent.sqlite: {err}"
            ));
        }
    }
}

#[cfg(test)]
pub(super) fn open_sqlite_authority(
    path: &Path,
    startup_warnings: &mut Vec<String>,
) -> (Option<SqliteWriterHandle>, Option<String>, bool) {
    let (_writer, handle, blocked, failed) =
        open_sqlite_authority_with_writer(path, startup_warnings);
    (handle, blocked, failed)
}

pub(super) fn open_sqlite_authority_with_writer(
    path: &Path,
    startup_warnings: &mut Vec<String>,
) -> (
    Option<SqliteWriter>,
    Option<SqliteWriterHandle>,
    Option<String>,
    bool,
) {
    match SqliteStore::open(path) {
        Ok(mut db) => {
            let mut integrity_failed = false;
            let mut mutating_blocked = None;
            if inspect_sqlite_on_startup(&db, startup_warnings) {
                integrity_failed = true;
                mutating_blocked = Some(
                    "SQLite integrity check failed for openagent.sqlite; mutating runs are blocked to protect durable history."
                        .to_owned(),
                );
            } else {
                reconcile_startup_attempts_on_boot(&mut db, path, startup_warnings);
            }
            match SqliteWriter::start(db) {
                Ok(writer) => {
                    let handle = writer.handle();
                    (
                        Some(writer),
                        Some(handle),
                        mutating_blocked,
                        integrity_failed,
                    )
                }
                Err(err) => {
                    let msg = format!(
                        "SQLite writer actor failed to start; mutating runs are blocked: {err}"
                    );
                    startup_warnings.push(msg.clone());
                    (None, None, Some(msg), true)
                }
            }
        }
        Err(err) => {
            let msg =
                format!("SQLite authority store failed to open; mutating runs are blocked: {err}");
            startup_warnings.push(msg.clone());
            (None, None, Some(msg), true)
        }
    }
}

pub(super) fn inspect_sqlite_on_startup(
    db: &SqliteStore,
    startup_warnings: &mut Vec<String>,
) -> bool {
    let mut integrity_failed = false;
    if let Err(err) = db.integrity_check() {
        integrity_failed = true;
        startup_warnings.push(format!(
            "SQLite integrity check failed for openagent.sqlite: {err}"
        ));
    }

    match db.schema_version() {
        Ok(version) => telemetry::set_crash_schema_version(version),
        Err(err) => startup_warnings.push(format!("Failed to read SQLite schema version: {err}")),
    }

    // Incomplete recovery transactions are surfaced rather than rolled back blindly
    // because rows may belong to different workspace roots; running
    // `RecoveryEngine::recover_on_startup` against an arbitrary root would falsely
    // mark healthy transactions as `needs_manual`.
    match db.list_incomplete_recovery_transactions() {
        Ok(txns) => {
            let needs_manual = txns
                .iter()
                .filter(|txn| txn.state == RecoveryTxnState::NeedsManual)
                .count();
            let txn_ids: Vec<String> = txns.iter().map(|txn| txn.txn_id.clone()).collect();
            telemetry::set_active_recovery_transactions(txn_ids);
            if needs_manual > 0 {
                startup_warnings.push(format!(
                    "{needs_manual} recovery transaction(s) require manual review ({} incomplete total); files were preserved untouched.",
                    txns.len()
                ));
            } else if !txns.is_empty() {
                startup_warnings.push(format!(
                    "{} incomplete recovery transaction(s) found on startup; review before modifying affected workspace files.",
                    txns.len()
                ));
            }
        }
        Err(err) => {
            telemetry::set_active_recovery_transactions(Vec::new());
            startup_warnings.push(format!(
                "Failed to inspect recovery transactions in openagent.sqlite: {err}"
            ));
        }
    }

    integrity_failed
}

pub(super) fn check_session_transcript_on_startup(
    store: &LocalStore,
    session_id: Option<&SessionId>,
) -> Option<String> {
    let sid = session_id?;
    let dir = match store.freehand_session_dir(sid.as_str()) {
        Ok(dir) => dir,
        Err(err) => {
            return Some(format!(
                "Active session '{}' has invalid transcript directory: {err}",
                sid.as_str()
            ));
        }
    };
    let transcript_path = dir.join("transcript.json");
    if !transcript_path.exists() {
        return None;
    }
    let raw = match std::fs::read_to_string(&transcript_path) {
        Ok(raw) => raw,
        Err(err) => {
            return Some(format!(
                "Failed to read transcript.json for session '{}': {err}",
                sid.as_str()
            ));
        }
    };
    let parsed: serde_json::Value = match serde_json::from_str(&raw) {
        Ok(val) => val,
        Err(err) => {
            return Some(format!(
                "Corrupt transcript.json for session '{}' (preserved untouched): {err}",
                sid.as_str()
            ));
        }
    };
    if instructions::is_v2_transcript(&parsed) {
        if let Err(err) = instructions::validate_v2_envelope(&parsed) {
            return Some(format!(
                "Invalid transcript.json v2 envelope for session '{}' (preserved untouched): {err}",
                sid.as_str()
            ));
        }
        if let Some(messages) = instructions::transcript_messages(&parsed)
            && let Err(err) = instructions::validate_conversation_messages(messages)
        {
            return Some(format!(
                "Invalid transcript.json v2 messages for session '{}' (preserved untouched): {err}",
                sid.as_str()
            ));
        }
        if let Some(bundle) = instructions::current_bundle(store.data(), sid.as_str())
            && let Some(recorded_id) = instructions::transcript_bundle_id(&parsed)
            && recorded_id != bundle.bundle_id()
        {
            return Some(format!(
                "transcript.json for session '{}' references bundle '{}' instead of current '{}' (preserved untouched).",
                sid.as_str(),
                recorded_id,
                bundle.bundle_id()
            ));
        }
        return None;
    }
    if parsed.is_array() {
        if let Err(err) = validate_transcript(&parsed, None) {
            return Some(format!(
                "Invalid legacy transcript.json for session '{}' (preserved untouched): {err}",
                sid.as_str()
            ));
        }
        return None;
    }
    Some(format!(
        "Unrecognized transcript.json format for session '{}' (preserved untouched).",
        sid.as_str()
    ))
}

pub(super) fn clamp_session_usage_to_ledger(usage: &mut SessionUsage, totals: BilledTotals) {
    let ledger_input = u64::try_from(totals.prompt_tokens).unwrap_or(0);
    let ledger_output = u64::try_from(totals.completion_tokens).unwrap_or(0);
    let ledger_total = u64::try_from(totals.total_tokens)
        .unwrap_or_else(|_| ledger_input.saturating_add(ledger_output));
    let ledger_cost = micros_to_usd(totals.cost_usd_micros);

    usage.total_input_tokens = usage.total_input_tokens.max(ledger_input);
    usage.total_output_tokens = usage.total_output_tokens.max(ledger_output);
    usage.total_tokens = usage.total_tokens.max(ledger_total).max(
        usage
            .total_input_tokens
            .saturating_add(usage.total_output_tokens),
    );
    usage.total_cost_usd = usage.total_cost_usd.max(ledger_cost);
}

pub(super) fn micros_to_usd(micros: i64) -> f64 {
    if micros <= 0 {
        return 0.0;
    }
    let whole = micros / 1_000_000;
    let frac = micros % 1_000_000;
    let whole_f = f64::from(i32::try_from(whole).unwrap_or(i32::MAX));
    let frac_f = f64::from(i32::try_from(frac).unwrap_or(0)) / 1_000_000.0;
    whole_f + frac_f
}

pub(super) fn normalize_workspace_lease_id(path: &Path) -> String {
    let normalized = WorkspaceRoot::new(path).map_or_else(
        |_| path.to_string_lossy().into_owned(),
        |root| root.as_str().to_owned(),
    );
    if cfg!(windows) {
        normalized.to_lowercase()
    } else {
        normalized
    }
}

pub(super) struct AutomationOutcomeSummary {
    pub(super) status_label: String,
    pub(super) notice: String,
    pub(super) transcript_note: String,
    pub(super) error: Option<String>,
}

pub(super) fn truncate_chars(text: &str, max_chars: usize) -> (String, bool) {
    let mut iter = text.chars();
    let taken: String = iter.by_ref().take(max_chars).collect();
    (taken, iter.next().is_some())
}

pub(super) fn format_automation_outcome(
    task_name: &str,
    command: &str,
    result: Result<ProcessOutcome, ProcessError>,
    secret_snapshot: &BTreeMap<String, String>,
) -> AutomationOutcomeSummary {
    let secret_values: Vec<&str> = secret_snapshot.values().map(String::as_str).collect();
    let (status_label, raw_output, truncated, error) = match result {
        Ok(outcome) => {
            let mut combined = outcome.stdout;
            if !outcome.stderr.is_empty() {
                if !combined.is_empty() && !combined.ends_with('\n') {
                    combined.push('\n');
                }
                combined.push_str(&outcome.stderr);
            }
            if outcome.timed_out {
                let label = format!("timed out after {AUTOMATION_TIMEOUT_SECS}s");
                (label.clone(), combined, outcome.truncated, Some(label))
            } else if outcome.cancelled {
                let label = "cancelled".to_owned();
                (label.clone(), combined, outcome.truncated, Some(label))
            } else {
                let label = outcome
                    .exit_code
                    .map_or_else(|| "exit unknown".to_owned(), |code| format!("exit {code}"));
                let err = (outcome.exit_code != Some(0)).then(|| label.clone());
                (label, combined, outcome.truncated, err)
            }
        }
        Err(err) => {
            let label = "error".to_owned();
            (label, err.to_string(), false, Some("error".to_owned()))
        }
    };

    let scrubbed_output = redact_with_values(raw_output.trim(), &secret_values);
    let scrubbed_command = redact_with_values(command, &secret_values);
    let notice = if scrubbed_output.is_empty() {
        format!("Automation `{task_name}` finished ({status_label}).")
    } else {
        let first_line = scrubbed_output
            .lines()
            .find(|line| !line.trim().is_empty())
            .unwrap_or(scrubbed_output.as_str())
            .trim();
        let (preview, cut) = truncate_chars(first_line, AUTOMATION_NOTICE_MAX_CHARS);
        let ellipsis = if cut { "..." } else { "" };
        format!("Automation `{task_name}` finished ({status_label}): {preview}{ellipsis}")
    };

    let (body, cut) = truncate_chars(&scrubbed_output, AUTOMATION_SUMMARY_MAX_CHARS);
    let transcript_note = if body.is_empty() {
        format!("Automation `{task_name}` (`{scrubbed_command}`) — **{status_label}** (no output).")
    } else {
        let suffix = if truncated || cut {
            "\n... (output truncated)"
        } else {
            ""
        };
        format!(
            "Automation `{task_name}` (`{scrubbed_command}`) — **{status_label}**\n\n\
             ```text\n{body}{suffix}\n```"
        )
    };

    AutomationOutcomeSummary {
        status_label,
        notice,
        transcript_note,
        error,
    }
}

pub(super) fn format_lease_owner(session_id: &str, run_id: Option<&str>) -> String {
    match run_id {
        Some(run) if !run.is_empty() => format!("session {session_id} (run {run})"),
        _ => format!("session {session_id}"),
    }
}

pub(super) fn now_unix_secs() -> i64 {
    i64::try_from(now_ms() / 1000).unwrap_or(i64::MAX)
}

pub(super) fn default_automations() -> Vec<AutomationTask> {
    vec![
        AutomationTask {
            id: AutomationId::new("auto_verify_tests"),
            name: "Run workspace tests".to_owned(),
            description: "Execute tests and summarize any failures.".to_owned(),
            kind: AutomationKind::Command,
            payload: "cargo test --workspace".to_owned(),
            last_run_at: None,
            last_status: None,
        },
        AutomationTask {
            id: AutomationId::new("auto_clippy"),
            name: "Lint with Clippy".to_owned(),
            description: "Check code quality and strict lint rules.".to_owned(),
            kind: AutomationKind::Command,
            payload: "cargo clippy --workspace --all-targets".to_owned(),
            last_run_at: None,
            last_status: None,
        },
        AutomationTask {
            id: AutomationId::new("auto_review_diff"),
            name: "Review uncommitted diff".to_owned(),
            description: "Audit current git changes for bugs and regressions.".to_owned(),
            kind: AutomationKind::Prompt,
            payload: "Use bash to run `git status` and `git diff`, then review all uncommitted changes for correctness, edge cases, and style issues.".to_owned(),
            last_run_at: None,
            last_status: None,
        },
    ]
}

pub(super) fn upsert_subagent_capped(list: &mut Vec<SubagentRecord>, sub: SubagentRecord) {
    if let Some(existing) = list.iter_mut().find(|s| s.id == sub.id) {
        *existing = sub;
    } else {
        list.insert(0, sub);
        list.truncate(MAX_SESSION_SUBAGENTS);
    }
}

pub(super) fn finalize_lingering_tools(
    messages: &mut [ChatMessage],
    ok: bool,
    error: Option<&str>,
) {
    let stopped_by_user = error == Some("Generation stopped by user.") || error.is_none();
    for msg in messages {
        msg.is_streaming = false;
        if !ok {
            for tc in &mut msg.tool_calls {
                if matches!(tc.status, ToolStatus::Running | ToolStatus::PendingApproval) {
                    tc.status = if stopped_by_user {
                        ToolStatus::Cancelled
                    } else {
                        ToolStatus::Error
                    };
                }
            }
        }
    }
}

pub(super) fn short_title(prompt: &str) -> String {
    let first_line = prompt.lines().next().unwrap_or(prompt).trim();
    if first_line.chars().count() <= 44 {
        first_line.to_owned()
    } else {
        let head: String = first_line.chars().take(42).collect();
        format!("{head}…")
    }
}
