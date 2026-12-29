//! Rule grammar and protected-root containment helpers for the policy resolver.

use super::types::PolicyAction;
use openagent_protocol::policy::WorkspaceRoot;
use std::path::{Component, Path};

pub(super) fn matches_any_allow_rule(rules: &[String], action: &PolicyAction) -> bool {
    rules.iter().any(|rule| allow_rule_matches(rule, action))
}

pub(super) fn matches_any_deny_rule(rules: &[String], action: &PolicyAction) -> bool {
    rules.iter().any(|rule| deny_rule_matches(rule, action))
}

/// Matches a run- or tool-scoped session grant.
///
/// For `bash` / `run_command` actions, matches the command target literally
/// without stripping trailing `*`, so approving `echo foo*` for the session
/// never escalates into a prefix wildcard covering `echo foobar` (`HPC-1`).
pub(super) fn session_grant_rule_matches(rule: &str, action: &PolicyAction) -> bool {
    let trimmed = rule.trim();
    if trimmed.is_empty() || trimmed == "*" {
        return false;
    }
    if action.tool_name == "bash"
        && let Some((tool_pattern, target_pattern)) = trimmed.split_once(':')
        && (tool_pattern == "bash" || tool_pattern == "run_command")
    {
        return action.target == target_pattern;
    }
    allow_rule_matches(rule, action)
}

/// Matches a persistent allow rule or grant.
///
/// Rejects bare `"*"`, `tool_pattern == "*"`, and empty-prefix `tool:*`
/// wildcards for non-MCP tools so grants can never degrade into blanket
/// host/tool allowances (`HPC-1`). Scoped `mcp__<id>:*` remains supported for
/// non-bash MCP server policies.
fn allow_rule_matches(rule: &str, action: &PolicyAction) -> bool {
    let trimmed = rule.trim();
    if trimmed.is_empty() || trimmed == "*" {
        return false;
    }
    if trimmed == action.tool_name || is_legacy_alias(trimmed, action) {
        return true;
    }
    let Some((tool_pattern, target_pattern)) = trimmed.split_once(':') else {
        return false;
    };
    if tool_pattern == "*" {
        return false;
    }
    let tool_matches = tool_pattern == action.tool_name || is_legacy_alias(tool_pattern, action);
    if !tool_matches {
        return false;
    }
    if let Some(prefix) = target_pattern.strip_suffix('*') {
        if prefix.is_empty() {
            // Only scoped non-bash `mcp__<id>:*` server policies are permitted.
            return action.tool_name.starts_with("mcp__") && action.tool_name.len() > 5;
        }
        return action.target.trim_start().starts_with(prefix);
    }
    action.target == target_pattern
}

/// Matches an explicit deny rule. Preserves `bash:*` and `mcp__<id>:*` deny
/// wildcards so users and server policies can always fail closed.
fn deny_rule_matches(rule: &str, action: &PolicyAction) -> bool {
    let trimmed = rule.trim();
    if trimmed.is_empty() {
        return false;
    }
    if trimmed == "*" || trimmed == action.tool_name || is_legacy_alias(trimmed, action) {
        return true;
    }
    let Some((tool_pattern, target_pattern)) = trimmed.split_once(':') else {
        return false;
    };
    let tool_matches = tool_pattern == "*"
        || tool_pattern == action.tool_name
        || is_legacy_alias(tool_pattern, action);
    if !tool_matches {
        return false;
    }
    if let Some(prefix) = target_pattern.strip_suffix('*') {
        return action.target.trim_start().starts_with(prefix);
    }
    action.target == target_pattern
}

fn is_legacy_alias(pattern: &str, action: &PolicyAction) -> bool {
    action.tool_name == "bash" && pattern == "run_command"
}

pub(super) fn is_protected(path: &WorkspaceRoot, protected_roots: &[WorkspaceRoot]) -> bool {
    protected_roots
        .iter()
        .any(|root| path_is_within(path.as_path(), root.as_path()))
}

fn path_is_within(path: &Path, root: &Path) -> bool {
    let mut path_components = path.components();
    for root_component in root.components() {
        match path_components.next() {
            Some(component) if components_eq(component, root_component) => {}
            _ => return false,
        }
    }
    true
}

fn components_eq(left: Component<'_>, right: Component<'_>) -> bool {
    left.as_os_str()
        .to_string_lossy()
        .eq_ignore_ascii_case(&right.as_os_str().to_string_lossy())
}
