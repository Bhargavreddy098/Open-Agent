use super::super::super::artifacts::{
    EXCERPT_TOTAL_BYTES, PendingToolArtifact, is_valid_json_container,
};
use super::super::policy::{live_policy_generation, policy_generation_is_current};
use super::super::policy_gate::{
    ApprovalIdentity, ApprovalMatch, PendingApprovalSlot, compute_args_digest,
    policy_gate_from_config,
};
use super::super::{
    AgentEvent, AgentExecutionState, AttemptClaim, AttemptDispatchError, AttemptState, BTreeMap,
    BashExecResult, ContentOrigin, DecisionOutcome, Duration, HookTrigger, Instant, MessageId,
    Ordering, POLICY_CHANGED_TOOL_MESSAGE, PermissionDecision, PermissionId, PermissionMode,
    PermissionRequest, PermissionResponse, PolicyDecision, PolicySource, PostBashVerifyOutcome,
    STALE_APPROVAL_MESSAGE, SYSTEM_MESSAGE_REVERT_NOTE, SYSTEM_MESSAGE_REVERT_NOTICE,
    StreamedToolCall, ToolCallId, ToolOutcomeKind, ToolStatus, TurnRunContext, TurnState, Value,
    build_tool_record, cap_tool_result_content, capture_pre_bash_node_snapshot, classify_tool_risk,
    effective_sandbox_label, emit_harness_notice, ensure_run_lease, execute_hooks_with_timeout,
    format_bash_tool_content, hooks_active_for_trust, json, load_transcript_strict, new_id,
    note_run_session_grant, note_tool_failure, now_ms, parse_bash_arguments, permission_cwd,
    prepare_and_dispatch_attempt, preview_with_footer, resolve_bash_permission, resolve_policy,
    session_grant_covers, verify_and_restore_post_bash_snapshot,
};

pub(super) enum BashCallOutcome {
    Continue {
        feedback: Option<String>,
        artifact: Option<Box<PendingToolArtifact>>,
        outcome: ToolOutcomeKind,
        claim: Option<AttemptClaim>,
        attempt_state: Option<AttemptState>,
        stop: Option<String>,
    },
    Cancelled {
        /// `true` when the post-T2 cancel path already committed `outcome_unknown` for this slot.
        already_committed: bool,
        /// `true` when cancellation occurred after T2 `prepare_and_dispatch_attempt` ran.
        post_dispatch: bool,
    },
    PolicyRevoked(String),
    LeaseConflict(String, String),
    Fatal(String),
}

