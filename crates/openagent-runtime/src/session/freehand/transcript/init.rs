//! Initial transcript creation, session resume, legacy v1 migration, and tool append.

use super::super::config::FreehandTurnConfig;
use super::super::instructions::expected_trusted_inputs;
use super::super::persistence::ToolMessageMetadata;
use super::{
    TRANSCRIPT_V1_BACKUP_FILE, atomic_write_bytes, atomic_write_json, backup_corrupt_transcript,
    decode_transcript_storage, repair_transcript_with_store, validate_transcript,
};
use serde_json::{Value, json};
use std::path::Path;

fn backup_corrupt_notice(path: &Path, reason: &str, notices: &mut Vec<String>) {
    let backup_label = match backup_corrupt_transcript(path) {
        Ok(p) => p.file_name().map_or_else(
            || "transcript.corrupt.json".to_owned(),
            |n| n.to_string_lossy().into_owned(),
        ),
        Err(err) => {
            tracing::warn!(error = %err, path = %path.display(), "failed to back up corrupt transcript");
            "transcript.corrupt.json".to_owned()
        }
    };
    notices.push(format!(
        "[harness] Invalid transcript.json ({reason}) backed up to {backup_label}. Starting fresh transcript."
    ));
}

fn resume_loaded_transcript(
    config: &FreehandTurnConfig,
    path: &Path,
    mut value: Value,
    force_write: bool,
    notices: &mut Vec<String>,
) -> Result<Option<Value>, String> {
    let session_dir = path.parent().unwrap_or_else(|| Path::new("."));
    let report =
        repair_transcript_with_store(&mut value, session_dir, config.sqlite_store.as_ref())?;
    if report.repaired_dangling_count > 0 {
        notices.push(format!(
            "[harness] Repaired {} dangling tool call(s) from an interrupted run.",
            report.repaired_dangling_count
        ));
    }
    if report.quarantined_count > 0 {
        notices.push(format!(
            "[harness] Quarantined {} orphan/duplicate transcript message(s) non-destructively.",
            report.quarantined_count
        ));
    }
    if report.mismatch_count > 0 {
        notices.push(format!(
            "[harness] {} transcript/attempt reconciliation mismatch(es) detected; marked outcome_unknown.",
            report.mismatch_count
        ));
    }
    let repaired = report.repaired_dangling_count + report.quarantined_count;
    match validate_transcript(&value, None) {
        Ok(()) => {
            let prompt_added = if !config.user_prompt.trim().is_empty()
                && let Some(messages) = value.as_array_mut()
            {
                messages.push(json!({ "role": "user", "content": config.user_prompt }));
                true
            } else {
                false
            };
            if force_write || repaired > 0 || prompt_added {
                atomic_write_json(path, &value)?;
            }
            Ok(Some(value))
        }
        Err(validation_err) => {
            backup_corrupt_notice(path, &validation_err, notices);
            Ok(None)
        }
    }
}

fn migrate_legacy_transcript(
    config: &FreehandTurnConfig,
    path: &Path,
    raw_bytes: &[u8],
    raw_value: &Value,
    notices: &mut Vec<String>,
) -> Option<Value> {
    if let Some(parent) = path.parent() {
        let backup_path = parent.join(TRANSCRIPT_V1_BACKUP_FILE);
        if !backup_path.exists() {
            if let Err(err) = atomic_write_bytes(&backup_path, raw_bytes) {
                notices.push(format!(
                    "[harness] Could not back up transcript.json v1 to {TRANSCRIPT_V1_BACKUP_FILE}: {err}"
                ));
                return None;
            }
        }
    }
    match crate::instructions::migrate_transcript_v1(raw_value, &expected_trusted_inputs(config), 1)
    {
        Ok(migration) => {
            notices.extend(migration.notices.iter().cloned());
            if !migration.tampered.is_empty() {
                notices.push(format!(
                    "[harness] transcript.json v1 had {} unexpected system message(s); recorded as tampered and not adopted as trusted instructions.",
                    migration.tampered.len()
                ));
            }
            Some(Value::Array(
                crate::instructions::transcript_messages(&migration.transcript)
                    .unwrap_or(&[])
                    .to_vec(),
            ))
        }
        Err(err) => {
            backup_corrupt_notice(path, &err, notices);
            None
        }
    }
}

