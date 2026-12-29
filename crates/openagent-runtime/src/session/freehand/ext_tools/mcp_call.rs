//! MCP tool call handler with policy, revocation, lease, and hook enforcement.

use super::super::STALE_APPROVAL_MESSAGE;

use super::super::POLICY_CHANGED_TOOL_MESSAGE;
use super::super::artifacts::{EXCERPT_TOTAL_BYTES, PendingToolArtifact, is_valid_json_container};
use super::super::attempt::{
    AttemptDispatchError, dispatch_prepared_attempt, fail_prepared_attempt, prepare_fresh_attempt,
};
use super::super::config::FreehandTurnConfig;
use super::super::formatting::{build_tool_record, cap_tool_result_content};
use super::super::lease::{RunLeaseGuard, ensure_run_lease};
use super::super::persistence::ToolOutcomeKind;
use super::super::policy::{
    effective_sandbox_label, hooks_active_for_trust, live_policy_generation, mcp_policy_action,
    mcp_policy_request, note_run_session_grant, permission_cwd, policy_generation_is_current,
};
use super::super::policy_gate::{
    ApprovalIdentity, ApprovalMatch, PendingApprovalSlot, compute_args_digest,
    policy_gate_from_config,
};
use super::McpCallOutcome;
use crate::agent::{AgentEvent, HarnessNotice, HarnessNoticeKind, execute_hooks_with_timeout};
use crate::db::AttemptState;
use crate::gateway::handle::CancelHandle;
use crate::gateway::schema::validate_args_against_schema;
use crate::mcp::{McpConnectionPool, McpRpcError};
use crate::policy::{DecisionOutcome, PolicyRequest, resolve_policy, resolve_tool_permission};
use crate::secrets::scrub_text_with_registry;
use crate::store::{new_id, now_ms};
use crate::tools::{ResolvedMcpTool, classify_mcp_tool_risk};
use openagent_protocol::policy::{ContentOrigin, PolicyGeneration};
use openagent_protocol::{
    AgentExecutionState, HookTrigger, MessageId, PermissionDecision, PermissionId, PermissionMode,
    PermissionRequest, PermissionResponse, ToolCallId, ToolStatus,
};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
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
    logical_turn_id: i64,
    pinned_generation: PolicyGeneration,
    run_lease: &mut Option<RunLeaseGuard>,
    secret_values: &[String],
    session_allowed: &mut BTreeSet<String>,
    new_permanent_rules: &mut Vec<String>,
    footer: &str,
    events: &Sender<AgentEvent>,
    decisions: &Receiver<PermissionResponse>,
    cancel: &CancelHandle,
) -> McpCallOutcome {
    let Some(ext) = config.extensions.as_ref() else {
        return McpCallOutcome::Continue {
            feedback: cap_tool_result_content(
                &format!("MCP runtime not configured.\n\n{footer}"),
                config.freehand.max_tool_result_chars,
            ),
            artifact: None,
            ok: false,
            outcome: ToolOutcomeKind::ValidationFailed,
            claim: None,
            attempt_state: None,
        };
    };
    let Some(server_cfg) = ext
        .mcp_servers
        .iter()
        .find(|s| s.id == resolved.server_id && s.enabled)
    else {
        return McpCallOutcome::Continue {
            feedback: cap_tool_result_content(
                &format!(
                    "MCP server `{}` is disabled or removed.\n\n{footer}",
                    resolved.server_name
                ),
                config.freehand.max_tool_result_chars,
            ),
            artifact: None,
            ok: false,
            outcome: ToolOutcomeKind::ValidationFailed,
            claim: None,
            attempt_state: None,
        };
    };
    // Pre-approval argument validation (G2, GRA-5): validate canonical args
    // against the advertised MCP schema before any permission prompt or dispatch.
    if let Some(schema) = resolved.input_schema.as_ref()
        && let Err(err) = validate_args_against_schema(&resolved.fn_name, schema, &args_val)
    {
        let reason = scrub_text_with_registry(&err.to_string(), secret_values);
        let mut failed = build_tool_record(tool_id, &resolved.fn_name, args_map, ToolStatus::Error);
        failed.error = Some(reason.clone());
        failed.result = Some(reason.clone());
        let _ = events.send(AgentEvent::ToolUpdate {
            message_id: msg_id.clone(),
            record: failed,
        });
        return McpCallOutcome::Continue {
            feedback: cap_tool_result_content(
                &format!("{reason}\n\n{footer}"),
                config.freehand.max_tool_result_chars,
            ),
            artifact: None,
            ok: false,
            outcome: ToolOutcomeKind::ValidationFailed,
            claim: None,
            attempt_state: None,
        };
    }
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
            return McpCallOutcome::Continue {
                feedback: cap_tool_result_content(
                    &format!("{reason}\n\n{footer}"),
                    config.freehand.max_tool_result_chars,
                ),
                artifact: None,
                ok: false,
                outcome: ToolOutcomeKind::Denied,
                claim: None,
                attempt_state: None,
            };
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
            let request_id = PermissionId::new(new_id("perm"));
            let args_digest = compute_args_digest(&resolved.fn_name, &args_val);
            let identity = ApprovalIdentity {
                request_id: request_id.clone(),
                session_id: config.session_id.clone(),
                run_id: run_id.to_owned(),
                tool_call_id: tool_id.as_str().to_owned(),
                args_digest: args_digest.clone(),
                policy_generation: pinned_generation,
            };
            let mut slot = PendingApprovalSlot::new(identity, None);
            let _ = events.send(AgentEvent::PermissionNeeded {
                request: PermissionRequest {
                    id: request_id,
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
                    tool_call_id: Some(tool_id.as_str().to_owned()),
                    args_digest: Some(args_digest),
                    subagent_chain: Vec::new(),
                },
            });
            let response = loop {
                if cancel.is_cancelled() || !policy_generation_is_current(config, pinned_generation)
                {
                    break PermissionResponse::new(PermissionDecision::Deny, None);
                }
                match decisions.recv_timeout(Duration::from_millis(25)) {
                    Ok(resp) => break resp,
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                        break PermissionResponse::new(PermissionDecision::Deny, None);
                    }
                }
            };
            let live_gen = live_policy_generation(config);
            let decision = match slot.take_and_verify(&response, live_gen, cancel.is_cancelled()) {
                ApprovalMatch::Cancelled => {
                    let mut cancelled = build_tool_record(
                        tool_id,
                        &resolved.fn_name,
                        args_map,
                        ToolStatus::Cancelled,
                    );
                    cancelled.error = Some("Cancelled by user.".to_owned());
                    let _ = events.send(AgentEvent::ToolUpdate {
                        message_id: msg_id.clone(),
                        record: cancelled,
                    });
                    return McpCallOutcome::Cancelled;
                }
                ApprovalMatch::Revoked => {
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
                ApprovalMatch::Expired | ApprovalMatch::RejectedStale { .. } => {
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
                    return McpCallOutcome::Continue {
                        feedback: cap_tool_result_content(
                            &format!("{msg}\n\n{footer}"),
                            config.freehand.max_tool_result_chars,
                        ),
                        artifact: None,
                        ok: false,
                        outcome: ToolOutcomeKind::Denied,
                        claim: None,
                        attempt_state: None,
                    };
                }
                ApprovalMatch::Matched(decision) => decision,
            };
            match decision {
                PermissionDecision::AllowOnce => true,
                PermissionDecision::AllowSession => {
                    let grant_rule = risk.suggested_rule.clone();
                    session_allowed.insert(grant_rule.clone());
                    note_run_session_grant(policy_request, &grant_rule, run_id, now_ms());
                    true
                }
                PermissionDecision::AllowAlways => {
                    if response.confirmed {
                        let grant_rule = risk.suggested_rule.clone();
                        session_allowed.insert(grant_rule.clone());
                        note_run_session_grant(policy_request, &grant_rule, run_id, now_ms());
                        if !new_permanent_rules.contains(&risk.suggested_rule) {
                            new_permanent_rules.push(risk.suggested_rule);
                        }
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
                    return McpCallOutcome::Continue {
                        feedback: cap_tool_result_content(
                            &format!("{msg}\n\n{footer}"),
                            config.freehand.max_tool_result_chars,
                        ),
                        artifact: None,
                        ok: false,
                        outcome: ToolOutcomeKind::Denied,
                        claim: None,
                        attempt_state: None,
                    };
                }
            }
        }
    };
    if !allowed {
        return McpCallOutcome::Continue {
            feedback: cap_tool_result_content(
                &format!("MCP call denied.\n\n{footer}"),
                config.freehand.max_tool_result_chars,
            ),
            artifact: None,
            ok: false,
            outcome: ToolOutcomeKind::Denied,
            claim: None,
            attempt_state: None,
        };
    }

    if !matches!(config.permission_mode, PermissionMode::Plan)
        && let Err(err) = ensure_run_lease(run_lease, config, run_id)
    {
        let err = scrub_text_with_registry(&err, secret_values);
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
            &config.workspace_trust,
            Duration::from_secs(30),
            Some(cancel),
        ) {
            let _ = events.send(AgentEvent::HookExecuted(rec));
        }
        if cancel.is_cancelled() {
            let mut cancelled =
                build_tool_record(tool_id, &resolved.fn_name, args_map, ToolStatus::Cancelled);
            cancelled.error = Some("Cancelled by user.".to_owned());
            let _ = events.send(AgentEvent::ToolUpdate {
                message_id: msg_id.clone(),
                record: cancelled,
            });
            return McpCallOutcome::Cancelled;
        }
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

    // Two-phase MCP dispatch (`IMP-13`) strictly preserving global lock order
    // (`SqliteWriterHandle -> McpConnectionPool::slots -> McpSlot ->
    // PolicyEpochGate -> CancelToken::waiters`):
    // 1. T1: claim `Prepared` (`dispatch_count = 0`) outside `McpSlot`.
    let prepared_attempt = match prepare_fresh_attempt(
        config.sqlite_store.as_ref(),
        run_id,
        "main",
        Some(logical_turn_id),
        tool_id.as_str(),
        &resolved.fn_name,
    ) {
        Ok(prepared) => Some(prepared),
        Err(AttemptDispatchError::MissingStore) => None,
        Err(err) => {
            let err_text = format!(
                "Refused MCP dispatch: {}",
                scrub_text_with_registry(&err.to_string(), secret_values)
            );
            let mut failed =
                build_tool_record(tool_id, &resolved.fn_name, args_map, ToolStatus::Error);
            failed.error = Some(err_text.clone());
            let _ = events.send(AgentEvent::ToolUpdate {
                message_id: msg_id.clone(),
                record: failed,
            });
            return McpCallOutcome::Continue {
                feedback: cap_tool_result_content(
                    &format!("{err_text}\n\n{footer}"),
                    config.freehand.max_tool_result_chars,
                ),
                artifact: None,
                ok: false,
                outcome: ToolOutcomeKind::SkippedGuard,
                claim: None,
                attempt_state: None,
            };
        }
    };

    // 2. Prepare transport (connect/spawn/init/serialize) with zero SQLite lock held;
    //    `McpSlot` is released before `prepare_call` returns.
    let prepared_call = match pool.prepare_call(
        server_cfg,
        &resolved.tool_name,
        args_val,
        &ext.secret_snapshot,
        config.workspace_trust.clone(),
        pinned_generation,
        Some(cancel),
    ) {
        Ok(call) => call,
        Err(err) => {
            let reason = match &err {
                McpRpcError::PreWriteConnect { .. } => "pre_write_connect",
                McpRpcError::PreWriteSerialize { .. } => "pre_write_serialize",
                McpRpcError::Cancelled => "cancelled_pre_dispatch",
                _ => "prepare_failed_pre_dispatch",
            };
            if let Some(ref prepared) = prepared_attempt {
                fail_prepared_attempt(config.sqlite_store.as_ref(), prepared, reason);
            }
            if matches!(err, McpRpcError::Cancelled) {
                let mut cancelled =
                    build_tool_record(tool_id, &resolved.fn_name, args_map, ToolStatus::Cancelled);
                cancelled.error = Some("Cancelled by user.".to_owned());
                let _ = events.send(AgentEvent::ToolUpdate {
                    message_id: msg_id.clone(),
                    record: cancelled,
                });
                return McpCallOutcome::Cancelled;
            }
            let scrubbed = scrub_text_with_registry(&err.message(), secret_values);
            let mut failed =
                build_tool_record(tool_id, &resolved.fn_name, args_map, ToolStatus::Error);
            failed.error = Some(scrubbed.clone());
            let _ = events.send(AgentEvent::ToolUpdate {
                message_id: msg_id.clone(),
                record: failed,
            });
            return McpCallOutcome::Continue {
                feedback: cap_tool_result_content(
                    &format!("MCP error: {scrubbed}\n\n{footer}"),
                    config.freehand.max_tool_result_chars,
                ),
                artifact: None,
                ok: false,
                outcome: ToolOutcomeKind::SkippedGuard,
                claim: None,
                attempt_state: None,
            };
        }
    };

    // 3. Re-check cancel/policy revocation and commit T2 (`Prepared -> Dispatched`)
    //    strictly outside `McpSlot` and before any `tools/call` bytes are written.
    if cancel.is_cancelled() {
        if let Some(ref prepared) = prepared_attempt {
            fail_prepared_attempt(
                config.sqlite_store.as_ref(),
                prepared,
                "cancelled_before_dispatch",
            );
        }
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
        if let Some(ref prepared) = prepared_attempt {
            fail_prepared_attempt(config.sqlite_store.as_ref(), prepared, "policy_revoked");
        }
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

    let attempt_claim = match (config.sqlite_store.as_ref(), prepared_attempt) {
        (Some(store), Some(prepared)) => match dispatch_prepared_attempt(store, prepared) {
            Ok(claim) => Some(claim),
            Err(err) => {
                let err_text = format!(
                    "Refused MCP dispatch: {}",
                    scrub_text_with_registry(&err.to_string(), secret_values)
                );
                let mut failed =
                    build_tool_record(tool_id, &resolved.fn_name, args_map, ToolStatus::Error);
                failed.error = Some(err_text.clone());
                let _ = events.send(AgentEvent::ToolUpdate {
                    message_id: msg_id.clone(),
                    record: failed,
                });
                return McpCallOutcome::Continue {
                    feedback: cap_tool_result_content(
                        &format!("{err_text}\n\n{footer}"),
                        config.freehand.max_tool_result_chars,
                    ),
                    artifact: None,
                    ok: false,
                    outcome: ToolOutcomeKind::SkippedGuard,
                    claim: None,
                    attempt_state: None,
                };
            }
        },
        _ => None,
    };

    // 4. Re-acquire `McpSlot`, enforce `PolicyEpochGate`, and dispatch once.
    let policy_gate = policy_gate_from_config(config);
    let call_res = pool.dispatch_prepared(
        prepared_call,
        pinned_generation,
        policy_gate.as_ref(),
        Some(cancel),
    );

    let target_attempt_state = if attempt_claim.is_some() {
        Some(match &call_res {
            Ok(_) => AttemptState::Confirmed,
            Err(_) => AttemptState::OutcomeUnknown,
        })
    } else {
        None
    };

    if hooks_active_for_trust(config)
        && !ext.hooks.is_empty()
        && !cancel.is_cancelled()
        && policy_generation_is_current(config, pinned_generation)
    {
        for rec in execute_hooks_with_timeout(
            &ext.hooks,
            HookTrigger::PostToolUse,
            &resolved.fn_name,
            &config.workspace_root,
            &config.workspace_trust,
            Duration::from_secs(30),
            Some(cancel),
        ) {
            let _ = events.send(AgentEvent::HookExecuted(rec));
        }
    }

    match call_res {
        Ok(output) => {
            if output.unsupported_images > 0 {
                let _ = events.send(AgentEvent::HarnessNotice(HarnessNotice {
                    kind: HarnessNoticeKind::UnsupportedMedia,
                    message: format!(
                        "MCP tool `{}` returned {} unsupported image block(s); placeholder emitted.",
                        resolved.fn_name, output.unsupported_images
                    ),
                }));
            }
            let scrubbed = scrub_text_with_registry(&output.text, secret_values);
            let mut done =
                build_tool_record(tool_id, &resolved.fn_name, args_map, ToolStatus::Completed);
            done.duration_ms = Some(output.elapsed_ms);
            done.result = Some(scrubbed.chars().take(600).collect());
            let _ = events.send(AgentEvent::ToolUpdate {
                message_id: msg_id.clone(),
                record: done,
            });
            let fallback = cap_tool_result_content(
                &format!("{scrubbed}\n\n{footer}"),
                config.freehand.max_tool_result_chars,
            );
            let artifact = if config.data_dir.is_some() && scrubbed.len() > EXCERPT_TOTAL_BYTES {
                let (content, mime_type) = if is_valid_json_container(&scrubbed) {
                    (scrubbed.trim().to_owned(), "application/json")
                } else {
                    (scrubbed, "text/plain")
                };
                Some(Box::new(PendingToolArtifact {
                    content,
                    mime_type,
                    suffix: footer.to_owned(),
                    fallback_content: fallback.clone(),
                }))
            } else {
                None
            };
            McpCallOutcome::Continue {
                feedback: fallback,
                artifact,
                ok: true,
                outcome: ToolOutcomeKind::Confirmed,
                claim: attempt_claim,
                attempt_state: target_attempt_state,
            }
        }
        Err(err) => {
            if matches!(err, McpRpcError::Cancelled) && attempt_claim.is_none() {
                let mut cancelled =
                    build_tool_record(tool_id, &resolved.fn_name, args_map, ToolStatus::Cancelled);
                cancelled.error = Some("Cancelled by user.".to_owned());
                let _ = events.send(AgentEvent::ToolUpdate {
                    message_id: msg_id.clone(),
                    record: cancelled,
                });
                return McpCallOutcome::Cancelled;
            }
            let dispatched = attempt_claim.is_some()
                || err.is_outcome_unknown()
                || !err.is_retryable_pre_write();
            let outcome = if dispatched {
                ToolOutcomeKind::OutcomeUnknown
            } else {
                ToolOutcomeKind::SkippedGuard
            };
            let scrubbed = scrub_text_with_registry(&err.message(), secret_values);
            let mut failed =
                build_tool_record(tool_id, &resolved.fn_name, args_map, ToolStatus::Error);
            failed.error = Some(scrubbed.clone());
            let _ = events.send(AgentEvent::ToolUpdate {
                message_id: msg_id.clone(),
                record: failed,
            });
            McpCallOutcome::Continue {
                feedback: cap_tool_result_content(
                    &format!("MCP error: {scrubbed}\n\n{footer}"),
                    config.freehand.max_tool_result_chars,
                ),
                artifact: None,
                ok: false,
                outcome,
                claim: attempt_claim,
                attempt_state: target_attempt_state,
            }
        }
    }
}
