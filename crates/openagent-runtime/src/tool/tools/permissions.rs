use super::registry::is_read_only_tool;
use super::{ToolPolicy, ToolRiskInfo, arg_str};
use openagent_protocol::{
    McpServerConfig, PermissionMode, PluginPermissionPolicy, ToolApprovalDefault,
};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// Classifies the risk and suggested allow-rule for a tool call.
pub fn classify_tool_risk(name: &str, args: &BTreeMap<String, Value>) -> ToolRiskInfo {
    match name {
        "bash" => {
            let cmd = arg_str(args, "command").unwrap_or("").trim();
            let truncated: String = cmd.chars().take(120).collect();
            let suggested = if cmd.is_empty() {
                String::new()
            } else {
                format!("bash:{cmd}")
            };
            ToolRiskInfo {
                reason: format!("Run bash command: {truncated}"),
                suggested_rule: suggested,
            }
        }
        _ => ToolRiskInfo {
            reason: format!("Execute tool {name}"),
            suggested_rule: name.to_owned(),
        },
    }
}

/// Classifies risk and returns a scoped allow rule for a resolved MCP tool call.
pub fn classify_mcp_tool_risk(server_id: &str, server_name: &str, tool_name: &str) -> ToolRiskInfo {
    ToolRiskInfo {
        reason: format!("Call MCP tool `{tool_name}` on server `{server_name}`"),
        suggested_rule: format!("mcp__{server_id}:{tool_name}"),
    }
}

/// Evaluates permission for a resolved MCP tool call with server and plugin scopes.
///
/// Legacy ad-hoc matcher, kept exported for compatibility and direct tests.
/// The Freehand harness decides MCP calls through the pure policy resolver
/// (`crate::policy::resolve_tool_permission`), which mirrors this ordering:
/// plugin `denied_tools` and `Deny` defaults become explicit deny rules,
/// `allowed_tools` and `Allow` defaults become allow rules, and server-scoped
/// session/persistent entries match natively because the resolver action uses
/// the `mcp__<server_id>` tool name with the original MCP tool name as target.
/// The one deliberate delta is bare slug-form entries (`mcp__<id>__<tool>`),
/// which the frozen rule grammar does not express; see
/// `docs/development/policy.md`.
#[allow(clippy::too_many_arguments)]
pub fn evaluate_mcp_permission(
    mode: PermissionMode,
    bypass_enabled: bool,
    server: &McpServerConfig,
    tool_name: &str,
    slug_name: &str,
    plugin_policy: Option<&PluginPermissionPolicy>,
    session_allowed: &BTreeSet<String>,
    persistent_rules: &[String],
) -> ToolPolicy {
    if let Some(policy) = plugin_policy
        && policy
            .denied_tools
            .iter()
            .any(|pat| match_mcp_pattern(pat, tool_name))
    {
        return ToolPolicy::Deny;
    }
    if matches!(mode, PermissionMode::Plan) {
        return ToolPolicy::Deny;
    }
    if matches!(server.default_policy, ToolApprovalDefault::Deny)
        || plugin_policy.is_some_and(|p| matches!(p.default_mcp_policy, ToolApprovalDefault::Deny))
    {
        return ToolPolicy::Deny;
    }
    if matches!(mode, PermissionMode::Bypass) && bypass_enabled {
        return ToolPolicy::Allow;
    }
    let server_wildcard = format!("mcp__{}:*", server.id);
    let server_exact = format!("mcp__{}:{tool_name}", server.id);
    if session_allowed.contains(slug_name)
        || session_allowed.contains(&server_exact)
        || session_allowed.contains(&server_wildcard)
    {
        return ToolPolicy::Allow;
    }
    if persistent_rules.iter().any(|rule| {
        let trimmed = rule.trim();
        if trimmed.is_empty()
            || trimmed == "*"
            || trimmed == "mcp__*"
            || trimmed == "*:*"
            || trimmed.starts_with("*:")
        {
            return false;
        }
        trimmed == slug_name
            || trimmed == server_exact
            || trimmed == server_wildcard
            || trimmed.strip_suffix('*').is_some_and(|prefix| {
                !prefix.is_empty()
                    && prefix != "mcp__"
                    && (server_exact.starts_with(prefix) || slug_name.starts_with(prefix))
            })
    }) {
        return ToolPolicy::Allow;
    }
    if let Some(policy) = plugin_policy
        && policy
            .allowed_tools
            .iter()
            .any(|pat| match_mcp_pattern(pat, tool_name))
    {
        return ToolPolicy::Allow;
    }
    if matches!(server.default_policy, ToolApprovalDefault::Allow)
        || plugin_policy.is_some_and(|p| matches!(p.default_mcp_policy, ToolApprovalDefault::Allow))
    {
        return ToolPolicy::Allow;
    }
    ToolPolicy::Ask
}

