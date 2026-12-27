//! Unified built-in tool registry, permission classifier, and workspace path containment.

mod execute;
mod permissions;
mod readonly_guard;
mod registry;
mod shell_parse;
#[cfg(test)]
mod tests;

use openagent_protocol::{PlanStep, ToolCallCategory};
use serde_json::Value;
use std::collections::BTreeMap;

/// Permission outcome for a proposed tool call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolPolicy {
    /// Execute immediately without prompting.
    Allow,
    /// Prompt the user for approval first.
    Ask,
    /// Reject automatically under current policy.
    Deny,
}

/// Risk metadata displayed inside permission approval prompts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolRiskInfo {
    /// Short human-readable explanation of the action.
    pub reason: String,
    /// Suggested allow-rule pattern (e.g. `bash:cargo*`).
    pub suggested_rule: String,
}

/// Result returned from executing a single builtin tool.
#[derive(Clone, Debug)]
pub struct ToolExecutionOutput {
    /// Output text returned to the model and UI summary.
    pub output: String,
    /// Updated task plan when `update_plan` ran.
    pub plan: Option<Vec<PlanStep>>,
    /// Whether the tool succeeded.
    pub ok: bool,
    /// Whether the tool mutated files or ran a command (triggers UI git/file refresh).
    pub mutated: bool,
    /// Optional unified diff when applicable.
    pub diff: Option<String>,
    /// Lines added by this tool call.
    pub additions: u32,
    /// Lines removed by this tool call.
    pub deletions: u32,
    /// Process exit code when applicable.
    pub exit_code: Option<i32>,
    /// Wall-clock duration in milliseconds.
    pub duration_ms: u64,
    /// Semantic category of this tool execution.
    pub category: ToolCallCategory,
}

pub(super) fn arg_str<'a>(args: &'a BTreeMap<String, Value>, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str)
}

pub use execute::{execute_tool, resolve_contained_path};
pub use permissions::{
    classify_mcp_tool_risk, classify_tool_risk, evaluate_mcp_permission, evaluate_permission,
    is_safe_auto_bash_command,
};
pub use readonly_guard::is_likely_mutating_bash_command;
pub use registry::{
    ResolvedMcpTool, build_extension_tool_definitions, builtin_tools, classify_tool_category,
    is_read_only_tool, is_verification_command, tool_definitions_json, tool_definitions_with_mcp,
};
