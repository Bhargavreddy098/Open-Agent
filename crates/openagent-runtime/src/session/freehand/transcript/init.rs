//! Initial transcript creation, session resume, legacy v1 migration, and tool append.

use super::super::config::FreehandTurnConfig;
use super::super::instructions::expected_trusted_inputs;
use super::{
    TRANSCRIPT_V1_BACKUP_FILE, atomic_write_bytes, atomic_write_json, backup_corrupt_transcript,
    decode_transcript_storage, repair_dangling_tool_calls, validate_transcript,
};
use serde_json::{Value, json};
use std::path::Path;

fn backup_corrupt_notice(path: &Path, reason: &str, notices: &mut Vec<String>) {
    let backup_label = backup_corrupt_transcript(path)
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_else(|| "transcript.corrupt.json".to_owned());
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
    let repaired = repair_dangling_tool_calls(&mut value);
    if repaired > 0 {
        notices.push(format!(
            "[harness] Repaired {repaired} dangling tool call(s) from an interrupted run."
        ));
    }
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
        let repaired = repair_dangling_tool_calls(&mut value);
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

pub(crate) fn append_tool_message(
    transcript: &mut Value,
    call_id: &str,
    content: &str,
) -> Result<(), String> {
    let Some(messages) = transcript.as_array_mut() else {
        return Err("transcript is not an array".to_owned());
    };
    messages.push(json!({
        "role": "tool",
        "tool_call_id": call_id,
        "content": content,
    }));
    Ok(())
}
