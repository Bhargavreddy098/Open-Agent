//! Argument parsing and validation for built-in Freehand tools.

use openagent_protocol::SubagentMode;
use serde_json::Value;
use std::collections::BTreeMap;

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
