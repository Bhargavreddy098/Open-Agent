use super::super::{
    AgentEvent, AgentExecutionState, AttemptState, BTreeMap, BashExecResult, ContentOrigin,
    DecisionOutcome, Duration, HookTrigger, Instant, MessageId, Ordering,
    POLICY_CHANGED_TOOL_MESSAGE, PermissionDecision, PermissionId, PermissionMode,
    PermissionRequest, PermissionResponse, PolicyDecision, PolicySource, STALE_APPROVAL_MESSAGE,
    SYSTEM_MESSAGE_REVERT_NOTE, SYSTEM_MESSAGE_REVERT_NOTICE, StreamedToolCall, ToolCallId,
    ToolStatus, TurnRunContext, TurnState, Value, build_tool_record, cap_tool_result_content,
    classify_tool_risk, effective_sandbox_label, emit_harness_notice, ensure_run_lease,
    execute_hooks_with_timeout, finalize_attempt, format_bash_tool_content, hooks_active_for_trust,
    is_likely_mutating_bash_command, json, load_transcript_strict, new_id, note_run_session_grant,
    note_tool_failure, now_ms, parse_bash_arguments, permission_cwd, policy_generation_is_current,
    prepare_and_dispatch_attempt, preview_with_footer, redact_secrets,
    repair_untrusted_system_messages, resolve_bash_permission, resolve_policy, revert_from_backup,
    session_grant_covers, validate_transcript,
};

