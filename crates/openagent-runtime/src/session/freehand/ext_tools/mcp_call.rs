//! MCP tool call handler with policy, revocation, lease, and hook enforcement.

use super::super::STALE_APPROVAL_MESSAGE;

use super::super::POLICY_CHANGED_TOOL_MESSAGE;
use super::super::attempt::{finalize_attempt, prepare_and_dispatch_attempt};
use super::super::config::FreehandTurnConfig;
use super::super::formatting::{build_tool_record, cap_tool_result_content};
use super::super::lease::{RunLeaseGuard, ensure_run_lease};
use super::super::policy::{
    effective_sandbox_label, hooks_active_for_trust, mcp_policy_action, mcp_policy_request,
    note_run_session_grant, permission_cwd, policy_generation_is_current,
};
use super::McpCallOutcome;
use crate::agent::{AgentEvent, execute_hooks_with_timeout};
use crate::db::AttemptState;
use crate::mcp::McpConnectionPool;
use crate::policy::{DecisionOutcome, PolicyRequest, resolve_policy, resolve_tool_permission};
use crate::secrets::redact_with_values;
use crate::store::{new_id, now_ms};
use crate::tools::{ResolvedMcpTool, classify_mcp_tool_risk};
use openagent_protocol::policy::{ContentOrigin, PolicyGeneration};
use openagent_protocol::{
    AgentExecutionState, HookTrigger, MessageId, PermissionDecision, PermissionId, PermissionMode,
    PermissionRequest, PermissionResponse, ToolCallId, ToolStatus,
};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::time::Duration;

