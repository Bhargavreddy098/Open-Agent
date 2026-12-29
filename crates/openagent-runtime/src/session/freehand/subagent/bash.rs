//! Policy-gated bash execution inside a bounded subagent.

use super::super::POLICY_CHANGED_TOOL_MESSAGE;
use super::super::args::parse_bash_arguments;
use super::super::attempt::{AttemptClaim, AttemptDispatchError, prepare_and_dispatch_attempt};
use super::super::config::FreehandTurnConfig;
use super::super::formatting::{append_truncation_notice, cap_tool_result_content};
use super::super::lease::RunLeaseGuard;
use super::super::persistence::ToolOutcomeKind;
use super::super::policy::{
    build_policy_request, policy_generation_is_current, resolve_bash_permission,
    session_grant_covers,
};
use super::super::policy_gate::policy_gate_from_config;
use super::super::tools::BashExecutor;
use super::SUBAGENT_TIMEOUT_SECS;
use crate::agent::AgentEvent;
use crate::db::{AttemptState, SqliteWriterHandle};
use crate::gateway::handle::CancelHandle;
use crate::policy::{DecisionOutcome, resolve_policy};
use crate::store::now_ms;
use crate::tools::is_likely_mutating_bash_command;
use openagent_protocol::policy::PolicyGeneration;
use openagent_protocol::{PermissionMode, SubagentMode};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;

/// Result of executing one policy-gated `bash` tool call inside a bounded subagent.
pub(crate) enum SubagentBashOutcome {
    /// Tool execution finished (either completed, failed, denied, or cancelled).
    Completed {
        ok: bool,
        output_text: String,
        outcome: ToolOutcomeKind,
        attempt_state: AttemptState,
        cancelled: bool,
        claim: Option<AttemptClaim>,
    },
    /// Workspace policy or trust was revoked before or during execution; abort immediately.
    PolicyRevoked {
        message: String,
        claim: Option<AttemptClaim>,
    },
}

