use super::ToolExecutionOutput;
use super::registry::classify_tool_category;
use openagent_protocol::{PlanStatus, PlanStep, ToolCallCategory};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::time::Instant;

/// Resolves a user/model path strictly inside `root`, rejecting directory traversal.
pub fn resolve_contained_path(root: &Path, raw: &str) -> Result<PathBuf, String> {
    let candidate = Path::new(raw.trim());
    if raw.trim().is_empty() {
        return Ok(root.to_path_buf());
    }
    if candidate.is_absolute() {
        let root_canon = root.canonicalize().map_err(|e| e.to_string())?;
        let resolved = if candidate.exists() {
            candidate.canonicalize().map_err(|e| e.to_string())?
        } else {
            let parent = candidate
                .parent()
                .ok_or_else(|| "Invalid absolute path".to_owned())?;
            let name = candidate
                .file_name()
                .ok_or_else(|| "Invalid filename".to_owned())?;
            parent.canonicalize().map_err(|e| e.to_string())?.join(name)
        };
        if !resolved.starts_with(&root_canon) {
            return Err("Access denied: path escapes workspace root.".to_owned());
        }
        return Ok(resolved);
    }

    let mut clean = PathBuf::new();
    for comp in candidate.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if !clean.pop() {
                    return Err("Access denied: relative path escapes workspace root.".to_owned());
                }
            }
            Component::Normal(part) => clean.push(part),
            Component::RootDir | Component::Prefix(_) => {
                return Err("Access denied: invalid path prefix.".to_owned());
            }
        }
    }
    Ok(root.join(clean))
}

/// Executes a single stateless builtin tool (`update_plan`).
///
/// `bash` is executed through the harness [`crate::BashExecutor`] and `spawn_subagent`
/// is dispatched by the harness turn runner.
pub fn execute_tool(
    name: &str,
    args: &BTreeMap<String, Value>,
    _workspace_root: &Path,
) -> ToolExecutionOutput {
    let span = tracing::info_span!("tool_call", tool = %name);
    let _span_guard = span.enter();
    let start = Instant::now();
    let category = classify_tool_category(name, args);
    let mut out = match name {
        "update_plan" => exec_update_plan(args),
        "bash" => err_out("`bash` must be executed through the active BashExecutor."),
        "spawn_subagent" => {
            err_out("`spawn_subagent` must be dispatched through the harness subagent runner.")
        }
        "read_artifact" => {
            err_out("`read_artifact` must be dispatched through the harness artifact store.")
        }
        _ => err_out(&format!("Unknown tool: {name}")),
    };
    out.duration_ms = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
    out.category = category;
    tracing::debug!(tool = %name, ok = out.ok, duration_ms = out.duration_ms, "tool call finished");
    out
}

fn exec_update_plan(args: &BTreeMap<String, Value>) -> ToolExecutionOutput {
    let mut steps = Vec::new();
    if let Some(items) = args.get("steps").and_then(Value::as_array) {
        for (idx, item) in items.iter().enumerate() {
            let content = item
                .get("content")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_owned();
            if content.is_empty() {
                continue;
            }
            let status = match item
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("pending")
            {
                "in_progress" => PlanStatus::InProgress,
                "completed" => PlanStatus::Completed,
                "failed" => PlanStatus::Failed,
                _ => PlanStatus::Pending,
            };
            steps.push(PlanStep {
                id: format!("step_{}", idx + 1),
                content,
                status,
            });
        }
    }
    let summary = format!("Updated plan with {} step(s).", steps.len());
    ToolExecutionOutput {
        output: summary,
        plan: Some(steps),
        ok: true,
        mutated: false,
        diff: None,
        additions: 0,
        deletions: 0,
        exit_code: None,
        duration_ms: 0,
        category: ToolCallCategory::Planning,
    }
}

fn err_out(msg: &str) -> ToolExecutionOutput {
    ToolExecutionOutput {
        output: msg.to_owned(),
        plan: None,
        ok: false,
        mutated: false,
        diff: None,
        additions: 0,
        deletions: 0,
        exit_code: None,
        duration_ms: 0,
        category: ToolCallCategory::Other,
    }
}