pub(super) fn execute_bash_call(
    ctx: &TurnRunContext<'_>,
    state: &mut TurnState,
    msg_id: &MessageId,
    call: &StreamedToolCall,
    tool_id: &ToolCallId,
    footer: &str,
) -> BashCallOutcome {
    let max_tool_failures = ctx.config.freehand.max_consecutive_tool_failures;
    let (command, timeout_s) =
        match parse_bash_arguments(&call.arguments, ctx.config.freehand.default_timeout_secs) {
            Ok(parsed) => parsed,
            Err(err) => {
                let err = crate::secrets::scrub_text_with_registry(&err, ctx.secret_values_owned);
                let feedback = format!("Bash argument error: {err}\n\n{footer}");
                let args_map: BTreeMap<String, Value> =
                    serde_json::from_str(&call.arguments).unwrap_or_default();
                let mut failed = build_tool_record(tool_id, "bash", args_map, ToolStatus::Error);
                failed.error = Some(err);
                failed.result = Some(feedback.clone());
                let _ = ctx.events.send(AgentEvent::ToolUpdate {
                    message_id: msg_id.clone(),
                    record: failed,
                });
                return BashCallOutcome::Continue {
                    feedback: Some(feedback),
                    artifact: None,
                    outcome: ToolOutcomeKind::ValidationFailed,
                    claim: None,
                    attempt_state: None,
                    stop: note_tool_failure(
                        &mut state.consecutive_tool_failures,
                        max_tool_failures,
                        "bash",
                    ),
                };
            }
        };
    let mut args_map = BTreeMap::new();
    args_map.insert("command".to_owned(), Value::String(command.clone()));
    args_map.insert("timeout_s".to_owned(), json!(timeout_s));
    let mut policy =
        resolve_bash_permission(&state.policy_request, &command, ctx.run_id, Some(&call.id));
    if policy.is_ask() && session_grant_covers(&state.session_allowed, "bash", &args_map) {
        policy = PolicyDecision::allow(PolicySource::SessionGrant);
    }
    let allowed = match approve_bash_call(
        ctx,
        state,
        msg_id,
        call,
        tool_id,
        &command,
        &args_map,
        policy,
        footer,
        max_tool_failures,
    ) {
        ApprovalResult::Allowed => true,
        ApprovalResult::Denied { feedback, stop } => {
            return BashCallOutcome::Continue {
                feedback,
                artifact: None,
                outcome: ToolOutcomeKind::Denied,
                claim: None,
                attempt_state: None,
                stop,
            };
        }
        ApprovalResult::Cancelled => {
            return BashCallOutcome::Cancelled {
                already_committed: false,
                post_dispatch: false,
            };
        }
        ApprovalResult::PolicyRevoked(feedback) => return BashCallOutcome::PolicyRevoked(feedback),
    };
    if !allowed {
        return BashCallOutcome::Continue {
            feedback: None,
            artifact: None,
            outcome: ToolOutcomeKind::Denied,
            claim: None,
            attempt_state: None,
            stop: None,
        };
    }
    if !matches!(ctx.config.permission_mode, PermissionMode::Plan)
        && let Err(err) = ensure_run_lease(&mut state.run_lease, ctx.config, ctx.run_id)
    {
        let feedback = format!("{err}\n\n{footer}");
        let mut denied = build_tool_record(tool_id, "bash", args_map, ToolStatus::Denied);
        denied.error = Some(err.clone());
        let _ = ctx.events.send(AgentEvent::ToolUpdate {
            message_id: msg_id.clone(),
            record: denied,
        });
        return BashCallOutcome::LeaseConflict(err, feedback);
    }
    let running = build_tool_record(tool_id, "bash", args_map.clone(), ToolStatus::Running);
    let _ = ctx.events.send(AgentEvent::ToolUpdate {
        message_id: msg_id.clone(),
        record: running,
    });
    let _ = ctx
        .events
        .send(AgentEvent::StateChange(AgentExecutionState::ToolExecuting));
    let pre_bash_transcript = state.transcript.clone();
    let pre_bash_snapshot =
        match capture_pre_bash_node_snapshot(ctx.transcript_path, &pre_bash_transcript) {
            Ok(snap) => snap,
            Err(err) => return BashCallOutcome::Fatal(err),
        };
    let bash_started = Instant::now();
    if hooks_active_for_trust(ctx.config)
        && let Some(ext) = ctx.config.extensions.as_ref()
        && !ext.hooks.is_empty()
    {
        for rec in execute_hooks_with_timeout(
            &ext.hooks,
            HookTrigger::PreToolUse,
            "bash",
            &ctx.config.workspace_root,
            &ctx.config.workspace_trust,
            Duration::from_secs(30),
            Some(ctx.cancel_handle),
        ) {
            let _ = ctx.events.send(AgentEvent::HookExecuted(rec));
        }
        if ctx.cancel.load(Ordering::Relaxed) {
            let mut cancelled_rec =
                build_tool_record(tool_id, "bash", args_map, ToolStatus::Cancelled);
            cancelled_rec.error = Some("Cancelled by user.".to_owned());
            let _ = ctx.events.send(AgentEvent::ToolUpdate {
                message_id: msg_id.clone(),
                record: cancelled_rec,
            });
            return BashCallOutcome::Cancelled {
                already_committed: false,
                post_dispatch: false,
            };
        }
        if !policy_generation_is_current(ctx.config, ctx.pinned_generation) {
            let feedback = format!("{POLICY_CHANGED_TOOL_MESSAGE}\n\n{footer}");
            let mut denied = build_tool_record(tool_id, "bash", args_map, ToolStatus::Denied);
            denied.error = Some(POLICY_CHANGED_TOOL_MESSAGE.to_owned());
            let _ = ctx.events.send(AgentEvent::ToolUpdate {
                message_id: msg_id.clone(),
                record: denied,
            });
            return BashCallOutcome::PolicyRevoked(feedback);
        }
    }
    let _policy_ticket = if let Some(gate) = policy_gate_from_config(ctx.config) {
        if let Ok(ticket) = gate.authorize_and_enter(ctx.pinned_generation, ctx.cancel_handle) {
            Some(ticket)
        } else {
            let feedback = format!("{POLICY_CHANGED_TOOL_MESSAGE}\n\n{footer}");
            let mut denied = build_tool_record(tool_id, "bash", args_map, ToolStatus::Denied);
            denied.error = Some(POLICY_CHANGED_TOOL_MESSAGE.to_owned());
            let _ = ctx.events.send(AgentEvent::ToolUpdate {
                message_id: msg_id.clone(),
                record: denied,
            });
            return BashCallOutcome::PolicyRevoked(feedback);
        }
    } else {
        None
    };
    let effective_policy = resolve_policy(&state.policy_request);
    let attempt_claim = match prepare_and_dispatch_attempt(
        ctx.config.sqlite_store.as_ref(),
        ctx.run_id,
        "main",
        Some(state.logical_turn_id),
        &call.id,
        "bash",
    ) {
        Ok(claim) => Some(claim),
        Err(AttemptDispatchError::MissingStore) => None,
        Err(err) => {
            let err_text = format!(
                "Refused bash dispatch: {}",
                crate::secrets::scrub_text_with_registry(&err.to_string(), ctx.secret_values_owned)
            );
            let feedback = format!("{err_text}\n\n{footer}");
            let mut failed = build_tool_record(tool_id, "bash", args_map, ToolStatus::Error);
            failed.error = Some(err_text);
            failed.result = Some(feedback.clone());
            let _ = ctx.events.send(AgentEvent::ToolUpdate {
                message_id: msg_id.clone(),
                record: failed,
            });
            return BashCallOutcome::Continue {
                feedback: Some(feedback),
                artifact: None,
                outcome: ToolOutcomeKind::SkippedGuard,
                claim: None,
                attempt_state: None,
                stop: note_tool_failure(
                    &mut state.consecutive_tool_failures,
                    max_tool_failures,
                    "bash",
                ),
            };
        }
    };
    let exec_result =
        ctx.executor
            .execute_with_policy(&command, timeout_s, ctx.cancel, &effective_policy);
    let (tool_outcome, attempt_outcome) = match &exec_result {
        Ok(res) if res.cancelled || ctx.cancel.load(Ordering::Relaxed) || res.timed_out => (
            ToolOutcomeKind::OutcomeUnknown,
            AttemptState::OutcomeUnknown,
        ),
        Ok(res) if res.exit_code == Some(0) => {
            (ToolOutcomeKind::Confirmed, AttemptState::Confirmed)
        }
        Ok(res) if res.exit_code.is_some() => (ToolOutcomeKind::Failed, AttemptState::Failed),
        Ok(_) | Err(_) => (
            ToolOutcomeKind::OutcomeUnknown,
            AttemptState::OutcomeUnknown,
        ),
    };
    let mut result = match exec_result {
        Ok(result) => result,
        Err(err) => BashExecResult {
            output: format!(
                "Bash execution failed: {}",
                crate::secrets::scrub_text_with_registry(&err, ctx.secret_values_owned)
            ),
            exit_code: None,
            timed_out: false,
            cancelled: ctx.cancel.load(Ordering::Relaxed),
            truncated: false,
        },
    };
    result.output =
        crate::secrets::scrub_text_with_registry(&result.output, ctx.secret_values_owned);
    if hooks_active_for_trust(ctx.config)
        && let Some(ext) = ctx.config.extensions.as_ref()
        && !ext.hooks.is_empty()
        && !ctx.cancel.load(Ordering::Relaxed)
        && policy_generation_is_current(ctx.config, ctx.pinned_generation)
    {
        for rec in execute_hooks_with_timeout(
            &ext.hooks,
            HookTrigger::PostToolUse,
            "bash",
            &ctx.config.workspace_root,
            &ctx.config.workspace_trust,
            Duration::from_secs(30),
            Some(ctx.cancel_handle),
        ) {
            let _ = ctx.events.send(AgentEvent::HookExecuted(rec));
        }
    }
    let bash_duration_ms = u64::try_from(bash_started.elapsed().as_millis()).unwrap_or(u64::MAX);
    if result.cancelled || ctx.cancel.load(Ordering::Relaxed) {
        let cancel_content = format!("Cancelled by user.\n\n{footer}");
        let logical_turn_id = state.logical_turn_id;
        let commit_ok = if let Err(err) = state.committer.commit_tool_result(
            ctx.transcript_path,
            &mut state.transcript,
            &call.id,
            &cancel_content,
            super::super::super::persistence::ToolMessageMetadata {
                name: "bash",
                is_error: true,
                outcome: ToolOutcomeKind::OutcomeUnknown,
                attempt_id: attempt_claim.as_ref().map(|c| c.attempt_id.as_str()),
                run_id: Some(ctx.run_id),
                agent_scope: Some("main"),
                logical_turn_id: Some(logical_turn_id),
            },
        ) {
            tracing::warn!(
                error = %err,
                tool_call_id = %call.id,
                "failed to persist outcome_unknown on post-T2 bash cancellation"
            );
            false
        } else {
            true
        };
        if let Some(claim) = attempt_claim.as_ref() {
            let key = super::super::super::persistence::make_execution_key(
                ctx.run_id,
                "main",
                logical_turn_id,
                &call.id,
            );
            state.committer.finalize_or_record_t5(
                ctx.config.sqlite_store.as_ref(),
                &claim.attempt_id,
                &claim.claim_owner,
                AttemptState::OutcomeUnknown,
                key,
                ToolOutcomeKind::OutcomeUnknown,
                ctx.events,
                &ctx.config.session_id,
                &ctx.config.model,
            );
        }
        let mut cancelled_rec = build_tool_record(tool_id, "bash", args_map, ToolStatus::Cancelled);
        cancelled_rec.duration_ms = Some(bash_duration_ms);
        cancelled_rec.error = Some("Cancelled by user.".to_owned());
        let _ = ctx.events.send(AgentEvent::ToolUpdate {
            message_id: msg_id.clone(),
            record: cancelled_rec,
        });
        return BashCallOutcome::Cancelled {
            already_committed: commit_ok,
            post_dispatch: true,
        };
    }
    let tool_content = format_bash_tool_content(&result, timeout_s, footer);
    let mut completed = build_tool_record(
        tool_id,
        "bash",
        args_map,
        if result.exit_code == Some(0) {
            ToolStatus::Completed
        } else {
            ToolStatus::Error
        },
    );
    completed.duration_ms = Some(bash_duration_ms);
    completed.exit_code = result.exit_code;
    let preview = preview_with_footer(&tool_content, footer);
    completed.result = Some(preview.clone());
    if result.exit_code != Some(0) {
        completed.error = Some(preview);
    }
    let _ = ctx.events.send(AgentEvent::ToolUpdate {
        message_id: msg_id.clone(),
        record: completed,
    });
    let _ = ctx.events.send(AgentEvent::WorkspaceMutated);

    let candidate = load_transcript_strict(ctx.transcript_path);
    let verified = match verify_and_restore_post_bash_snapshot(
        ctx.transcript_path,
        &mut state.committer,
        &pre_bash_snapshot,
        &pre_bash_transcript,
        candidate,
        &call.id,
    ) {
        Ok(v) => v,
        Err(err) => return BashCallOutcome::Fatal(err),
    };
    let (feedback, artifact) = match verified {
        PostBashVerifyOutcome::Accepted {
            value,
            modified,
            system_messages_repaired,
        } => {
            if modified {
                state.transcript = value;
                state.last_prompt_tokens_if_unmodified = None;
                emit_harness_notice(
                    ctx.events,
                    &ctx.config.session_id,
                    &ctx.config.model,
                    "[harness] transcript.json was edited during bash; the model-authored transcript is active while the UI transcript stays separate.".to_owned(),
                    None,
                );
            }
            let mut model_content = tool_content;
            if system_messages_repaired {
                if !model_content.ends_with('\n') {
                    model_content.push('\n');
                }
                model_content.push_str(SYSTEM_MESSAGE_REVERT_NOTE);
                emit_harness_notice(
                    ctx.events,
                    &ctx.config.session_id,
                    &ctx.config.model,
                    String::new(),
                    Some(SYSTEM_MESSAGE_REVERT_NOTICE.to_owned()),
                );
            }
            let fallback =
                cap_tool_result_content(&model_content, ctx.config.freehand.max_tool_result_chars);
            let pending =
                if ctx.config.data_dir.is_some() && model_content.len() > EXCERPT_TOTAL_BYTES {
                    if is_valid_json_container(&result.output) {
                        let meta_tail = format_bash_tool_content(
                            &BashExecResult {
                                output: String::new(),
                                ..result.clone()
                            },
                            timeout_s,
                            footer,
                        );
                        let mut suffix = meta_tail.trim_start().to_owned();
                        if system_messages_repaired {
                            if !suffix.ends_with('\n') {
                                suffix.push('\n');
                            }
                            suffix.push_str(SYSTEM_MESSAGE_REVERT_NOTE);
                        }
                        Some(Box::new(PendingToolArtifact {
                            content: result.output.trim().to_owned(),
                            mime_type: "application/json",
                            suffix,
                            fallback_content: fallback.clone(),
                        }))
                    } else {
                        let mut body = format_bash_tool_content(&result, timeout_s, "");
                        if system_messages_repaired {
                            if !body.ends_with('\n') {
                                body.push('\n');
                            }
                            body.push_str(SYSTEM_MESSAGE_REVERT_NOTE);
                        }
                        Some(Box::new(PendingToolArtifact {
                            content: body.trim_end().to_owned(),
                            mime_type: "text/plain",
                            suffix: footer.to_owned(),
                            fallback_content: fallback.clone(),
                        }))
                    }
                } else {
                    None
                };
            (fallback, pending)
        }
        PostBashVerifyOutcome::TamperReverted { restored, reason } => {
            let redacted =
                crate::secrets::scrub_text_with_registry(&reason, ctx.secret_values_owned);
            state.transcript = restored;
            state.last_prompt_tokens_if_unmodified = None;
            let fb = format!(
                "Harness revert: transcript.json edit rejected: {redacted}. Pre-bash snapshot restored.\n\n{footer}"
            );
            emit_harness_notice(
                ctx.events,
                &ctx.config.session_id,
                &ctx.config.model,
                String::new(),
                Some(fb.clone()),
            );
            (fb, None)
        }
    };
    let stop = if result.exit_code == Some(0) && !result.timed_out {
        state.consecutive_tool_failures = 0;
        None
    } else {
        note_tool_failure(
            &mut state.consecutive_tool_failures,
            max_tool_failures,
            "bash",
        )
    };
    BashCallOutcome::Continue {
        feedback: Some(feedback),
        artifact,
        outcome: tool_outcome,
        claim: attempt_claim,
        attempt_state: Some(attempt_outcome),
        stop,
    }
}

