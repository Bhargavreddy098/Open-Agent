//! Token, cost, and context-window usage telemetry records.

use serde::{Deserialize, Serialize};

/// Maximum number of per-run usage records retained on a session.
pub const MAX_SESSION_RUNS: usize = 50;

/// Maximum number of applied run IDs retained for single-apply deduplication.
pub const MAX_APPLIED_RUN_IDS: usize = 200;

/// Maximum number of subagent records retained on a session.
pub const MAX_SESSION_SUBAGENTS: usize = 50;

/// Token, cost, and timing telemetry recorded for a single agent run.
/// Token, cost, and timing telemetry recorded for a single agent run.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunUsage {
    /// Unique identifier for the run (used for idempotent session and global rollup).
    #[serde(default)]
    pub run_id: String,
    /// Number of model turns executed during the run.
    #[serde(default)]
    pub turns: u64,
    /// Prompt tokens consumed across the run (including subagent prompt tokens).
    #[serde(default)]
    pub input_tokens: u64,
    /// Cached prompt tokens across the run (including subagent cached tokens).
    #[serde(default)]
    pub cached_tokens: u64,
    /// Completion tokens generated across the run (including subagent completion tokens).
    #[serde(default)]
    pub output_tokens: u64,
    /// Prompt context token count observed on the final turn of this run.
    #[serde(default)]
    pub last_context_tokens: u64,
    /// Estimated total USD cost of the run (including subagent cost).
    #[serde(default)]
    pub cost_usd: f64,
    /// Wall-clock duration of the run in seconds.
    #[serde(default)]
    pub elapsed_secs: u64,
    /// Whether token counts were estimated locally rather than reported by the provider.
    #[serde(default)]
    pub estimated: bool,
    /// Subagent prompt token breakdown (already included in `input_tokens`).
    #[serde(default)]
    pub subagent_input_tokens: u64,
    /// Subagent cached token breakdown (already included in `cached_tokens`).
    #[serde(default)]
    pub subagent_cached_tokens: u64,
    /// Subagent output token breakdown (already included in `output_tokens`).
    #[serde(default)]
    pub subagent_output_tokens: u64,
    /// Subagent USD cost breakdown (already included in `cost_usd`).
    #[serde(default)]
    pub subagent_cost_usd: f64,
}

impl RunUsage {
    /// Returns total non-cached plus cached input and output tokens for this run.
    #[must_use]
    pub const fn total_tokens(&self) -> u64 {
        self.input_tokens.saturating_add(self.output_tokens)
    }

    /// Rolls a child subagent's usage once into both main totals and the `subagent_*` breakdown.
    pub fn add_child_usage(&mut self, child: &Self) {
        self.input_tokens = self.input_tokens.saturating_add(child.input_tokens);
        self.cached_tokens = self.cached_tokens.saturating_add(child.cached_tokens);
        self.output_tokens = self.output_tokens.saturating_add(child.output_tokens);
        self.cost_usd += child.cost_usd;
        self.estimated |= child.estimated;

        self.subagent_input_tokens = self
            .subagent_input_tokens
            .saturating_add(child.input_tokens);
        self.subagent_cached_tokens = self
            .subagent_cached_tokens
            .saturating_add(child.cached_tokens);
        self.subagent_output_tokens = self
            .subagent_output_tokens
            .saturating_add(child.output_tokens);
        self.subagent_cost_usd += child.cost_usd;
    }
}

/// Cumulative token, cost, and timing totals across all runs applied to a session.
/// Cumulative token, cost, and timing totals across all runs applied to a session.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionUsage {
    /// Total number of runs applied to this session.
    #[serde(default)]
    pub total_runs: u64,
    /// Total model turns executed across applied runs.
    #[serde(default)]
    pub total_turns: u64,
    /// Total prompt tokens consumed across applied runs.
    #[serde(default)]
    pub total_input_tokens: u64,
    /// Total cached prompt tokens across applied runs.
    #[serde(default)]
    pub total_cached_tokens: u64,
    /// Total completion tokens generated across applied runs.
    #[serde(default)]
    pub total_output_tokens: u64,
    /// Total tokens (`total_input_tokens + total_output_tokens`).
    #[serde(default)]
    pub total_tokens: u64,
    /// Total estimated USD cost across applied runs.
    #[serde(default)]
    pub total_cost_usd: f64,
    /// Total wall-clock elapsed seconds across applied runs.
    #[serde(default)]
    pub total_elapsed_secs: u64,
    /// Last non-zero prompt context token count observed in this session.
    #[serde(default)]
    pub last_context_tokens: u64,
}