#[allow(clippy::too_many_arguments)]
pub(crate) fn handle_mcp_tool_call(
    tool_id: &ToolCallId,
    msg_id: &MessageId,
    resolved: &ResolvedMcpTool,
    args_val: Value,
    args_map: BTreeMap<String, Value>,
    config: &FreehandTurnConfig,
    policy_request: &mut PolicyRequest,
    run_id: &str,
    pinned_generation: PolicyGeneration,
    run_lease: &mut Option<RunLeaseGuard>,
    secret_values: &[String],
    session_allowed: &mut BTreeSet<String>,
    new_permanent_rules: &mut Vec<String>,
    footer: &str,
    events: &Sender<AgentEvent>,
    decisions: &Receiver<PermissionResponse>,
    cancel: &Arc<AtomicBool>,
) -> McpCallOutcome {
    let Some(ext) = config.extensions.as_ref() else {
        return McpCallOutcome::Continue(
            cap_tool_result_content(
                &format!("MCP runtime not configured.\n\n{footer}"),
                config.freehand.max_tool_result_chars,
            ),
            false,
        );
    };
    let Some(server_cfg) = ext
        .mcp_servers
        .iter()
        .find(|s| s.id == resolved.server_id && s.enabled)
    else {
        return McpCallOutcome::Continue(
            cap_tool_result_content(
                &format!(
                    "MCP server `{}` is disabled or removed.\n\n{footer}",
                    resolved.server_name
                ),
                config.freehand.max_tool_result_chars,
            ),
            false,
        );
    };
    let plugin_policy = server_cfg
        .plugin_id
        .as_deref()
        .and_then(|pid| ext.plugin_permissions.get(pid));

    // The pure policy resolver decides MCP calls: plugin denied/allowed tools
    // and default policies become deny/allow rules on a per-call request
    // clone, and the action uses the `mcp__<server_id>` tool name with the
    // original MCP tool name as target so the frozen rule grammar covers the
    // server-scoped session and persistent rule forms.
    let mcp_request = mcp_policy_request(
        policy_request,
        &server_cfg.id,
        server_cfg.default_policy,
        plugin_policy,
    );
    let action = mcp_policy_action(resolved, run_id, Some(tool_id.as_str()));
    let policy = resolve_tool_permission(&mcp_request, &action);
    tracing::debug!(
        outcome = ?policy.outcome,
        precedence = policy.source.precedence().rank(),
        "policy decision for MCP tool"
    );

    let allowed = match policy.outcome {
        DecisionOutcome::Allow => true,
        DecisionOutcome::Deny => {
            let reason = format!(
                "MCP tool `{}` on `{}` denied by policy.",
                resolved.tool_name, resolved.server_name
            );
            let mut denied =
                build_tool_record(tool_id, &resolved.fn_name, args_map, ToolStatus::Denied);
            denied.error = Some(reason.clone());
            let _ = events.send(AgentEvent::ToolUpdate {
                message_id: msg_id.clone(),
                record: denied,
            });
            return McpCallOutcome::Continue(
                cap_tool_result_content(
                    &format!("{reason}\n\n{footer}"),
                    config.freehand.max_tool_result_chars,
                ),
                false,
            );
        }
        DecisionOutcome::Ask => {
            let risk = classify_mcp_tool_risk(
                &resolved.server_id,
                &resolved.server_name,
                &resolved.tool_name,
            );
            let pending = build_tool_record(
                tool_id,
                &resolved.fn_name,
                args_map.clone(),
                ToolStatus::PendingApproval,
            );
            let _ = events.send(AgentEvent::StateChange(
                AgentExecutionState::ToolPendingApproval,
            ));
            let _ = events.send(AgentEvent::ToolUpdate {
                message_id: msg_id.clone(),
                record: pending,
            });
            let effective = resolve_policy(&mcp_request);
            let _ = events.send(AgentEvent::PermissionNeeded {
                request: PermissionRequest {
                    id: PermissionId::new(new_id("perm")),
                    session_id: config.session_id.clone(),
                    tool_name: resolved.fn_name.clone(),
                    reason: risk.reason,
                    suggested_rule: risk.suggested_rule.clone(),
                    origin: Some(ContentOrigin::AgentTool {
                        run_id: run_id.to_owned(),
                        tool_call_id: tool_id.as_str().to_owned(),
                    }),
                    cwd: permission_cwd(&config.workspace_root),
                    policy_generation: Some(pinned_generation),
                    effective_sandbox: Some(effective_sandbox_label(&effective)),
                    run_id: Some(run_id.to_owned()),
                    subagent_chain: Vec::new(),
                },
            });
            let response = decisions
                .recv()
                .unwrap_or_else(|_| PermissionResponse::new(PermissionDecision::Deny, None));
            if cancel.load(Ordering::Relaxed) {
                let mut cancelled =
                    build_tool_record(tool_id, &resolved.fn_name, args_map, ToolStatus::Cancelled);
                cancelled.error = Some("Cancelled by user.".to_owned());
                let _ = events.send(AgentEvent::ToolUpdate {
                    message_id: msg_id.clone(),
                    record: cancelled,
                });
                return McpCallOutcome::Cancelled;
            }
            if !policy_generation_is_current(config, pinned_generation) {
                let msg = POLICY_CHANGED_TOOL_MESSAGE.to_owned();
                let mut denied =
                    build_tool_record(tool_id, &resolved.fn_name, args_map, ToolStatus::Denied);
                denied.error = Some(msg.clone());
                let _ = events.send(AgentEvent::ToolUpdate {
                    message_id: msg_id.clone(),
                    record: denied,
                });
                return McpCallOutcome::PolicyRevoked(cap_tool_result_content(
                    &format!("{msg}\n\n{footer}"),
                    config.freehand.max_tool_result_chars,
                ));
            }
            if response
                .policy_generation
                .is_some_and(|generation| generation != pinned_generation)
            {
                let msg = format!(
                    "{STALE_APPROVAL_MESSAGE} MCP tool `{}` on `{}` denied.",
                    resolved.tool_name, resolved.server_name
                );
                let mut denied =
                    build_tool_record(tool_id, &resolved.fn_name, args_map, ToolStatus::Denied);
                denied.error = Some(msg.clone());
                let _ = events.send(AgentEvent::ToolUpdate {
                    message_id: msg_id.clone(),
                    record: denied,
                });
                return McpCallOutcome::Continue(
                    cap_tool_result_content(
                        &format!("{msg}\n\n{footer}"),
                        config.freehand.max_tool_result_chars,
                    ),
                    false,
                );
            }
            let decision = response.decision;
            match decision {
                PermissionDecision::AllowOnce => true,
                PermissionDecision::AllowSession => {
                    let grant_rule = risk.suggested_rule.clone();
                    session_allowed.insert(grant_rule.clone());
                    note_run_session_grant(policy_request, &grant_rule, run_id, now_ms());
                    true
                }
                PermissionDecision::AllowAlways => {
                    let grant_rule = risk.suggested_rule.clone();
                    session_allowed.insert(grant_rule.clone());
                    note_run_session_grant(policy_request, &grant_rule, run_id, now_ms());
                    if response.confirmed && !new_permanent_rules.contains(&risk.suggested_rule) {
                        new_permanent_rules.push(risk.suggested_rule);
                    }
                    true
                }
                PermissionDecision::Deny | _ => {
                    let msg = format!(
                        "MCP tool `{}` on `{}` denied by user.",
                        resolved.tool_name, resolved.server_name
                    );
                    let mut denied =
                        build_tool_record(tool_id, &resolved.fn_name, args_map, ToolStatus::Denied);
                    denied.error = Some(msg.clone());
                    let _ = events.send(AgentEvent::ToolUpdate {
                        message_id: msg_id.clone(),
                        record: denied,
                    });
                    return McpCallOutcome::Continue(
                        cap_tool_result_content(
                            &format!("{msg}\n\n{footer}"),
                            config.freehand.max_tool_result_chars,
                        ),
                        false,
                    );
                }
            }
        }
    };
    if !allowed {
        return McpCallOutcome::Continue(
            cap_tool_result_content(
                &format!("MCP call denied.\n\n{footer}"),
                config.freehand.max_tool_result_chars,
            ),
            false,
        );
    }

    if !matches!(config.permission_mode, PermissionMode::Plan)
        && let Err(err) = ensure_run_lease(run_lease, config, run_id)
    {
        let mut denied =
            build_tool_record(tool_id, &resolved.fn_name, args_map, ToolStatus::Denied);
        denied.error = Some(err.clone());
        let _ = events.send(AgentEvent::ToolUpdate {
            message_id: msg_id.clone(),
            record: denied,
        });
        return McpCallOutcome::LeaseConflict(
            err.clone(),
            cap_tool_result_content(
                &format!("{err}\n\n{footer}"),
                config.freehand.max_tool_result_chars,
            ),
        );
    }

    if hooks_active_for_trust(config) && !ext.hooks.is_empty() {
        for rec in execute_hooks_with_timeout(
            &ext.hooks,
            HookTrigger::PreToolUse,
            &resolved.fn_name,
            &config.workspace_root,
            Duration::from_secs(30),
        ) {
            let _ = events.send(AgentEvent::HookExecuted(rec));
        }
    }

    let running = build_tool_record(
        tool_id,
        &resolved.fn_name,
        args_map.clone(),
        ToolStatus::Running,
    );
    let _ = events.send(AgentEvent::ToolUpdate {
        message_id: msg_id.clone(),
        record: running,
    });
    let _ = events.send(AgentEvent::StateChange(AgentExecutionState::ToolExecuting));

    let owned_pool;
    let pool = if let Some(p) = ext.mcp_pool.as_deref() {
        p
    } else {
        owned_pool = McpConnectionPool::new();
        &owned_pool
    };

    let attempt_id = prepare_and_dispatch_attempt(
        config.sqlite_store.as_ref(),
        run_id,
        tool_id.as_str(),
        &resolved.fn_name,
    );
    let call_res = pool.call_tool_with_secrets(
        server_cfg,
        &resolved.tool_name,
        args_val,
        &ext.secret_snapshot,
    );
    finalize_attempt(
        config.sqlite_store.as_ref(),
        attempt_id.as_deref(),
        match &call_res {
            Ok(_) => AttemptState::Confirmed,
            Err(_) => AttemptState::OutcomeUnknown,
        },
    );

    if hooks_active_for_trust(config) && !ext.hooks.is_empty() && !cancel.load(Ordering::Relaxed) {
        for rec in execute_hooks_with_timeout(
            &ext.hooks,
            HookTrigger::PostToolUse,
            &resolved.fn_name,
            &config.workspace_root,
            Duration::from_secs(30),
        ) {
            let _ = events.send(AgentEvent::HookExecuted(rec));
        }
    }

    let secret_refs: Vec<&str> = secret_values.iter().map(String::as_str).collect();
    match call_res {
        Ok((output, duration_ms)) => {
            let scrubbed = redact_with_values(&output, &secret_refs);
            let mut done =
                build_tool_record(tool_id, &resolved.fn_name, args_map, ToolStatus::Completed);
            done.duration_ms = Some(duration_ms);
            done.result = Some(scrubbed.chars().take(600).collect());
            let _ = events.send(AgentEvent::ToolUpdate {
                message_id: msg_id.clone(),
                record: done,
            });
            McpCallOutcome::Continue(
                cap_tool_result_content(
                    &format!("{scrubbed}\n\n{footer}"),
                    config.freehand.max_tool_result_chars,
                ),
                true,
            )
        }
        Err(err) => {
            let scrubbed = redact_with_values(&err, &secret_refs);
            let mut failed =
                build_tool_record(tool_id, &resolved.fn_name, args_map, ToolStatus::Error);
            failed.error = Some(scrubbed.clone());
            let _ = events.send(AgentEvent::ToolUpdate {
                message_id: msg_id.clone(),
                record: failed,
            });
            McpCallOutcome::Continue(
                cap_tool_result_content(
                    &format!("MCP error: {scrubbed}\n\n{footer}"),
                    config.freehand.max_tool_result_chars,
                ),
                false,
            )
        }
    }
}
