use crate::db::{BilledTotals, BilledUsage, UsageSource};

use super::pricing::{ModelPricing, PricedCost};

/// One provider request to append to the immutable billing ledger.
///
/// `pricing: None` is an explicit missing-pricing signal: the recorded cost is zero and marked
/// with [`super::CostBasis::MissingPricingExplicitZero`]. `occurred_at` is supplied by the caller
/// in `Unix` seconds; this module never reads the wall clock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BillingRequest {
    /// Provider request ID; unique idempotency key for the ledger.
    pub request_id: String,
    /// Run that issued the request.
    pub run_id: String,
    /// Session that owns the run.
    pub session_id: String,
    /// Provider identifier.
    pub provider: String,
    /// Model identifier.
    pub model: String,
    /// Prompt/input token count.
    pub prompt_tokens: i64,
    /// Completion/output token count.
    pub completion_tokens: i64,
    /// Total token count as reported or computed by the caller.
    pub total_tokens: i64,
    /// Caller-supplied `Unix` timestamp in seconds when the request occurred.
    pub occurred_at: i64,
    /// Raw provider usage `JSON`, stored losslessly.
    pub raw_usage_json: String,
    /// Whether usage came from the provider, is estimated, or was manually reconciled.
    pub source: UsageSource,
    /// Model pricing, or `None` to record an explicit zero-cost missing-pricing entry.
    pub pricing: Option<ModelPricing>,
}

/// Outcome of [`super::BillingService::record_request`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordOutcome {
    /// A new ledger row was appended and both aggregate revisions advanced atomically.
    Inserted {
        /// Provider request ID that was inserted.
        request_id: String,
        /// Computed cost and its explicit pricing basis.
        cost: PricedCost,
        /// Session aggregate revision after the insert.
        session_revision: u64,
        /// Global aggregate revision after the insert.
        global_revision: u64,
    },
    /// The request ID already existed; no ledger row, total, or revision changed.
    Duplicate {
        /// Provider request ID that was already present.
        request_id: String,
    },
}

impl RecordOutcome {
    /// Returns `true` when the request was an idempotently ignored duplicate.
    #[must_use]
    pub const fn is_duplicate(&self) -> bool {
        matches!(self, Self::Duplicate { .. })
    }
}

/// Session billed totals derived from the ledger plus the session aggregate revision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionBilling {
    /// Session these totals belong to.
    pub session_id: String,
    /// Totals derived directly from append-only ledger rows for the session.
    pub totals: BilledTotals,
    /// Revision advanced on each new ledger insert for this session.
    pub revision: u64,
}

/// Global billed totals derived from the ledger plus the global aggregate revision.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GlobalBilling {
    /// Totals derived directly from all append-only ledger rows.
    pub totals: BilledTotals,
    /// Revision advanced on each new ledger insert across all sessions.
    pub revision: u64,
}

/// Point-in-time billing view used to prove checkpoint restore invariance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BillingSnapshot {
    /// Session totals and revision.
    pub session: SessionBilling,
    /// Global totals and revision.
    pub global: GlobalBilling,
    /// Durable ledger rows for the session in occurrence order.
    pub session_rows: Vec<BilledUsage>,
}

/// Result of comparing billing snapshots across a checkpoint restore.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RestoreInvariance {
    /// Ledger rows, session totals, global totals, and revisions were all unchanged.
    Invariant,
    /// One or more billing facts changed across the restore.
    Violated {
        /// Human-readable list of changed billing facts.
        differences: Vec<String>,
    },
}

/// Pure helper comparing pre-restore and post-restore snapshots.
///
/// Restoring a checkpoint must never change ledger rows, session billed totals, global totals,
/// or aggregate revisions. This function performs no I/O and returns a structured verdict.
#[must_use]
pub fn check_restore_invariance(
    before: &BillingSnapshot,
    after: &BillingSnapshot,
) -> RestoreInvariance {
    let mut differences = Vec::new();
    if before.session_rows != after.session_rows {
        differences.push("session ledger rows changed".to_owned());
    }
    if before.session.totals != after.session.totals {
        differences.push("session billed totals changed".to_owned());
    }
    if before.session.revision != after.session.revision {
        differences.push("session revision changed".to_owned());
    }
    if before.global.totals != after.global.totals {
        differences.push("global billed totals changed".to_owned());
    }
    if before.global.revision != after.global.revision {
        differences.push("global revision changed".to_owned());
    }
    if differences.is_empty() {
        RestoreInvariance::Invariant
    } else {
        RestoreInvariance::Violated { differences }
    }
}
