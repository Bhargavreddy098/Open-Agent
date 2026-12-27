//! Rule grammar and protected-root containment helpers for the policy resolver.

use super::types::PolicyAction;
use openagent_protocol::policy::WorkspaceRoot;
use std::path::{Component, Path};

pub(super) fn matches_any_rule(rules: &[String], action: &PolicyAction) -> bool {
    rules.iter().any(|rule| rule_matches(rule, action))
}

pub(super) fn rule_matches(rule: &str, action: &PolicyAction) -> bool {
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
