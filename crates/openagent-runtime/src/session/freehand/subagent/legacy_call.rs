//! Legacy blocking-HTTP model turn execution for bounded subagents.

use super::super::usage::compute_priced_cost_usd;
use super::super::{
    BilledRequestUsage, Ordering, ProviderRetryDecision, RunUsage, SUBAGENT_MAX_RETRIES,
    SubagentExecCtx, SubagentRecord, UsageSource, Value, classify_provider_retry, estimate_tokens,
    json, parse_subagent_message, record_subagent_billed_usage, redact_secrets, retry_delay,
    sleep_with_cancel, try_apply_auth, update_active_subagent,
};
use super::runner::{SubagentModelOutcome, SubagentModelTurn};

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub(super) fn execute_legacy_subagent_turn(
    ctx: &SubagentExecCtx<'_>,
    client: &reqwest::blocking::Client,
    endpoint: &str,
    sub_turn: usize,
    msgs: &[Value],
    tools: &Value,
    child_usage: &mut RunUsage,
    rec: &mut SubagentRecord,
) -> SubagentModelOutcome {
    let body = json!({
        "model": ctx.parent.model,
        "messages": msgs,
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
    let mut accepted_attempt = 0u32;
    let mut last_err = String::new();
    for attempt in 0..SUBAGENT_MAX_RETRIES {
        if ctx.cancel.load(Ordering::Relaxed) {
            break;
        }
        if attempt > 0 {
            rec.activity = format!("Retrying ({}/{SUBAGENT_MAX_RETRIES})...", attempt + 1);
            update_active_subagent(ctx.events, ctx.active_subagents, rec);
            if sleep_with_cancel(retry_delay(attempt), ctx.cancel) {
                break;
            }
        }
        let req = match try_apply_auth(
            client.post(endpoint).json(&body),
            ctx.parent.api_key.as_deref(),
            ctx.parent.auth_mode,
            &ctx.parent.base_url,
        ) {
            Ok(req) => req,
            Err(err) => {
                last_err = scrub(&err.to_string());
                break;
            }
        };
        match req.send() {
            Ok(resp) if resp.status().is_success() => {
                accepted_attempt = attempt;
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
        return SubagentModelOutcome::Cancelled;
    }
    let Some(resp) = resp_opt else {
        let err = if last_err.is_empty() {
            "Subagent request failed.".to_owned()
        } else {
            last_err
        };
        return SubagentModelOutcome::Failed {
            activity: "Request failed",
            error: err,
        };
    };

    let raw_body = match resp.text() {
        Ok(text) => text,
        Err(e) => {
            return SubagentModelOutcome::Failed {
                activity: "Read error",
                error: scrub(&format!("Subagent response read failed: {e}")),
            };
        }
    };
    let payload: Value = match serde_json::from_str(&raw_body) {
        Ok(v) => v,
        Err(e) => {
            return SubagentModelOutcome::Failed {
                activity: "Invalid JSON",
                error: scrub(&format!("Subagent received invalid JSON response: {e}")),
            };
        }
    };
    if let Some(err_val) = payload.get("error").filter(|v| !v.is_null()) {
        let msg = err_val
            .get("message")
            .and_then(Value::as_str)
            .map_or_else(|| err_val.to_string(), str::to_owned);
        return SubagentModelOutcome::Failed {
            activity: "Provider error",
            error: scrub(&format!("Subagent provider error: {msg}")),
        };
    }

    let (content, refusal, tool_calls, finish_reason) = parse_subagent_message(&payload);
    let pricing = ctx.parent.gateway.as_ref().and_then(|g| g.pricing);
    let turn_index = u64::try_from(sub_turn).unwrap_or(0).saturating_add(1);
    if let Some(usage) = payload.get("usage").and_then(Value::as_object) {
        let prompt_tokens = usage.get("prompt_tokens").and_then(Value::as_u64);
        let completion_tokens = usage.get("completion_tokens").and_then(Value::as_u64);
        let cached_tokens = usage
            .get("prompt_tokens_details")
            .and_then(|d| d.get("cached_tokens"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let reasoning_tokens = usage
            .get("completion_tokens_details")
            .and_then(|d| d.get("reasoning_tokens"))
            .and_then(Value::as_u64);
        let total_field = usage.get("total_tokens").and_then(Value::as_u64);
        let (in_tok, out_tok, was_estimated) = match (prompt_tokens, completion_tokens, total_field)
        {
            (Some(p), Some(c), _) => (p, c, false),
            (Some(p), None, Some(t)) => (p, t.saturating_sub(p), false),
            (None, Some(c), Some(t)) => (t.saturating_sub(c), c, false),
            (None, None, Some(t)) => (t, 0, false),
            _ => {
                let est_in = estimate_tokens(&serde_json::to_string(msgs).unwrap_or_default());
                let est_out = estimate_tokens(&content).saturating_add(estimate_tokens(
                    &serde_json::to_string(&tool_calls).unwrap_or_default(),
                ));
                child_usage.estimated = true;
                (est_in, est_out, true)
            }
        };
        child_usage.input_tokens = child_usage.input_tokens.saturating_add(in_tok);
        child_usage.cached_tokens = child_usage.cached_tokens.saturating_add(cached_tokens);
        child_usage.output_tokens = child_usage.output_tokens.saturating_add(out_tok);
        let sub_turn_cost = compute_priced_cost_usd(
            &ctx.parent.freehand,
            in_tok,
            cached_tokens,
            None,
            out_tok,
            reasoning_tokens,
            pricing,
        );
        child_usage.cost_usd += sub_turn_cost;
        if in_tok > 0 {
            child_usage.last_context_tokens = in_tok;
        }
        let source = if was_estimated {
            UsageSource::Estimated
        } else {
            UsageSource::Provider
        };
        let raw_usage_json = if was_estimated {
            json!({
                "estimated": true,
                "prompt_tokens": in_tok,
                "completion_tokens": out_tok,
                "raw": usage,
            })
            .to_string()
        } else {
            serde_json::to_string(usage).unwrap_or_else(|_| "{}".to_owned())
        };
        record_subagent_billed_usage(
            ctx.parent,
            rec.id.as_str(),
            &BilledRequestUsage {
                run_id: ctx.policy_run_id,
                turn_index,
                attempt: accepted_attempt,
                prompt_tokens: in_tok,
                completion_tokens: out_tok,
                cost_usd: sub_turn_cost,
                source,
                raw_usage_json,
            },
        );
    } else {
        let est_in = estimate_tokens(&serde_json::to_string(msgs).unwrap_or_default());
        let est_out = estimate_tokens(&content).saturating_add(estimate_tokens(
            &serde_json::to_string(&tool_calls).unwrap_or_default(),
        ));
        let sub_turn_cost = compute_priced_cost_usd(
            &ctx.parent.freehand,
            est_in,
            0,
            None,
            est_out,
            None,
            pricing,
        );
        child_usage.input_tokens = child_usage.input_tokens.saturating_add(est_in);
        child_usage.output_tokens = child_usage.output_tokens.saturating_add(est_out);
        child_usage.cost_usd += sub_turn_cost;
        child_usage.last_context_tokens = est_in;
        child_usage.estimated = true;
        record_subagent_billed_usage(
            ctx.parent,
            rec.id.as_str(),
            &BilledRequestUsage {
                run_id: ctx.policy_run_id,
                turn_index,
                attempt: accepted_attempt,
                prompt_tokens: est_in,
                completion_tokens: est_out,
                cost_usd: sub_turn_cost,
                source: UsageSource::Estimated,
                raw_usage_json: json!({
                    "estimated": true,
                    "prompt_tokens": est_in,
                    "completion_tokens": out_tok_for_json(est_out),
                })
                .to_string(),
            },
        );
    }
    child_usage.turns = child_usage.turns.saturating_add(1);
    rec.tokens_used = child_usage.total_tokens();

    SubagentModelOutcome::Turn(SubagentModelTurn {
        content,
        refusal,
        tool_calls,
        finish_reason,
        output_blocks: Vec::new(),
        opaque_blocks: Vec::new(),
        served_connection_id: ctx
            .parent
            .gateway
            .as_ref()
            .and_then(|g| g.connection_id.clone()),
        served_model_id: Some(ctx.parent.model.clone()),
    })
}

const fn out_tok_for_json(val: u64) -> u64 {
    val
}
