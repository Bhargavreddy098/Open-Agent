//! Policy-gated bash execution inside a bounded subagent.

use super::super::POLICY_CHANGED_TOOL_MESSAGE;
use super::super::args::parse_bash_arguments;
use super::super::config::FreehandTurnConfig;
use super::super::formatting::append_truncation_notice;
use super::super::policy::{
    build_policy_request, policy_generation_is_current, resolve_bash_permission,
    session_grant_covers,
};
use super::super::tools::BashExecutor;
use super::SUBAGENT_TIMEOUT_SECS;
use crate::agent::AgentEvent;
use crate::policy::{DecisionOutcome, resolve_policy};
use crate::secrets::redact_secrets;
use crate::store::now_ms;
use crate::tools::is_likely_mutating_bash_command;
use openagent_protocol::SubagentMode;
use openagent_protocol::policy::PolicyGeneration;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Sender;

#[allow(clippy::too_many_arguments)]
pub(crate) fn run_subagent_bash(
    config: &FreehandTurnConfig,
    session_allowed: &BTreeSet<String>,
    policy_run_id: &str,
    pinned_generation: PolicyGeneration,
    executor: &dyn BashExecutor,
    mode: SubagentMode,
    workspace_root: &Path,
    child_session_dir: &Path,
    tool_name: &str,
    args_raw: &str,
    events: &Sender<AgentEvent>,
    cancel: &AtomicBool,
) -> (bool, String) {
    if tool_name == "spawn_subagent" {
        return (false, "Subagents cannot spawn other subagents.".to_owned());
    }
    if tool_name != "bash" {
        return (
            false,
            format!("Subagent tool `{tool_name}` is not available; only `bash` is allowed."),
        );
    }
    if !policy_generation_is_current(config, pinned_generation) {
        return (false, POLICY_CHANGED_TOOL_MESSAGE.to_owned());
    }
    let (command, timeout_s) =
        match parse_bash_arguments(args_raw, config.freehand.default_timeout_secs) {
            Ok(parsed) => parsed,
            Err(err) => return (false, err),
        };
    if matches!(mode, SubagentMode::ReadOnly) && is_likely_mutating_bash_command(&command) {
        return (
            false,
            "Read-only subagent rejected potentially mutating bash command. Re-run with `mode: \"write\"` if edits are required.".to_owned(),
        );
    }
    let mut args_map = BTreeMap::new();
    args_map.insert("command".to_owned(), Value::String(command.clone()));
    args_map.insert("timeout_s".to_owned(), json!(timeout_s));
    // The pure policy resolver decides subagent bash through the same request
    // shape as the main loop; subagents cannot prompt, so an Ask fails closed
    // unless a scoped session grant covers the command. The request is pinned
    // to the parent's policy generation so resolved policies report it.
    let mut subagent_request =
        build_policy_request(config, policy_run_id, session_allowed, now_ms());
    let initial_subagent_policy = resolve_policy(&subagent_request);
    subagent_request.previous_policy =
        Some(initial_subagent_policy.with_generation(pinned_generation));
    let decision = resolve_bash_permission(&subagent_request, &command, policy_run_id, None);
    match decision.outcome {
        DecisionOutcome::Allow => {}
        DecisionOutcome::Deny => return (false, "Denied by active permission mode.".to_owned()),
        DecisionOutcome::Ask => {
            // Scoped session grants (e.g. `bash:<exact command>`) still apply to
            // subagents; anything else fails closed because subagents cannot prompt.
            if !session_grant_covers(session_allowed, "bash", &args_map) {
                return (
                    false,
                    "Tool requires interactive approval and is not available to inline subagents."
                        .to_owned(),
                );
            }
        }
    }
    let effective_timeout = timeout_s.min(SUBAGENT_TIMEOUT_SECS);
    let effective_policy = resolve_policy(&subagent_request);
    match executor.execute_in_context_with_policy(
        &command,
        effective_timeout,
        cancel,
        workspace_root,
        child_session_dir,
        &effective_policy,
    ) {
        Ok(result) if result.cancelled => (false, "Cancelled.".to_owned()),
        Ok(result) => {
            if matches!(mode, SubagentMode::Write) || is_likely_mutating_bash_command(&command) {
                let _ = events.send(AgentEvent::WorkspaceMutated);
            }
            let ok = result.exit_code == Some(0) && !result.timed_out;
            let code = result
                .exit_code
                .map_or_else(|| "none".to_owned(), |c| c.to_string());
            let mut text = result.output.clone();
            if result.timed_out {
                if !text.is_empty() && !text.ends_with('\n') {
                    text.push('\n');
                }
                let _ = write!(text, "[bash timed out after {effective_timeout}s]");
            }
            append_truncation_notice(&mut text, &result);
            if !text.is_empty() && !text.ends_with('\n') {
                text.push('\n');
            }
            let _ = write!(text, "[exit code: {code}]");
            (ok, text)
        }
        Err(err) => (
            false,
            format!("Bash execution failed: {}", redact_secrets(&err)),
        ),
    }
}
