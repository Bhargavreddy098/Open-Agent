use super::super::{
    BTreeMap, BilledRequestUsage, Duration, Instant, Ordering, Path, PathBuf,
    ProviderRetryDecision, RunUsage, SUBAGENT_MAX_CONSECUTIVE_FAILURES,
    SUBAGENT_MAX_REPEATED_CALLS, SUBAGENT_MAX_RETRIES, SUBAGENT_MAX_TOKENS, SUBAGENT_MAX_TURNS,
    SUBAGENT_TIMEOUT_SECS, SubagentExecCtx, SubagentId, SubagentMode, SubagentRecord,
    SubagentRunResult, SubagentStatus, UsageSource, Value, apply_auth, atomic_write_json,
    build_client, check_host_budget, classify_provider_retry, compute_cost_usd, estimate_tokens,
    finish_subagent, json, new_id, normalize_api_base, now_ms, parse_subagent_message,
    record_subagent_billed_usage, redact_secrets, retry_delay, run_subagent_bash,
    sleep_with_cancel, subagent_tool_call_signature, update_active_subagent,
};

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub(crate) fn run_bounded_subagent(
    ctx: &SubagentExecCtx<'_>,
    sub_id: &SubagentId,
    role: &str,
    task: &str,
    mode: SubagentMode,
    workspace_root: &Path,
    worktree_path: Option<PathBuf>,
    worktree_branch: Option<String>,
) -> SubagentRunResult {
    let start = Instant::now();
    let child_session_dir = ctx.session_dir.join("subagents").join(sub_id.as_str());
    let mut child_usage = RunUsage {
        run_id: sub_id.as_str().to_owned(),
        ..Default::default()
    };
    let rec = SubagentRecord {
        id: sub_id.clone(),
        session_id: ctx.parent.session_id.clone(),
        role: role.to_owned(),
        task: task.to_owned(),
        status: SubagentStatus::Starting,
        activity: "Starting subagent...".to_owned(),
        output: None,
        error: None,
        started_at: now_ms(),
        duration_ms: None,
        tokens_used: 0,
        tool_calls_count: 0,
    };
    update_active_subagent(ctx.events, ctx.active_subagents, &rec);
    let mut rec = rec;

    if let Err(err) = std::fs::create_dir_all(&child_session_dir) {
        return finish_subagent(
            ctx.events,
            ctx.active_subagents,
            rec,
            SubagentStatus::Failed,
            "Session setup failed",
            None,
            Some(format!("Failed to create subagent session dir: {err}")),
            child_usage,
            start,
            worktree_path,
            worktree_branch,
        );
    }

    let client = match build_client(45) {
        Ok(c) => c,
        Err(e) => {
            return finish_subagent(
                ctx.events,
                ctx.active_subagents,
                rec,
                SubagentStatus::Failed,
                "Launch failed",
                None,
                Some(e),
                child_usage,
                start,
                worktree_path,
                worktree_branch,
            );
        }
    };

    let endpoint = format!(
        "{}/chat/completions",
        normalize_api_base(&ctx.parent.base_url)
    );
    let tools =
        super::request::subagent_tool_definitions_for_mode(matches!(mode, SubagentMode::Write));
    let mode_label = match mode {
        SubagentMode::Write => "write (scoped to assigned workspace/worktree)",
        _ => "read-only (mutating bash commands are blocked)",
    };
    let mut msgs = vec![
        json!({
            "role": "system",
            "content": format!(
                "You are a focused bounded subagent with role `{role}` ({mode_label}) working inside `{}`. \
                 Use `bash` only when allowed by policy. Never spawn another subagent. \
                 Return a concise, grounded summary of findings.",
                workspace_root.display()
            )
        }),
        json!({ "role": "user", "content": task.to_owned() }),
    ];
    let child_transcript_path = child_session_dir.join("transcript.json");
    let _ = atomic_write_json(&child_transcript_path, &Value::Array(msgs.clone()));

    rec.status = SubagentStatus::Running;
    "Running...".clone_into(&mut rec.activity);
    update_active_subagent(ctx.events, ctx.active_subagents, &rec);

    let token_ceiling = if ctx.parent.freehand.max_session_tokens > 0 {
        ctx.parent
            .freehand
            .max_session_tokens
            .min(SUBAGENT_MAX_TOKENS)
    } else {
        SUBAGENT_MAX_TOKENS
    };
    let mut consecutive_failures = 0u32;
    let mut last_signature: Option<String> = None;
    let mut repeated_calls = 0u32;

    let record_ledger = |usage: &RunUsage| {
        if let Ok(mut ledger) = ctx.shared_budget.lock() {
            ledger.apply_run(usage);
        }
    };

    macro_rules! finish {
        ($status:expr, $activity:expr, $output:expr, $error:expr) => {{
            child_usage.elapsed_secs = start.elapsed().as_secs();
            record_ledger(&child_usage);
            finish_subagent(
                ctx.events,
                ctx.active_subagents,
                rec,
                $status,
                $activity,
                $output,
                $error,
                child_usage,
                start,
                worktree_path,
                worktree_branch,
            )
        }};
    }

    for sub_turn in 0..SUBAGENT_MAX_TURNS {
        if ctx.cancel.load(Ordering::Relaxed) {
            return finish!(
                SubagentStatus::Cancelled,
                "Cancelled",
                None,
                Some("Subagent cancelled.".to_owned())
            );
        }
        if start.elapsed() >= Duration::from_secs(SUBAGENT_TIMEOUT_SECS) {
            let reason =
                format!("Subagent stopped: time limit of {SUBAGENT_TIMEOUT_SECS}s exceeded.");
            return finish!(SubagentStatus::Failed, "Timed out", None, Some(reason));
        }
        if child_usage.total_tokens() >= token_ceiling {
            let reason = format!(
                "Subagent stopped: token budget of {token_ceiling} tokens reached ({} used).",
                child_usage.total_tokens()
            );
            return finish!(SubagentStatus::Failed, "Token budget", None, Some(reason));
        }
        if let Ok(ledger) = ctx.shared_budget.lock() {
            let projected = ledger.combined_with(&child_usage);
            if let Some(reason) = check_host_budget(&ctx.parent.freehand, &projected) {
                drop(ledger);
                return finish!(SubagentStatus::Failed, "Session budget", None, Some(reason));
            }
        }

        let body = json!({
            "model": ctx.parent.model,
            "messages": msgs.clone(),
            "stream": false,
            "tools": tools,
            "tool_choice": "auto",
        });

        let scrub = |raw: &str| -> String {
            match ctx.parent.api_key.as_deref().filter(|k| !k.is_empty()) {
                Some(k) => crate::secrets::redact_with_values(raw, &[k]),
                None => redact_secrets(raw),
            }
        };
        let mut resp_opt = None;
        let mut last_err = String::new();
        for attempt in 0..SUBAGENT_MAX_RETRIES {
            if ctx.cancel.load(Ordering::Relaxed) {
                break;
            }
            if attempt > 0 {
                rec.activity = format!("Retrying ({}/{SUBAGENT_MAX_RETRIES})...", attempt + 1);
                update_active_subagent(ctx.events, ctx.active_subagents, &rec);
                if sleep_with_cancel(retry_delay(attempt), ctx.cancel) {
                    break;
                }
            }
            let req = apply_auth(
                client.post(&endpoint).json(&body),
                ctx.parent.api_key.as_deref(),
                ctx.parent.auth_mode,
                &ctx.parent.base_url,
            );
            match req.send() {
                Ok(resp) if resp.status().is_success() => {
                    resp_opt = Some(resp);
                    break;
                }
                Ok(resp) => {
                    let status = resp.status().as_u16();
                    last_err = scrub(&format!("Subagent HTTP {status}"));
                    if classify_provider_retry(Some(status), false, false, false)
                        != ProviderRetryDecision::Retry
                    {
                        break;
                    }
                }
                Err(e) => {
                    last_err = scrub(&format!("Subagent error: {e}"));
                    if classify_provider_retry(None, e.is_connect(), false, false)
                        != ProviderRetryDecision::Retry
                    {
                        break;
                    }
                }
            }
        }
        if ctx.cancel.load(Ordering::Relaxed) {
            return finish!(
                SubagentStatus::Cancelled,
                "Cancelled",
                None,
                Some("Subagent cancelled.".to_owned())
            );
        }
        let Some(resp) = resp_opt else {
            let err = if last_err.is_empty() {
                "Subagent request failed.".to_owned()
            } else {
                last_err
            };
            return finish!(SubagentStatus::Failed, "Request failed", None, Some(err));
        };

        let raw_body = match resp.text() {
            Ok(text) => text,
            Err(e) => {
                return finish!(
                    SubagentStatus::Failed,
                    "Read error",
                    None,
                    Some(scrub(&format!("Subagent response read failed: {e}")))
                );
            }
        };
        let payload: Value = match serde_json::from_str(&raw_body) {
            Ok(v) => v,
            Err(e) => {
                return finish!(
                    SubagentStatus::Failed,
                    "Invalid JSON",
                    None,
                    Some(scrub(&format!(
                        "Subagent received invalid JSON response: {e}"
                    )))
                );
            }
        };

        if let Some(err_val) = payload.get("error").filter(|v| !v.is_null()) {
            let msg = err_val
                .get("message")
                .and_then(Value::as_str)
                .map_or_else(|| err_val.to_string(), str::to_owned);
            return finish!(
                SubagentStatus::Failed,
                "Provider error",
                None,
                Some(scrub(&format!("Subagent provider error: {msg}")))
            );
        }
        let (content, refusal, tool_calls, finish_reason) = parse_subagent_message(&payload);
        if let Some(usage) = payload.get("usage").and_then(Value::as_object) {
            let prompt_tokens = usage.get("prompt_tokens").and_then(Value::as_u64);
            let completion_tokens = usage.get("completion_tokens").and_then(Value::as_u64);
            let cached_tokens = usage
                .get("prompt_tokens_details")
                .and_then(|d| d.get("cached_tokens"))
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let total_field = usage.get("total_tokens").and_then(Value::as_u64);
            let (in_tok, out_tok) = match (prompt_tokens, completion_tokens, total_field) {
                (Some(p), Some(c), _) => (p, c),
                (Some(p), None, Some(t)) => (p, t.saturating_sub(p)),
                (None, Some(c), Some(t)) => (t.saturating_sub(c), c),
                (None, None, Some(t)) => (t, 0),
                _ => {
                    let est_in = estimate_tokens(&serde_json::to_string(&msgs).unwrap_or_default());
                    let est_out = estimate_tokens(&content);
                    child_usage.estimated = true;
                    (est_in, est_out)
                }
            };
            child_usage.input_tokens = child_usage.input_tokens.saturating_add(in_tok);
            child_usage.cached_tokens = child_usage.cached_tokens.saturating_add(cached_tokens);
            child_usage.output_tokens = child_usage.output_tokens.saturating_add(out_tok);
            let sub_turn_cost =
                compute_cost_usd(&ctx.parent.freehand, in_tok, cached_tokens, out_tok);
            child_usage.cost_usd += sub_turn_cost;
            if in_tok > 0 {
                child_usage.last_context_tokens = in_tok;
            }
            let sub_run_id = ctx
                .parent
                .run_id
                .as_deref()
                .unwrap_or(ctx.parent.session_id.as_str());
            record_subagent_billed_usage(
                ctx.parent,
                rec.id.as_str(),
                &BilledRequestUsage {
                    run_id: sub_run_id,
                    turn_index: u64::try_from(sub_turn).unwrap_or(0).saturating_add(1),
                    attempt: 0,
                    prompt_tokens: in_tok,
                    completion_tokens: out_tok,
                    cost_usd: sub_turn_cost,
                    source: UsageSource::Provider,
                    raw_usage_json: serde_json::to_string(usage)
                        .unwrap_or_else(|_| "{}".to_owned()),
                },
            );
        } else {
            let est_in = estimate_tokens(&serde_json::to_string(&msgs).unwrap_or_default());
            let est_out = estimate_tokens(&content).saturating_add(estimate_tokens(
                &serde_json::to_string(&tool_calls).unwrap_or_default(),
            ));
            child_usage.input_tokens = child_usage.input_tokens.saturating_add(est_in);
            child_usage.output_tokens = child_usage.output_tokens.saturating_add(est_out);
            child_usage.cost_usd += compute_cost_usd(&ctx.parent.freehand, est_in, 0, est_out);
            child_usage.last_context_tokens = est_in;
            child_usage.estimated = true;
        }
        child_usage.turns = child_usage.turns.saturating_add(1);
        rec.tokens_used = child_usage.total_tokens();

        if let Some(refusal_text) = refusal {
            return finish!(
                SubagentStatus::Failed,
                "Refused",
                None,
                Some(scrub(&format!("Subagent refused: {refusal_text}")))
            );
        }
        if tool_calls.is_empty() {
            if !matches!(finish_reason, Some(crate::gateway::FinishReason::Stop)) {
                return finish!(
                    SubagentStatus::Failed,
                    "Incomplete response",
                    None,
                    Some(format!(
                        "Subagent stopped with non-complete finish_reason {finish_reason:?}."
                    ))
                );
            }
            let summary: String = content.chars().take(1_200).collect();
            let output = if summary.is_empty() {
                "(no subagent response)".to_owned()
            } else {
                summary
            };
            msgs.push(json!({ "role": "assistant", "content": content }));
            let _ = atomic_write_json(&child_transcript_path, &Value::Array(msgs));
            return finish!(SubagentStatus::Completed, "Completed", Some(output), None);
        }
        if !matches!(
            finish_reason,
            Some(crate::gateway::FinishReason::Stop | crate::gateway::FinishReason::ToolCalls)
        ) {
            return finish!(
                SubagentStatus::Failed,
                "Blocked tool call",
                None,
                Some(format!(
                    "Subagent blocked tool execution due to finish_reason {finish_reason:?}."
                ))
            );
        }
        // Atomic batch pre-validation (two-pass):
        // Pass 1 assigns stable synthetic IDs onto materialized tool_calls and rejects
        // duplicate IDs across the entire batch before inspecting arguments.
        let mut seen_sub_ids: std::collections::BTreeSet<String> =
            std::collections::BTreeSet::new();
        let mut normalized_tool_calls: Vec<Value> = Vec::with_capacity(tool_calls.len());
        let mut materialized_ids: Vec<String> = Vec::with_capacity(tool_calls.len());
        for mut tc in tool_calls {
            let call_id = tc
                .get("id")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map_or_else(|| new_id("tc"), str::to_owned);
            if !seen_sub_ids.insert(call_id.clone()) {
                return finish!(
                    SubagentStatus::Failed,
                    "Duplicate tool call id",
                    None,
                    Some(format!(
                        "Subagent received duplicate tool call id `{call_id}`."
                    ))
                );
            }
            if let Some(obj) = tc.as_object_mut() {
                obj.insert("id".to_owned(), Value::String(call_id.clone()));
            }
            materialized_ids.push(call_id);
            normalized_tool_calls.push(tc);
        }
        // Pass 2 validates string & JSON object arguments without replaying raw non-string payloads.
        let mut validated_calls: Vec<(String, String, BTreeMap<String, Value>, String)> =
            Vec::with_capacity(normalized_tool_calls.len());
        let mut batch_invalid_error: Option<(String, String)> = None;
        for (tc, call_id) in normalized_tool_calls.iter().zip(materialized_ids.iter()) {
            let func = tc.get("function");
            let tool_name = func
                .and_then(|f| f.get("name"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let Some(Value::String(args_raw)) = func.and_then(|f| f.get("arguments")) else {
                return finish!(
                    SubagentStatus::Failed,
                    "Invalid tool arguments",
                    None,
                    Some(format!(
                        "Subagent rejected non-string arguments for tool `{tool_name}`."
                    ))
                );
            };
            if let crate::gateway::ToolCallArguments::Parsed(Value::Object(map)) =
                crate::gateway::decoder::parse_tool_args_strict(args_raw, true)
            {
                validated_calls.push((
                    call_id.clone(),
                    tool_name,
                    map.into_iter().collect(),
                    args_raw.clone(),
                ));
            } else if batch_invalid_error.is_none() {
                batch_invalid_error = Some((
                    call_id.clone(),
                    format!(
                        "Invalid arguments for tool `{tool_name}`: expected a valid JSON object."
                    ),
                ));
            }
        }
        msgs.push(json!({
            "role": "assistant",
            "content": if content.is_empty() { Value::Null } else { Value::String(content) },
            "tool_calls": normalized_tool_calls,
        }));
        let _ = atomic_write_json(&child_transcript_path, &Value::Array(msgs.clone()));
        if let Some((bad_id, err_msg)) = batch_invalid_error {
            for tid in &materialized_ids {
                msgs.push(json!({
                    "role": "tool",
                    "tool_call_id": tid,
                    "content": if tid == &bad_id { err_msg.as_str() } else { "Skipped because another tool call in the same batch had invalid arguments." },
                }));
            }
            let _ = atomic_write_json(&child_transcript_path, &Value::Array(msgs.clone()));
            consecutive_failures = consecutive_failures.saturating_add(1);
            if consecutive_failures >= SUBAGENT_MAX_CONSECUTIVE_FAILURES {
                return finish!(
                    SubagentStatus::Failed,
                    "Invalid tool arguments",
                    None,
                    Some("Subagent stopped after repeated invalid tool arguments.".to_owned())
                );
            }
            continue;
        }

        for (call_id, tool_name, parsed_args, args_raw) in validated_calls {
            if ctx.cancel.load(Ordering::Relaxed) {
                return finish!(
                    SubagentStatus::Cancelled,
                    "Cancelled",
                    None,
                    Some("Subagent cancelled.".to_owned())
                );
            }
            let signature = subagent_tool_call_signature(&tool_name, &parsed_args);
            if last_signature.as_deref() == Some(signature.as_str()) {
                repeated_calls = repeated_calls.saturating_add(1);
            } else {
                last_signature = Some(signature);
                repeated_calls = 1;
            }
            if repeated_calls >= SUBAGENT_MAX_REPEATED_CALLS {
                let reason = format!(
                    "Subagent stopped: stall detected, tool `{tool_name}` called {repeated_calls} times in a row with identical arguments."
                );
                return finish!(SubagentStatus::Failed, "Stall detected", None, Some(reason));
            }

            rec.tool_calls_count = rec.tool_calls_count.saturating_add(1);
            rec.activity = format!("Tool: {tool_name}");
            update_active_subagent(ctx.events, ctx.active_subagents, &rec);
            let (ok, output_text) = run_subagent_bash(
                ctx.parent,
                ctx.session_allowed,
                ctx.policy_run_id,
                ctx.pinned_generation,
                ctx.executor,
                mode,
                workspace_root,
                &child_session_dir,
                &tool_name,
                &args_raw,
                ctx.events,
                ctx.cancel,
            );
            msgs.push(json!({
                "role": "tool",
                "tool_call_id": call_id,
                "content": output_text,
            }));
            let _ = atomic_write_json(&child_transcript_path, &Value::Array(msgs.clone()));
            if ok {
                consecutive_failures = 0;
            } else {
                consecutive_failures = consecutive_failures.saturating_add(1);
                if consecutive_failures >= SUBAGENT_MAX_CONSECUTIVE_FAILURES {
                    let reason = format!(
                        "Subagent stopped: {consecutive_failures} consecutive tool failures (last tool: `{tool_name}`)."
                    );
                    return finish!(SubagentStatus::Failed, "Tool failures", None, Some(reason));
                }
            }
            rec.activity = format!("{tool_name}: {}", if ok { "ok" } else { "error" });
            update_active_subagent(ctx.events, ctx.active_subagents, &rec);
        }
    }

    let reason =
        format!("Subagent stopped: reached max steps per subagent ({SUBAGENT_MAX_TURNS}).");
    finish!(SubagentStatus::Failed, "Max steps", None, Some(reason))
}
