//! Token usage parsing, pricing, harness footer formatting, and billed usage rows.

use super::attempt::provider_label_from_base_url;
use super::config::FreehandTurnConfig;
use super::lease::now_unix_secs_i64;
use crate::db::{BilledUsage, UsageSource};
use openagent_protocol::{FreehandConfig, ModelPricingMeta, SessionUsage};
use serde_json::Value;

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct UsageInfo {
    /// Inclusive prompt/context window tokens (`uncached + cached_read + cache_write`).
    pub(super) prompt: u64,
    pub(super) completion: u64,
    pub(super) cached: u64,
    pub(super) cache_write: Option<u64>,
    pub(super) reasoning: Option<u64>,
}

pub(super) fn parse_usage_chunk(chunk: &Value) -> Option<UsageInfo> {
    let usage = chunk.get("usage")?;
    if !usage.is_object() {
        return None;
    }
    let prompt = usage
        .get("prompt_tokens")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let completion = usage
        .get("completion_tokens")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let cached = usage
        .get("prompt_tokens_details")
        .and_then(|details| details.get("cached_tokens"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    Some(UsageInfo {
        prompt,
        completion,
        cached,
        cache_write: None,
        reasoning: usage
            .pointer("/completion_tokens_details/reasoning_tokens")
            .and_then(Value::as_u64),
    })
}

#[allow(clippy::cast_precision_loss)]
pub(super) fn compute_cost_usd(
    config: &FreehandConfig,
    total_in: u64,
    cached_tokens: u64,
    total_out: u64,
) -> f64 {
    let cached = cached_tokens.min(total_in);
    let uncached = total_in.saturating_sub(cached);
    (uncached as f64 * config.input_usd_per_mtok
        + cached as f64 * config.cached_input_usd_per_mtok
        + total_out as f64 * config.output_usd_per_mtok)
        / 1_000_000.0
}

/// Computes USD cost preferring valid [`ModelPricingMeta`] rates before
/// falling back to [`FreehandConfig`] per-million token defaults.
pub(super) fn compute_priced_cost_usd(
    freehand: &FreehandConfig,
    prompt_tokens: u64,
    cached_tokens: u64,
    cache_write_tokens: Option<u64>,
    completion_tokens: u64,
    reasoning_tokens: Option<u64>,
    model_pricing: Option<ModelPricingMeta>,
) -> f64 {
    if let Some(meta) = model_pricing
        && meta.is_valid()
    {
        let cache_write = cache_write_tokens.unwrap_or(0);
        let uncached = prompt_tokens
            .saturating_sub(cached_tokens)
            .saturating_sub(cache_write);
        let norm = crate::gateway::NormalizedUsage {
            input_tokens: Some(uncached),
            output_tokens: Some(completion_tokens),
            cached_read_tokens: Some(cached_tokens),
            cache_write_tokens,
            reasoning_tokens,
            total_tokens_reported: None,
            raw_json: Value::Null,
        };
        let (micros, _) =
            crate::gateway::transport::compute_cost_micros(&norm, Some(meta), freehand);
        #[allow(clippy::cast_precision_loss)]
        {
            return micros as f64 / 1_000_000.0;
        }
    }
    compute_cost_usd(freehand, prompt_tokens, cached_tokens, completion_tokens)
}

/// Formats the exact FREEHAND status meter footer line.
#[allow(clippy::too_many_arguments)]
pub fn format_harness_footer(
    turn: u64,
    context_tokens: u64,
    total_in: u64,
    cached_tokens: u64,
    total_out: u64,
    cost_usd: f64,
    elapsed_minutes: u64,
) -> String {
    format!(
        "[harness] turn {turn} | context {context_tokens} tokens | total in {total_in} (cached {cached_tokens}) out {total_out} | ${cost_usd:.4} | {elapsed_minutes} min elapsed"
    )
}

/// Formats the FREEHAND status meter footer line with explicit context window limit.
#[allow(clippy::too_many_arguments)]
pub fn format_harness_footer_with_limit(
    turn: u64,
    context_tokens: u64,
    context_limit: u64,
    total_in: u64,
    cached_tokens: u64,
    total_out: u64,
    cost_usd: f64,
    elapsed_minutes: u64,
) -> String {
    format!(
        "[harness] turn {turn} | context {context_tokens}/{context_limit} tokens | total in {total_in} (cached {cached_tokens}) out {total_out} | ${cost_usd:.4} | {elapsed_minutes} min elapsed"
    )
}

pub(super) fn usd_to_micros(cost_usd: f64) -> i64 {
    if !cost_usd.is_finite() || cost_usd <= 0.0 {
        return 0;
    }
    let scaled = (cost_usd * 1_000_000.0).round();
    #[allow(clippy::cast_precision_loss)]
    let max_i64 = i64::MAX as f64;
    if scaled >= max_i64 {
        return i64::MAX;
    }
    #[allow(clippy::cast_possible_truncation)]
    let micros = scaled as i64;
    micros.max(0)
}

pub(super) fn billed_request_id(run_id: &str, turn_index: u64, attempt: u32) -> String {
    if attempt == 0 {
        format!("{run_id}:turn-{turn_index}")
    } else {
        format!("{run_id}:turn-{turn_index}:attempt-{attempt}")
    }
}

pub(super) struct BilledRequestUsage<'a> {
    pub(super) run_id: &'a str,
    pub(super) turn_index: u64,
    pub(super) attempt: u32,
    pub(super) prompt_tokens: u64,
    pub(super) completion_tokens: u64,
    pub(super) cost_usd: f64,
    pub(super) source: UsageSource,
    pub(super) raw_usage_json: String,
}

pub(super) fn resolve_provider_label(config: &FreehandTurnConfig) -> String {
    config
        .gateway
        .as_ref()
        .filter(|g| !g.provider_id.is_empty())
        .map_or_else(
            || provider_label_from_base_url(&config.base_url),
            |g| g.provider_id.as_str().to_owned(),
        )
}

/// Appends one immutable `billed_usage` ledger row for a completed provider
/// request when `config.sqlite_store` is configured. Duplicate `request_id`
/// inserts are ignored idempotently; unexpected store errors emit a warning
/// without failing the user turn.
pub(super) fn record_billed_usage_row(config: &FreehandTurnConfig, entry: &BilledRequestUsage<'_>) {
    let provider_label = resolve_provider_label(config);
    record_billed_usage_for_target(
        config,
        &billed_request_id(entry.run_id, entry.turn_index, entry.attempt),
        entry.run_id,
        &provider_label,
        &config.model,
        entry,
    );
}

pub(super) fn record_billed_usage_for_target(
    config: &FreehandTurnConfig,
    request_id: &str,
    run_id: &str,
    provider_label: &str,
    model_name: &str,
    entry: &BilledRequestUsage<'_>,
) {
    let Some(store) = config.sqlite_store.as_ref() else {
        return;
    };
    let model = if model_name.is_empty() {
        "unknown".to_owned()
    } else {
        model_name.to_owned()
    };
    let row = BilledUsage {
        request_id: request_id.to_owned(),
        run_id: run_id.to_owned(),
        session_id: config.session_id.as_str().to_owned(),
        provider: provider_label.to_owned(),
        model,
        prompt_tokens: i64::try_from(entry.prompt_tokens).unwrap_or(i64::MAX),
        completion_tokens: i64::try_from(entry.completion_tokens).unwrap_or(i64::MAX),
        total_tokens: i64::try_from(entry.prompt_tokens.saturating_add(entry.completion_tokens))
            .unwrap_or(i64::MAX),
        cost_usd_micros: usd_to_micros(entry.cost_usd),
        source: entry.source,
        occurred_at: now_unix_secs_i64(),
        raw_usage_json: entry.raw_usage_json.clone(),
    };
    let request_id_log = row.request_id.clone();
    if let Err(err) = store.exec(move |db| {
        db.insert_billed_usage(&row)?;
        Ok(())
    }) {
        tracing::warn!(
            error = %err,
            request_id = %request_id_log,
            "failed to insert billed_usage row"
        );
    }
}

pub(super) fn record_subagent_billed_usage(
    parent: &FreehandTurnConfig,
    subagent_id: &str,
    entry: &BilledRequestUsage<'_>,
) {
    let provider_label = resolve_provider_label(parent);
    record_subagent_billed_usage_for_target(
        parent,
        subagent_id,
        &provider_label,
        &parent.model,
        entry,
    );
}

pub(super) fn record_subagent_billed_usage_for_target(
    parent: &FreehandTurnConfig,
    subagent_id: &str,
    provider_label: &str,
    model_name: &str,
    entry: &BilledRequestUsage<'_>,
) {
    let request_id = billed_request_id(
        &format!("{}:sub-{subagent_id}", entry.run_id),
        entry.turn_index,
        entry.attempt,
    );
    record_billed_usage_for_target(
        parent,
        &request_id,
        entry.run_id,
        provider_label,
        model_name,
        entry,
    );
}

/// Returns the pre-run session usage baseline for budget checks, flooring
/// against the append-only `billed_usage` ledger when `config.sqlite_store` is
/// configured so checkpoint restores cannot rewind billed spend.
pub(super) fn effective_initial_session_usage(config: &FreehandTurnConfig) -> SessionUsage {
    let mut baseline = config.initial_session_usage.clone();
    let Some(store) = config.sqlite_store.as_ref() else {
        return baseline;
    };
    let session_id = config.session_id.as_str().to_owned();
    let totals = match store.exec(move |db| db.usage_totals_for_session(&session_id)) {
        Ok(totals) => totals,
        Err(err) => {
            tracing::warn!(
                error = %err,
                session_id = %config.session_id,
                "failed to read billed_usage totals for session"
            );
            return baseline;
        }
    };
    let ledger_prompt = u64::try_from(totals.prompt_tokens.max(0)).unwrap_or(0);
    let ledger_completion = u64::try_from(totals.completion_tokens.max(0)).unwrap_or(0);
    let ledger_total = u64::try_from(totals.total_tokens.max(0)).unwrap_or(0);
    #[allow(clippy::cast_precision_loss)]
    let ledger_cost = totals.cost_usd_micros.max(0) as f64 / 1_000_000.0;
    baseline.total_input_tokens = baseline.total_input_tokens.max(ledger_prompt);
    baseline.total_output_tokens = baseline.total_output_tokens.max(ledger_completion);
    baseline.total_tokens = baseline.total_tokens.max(ledger_total).max(
        baseline
            .total_input_tokens
            .saturating_add(baseline.total_output_tokens),
    );
    baseline.total_cost_usd = baseline.total_cost_usd.max(ledger_cost);
    baseline
}