pub(super) enum BashCallOutcome {
    Continue {
        feedback: Option<String>,
        stop: Option<String>,
    },
    Cancelled,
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
            return BashCallOutcome::Continue { feedback, stop };
        }
        ApprovalResult::Cancelled => return BashCallOutcome::Cancelled,
        ApprovalResult::PolicyRevoked(feedback) => return BashCallOutcome::PolicyRevoked(feedback),
    };
    if !allowed {
        return BashCallOutcome::Continue {
            feedback: None,
            stop: None,
        };
    }
    if !matches!(ctx.config.permission_mode, PermissionMode::Plan)
        && is_likely_mutating_bash_command(&command)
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
            Duration::from_secs(30),
        ) {
            let _ = ctx.events.send(AgentEvent::HookExecuted(rec));
        }
    }
    let effective_policy = resolve_policy(&state.policy_request);
    let attempt_id = prepare_and_dispatch_attempt(
        ctx.config.sqlite_store.as_ref(),
        ctx.run_id,
        &call.id,
        "bash",
    );
    let exec_result =
        ctx.executor
            .execute_with_policy(&command, timeout_s, ctx.cancel, &effective_policy);
    let attempt_outcome = match &exec_result {
        Ok(res) if res.cancelled || ctx.cancel.load(Ordering::Relaxed) || res.timed_out => {
            AttemptState::OutcomeUnknown
        }
        Ok(res) if res.exit_code == Some(0) => AttemptState::Confirmed,
        Ok(res) if res.exit_code.is_some() => AttemptState::Failed,
        Ok(_) | Err(_) => AttemptState::OutcomeUnknown,
    };
    finalize_attempt(
        ctx.config.sqlite_store.as_ref(),
        attempt_id.as_deref(),
        attempt_outcome,
    );
    let result = match exec_result {
        Ok(result) => result,
        Err(err) => BashExecResult {
            output: format!("Bash execution failed: {}", redact_secrets(&err)),
            exit_code: None,
            timed_out: false,
            cancelled: ctx.cancel.load(Ordering::Relaxed),
            truncated: false,
        },
    };
    if hooks_active_for_trust(ctx.config)
        && let Some(ext) = ctx.config.extensions.as_ref()
        && !ext.hooks.is_empty()
        && !ctx.cancel.load(Ordering::Relaxed)
    {
        for rec in execute_hooks_with_timeout(
            &ext.hooks,
            HookTrigger::PostToolUse,
            "bash",
            &ctx.config.workspace_root,
            Duration::from_secs(30),
        ) {
            let _ = ctx.events.send(AgentEvent::HookExecuted(rec));
        }
    }
    let bash_duration_ms = u64::try_from(bash_started.elapsed().as_millis()).unwrap_or(u64::MAX);
    if result.cancelled || ctx.cancel.load(Ordering::Relaxed) {
        let mut cancelled_rec = build_tool_record(tool_id, "bash", args_map, ToolStatus::Cancelled);
        cancelled_rec.duration_ms = Some(bash_duration_ms);
        cancelled_rec.error = Some("Cancelled by user.".to_owned());
        let _ = ctx.events.send(AgentEvent::ToolUpdate {
            message_id: msg_id.clone(),
            record: cancelled_rec,
        });
        return BashCallOutcome::Cancelled;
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

    let mut system_messages_repaired = false;
    let post = load_transcript_strict(ctx.transcript_path).and_then(|mut value| {
        validate_transcript(&value, Some(&call.id))?;
        system_messages_repaired =
            repair_untrusted_system_messages(&pre_bash_transcript, &mut value);
        Ok(value)
    });
    let feedback = match post {
        Ok(value) => {
            if value != pre_bash_transcript {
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
            cap_tool_result_content(&model_content, ctx.config.freehand.max_tool_result_chars)
        }
        Err(validation_err) => {
            let redacted = redact_secrets(&validation_err);
            if let Err(err) =
                revert_from_backup(ctx.transcript_path, ctx.backup_path, &mut state.transcript)
            {
                return BashCallOutcome::Fatal(err);
            }
            state.backup_available = false;
            state.last_prompt_tokens_if_unmodified = None;
            let fb = format!(
                "Harness revert: transcript.json edit rejected: {redacted}. Previous valid snapshot restored.\n\n{footer}"
            );
            emit_harness_notice(
                ctx.events,
                &ctx.config.session_id,
                &ctx.config.model,
                String::new(),
                Some(fb.clone()),
            );
            fb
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
            let _ = ctx.events.send(AgentEvent::PermissionNeeded {
                request: PermissionRequest {
                    id: PermissionId::new(new_id("perm")),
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
                    subagent_chain: Vec::new(),
                },
            });
            let response = ctx
                .decisions
                .recv()
                .unwrap_or_else(|_| PermissionResponse::new(PermissionDecision::Deny, None));
            if ctx.cancel.load(Ordering::Relaxed) {
                let mut cancelled_rec =
                    build_tool_record(tool_id, "bash", args_map.clone(), ToolStatus::Cancelled);
                cancelled_rec.error = Some("Cancelled by user.".to_owned());
                let _ = ctx.events.send(AgentEvent::ToolUpdate {
                    message_id: msg_id.clone(),
                    record: cancelled_rec,
                });
                return ApprovalResult::Cancelled;
            }
            if !policy_generation_is_current(ctx.config, ctx.pinned_generation) {
                let feedback = format!("{POLICY_CHANGED_TOOL_MESSAGE}\n\n{footer}");
                let mut denied =
                    build_tool_record(tool_id, "bash", args_map.clone(), ToolStatus::Denied);
                denied.error = Some(POLICY_CHANGED_TOOL_MESSAGE.to_owned());
                let _ = ctx.events.send(AgentEvent::ToolUpdate {
                    message_id: msg_id.clone(),
                    record: denied,
                });
                return ApprovalResult::PolicyRevoked(feedback);
            }
            if response
                .policy_generation
                .is_some_and(|generation| generation != ctx.pinned_generation)
            {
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
                return ApprovalResult::Denied {
                    feedback: Some(feedback),
                    stop,
                };
            }
            match response.decision {
                PermissionDecision::AllowOnce => ApprovalResult::Allowed,
                PermissionDecision::AllowSession => {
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
                PermissionDecision::AllowAlways => {
                    let grant_rule = format!("bash:{command}");
                    state.session_allowed.insert(grant_rule.clone());
                    note_run_session_grant(
                        &mut state.policy_request,
                        &grant_rule,
                        ctx.run_id,
                        now_ms(),
                    );
                    if response.confirmed
                        && !risk.suggested_rule.is_empty()
                        && !state.new_permanent_rules.contains(&risk.suggested_rule)
                    {
                        state.new_permanent_rules.push(risk.suggested_rule);
                    }
                    ApprovalResult::Allowed
                }
                PermissionDecision::Deny | _ => {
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
