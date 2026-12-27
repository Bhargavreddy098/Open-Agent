use super::super::{
    AgentEvent, AgentExecutionState, MessageId, Ordering, ProviderRetryDecision, TurnRunContext,
    TurnState, Value, append_tool_message, apply_auth, atomic_write_json, classify_provider_retry,
    emit_harness_notice, is_context_overflow_error, is_reasoning_content_error,
    is_stream_options_error, json, redact_secrets, retry_delay, revert_from_backup,
    sleep_with_cancel, strip_reasoning_content_from_transcript, try_emergency_compact,
};

pub(in crate::session::freehand::turn) enum HttpStreamOutcome {
    Response(reqwest::blocking::Response, u32),
    RetryTurn,
    Cancelled,
    Failed(String),
}

pub(in crate::session::freehand::turn) fn open_openai_stream(
    ctx: &TurnRunContext<'_>,
    state: &mut TurnState,
    request_messages: &Value,
    msg_id: &MessageId,
) -> HttpStreamOutcome {
    let outbound_messages = if state.reasoning_content_stripped {
        let mut cloned = request_messages.clone();
        let _ = strip_reasoning_content_from_transcript(&mut cloned);
        cloned
    } else {
        request_messages.clone()
    };
    let mut body = json!({
        "model": ctx.config.model,
        "messages": outbound_messages,
        "stream": true,
        "tools": ctx.tools.clone(),
        "tool_choice": "auto",
    });
    let allow_stream_usage = ctx
        .config
        .gateway
        .as_ref()
        .is_none_or(|g| g.capabilities.stream_usage);
    if !state.stream_options_disabled
        && allow_stream_usage
        && let Some(obj) = body.as_object_mut()
    {
        obj.insert(
            "stream_options".to_owned(),
            json!({ "include_usage": true }),
        );
    }
    if let Some(gw) = &ctx.config.gateway
        && let Some(obj) = body.as_object_mut()
    {
        if gw.capabilities.parallel_tool_calls {
            obj.insert(
                "parallel_tool_calls".to_owned(),
                Value::Bool(gw.enable_parallel_tool_calls),
            );
        }
        let gen_params = gw.generation.validated();
        if gw.capabilities.supports_temperature
            && let Some(temp) = gen_params.temperature
        {
            obj.insert("temperature".to_owned(), json!(temp));
        }
        if gw.capabilities.supports_top_p
            && let Some(top_p) = gen_params.top_p
        {
            obj.insert("top_p".to_owned(), json!(top_p));
        }
        if let Some(max_out) = gen_params.max_output_tokens {
            let key = if gw.capabilities.uses_max_completion_tokens {
                "max_completion_tokens"
            } else {
                "max_tokens"
            };
            obj.insert(key.to_owned(), json!(max_out));
        }
        if gw.capabilities.supports_stop && !gen_params.stop_sequences.is_empty() {
            obj.insert("stop".to_owned(), json!(gen_params.stop_sequences));
        }
    }
    if let Some(effort) = ctx.config.freehand.reasoning_effort
        && ctx
            .config
            .gateway
            .as_ref()
            .is_none_or(|g| g.capabilities.reasoning)
        && let Some(obj) = body.as_object_mut()
    {
        obj.insert("reasoning_effort".to_owned(), json!(effort));
    }

    let mut resp_opt = None;
    let mut accepted_attempt = 0u32;
    let mut last_err = String::new();
    let mut schema_reject: Option<(u16, String, String)> = None;
    let mut fatal = false;
    for attempt in 0..=ctx.max_retries {
        if ctx.cancel.load(Ordering::Relaxed) {
            break;
        }
        if attempt > 0 {
            let _ = ctx
                .events
                .send(AgentEvent::StateChange(AgentExecutionState::Recovering));
            if sleep_with_cancel(retry_delay(attempt), ctx.cancel) {
                break;
            }
        }
        let request_span =
            tracing::info_span!("provider_request", model = %ctx.config.model, attempt);
        let _request_guard = request_span.enter();
        let req = apply_auth(
            ctx.client.post(ctx.endpoint).json(&body),
            ctx.config.api_key.as_deref(),
            ctx.config.auth_mode,
            &ctx.config.base_url,
        );
        match req.send() {
            Ok(resp) if resp.status().is_success() => {
                tracing::debug!(status = resp.status().as_u16(), "provider stream accepted");
                accepted_attempt = attempt;
                resp_opt = Some(resp);
                break;
            }
            Ok(resp) => {
                let status = resp.status().as_u16();
                tracing::warn!(status, "provider stream rejected");
                let raw = resp.text().unwrap_or_default();
                let raw_err = format!(
                    "Provider error HTTP {status}: {}",
                    raw.chars().take(400).collect::<String>()
                );
                let err = match ctx.config.api_key.as_deref().filter(|k| !k.is_empty()) {
                    Some(k) => crate::secrets::redact_with_values(&raw_err, &[k]),
                    None => redact_secrets(&raw_err),
                };
                if status == 400 || status == 422 {
                    schema_reject = Some((status, err, raw));
                    break;
                }
                last_err = err;
                if classify_provider_retry(Some(status), false, false, false)
                    != ProviderRetryDecision::Retry
                {
                    fatal = true;
                    break;
                }
            }
            Err(err) => {
                tracing::warn!("provider stream request failed: {err}");
                let raw_err = format!("Request failed: {err}");
                last_err = match ctx.config.api_key.as_deref().filter(|k| !k.is_empty()) {
                    Some(k) => crate::secrets::redact_with_values(&raw_err, &[k]),
                    None => redact_secrets(&raw_err),
                };
                if classify_provider_retry(None, err.is_connect(), false, false)
                    != ProviderRetryDecision::Retry
                {
                    fatal = true;
                    break;
                }
            }
        }
    }
    if ctx.cancel.load(Ordering::Relaxed) {
        return HttpStreamOutcome::Cancelled;
    }
    if let Some(resp) = resp_opt {
        return HttpStreamOutcome::Response(resp, accepted_attempt);
    }
    if let Some((status, api_error, raw_body)) = schema_reject {
        return handle_schema_reject(ctx, state, msg_id, status, api_error, &raw_body);
    }
    let err = if fatal || last_err.is_empty() {
        if last_err.is_empty() {
            "Request failed without provider response.".to_owned()
        } else {
            last_err
        }
    } else {
        last_err
    };
    HttpStreamOutcome::Failed(err)
}