fn completed_err(output_text: String) -> SubagentBashOutcome {
    SubagentBashOutcome::Completed {
        ok: false,
        output_text,
        outcome: ToolOutcomeKind::Failed,
        attempt_state: AttemptState::Failed,
        cancelled: false,
        claim: None,
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn run_subagent_bash(
    config: &FreehandTurnConfig,
    session_allowed: &BTreeSet<String>,
    policy_run_id: &str,
    agent_scope: &str,
    logical_turn_id: i64,
    sqlite_store: Option<&SqliteWriterHandle>,
    pinned_generation: PolicyGeneration,
    executor: &dyn BashExecutor,
    mode: SubagentMode,
    workspace_root: &Path,
    child_session_dir: &Path,
    tool_call_id: &str,
    tool_name: &str,
    args_raw: &str,
    events: &Sender<AgentEvent>,
    cancel_handle: &CancelHandle,
    cancel: &AtomicBool,
    parent_has_lease: bool,
) -> SubagentBashOutcome {
    if tool_name == "spawn_subagent" {
        return completed_err("Subagents cannot spawn other subagents.".to_owned());
    }
    if tool_name != "bash" {
        return completed_err(format!(
            "Subagent tool `{tool_name}` is not available; only `bash` is allowed."
        ));
    }
    if !policy_generation_is_current(config, pinned_generation) {
        return SubagentBashOutcome::PolicyRevoked {
            message: POLICY_CHANGED_TOOL_MESSAGE.to_owned(),
            claim: None,
        };
    }
    let mut extra_secrets: Vec<String> = config
        .extensions
        .as_ref()
        .map(|ext| ext.secret_snapshot.values().cloned().collect())
        .unwrap_or_default();
    if let Some(key) = config.api_key.as_ref().filter(|k| !k.trim().is_empty()) {
        extra_secrets.push(key.clone());
    }
    let (command, timeout_s) =
        match parse_bash_arguments(args_raw, config.freehand.default_timeout_secs) {
            Ok(parsed) => parsed,
            Err(err) => {
                return completed_err(crate::secrets::scrub_text_with_registry(
                    &err,
                    &extra_secrets,
                ));
            }
        };
    if matches!(mode, SubagentMode::ReadOnly) && is_likely_mutating_bash_command(&command) {
        return completed_err(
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
    let decision = resolve_bash_permission(
        &subagent_request,
        &command,
        policy_run_id,
        Some(tool_call_id),
    );
    match decision.outcome {
        DecisionOutcome::Allow => {}
        DecisionOutcome::Deny => {
            return SubagentBashOutcome::Completed {
                ok: false,
                output_text: "Denied by active permission mode.".to_owned(),
                outcome: ToolOutcomeKind::Denied,
                attempt_state: AttemptState::Failed,
                cancelled: false,
                claim: None,
            };
        }
        DecisionOutcome::Ask => {
            // Scoped session grants (e.g. `bash:<exact command>`) still apply to
            // subagents; anything else fails closed because subagents cannot prompt.
            if !session_grant_covers(session_allowed, "bash", &args_map) {
                return SubagentBashOutcome::Completed {
                    ok: false,
                    output_text:
                        "Tool requires interactive approval and is not available to inline subagents."
                            .to_owned(),
                    outcome: ToolOutcomeKind::Denied,
                    attempt_state: AttemptState::Failed,
                    cancelled: false,
                    claim: None,
                };
            }
        }
    }
    let _subagent_lease = if !matches!(config.permission_mode, PermissionMode::Plan)
        && !parent_has_lease
        && let Some(store) = config.sqlite_store.as_ref()
    {
        match RunLeaseGuard::acquire(
            store,
            &config.workspace_root,
            &config.session_id,
            policy_run_id,
            config.boot_id.as_deref(),
        ) {
            Ok(guard) => Some(guard),
            Err(err) => {
                return SubagentBashOutcome::Completed {
                    ok: false,
                    output_text: crate::secrets::scrub_text_with_registry(&err, &extra_secrets),
                    outcome: ToolOutcomeKind::LeaseConflict,
                    attempt_state: AttemptState::Failed,
                    cancelled: false,
                    claim: None,
                };
            }
        }
    } else {
        None
    };
    let _policy_ticket = if let Some(gate) = policy_gate_from_config(config) {
        match gate.authorize_and_enter(pinned_generation, cancel_handle) {
            Ok(ticket) => Some(ticket),
            Err(_) => {
                return SubagentBashOutcome::PolicyRevoked {
                    message: POLICY_CHANGED_TOOL_MESSAGE.to_owned(),
                    claim: None,
                };
            }
        }
    } else {
        None
    };
    // T2 runs strictly AFTER policy, permission, lease, and plan-mode checks so denied or
    // lease-conflicted calls never create a `dispatch_count >= 1` row.
    let claim = match prepare_and_dispatch_attempt(
        sqlite_store,
        policy_run_id,
        agent_scope,
        Some(logical_turn_id),
        tool_call_id,
        tool_name,
    ) {
        Ok(claim) => Some(claim),
        Err(AttemptDispatchError::MissingStore) => None,
        Err(err) => {
            return SubagentBashOutcome::Completed {
                ok: false,
                output_text: format!(
                    "Refused subagent `{tool_name}` dispatch: {}",
                    crate::secrets::scrub_text_with_registry(&err.to_string(), &extra_secrets)
                ),
                outcome: ToolOutcomeKind::SkippedGuard,
                attempt_state: AttemptState::Failed,
                cancelled: false,
                claim: None,
            };
        }
    };
    let effective_timeout = timeout_s.min(SUBAGENT_TIMEOUT_SECS);
    let effective_policy = resolve_policy(&subagent_request);
    let exec_res = executor.execute_in_context_with_policy(
        &command,
        effective_timeout,
        cancel,
        workspace_root,
        child_session_dir,
        &effective_policy,
    );
    if !policy_generation_is_current(config, pinned_generation) {
        return SubagentBashOutcome::PolicyRevoked {
            message: POLICY_CHANGED_TOOL_MESSAGE.to_owned(),
            claim,
        };
    }
    match exec_res {
        Ok(result) if result.cancelled || cancel.load(Ordering::Relaxed) => {
            SubagentBashOutcome::Completed {
                ok: false,
                output_text: "Cancelled.".to_owned(),
                outcome: ToolOutcomeKind::OutcomeUnknown,
                attempt_state: AttemptState::OutcomeUnknown,
                cancelled: true,
                claim,
            }
        }
        Ok(result) => {
            if matches!(mode, SubagentMode::Write) || is_likely_mutating_bash_command(&command) {
                let _ = events.send(AgentEvent::WorkspaceMutated);
            }
            let ok = result.exit_code == Some(0) && !result.timed_out;
            let (outcome, attempt_state) = if result.timed_out || result.exit_code.is_none() {
                (
                    ToolOutcomeKind::OutcomeUnknown,
                    AttemptState::OutcomeUnknown,
                )
            } else if ok {
                (ToolOutcomeKind::Confirmed, AttemptState::Confirmed)
            } else {
                (ToolOutcomeKind::Failed, AttemptState::Failed)
            };
            let code = result
                .exit_code
                .map_or_else(|| "none".to_owned(), |c| c.to_string());
            let mut text = crate::secrets::scrub_text_with_registry(&result.output, &extra_secrets);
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
            let capped = cap_tool_result_content(&text, config.freehand.max_tool_result_chars);
            SubagentBashOutcome::Completed {
                ok,
                output_text: capped,
                outcome,
                attempt_state,
                cancelled: false,
                claim,
            }
        }
        Err(err) => {
            let scrubbed = crate::secrets::scrub_text_with_registry(&err, &extra_secrets);
            let msg = cap_tool_result_content(
                &format!("Bash execution failed: {scrubbed}"),
                config.freehand.max_tool_result_chars,
            );
            SubagentBashOutcome::Completed {
                ok: false,
                output_text: msg,
                outcome: ToolOutcomeKind::Failed,
                attempt_state: AttemptState::Failed,
                cancelled: false,
                claim,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::{GrantScope, SessionGrant};
    use openagent_protocol::policy::{CapabilitySet, WorkspaceTrust};

    #[test]
    fn subagent_ask_passes_tool_call_id_to_policy_resolver() {
        let mut req = crate::policy::PolicyRequest::new(
            WorkspaceTrust::trusted(0),
            PermissionMode::Ask,
            CapabilitySet::host_process(),
        );
        req.session_grants.push(SessionGrant::new(
            "bash:echo ok",
            GrantScope::ToolCall {
                run_id: "run_sub_tid".to_owned(),
                tool_call_id: "subtc_exact_1".to_owned(),
            },
            0,
            None,
        ));
        let mut other = req.clone();
        other.session_grants[0].scope = GrantScope::ToolCall {
            run_id: "run_sub_tid".to_owned(),
            tool_call_id: "subtc_other".to_owned(),
        };
        assert!(
            resolve_bash_permission(&req, "echo ok", "run_sub_tid", Some("subtc_exact_1"))
                .is_allow()
        );
        assert!(
            resolve_bash_permission(&other, "echo ok", "run_sub_tid", Some("subtc_exact_1"))
                .is_ask()
        );
    }
}