enum ApprovalResult {
    Allowed,
    Denied {
        feedback: Option<String>,
        stop: Option<String>,
    },
    Cancelled,
    PolicyRevoked(String),
}

#[allow(clippy::too_many_arguments)]
fn approve_bash_call(
    ctx: &TurnRunContext<'_>,
    state: &mut TurnState,
    msg_id: &MessageId,
    call: &StreamedToolCall,
    tool_id: &ToolCallId,
    command: &str,
    args_map: &BTreeMap<String, Value>,
    policy: PolicyDecision,
    footer: &str,
    max_tool_failures: u32,
) -> ApprovalResult {
    match policy.outcome {
        DecisionOutcome::Allow => ApprovalResult::Allowed,
        DecisionOutcome::Deny => {
            let feedback = format!("Denied by user policy (Plan mode is read-only).\n\n{footer}");
            let mut denied =
                build_tool_record(tool_id, "bash", args_map.clone(), ToolStatus::Denied);
            denied.error = Some("Denied by user policy (Plan mode is read-only).".to_owned());
            let _ = ctx.events.send(AgentEvent::ToolUpdate {
                message_id: msg_id.clone(),
                record: denied,
            });
            ApprovalResult::Denied {
                feedback: Some(feedback),
                stop: None,
            }
        }
        DecisionOutcome::Ask => {
            let risk = classify_tool_risk("bash", args_map);
            let pending = build_tool_record(
                tool_id,
                "bash",
                args_map.clone(),
                ToolStatus::PendingApproval,
            );
            let _ = ctx.events.send(AgentEvent::StateChange(
                AgentExecutionState::ToolPendingApproval,
            ));
            let _ = ctx.events.send(AgentEvent::ToolUpdate {
                message_id: msg_id.clone(),
                record: pending,
            });
            let effective = resolve_policy(&state.policy_request);
            let request_id = PermissionId::new(new_id("perm"));
            let args_value = Value::Object(
                args_map
                    .iter()
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect(),
            );
            let args_digest = compute_args_digest("bash", &args_value);
            let identity = ApprovalIdentity {
                request_id: request_id.clone(),
                session_id: ctx.config.session_id.clone(),
                run_id: ctx.run_id.to_owned(),
                tool_call_id: call.id.clone(),
                args_digest: args_digest.clone(),
                policy_generation: ctx.pinned_generation,
            };
            let mut slot = PendingApprovalSlot::new(identity, None);
            let _ = ctx.events.send(AgentEvent::PermissionNeeded {
                request: PermissionRequest {
                    id: request_id,
                    session_id: ctx.config.session_id.clone(),
                    tool_name: "bash".to_owned(),
                    reason: risk.reason,
                    suggested_rule: risk.suggested_rule.clone(),
                    origin: Some(ContentOrigin::AgentTool {
                        run_id: ctx.run_id.to_owned(),
                        tool_call_id: call.id.clone(),
                    }),
                    cwd: permission_cwd(&ctx.config.workspace_root),
                    policy_generation: Some(ctx.pinned_generation),
                    effective_sandbox: Some(effective_sandbox_label(&effective)),
                    run_id: Some(ctx.run_id.to_owned()),
                    tool_call_id: Some(call.id.clone()),
                    args_digest: Some(args_digest),
                    subagent_chain: Vec::new(),
                },
            });
            let response = loop {
                if ctx.cancel.load(Ordering::Relaxed)
                    || !policy_generation_is_current(ctx.config, ctx.pinned_generation)
                {
                    break PermissionResponse::new(PermissionDecision::Deny, None);
                }
                match ctx.decisions.recv_timeout(Duration::from_millis(25)) {
                    Ok(resp) => break resp,
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                        break PermissionResponse::new(PermissionDecision::Deny, None);
                    }
                }
            };
            let live_gen = live_policy_generation(ctx.config);
            let cancelled = ctx.cancel.load(Ordering::Relaxed);
            match slot.take_and_verify(&response, live_gen, cancelled) {
                ApprovalMatch::Cancelled => {
                    let mut cancelled_rec =
                        build_tool_record(tool_id, "bash", args_map.clone(), ToolStatus::Cancelled);
                    cancelled_rec.error = Some("Cancelled by user.".to_owned());
                    let _ = ctx.events.send(AgentEvent::ToolUpdate {
                        message_id: msg_id.clone(),
                        record: cancelled_rec,
                    });
                    ApprovalResult::Cancelled
                }
                ApprovalMatch::Revoked => {
                    let feedback = format!("{POLICY_CHANGED_TOOL_MESSAGE}\n\n{footer}");
                    let mut denied =
                        build_tool_record(tool_id, "bash", args_map.clone(), ToolStatus::Denied);
                    denied.error = Some(POLICY_CHANGED_TOOL_MESSAGE.to_owned());
                    let _ = ctx.events.send(AgentEvent::ToolUpdate {
                        message_id: msg_id.clone(),
                        record: denied,
                    });
                    ApprovalResult::PolicyRevoked(feedback)
                }
                ApprovalMatch::Expired | ApprovalMatch::RejectedStale { .. } => {
                    let msg = format!("{STALE_APPROVAL_MESSAGE} Command denied.");
                    let feedback = format!("{msg}\n\n{footer}");
                    let mut denied =
                        build_tool_record(tool_id, "bash", args_map.clone(), ToolStatus::Denied);
                    denied.error = Some(msg);
                    let _ = ctx.events.send(AgentEvent::ToolUpdate {
                        message_id: msg_id.clone(),
                        record: denied,
                    });
                    let stop = note_tool_failure(
                        &mut state.consecutive_tool_failures,
                        max_tool_failures,
                        "bash",
                    );
                    ApprovalResult::Denied {
                        feedback: Some(feedback),
                        stop,
                    }
                }
                ApprovalMatch::Matched(PermissionDecision::AllowOnce) => ApprovalResult::Allowed,
                ApprovalMatch::Matched(PermissionDecision::AllowSession) => {
                    let grant_rule = format!("bash:{command}");
                    state.session_allowed.insert(grant_rule.clone());
                    note_run_session_grant(
                        &mut state.policy_request,
                        &grant_rule,
                        ctx.run_id,
                        now_ms(),
                    );
                    ApprovalResult::Allowed
                }
                ApprovalMatch::Matched(PermissionDecision::AllowAlways) => {
                    if response.confirmed {
                        let grant_rule = format!("bash:{command}");
                        state.session_allowed.insert(grant_rule.clone());
                        note_run_session_grant(
                            &mut state.policy_request,
                            &grant_rule,
                            ctx.run_id,
                            now_ms(),
                        );
                        if !risk.suggested_rule.is_empty()
                            && !state.new_permanent_rules.contains(&risk.suggested_rule)
                        {
                            state.new_permanent_rules.push(risk.suggested_rule);
                        }
                    }
                    ApprovalResult::Allowed
                }
                ApprovalMatch::Matched(PermissionDecision::Deny | _) => {
                    let feedback = format!("Command denied by user.\n\n{footer}");
                    let mut denied =
                        build_tool_record(tool_id, "bash", args_map.clone(), ToolStatus::Denied);
                    denied.error = Some("Command denied by user.".to_owned());
                    let _ = ctx.events.send(AgentEvent::ToolUpdate {
                        message_id: msg_id.clone(),
                        record: denied,
                    });
                    let stop = note_tool_failure(
                        &mut state.consecutive_tool_failures,
                        max_tool_failures,
                        "bash",
                    );
                    ApprovalResult::Denied {
                        feedback: Some(feedback),
                        stop,
                    }
                }
            }
        }
    }
}