fn handle_schema_reject(
    ctx: &TurnRunContext<'_>,
    state: &mut TurnState,
    msg_id: &MessageId,
    status: u16,
    api_error: String,
    raw_body: &str,
) -> HttpStreamOutcome {
    if !state.stream_options_disabled && is_stream_options_error(status, raw_body) {
        state.stream_options_disabled = true;
        let _ = ctx.events.send(AgentEvent::MessageEnd {
            message_id: msg_id.clone(),
            error: None,
        });
        return HttpStreamOutcome::RetryTurn;
    }
    if !state.reasoning_content_stripped && is_reasoning_content_error(status, raw_body) {
        // Q4: Strip reasoning_content on the outbound request clone only; never
        // destructively mutate persisted transcript.json on disk.
        state.reasoning_content_stripped = true;
        let _ = ctx.events.send(AgentEvent::MessageEnd {
            message_id: msg_id.clone(),
            error: None,
        });
        return HttpStreamOutcome::RetryTurn;
    }
    if !state.overflow_compact_retried && is_context_overflow_error(status, raw_body) {
        state.overflow_compact_retried = true;
        return match try_emergency_compact(
            ctx.transcript_path,
            ctx.session_dir,
            &mut state.transcript,
            ctx.events,
            ctx.config,
            "provider context overflow",
        ) {
            Ok(_) => {
                state.last_prompt_tokens_if_unmodified = None;
                state.transcript_revision = state.transcript_revision.saturating_add(1);
                let _ = ctx.events.send(AgentEvent::MessageEnd {
                    message_id: msg_id.clone(),
                    error: None,
                });
                HttpStreamOutcome::RetryTurn
            }
            Err(comp_err) => HttpStreamOutcome::Failed(format!(
                "{api_error} (emergency compaction failed: {comp_err})"
            )),
        };
    }
    if !state.just_reverted && state.backup_available && !state.last_batch_tool_ids.is_empty() {
        return match revert_from_backup(ctx.transcript_path, ctx.backup_path, &mut state.transcript)
        {
            Ok(()) => {
                let footer = state.last_turn_footer.clone().unwrap_or_default();
                let feedback = format!(
                    "Harness revert: provider rejected transcript.json (HTTP {status}): {api_error}. Previous valid snapshot restored.\n\n{footer}"
                );
                let mut append_res = Ok(());
                for (idx, call_id) in state.last_batch_tool_ids.iter().enumerate() {
                    let msg_text = if idx == 0 {
                        feedback.as_str()
                    } else {
                        "Harness revert: batch rolled back due to HTTP rejection."
                    };
                    if let Err(err) = append_tool_message(&mut state.transcript, call_id, msg_text)
                    {
                        append_res = Err(err);
                        break;
                    }
                }
                if let Err(err) = append_res
                    .and_then(|()| atomic_write_json(ctx.transcript_path, &state.transcript))
                {
                    return HttpStreamOutcome::Failed(err);
                }
                state.backup_available = false;
                state.just_reverted = true;
                state.last_prompt_tokens_if_unmodified = None;
                state.transcript_revision = state.transcript_revision.saturating_add(1);
                emit_harness_notice(
                    ctx.events,
                    &ctx.config.session_id,
                    &ctx.config.model,
                    String::new(),
                    Some(feedback),
                );
                let _ = ctx.events.send(AgentEvent::MessageEnd {
                    message_id: msg_id.clone(),
                    error: None,
                });
                HttpStreamOutcome::RetryTurn
            }
            Err(err) => HttpStreamOutcome::Failed(err),
        };
    }
    let err = if state.just_reverted {
        format!("Provider rejected transcript payload again: {api_error}")
    } else {
        api_error
    };
    HttpStreamOutcome::Failed(err)
}
