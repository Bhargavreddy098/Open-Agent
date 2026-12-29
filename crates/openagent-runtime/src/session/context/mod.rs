//! Context window token estimation and transcript compaction.

mod compact;
mod extract;
mod metrics;
mod summary;
#[cfg(test)]
mod tests;

const DEFAULT_CONTEXT_LIMIT_TOKENS: u64 = 128_000;
const MIN_CONTEXT_LIMIT_TOKENS: u64 = 1_024;
const COMPACTED_SUMMARY_HEADER: &str = "[harness] Compacted Context Summary";
const MAX_OBJECTIVE_CHARS: usize = 400;
const MAX_ITEM_CHARS: usize = 160;
const MAX_SECTION_ITEMS: usize = 6;
const MAX_FILE_ITEMS: usize = 12;
const MAX_PLAN_ITEMS: usize = 10;
const MAX_NEXT_ACTIONS: usize = 4;

pub use compact::{
    NON_AUTHORITATIVE_SUMMARY_TAG, compact_messages, compact_preserving_protected,
    compact_transcript, protected_tail_start,
};
pub use metrics::{
    ContextBudgetOverhead, DEFAULT_IMAGE_TOKEN_ESTIMATE, DEFAULT_REASONING_OVERHEAD_TOKENS,
    DEFAULT_RESERVED_OUTPUT_TOKENS, compute_context_metrics, compute_freehand_context_metrics,
    estimate_request_overhead_tokens, estimate_tokens, estimate_transcript_tokens_excluding_images,
};