pub(crate) fn initial_transcript(
    config: &FreehandTurnConfig,
    path: &Path,
) -> Result<(Value, Vec<String>), String> {
    let mut notices = Vec::new();
    if let Some(messages) = &config.initial_transcript {
        let conversation: Vec<Value> = messages
            .iter()
            .filter(|message| message.get("role").and_then(Value::as_str) != Some("system"))
            .cloned()
            .collect();
        let mut value = Value::Array(conversation);
        let session_dir = path.parent().unwrap_or_else(|| Path::new("."));
        let report =
            repair_transcript_with_store(&mut value, session_dir, config.sqlite_store.as_ref())?;
        let repaired = report.repaired_dangling_count;
        if repaired > 0 {
            notices.push(format!(
                "[harness] Repaired {repaired} dangling tool call(s) from an interrupted run."
            ));
        }
        validate_transcript(&value, None)?;
        atomic_write_json(path, &value)?;
        return Ok((value, notices));
    }
    if path.exists() {
        match std::fs::read(path)
            .map_err(|e| format!("Failed to read transcript: {e}"))
            .and_then(|bytes| {
                serde_json::from_slice::<Value>(&bytes)
                    .map(|value| (bytes, value))
                    .map_err(|e| format!("Invalid transcript JSON: {e}"))
            }) {
            Ok((_, raw_value)) if crate::instructions::is_v2_transcript(&raw_value) => {
                match decode_transcript_storage(raw_value, false) {
                    Ok(value) => {
                        if let Some(resumed) =
                            resume_loaded_transcript(config, path, value, false, &mut notices)?
                        {
                            return Ok((resumed, notices));
                        }
                    }
                    Err(validation_err) => {
                        backup_corrupt_notice(path, &validation_err, &mut notices);
                    }
                }
            }
            Ok((raw_bytes, raw_value)) if raw_value.is_array() => {
                if let Some(value) =
                    migrate_legacy_transcript(config, path, &raw_bytes, &raw_value, &mut notices)
                    && let Some(resumed) =
                        resume_loaded_transcript(config, path, value, true, &mut notices)?
                {
                    return Ok((resumed, notices));
                }
            }
            Ok((_, raw_value)) => {
                let err = if raw_value.is_object() {
                    "unknown transcript envelope".to_owned()
                } else {
                    "transcript must be a JSON array or v2 envelope".to_owned()
                };
                backup_corrupt_notice(path, &err, &mut notices);
            }
            Err(load_err) => backup_corrupt_notice(path, &load_err, &mut notices),
        }
    }
    let value = json!([{ "role": "user", "content": config.user_prompt }]);
    validate_transcript(&value, None)?;
    atomic_write_json(path, &value)?;
    Ok((value, notices))
}

pub(crate) fn append_tool_message_with_outcome(
    transcript: &mut Value,
    call_id: &str,
    content: &str,
    meta: ToolMessageMetadata<'_>,
) -> Result<(), String> {
    let Some(messages) = transcript.as_array_mut() else {
        return Err("transcript is not an array".to_owned());
    };
    let mut obj = serde_json::Map::new();
    obj.insert("role".to_owned(), Value::String("tool".to_owned()));
    obj.insert("tool_call_id".to_owned(), Value::String(call_id.to_owned()));
    obj.insert("content".to_owned(), Value::String(content.to_owned()));
    if !meta.name.is_empty() {
        obj.insert("name".to_owned(), Value::String(meta.name.to_owned()));
    }
    obj.insert("is_error".to_owned(), Value::Bool(meta.is_error));
    obj.insert(
        "outcome".to_owned(),
        Value::String(meta.outcome.as_str().to_owned()),
    );
    if let Some(attempt_id) = meta.attempt_id.filter(|s| !s.is_empty()) {
        obj.insert(
            "attempt_id".to_owned(),
            Value::String(attempt_id.to_owned()),
        );
    }
    if let Some(run_id) = meta.run_id.filter(|s| !s.is_empty()) {
        obj.insert("run_id".to_owned(), Value::String(run_id.to_owned()));
    }
    if let Some(agent_scope) = meta.agent_scope.filter(|s| !s.is_empty()) {
        obj.insert(
            "agent_scope".to_owned(),
            Value::String(agent_scope.to_owned()),
        );
    }
    if let Some(turn_id) = meta.logical_turn_id.filter(|id| *id >= 1) {
        obj.insert("logical_turn_id".to_owned(), json!(turn_id));
    }
    messages.push(Value::Object(obj));
    Ok(())
}