fn match_mcp_pattern(pattern: &str, tool_name: &str) -> bool {
    let trimmed = pattern.trim();
    if trimmed.is_empty() {
        return false;
    }
    if trimmed == "*" {
        return true;
    }
    if let Some(prefix) = trimmed.strip_suffix('*') {
        return tool_name.starts_with(prefix);
    }
    trimmed == tool_name
}

/// Evaluates whether a tool call can execute automatically, needs approval, or is denied.
///
/// Legacy ad-hoc matcher, kept exported for compatibility and direct tests.
/// The Freehand harness decides tool calls through the pure policy resolver
/// (`crate::policy::resolve_tool_permission`), which mirrors this ordering and
/// this rule grammar (see `match_rule` and `crate::policy` rule matching):
/// read-only auto-allow, Plan denial, the Bypass gate, session allowances,
/// persistent allow rules (including legacy `run_command` aliases), and the
/// Auto safe-command heuristic. The harness keeps the Auto heuristic live via
/// [`is_safe_auto_bash_command`], which gates the resolver's `Auto` mode
/// default; see `docs/development/policy.md`.
pub fn evaluate_permission(
    mode: PermissionMode,
    bypass_enabled: bool,
    tool_name: &str,
    args: &BTreeMap<String, Value>,
    session_allowed: &BTreeSet<String>,
    persistent_rules: &[String],
) -> ToolPolicy {
    if is_read_only_tool(tool_name) {
        return ToolPolicy::Allow;
    }
    if matches!(mode, PermissionMode::Plan) {
        return ToolPolicy::Deny;
    }
    if matches!(mode, PermissionMode::Bypass) && bypass_enabled {
        return ToolPolicy::Allow;
    }
    if session_allowed.contains(tool_name) {
        return ToolPolicy::Allow;
    }
    if persistent_rules
        .iter()
        .any(|rule| match_rule(rule, tool_name, args))
    {
        return ToolPolicy::Allow;
    }
    if matches!(mode, PermissionMode::Auto)
        && tool_name == "bash"
        && is_safe_auto_bash_command(arg_str(args, "command").unwrap_or(""))
    {
        return ToolPolicy::Allow;
    }
    ToolPolicy::Ask
}

/// Returns `true` when an Auto-mode bash command is a safe, non-chained
/// inspection prefix (`git status`, `git diff`, `git log`, `cargo check`,
/// `cargo test`, `npm test`, `ls`, `dir`).
///
/// Chained commands (containing `;`, `|`, `&`, `<`, `>`, backticks, newlines,
/// or `$(...)`) are never safe. This single implementation backs both the
/// legacy [`evaluate_permission`] evaluator and the Freehand resolver-driven
/// Auto-mode gate in `freehand.rs`: the pure policy resolver's `Auto` mode
/// default allows execution, so the harness downgrades a mode-default allow
/// for a non-safe command back to a default ask, preserving pre-wiring
/// behavior. See `docs/development/policy.md`.
#[must_use]
pub fn is_safe_auto_bash_command(command: &str) -> bool {
    let cmd = command.trim().to_lowercase();
    let has_shell_chain = cmd
        .chars()
        .any(|c| matches!(c, ';' | '|' | '&' | '>' | '<' | '`' | '\n' | '\r'))
        || cmd.contains("$(");
    let has_unsafe_git_flag = (cmd.starts_with("git diff") || cmd.starts_with("git log"))
        && cmd
            .split_whitespace()
            .any(|tok| tok == "--output" || tok.starts_with("--output=") || tok == "--no-index");
    !has_shell_chain
        && !has_unsafe_git_flag
        && [
            "git status",
            "git diff",
            "git log",
            "cargo check",
            "cargo test",
            "npm test",
            "ls",
            "dir",
        ]
        .iter()
        .any(|prefix| {
            cmd.strip_prefix(prefix)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace))
        })
}

fn match_rule(rule: &str, tool_name: &str, args: &BTreeMap<String, Value>) -> bool {
    let trimmed = rule.trim();
    if trimmed.is_empty() || trimmed == "*" {
        return false;
    }
    // Preserve backward compatibility with saved `run_command` rules from earlier versions.
    let matches_tool =
        |pat: &str| pat == tool_name || (tool_name == "bash" && pat == "run_command");
    if matches_tool(trimmed) {
        return true;
    }
    if let Some((pat_tool, pat_arg)) = trimmed.split_once(':') {
        if !matches_tool(pat_tool) {
            return false;
        }
        let target = if tool_name == "bash" {
            arg_str(args, "command").unwrap_or("")
        } else {
            arg_str(args, "path").unwrap_or("")
        };
        if let Some(prefix) = pat_arg.strip_suffix('*') {
            if prefix.is_empty() {
                return tool_name.starts_with("mcp__") && tool_name.len() > 5;
            }
            return target.trim_start().starts_with(prefix);
        }
        return target == pat_arg;
    }
    false
}