impl SessionUsage {
    /// Applies a single run's usage metrics into this session aggregate.
    pub fn apply_run(&mut self, run: &RunUsage) {
        self.total_runs = self.total_runs.saturating_add(1);
        self.total_turns = self.total_turns.saturating_add(run.turns);
        self.total_input_tokens = self.total_input_tokens.saturating_add(run.input_tokens);
        self.total_cached_tokens = self.total_cached_tokens.saturating_add(run.cached_tokens);
        self.total_output_tokens = self.total_output_tokens.saturating_add(run.output_tokens);
        self.total_tokens = self
            .total_input_tokens
            .saturating_add(self.total_output_tokens);
        self.total_cost_usd += run.cost_usd;
        self.total_elapsed_secs = self.total_elapsed_secs.saturating_add(run.elapsed_secs);
        if run.last_context_tokens > 0 {
            self.last_context_tokens = run.last_context_tokens;
        }
    }

    /// Returns a combined usage snapshot including an in-flight run without mutating `self`.
    #[must_use]
    pub fn combined_with(&self, active_run: &RunUsage) -> Self {
        let mut combined = self.clone();
        combined.apply_run(active_run);
        combined
    }
}

/// Persisted conversation session summary.
/// Context window utilization breakdown computed from current session state.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextMetrics {
    /// Estimated tokens used by system prompt and tool definitions.
    #[serde(default)]
    pub system_tokens: u64,
    /// Estimated tokens used by memory (`AGENTS.md`) and active skills.
    #[serde(default)]
    pub memory_tokens: u64,
    /// Estimated tokens used by conversation messages.
    #[serde(default)]
    pub message_tokens: u64,
    /// Estimated tokens used by tool call outputs.
    #[serde(default)]
    pub tool_tokens: u64,
    /// Configured model context window limit.
    #[serde(default = "default_context_window")]
    pub limit_tokens: u64,
}

const fn default_context_window() -> u64 {
    128_000
}

impl Default for ContextMetrics {
    fn default() -> Self {
        Self {
            system_tokens: 0,
            memory_tokens: 0,
            message_tokens: 0,
            tool_tokens: 0,
            limit_tokens: default_context_window(),
        }
    }
}

impl ContextMetrics {
    /// Returns total estimated prompt tokens.
    pub const fn total_tokens(&self) -> u64 {
        self.system_tokens
            .saturating_add(self.memory_tokens)
            .saturating_add(self.message_tokens)
            .saturating_add(self.tool_tokens)
    }

    /// Returns clamped utilization fraction in `0.0..=1.0`.
    // Display-only ratio clamped to 0.0..=1.0; f32 mantissa precision is
    // ample for a progress bar, so the u64 -> f32 precision loss is moot.
    #[allow(clippy::cast_precision_loss)]
    pub fn utilization(&self) -> f32 {
        let limit = self.limit_tokens.max(1);
        let ratio = self.total_tokens() as f32 / limit as f32;
        ratio.clamp(0.0, 1.0)
    }
}

/// Aggregated token and cost usage metrics.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct UsageSummary {
    /// Total sessions tracked globally.
    #[serde(default)]
    pub total_sessions: u64,
    /// Total requests or runs executed.
    #[serde(default)]
    pub total_requests: u64,
    /// Total prompt tokens consumed globally.
    #[serde(default)]
    pub total_input_tokens: u64,
    /// Total cached prompt tokens globally.
    #[serde(default)]
    pub total_cached_tokens: u64,
    /// Total completion tokens generated globally.
    #[serde(default)]
    pub total_output_tokens: u64,
    /// Total tokens processed (`total_input_tokens + total_output_tokens`).
    #[serde(default)]
    pub total_tokens: u64,
    /// Estimated total USD spend.
    #[serde(default)]
    pub total_cost_usd: f64,
}

impl UsageSummary {
    /// Applies a single run's usage metrics into this global aggregate.
    pub fn apply_run(&mut self, run: &RunUsage) {
        self.total_requests = self.total_requests.saturating_add(1);
        self.total_input_tokens = self.total_input_tokens.saturating_add(run.input_tokens);
        self.total_cached_tokens = self.total_cached_tokens.saturating_add(run.cached_tokens);
        self.total_output_tokens = self.total_output_tokens.saturating_add(run.output_tokens);
        self.total_tokens = self
            .total_input_tokens
            .saturating_add(self.total_output_tokens);
        self.total_cost_usd += run.cost_usd;
    }
}
