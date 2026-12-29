//! Argument parsing and validation for built-in Freehand tools.

use openagent_protocol::SubagentMode;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// Borrowed tool-call descriptor validated atomically before batch dispatch.
pub(super) struct BatchToolCallRef<'a> {
    pub(super) id: &'a str,
    pub(super) name: &'a str,
    pub(super) arguments: &'a str,
    pub(super) raw_arguments: Option<&'a str>,
}

/// Failure category returned by [`validate_tool_batch`].
pub(super) enum BatchValidationError {
    /// Slot overflow, empty/whitespace/duplicate ID, or empty/whitespace tool name.
    /// These batches cannot safely be persisted as `assistant.tool_calls`.
    Structural(String),
    /// All IDs and names are valid and unique, but at least one slot has malformed or
    /// non-object JSON arguments (or preserved `raw_arguments`).
    Arguments { bad_slot: usize, error: String },
}

/// Performs two-pass atomic pre-dispatch validation across an entire tool-call batch.
///
/// Pass 1 rejects slot overflow, empty/whitespace IDs, duplicate IDs, and empty/whitespace tool
/// names. Pass 2 verifies every slot has no preserved `raw_arguments` and parses strictly as a
/// JSON object. On success, returns parsed argument maps aligned 1:1 with `calls`.
pub(super) fn validate_tool_batch(
    calls: &[BatchToolCallRef<'_>],
    max_slots: usize,
) -> Result<Vec<BTreeMap<String, Value>>, BatchValidationError> {
    if calls.len() > max_slots {
        return Err(BatchValidationError::Structural(format!(
            "Tool batch rejected: {} tool calls exceeds maximum of {max_slots} slots.",
            calls.len()
        )));
    }
    let mut seen_ids: BTreeSet<&str> = BTreeSet::new();
    for (idx, call) in calls.iter().enumerate() {
        let id = call.id.trim();
        if id.is_empty() {
            return Err(BatchValidationError::Structural(format!(
                "Tool batch rejected: tool call slot {idx} has an empty or whitespace-only id."
            )));
        }
        if !seen_ids.insert(id) {
            return Err(BatchValidationError::Structural(format!(
                "Tool batch rejected: duplicate tool call id `{id}` at slot {idx}."
            )));
        }
        if call.name.trim().is_empty() {
            return Err(BatchValidationError::Structural(format!(
                "Tool batch rejected: tool call slot {idx} (`{id}`) has an empty tool name."
            )));
        }
    }
    let mut parsed_args = Vec::with_capacity(calls.len());
    for (idx, call) in calls.iter().enumerate() {
        if call.raw_arguments.is_some() {
            return Err(BatchValidationError::Arguments {
                bad_slot: idx,
                error: format!(
                    "Invalid arguments for tool `{}`: raw malformed arguments cannot be executed.",
                    call.name
                ),
            });
        }
        match crate::gateway::decoder::parse_tool_args_strict(call.arguments, true) {
            crate::gateway::ToolCallArguments::Parsed(Value::Object(map)) => {
                parsed_args.push(map.into_iter().collect());
            }
            crate::gateway::ToolCallArguments::InvalidRaw { error, .. } => {
                return Err(BatchValidationError::Arguments {
                    bad_slot: idx,
                    error: format!("Invalid arguments for tool `{}`: {error}.", call.name),
                });
            }
            crate::gateway::ToolCallArguments::Parsed(_) => {
                return Err(BatchValidationError::Arguments {
                    bad_slot: idx,
                    error: format!(
                        "Invalid arguments for tool `{}`: expected a valid JSON object.",
                        call.name
                    ),
                });
            }
        }
    }
    Ok(parsed_args)
}

/// Resolves the optional bash timeout argument with default and `1..=86_400` clamping.
// Values are clamped to `1..=86_400` before casting to `u64`, preventing sign loss.
#[allow(clippy::cast_sign_loss)]
pub fn resolve_bash_timeout(timeout_arg: Option<&Value>, default_timeout: u64) -> u64 {
    if let Some(value) = timeout_arg {
        if let Some(n) = value.as_u64() {
            return n.clamp(1, 86_400);
        }
        if let Some(n) = value.as_i64() {
            return n.clamp(1, 86_400) as u64;
        }
        if let Some(raw) = value.as_str()
            && let Ok(n) = raw.trim().parse::<i64>()
        {
            return n.clamp(1, 86_400) as u64;
        }
    }
    default_timeout.clamp(1, 86_400)
}

pub(super) fn parse_bash_arguments(
    args_raw: &str,
    default_timeout: u64,
) -> Result<(String, u64), String> {
    let value: Value =
        serde_json::from_str(args_raw).map_err(|e| format!("Invalid bash arguments JSON: {e}"))?;
    let Some(obj) = value.as_object() else {
        return Err("bash arguments must be a JSON object".to_owned());
    };
    let Some(command) = obj.get("command").and_then(Value::as_str) else {
        return Err("bash tool requires string `command`".to_owned());
    };
    let timeout_s = resolve_bash_timeout(obj.get("timeout_s"), default_timeout);
    Ok((command.to_owned(), timeout_s))
}

pub(super) fn validate_update_plan_args(args_raw: &str) -> Result<BTreeMap<String, Value>, String> {
    let value: Value = serde_json::from_str(args_raw)
        .map_err(|e| format!("Invalid update_plan arguments JSON: {e}"))?;
    let Some(obj) = value.as_object() else {
        return Err("update_plan arguments must be a JSON object".to_owned());
    };
    let Some(steps) = obj.get("steps").and_then(Value::as_array) else {
        return Err("update_plan requires a `steps` array".to_owned());
    };
    for (idx, step) in steps.iter().enumerate() {
        let Some(step_obj) = step.as_object() else {
            return Err(format!("update_plan step {idx} must be a JSON object"));
        };
        if step_obj
            .get("content")
            .and_then(Value::as_str)
            .map(str::trim)
            .is_none_or(str::is_empty)
        {
            return Err(format!(
                "update_plan step {idx} requires a non-empty string `content`"
            ));
        }
        if let Some(status_val) = step_obj.get("status") {
            let Some(status) = status_val.as_str() else {
                return Err(format!("update_plan step {idx} `status` must be a string"));
            };
            if !matches!(status, "pending" | "in_progress" | "completed" | "failed") {
                return Err(format!(
                    "update_plan step {idx} has invalid status `{status}` (expected pending, in_progress, completed, or failed)"
                ));
            }
        }
    }
    Ok(obj.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
}

pub(super) fn parse_subagent_mode(
    args_map: &BTreeMap<String, Value>,
) -> Result<SubagentMode, String> {
    match args_map.get("mode") {
        None | Some(Value::Null) => Ok(SubagentMode::ReadOnly),
        Some(Value::String(raw)) => match raw.trim().to_ascii_lowercase().as_str() {
            "" | "read_only" => Ok(SubagentMode::ReadOnly),
            "write" => Ok(SubagentMode::Write),
            other => Err(format!(
                "Invalid spawn_subagent mode `{other}`; expected `read_only` or `write`."
            )),
        },
        Some(_) => {
            Err("spawn_subagent `mode` must be a string (`read_only` or `write`).".to_owned())
        }
    }
}
