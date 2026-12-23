//! Append-only billed usage ledger and derived aggregates (refactor-plan Phase 4).
//!
//! This module is the service layer over the `SQLite` authority in [`crate::db`]. Ledger rows
//! are stored in the append-only `billed_usage` table owned by [`SqliteStore`], while aggregate
//! revisions are tracked in a small `billing_revisions` table created by this module. A new
//! request inserts the ledger row and bumps both session and global revisions inside one
//! immediate `SQLite` transaction. Duplicate `request_id` inserts are ignored idempotently and
//! never advance a revision.
//!
//! Conversion to `openagent_protocol::SessionUsage` / `UsageSummary` is intentionally omitted:
//! the protocol aggregates track runs, turns, cached tokens, elapsed time, and `f64` dollars,
//! none of which the immutable ledger can reconstruct without inventing data or losing
//! micro-dollar precision.

use std::error::Error;
use std::fmt;
use std::path::Path;

use rusqlite::{OptionalExtension, Transaction, params};

use crate::db::{BilledTotals, BilledUsage, SqliteError, SqliteStore, UsageSource};

/// Scale for converting per-million-token micro-dollar prices to request costs.
const PRICE_SCALE: i128 = 1_000_000;
/// Half of [`PRICE_SCALE`], added before division to round to the nearest micro-dollar.
const ROUND_BIAS: i128 = 500_000;
/// Scope key used for the global aggregate revision.
const GLOBAL_SCOPE: &str = "global";

/// Schema for this module's aggregate revision table.
const BILLING_SCHEMA_SQL: &str = "
CREATE TABLE IF NOT EXISTS billing_revisions (
    scope TEXT PRIMARY KEY,
    revision INTEGER NOT NULL CHECK (revision >= 0)
);
";

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

/// Error returned by [`BillingService`] and billing pricing helpers.
#[derive(Debug)]
pub enum BillingError {
    /// Underlying `SQLite` authority error from [`SqliteStore`].
    Database(SqliteError),
    /// Caller-supplied billing request or pricing fields failed validation.
    InvalidRequest {
        /// Human-readable validation failure reason.
        reason: String,
    },
    /// A stored aggregate revision could not be represented as a non-negative `u64`.
    InvalidStoredValue {
        /// Human-readable conversion failure reason.
        reason: String,
    },
}

impl fmt::Display for BillingError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Database(err) => write!(formatter, "billing database error: {err}"),
            Self::InvalidRequest { reason } => {
                write!(formatter, "invalid billing request: {reason}")
            }
            Self::InvalidStoredValue { reason } => {
                write!(formatter, "invalid stored billing value: {reason}")
            }
        }
    }
}

impl Error for BillingError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Database(err) => Some(err),
            Self::InvalidRequest { .. } | Self::InvalidStoredValue { .. } => None,
        }
    }
}

impl From<SqliteError> for BillingError {
    fn from(value: SqliteError) -> Self {
        Self::Database(value)
    }
}

// ---------------------------------------------------------------------------
// Pricing
// ---------------------------------------------------------------------------

/// Provider model pricing in millionths of a US dollar per million tokens.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ModelPricing {
    /// Micro-dollars charged per million prompt/input tokens.
    pub prompt_usd_micros_per_million: i64,
    /// Micro-dollars charged per million completion/output tokens.
    pub completion_usd_micros_per_million: i64,
}

impl ModelPricing {
    /// Construct a pricing entry from per-million-token micro-dollar prices.
    #[must_use]
    pub const fn new(
        prompt_usd_micros_per_million: i64,
        completion_usd_micros_per_million: i64,
    ) -> Self {
        Self {
            prompt_usd_micros_per_million,
            completion_usd_micros_per_million,
        }
    }

    /// Compute the request cost in micro-dollars from prompt and completion token counts.
    ///
    /// # Errors
    ///
    /// Returns [`BillingError::InvalidRequest`] for negative token counts or prices, or when
    /// the intermediate or final cost overflows.
    #[must_use = "the computed cost must be inspected"]
    pub fn cost_for_tokens(
        &self,
        prompt_tokens: i64,
        completion_tokens: i64,
    ) -> Result<PricedCost, BillingError> {
        priced_cost(Some(self), prompt_tokens, completion_tokens)
    }
}

/// Why a [`PricedCost`] has its recorded value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CostBasis {
    /// Cost was computed from explicit [`ModelPricing`].
    Priced,
    /// Model pricing was missing; cost is explicitly zero and must not be treated as priced.
    MissingPricingExplicitZero,
}

impl CostBasis {
    /// Returns `true` when pricing was missing and the cost is explicitly zero.
    #[must_use]
    pub const fn explicit_zero(self) -> bool {
        matches!(self, Self::MissingPricingExplicitZero)
    }

    /// Returns `true` when the cost is an explicit unpriced estimate (zero with no pricing).
    #[must_use]
    pub const fn estimated(self) -> bool {
        matches!(self, Self::MissingPricingExplicitZero)
    }
}

/// Computed request cost plus how it was determined.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PricedCost {
    /// Cost in millionths of a US dollar.
    pub cost_usd_micros: i64,
    /// Whether the cost came from pricing or is an explicit missing-pricing zero.
    pub basis: CostBasis,
}

impl PricedCost {
    /// Returns `true` when model pricing was missing and the cost is explicitly zero.
    #[must_use]
    pub const fn explicit_zero(&self) -> bool {
        self.basis.explicit_zero()
    }

    /// Returns `true` when the cost is an explicit estimated/zero cost without pricing.
    #[must_use]
    pub const fn estimated(&self) -> bool {
        self.basis.estimated()
    }
}

/// Compute the cost in micro-dollars for prompt and completion token counts.
///
/// When `pricing` is `None`, the returned cost is zero with
/// [`CostBasis::MissingPricingExplicitZero`]; it is never silently reported as a priced cost.
/// Otherwise each per-million-token price is multiplied by its token count and divided by one
/// million, rounding to the nearest micro-dollar (half up).
///
/// # Errors
///
/// Returns [`BillingError::InvalidRequest`] for negative token counts or prices, or when the
/// intermediate or final cost overflows.
#[must_use = "the computed cost must be inspected"]
pub fn priced_cost(
    pricing: Option<&ModelPricing>,
    prompt_tokens: i64,
    completion_tokens: i64,
) -> Result<PricedCost, BillingError> {
    if prompt_tokens < 0 || completion_tokens < 0 {
        return Err(BillingError::InvalidRequest {
            reason: "token counts must be non-negative".to_owned(),
        });
    }
    let Some(pricing) = pricing else {
        return Ok(PricedCost {
            cost_usd_micros: 0,
            basis: CostBasis::MissingPricingExplicitZero,
        });
    };
    if pricing.prompt_usd_micros_per_million < 0 || pricing.completion_usd_micros_per_million < 0 {
        return Err(BillingError::InvalidRequest {
            reason: "model pricing must be non-negative".to_owned(),
        });
    }
    let prompt_total = i128::from(prompt_tokens)
        .checked_mul(i128::from(pricing.prompt_usd_micros_per_million))
        .ok_or_else(|| BillingError::InvalidRequest {
            reason: "prompt cost overflow".to_owned(),
        })?;
    let completion_total = i128::from(completion_tokens)
        .checked_mul(i128::from(pricing.completion_usd_micros_per_million))
        .ok_or_else(|| BillingError::InvalidRequest {
            reason: "completion cost overflow".to_owned(),
        })?;
    let scaled = prompt_total
        .checked_add(completion_total)
        .and_then(|total| total.checked_add(ROUND_BIAS))
        .ok_or_else(|| BillingError::InvalidRequest {
            reason: "combined cost overflow".to_owned(),
        })?;
    let micros = scaled / PRICE_SCALE;
    let cost_usd_micros = i64::try_from(micros).map_err(|_| BillingError::InvalidRequest {
        reason: "cost exceeds i64 micro-dollar range".to_owned(),
    })?;
    Ok(PricedCost {
        cost_usd_micros,
        basis: CostBasis::Priced,
    })
}

// ---------------------------------------------------------------------------
// Requests and results
// ---------------------------------------------------------------------------

/// One provider request to append to the immutable billing ledger.
///
/// `pricing: None` is an explicit missing-pricing signal: the recorded cost is zero and marked
/// with [`CostBasis::MissingPricingExplicitZero`]. `occurred_at` is supplied by the caller in
/// `Unix` seconds; this module never reads the wall clock.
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

/// Outcome of [`BillingService::record_request`].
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

// ---------------------------------------------------------------------------
// Service
// ---------------------------------------------------------------------------

/// Append-only billing service wrapping the `SQLite` authority store.
pub struct BillingService {
    store: SqliteStore,
}

impl BillingService {
    /// Open a file-backed authority database and ensure billing revision storage exists.
    ///
    /// # Errors
    ///
    /// Returns [`BillingError::Database`] when opening, migrating, or initializing the store
    /// fails.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, BillingError> {
        let store = SqliteStore::open(path)?;
        Self::initialize(store)
    }

    /// Open an in-memory authority database and ensure billing revision storage exists.
    ///
    /// # Errors
    ///
    /// Returns [`BillingError::Database`] when opening, migrating, or initializing the store
    /// fails.
    pub fn open_in_memory() -> Result<Self, BillingError> {
        let store = SqliteStore::open_in_memory()?;
        Self::initialize(store)
    }

    fn initialize(mut store: SqliteStore) -> Result<Self, BillingError> {
        store.with_immediate_transaction(ensure_billing_schema)?;
        Ok(Self { store })
    }

    /// Record one provider request in the immutable ledger.
    ///
    /// A new `request_id` inserts the ledger row, bumps the session and global revisions, and
    /// commits all three changes in the same immediate `SQLite` transaction. A duplicate
    /// `request_id` returns [`RecordOutcome::Duplicate`] without changing rows, totals, or
    /// revisions.
    ///
    /// # Errors
    ///
    /// Returns [`BillingError::InvalidRequest`] when request fields are empty, token counts are
    /// negative, pricing is negative, or `raw_usage_json` is not valid `JSON`, or
    /// [`BillingError::Database`] for `SQLite` failures.
    pub fn record_request(
        &mut self,
        request: &BillingRequest,
    ) -> Result<RecordOutcome, BillingError> {
        validate_request(request)?;
        let cost = priced_cost(
            request.pricing.as_ref(),
            request.prompt_tokens,
            request.completion_tokens,
        )?;
        let usage = BilledUsage {
            request_id: request.request_id.clone(),
            run_id: request.run_id.clone(),
            session_id: request.session_id.clone(),
            provider: request.provider.clone(),
            model: request.model.clone(),
            prompt_tokens: request.prompt_tokens,
            completion_tokens: request.completion_tokens,
            total_tokens: request.total_tokens,
            cost_usd_micros: cost.cost_usd_micros,
            source: request.source,
            occurred_at: request.occurred_at,
            raw_usage_json: request.raw_usage_json.clone(),
        };
        let request_id = request.request_id.clone();
        let session_key = session_scope(&request.session_id);
        let transaction_outcome = self.store.with_immediate_transaction(|tx| {
            ensure_billing_schema(tx)?;
            let inserted = tx.execute(
                "INSERT INTO billed_usage (request_id, run_id, session_id, provider, model, \
                 prompt_tokens, completion_tokens, total_tokens, cost_usd_micros, source, \
                 occurred_at, raw_usage_json) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12) \
                 ON CONFLICT(request_id) DO NOTHING",
                params![
                    usage.request_id,
                    usage.run_id,
                    usage.session_id,
                    usage.provider,
                    usage.model,
                    usage.prompt_tokens,
                    usage.completion_tokens,
                    usage.total_tokens,
                    usage.cost_usd_micros,
                    usage.source.as_str(),
                    usage.occurred_at,
                    usage.raw_usage_json
                ],
            )?;
            if inserted == 0 {
                return Ok(TransactionOutcome::Duplicate);
            }
            let session_revision = bump_revision(tx, &session_key)?;
            let global_revision = bump_revision(tx, GLOBAL_SCOPE)?;
            Ok(TransactionOutcome::Inserted {
                session_revision,
                global_revision,
            })
        })?;
        match transaction_outcome {
            TransactionOutcome::Duplicate => Ok(RecordOutcome::Duplicate { request_id }),
            TransactionOutcome::Inserted {
                session_revision,
                global_revision,
            } => Ok(RecordOutcome::Inserted {
                request_id,
                cost,
                session_revision: revision_value(session_revision)?,
                global_revision: revision_value(global_revision)?,
            }),
        }
    }

    /// Derive billed totals for a session plus its aggregate revision.
    ///
    /// Takes `&mut self` because the authority store exposes its connection only through
    /// transactions.
    ///
    /// # Errors
    ///
    /// Returns [`BillingError::Database`] for `SQLite` failures or
    /// [`BillingError::InvalidStoredValue`] for an invalid stored revision.
    #[must_use = "the derived session billing must be inspected"]
    pub fn session_totals(&mut self, session_id: &str) -> Result<SessionBilling, BillingError> {
        let scope = session_scope(session_id);
        let revision = self
            .store
            .with_immediate_transaction(|tx| fetch_revision(tx, &scope))?;
        let totals = self.store.usage_totals_for_session(session_id)?;
        Ok(SessionBilling {
            session_id: session_id.to_owned(),
            totals,
            revision: revision_value(revision)?,
        })
    }

    /// Derive global billed totals plus the global aggregate revision.
    ///
    /// # Errors
    ///
    /// Returns [`BillingError::Database`] for `SQLite` failures or
    /// [`BillingError::InvalidStoredValue`] for an invalid stored revision.
    #[must_use = "the derived global billing must be inspected"]
    pub fn global_totals(&mut self) -> Result<GlobalBilling, BillingError> {
        let revision = self
            .store
            .with_immediate_transaction(|tx| fetch_revision(tx, GLOBAL_SCOPE))?;
        let totals = self.store.usage_totals_global()?;
        Ok(GlobalBilling {
            totals,
            revision: revision_value(revision)?,
        })
    }

    /// Capture session rows, session totals, global totals, and revisions in one snapshot.
    ///
    /// # Errors
    ///
    /// Returns [`BillingError::Database`] for `SQLite` failures or
    /// [`BillingError::InvalidStoredValue`] for invalid stored revisions.
    #[must_use = "the billing snapshot must be inspected"]
    pub fn snapshot(&mut self, session_id: &str) -> Result<BillingSnapshot, BillingError> {
        let session = self.session_totals(session_id)?;
        let global = self.global_totals()?;
        let session_rows = self.store.usage_rows_for_session(session_id)?;
        Ok(BillingSnapshot {
            session,
            global,
            session_rows,
        })
    }
}

// ---------------------------------------------------------------------------
// Internal helpers
// ---------------------------------------------------------------------------

enum TransactionOutcome {
    Inserted {
        session_revision: i64,
        global_revision: i64,
    },
    Duplicate,
}

fn ensure_billing_schema(tx: &Transaction<'_>) -> Result<(), SqliteError> {
    tx.execute_batch(BILLING_SCHEMA_SQL)?;
    Ok(())
}

fn session_scope(session_id: &str) -> String {
    format!("session:{session_id}")
}

fn fetch_revision(tx: &Transaction<'_>, scope: &str) -> Result<i64, SqliteError> {
    let revision = tx
        .query_row(
            "SELECT revision FROM billing_revisions WHERE scope = ?1",
            params![scope],
            |row| row.get(0),
        )
        .optional()?;
    Ok(revision.unwrap_or(0))
}

fn bump_revision(tx: &Transaction<'_>, scope: &str) -> Result<i64, SqliteError> {
    tx.execute(
        "INSERT INTO billing_revisions (scope, revision) VALUES (?1, 1) \
         ON CONFLICT(scope) DO UPDATE SET revision = billing_revisions.revision + 1",
        params![scope],
    )?;
    fetch_revision(tx, scope)
}

fn revision_value(value: i64) -> Result<u64, BillingError> {
    u64::try_from(value).map_err(|_| BillingError::InvalidStoredValue {
        reason: format!("revision {value} is negative"),
    })
}

fn validate_request(request: &BillingRequest) -> Result<(), BillingError> {
    for (field, value) in [
        ("request_id", request.request_id.as_str()),
        ("run_id", request.run_id.as_str()),
        ("session_id", request.session_id.as_str()),
        ("provider", request.provider.as_str()),
        ("model", request.model.as_str()),
    ] {
        if value.is_empty() {
            return Err(BillingError::InvalidRequest {
                reason: format!("{field} must not be empty"),
            });
        }
    }
    if request.prompt_tokens < 0 || request.completion_tokens < 0 || request.total_tokens < 0 {
        return Err(BillingError::InvalidRequest {
            reason: "token counts must be non-negative".to_owned(),
        });
    }
    serde_json::from_str::<serde_json::Value>(&request.raw_usage_json).map_err(|err| {
        BillingError::InvalidRequest {
            reason: format!("raw_usage_json is not valid JSON: {err}"),
        }
    })?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::{
        BillingRequest, BillingService, CostBasis, ModelPricing, RecordOutcome, RestoreInvariance,
        check_restore_invariance, priced_cost,
    };
    use crate::db::{BilledTotals, SqliteError, UsageSource};

    const PROMPT: &str = "openrouter";
    const MODEL: &str = "test-model";
    const OCCURRED_AT: i64 = 1_700_000_000;

    fn base_request(
        request_id: &str,
        run_id: &str,
        session_id: &str,
        prompt_tokens: i64,
        completion_tokens: i64,
    ) -> BillingRequest {
        let total_tokens = prompt_tokens + completion_tokens;
        BillingRequest {
            request_id: request_id.to_owned(),
            run_id: run_id.to_owned(),
            session_id: session_id.to_owned(),
            provider: PROMPT.to_owned(),
            model: MODEL.to_owned(),
            prompt_tokens,
            completion_tokens,
            total_tokens,
            occurred_at: OCCURRED_AT,
            raw_usage_json: format!(
                r#"{{"prompt_tokens":{prompt_tokens},"completion_tokens":{completion_tokens},"total_tokens":{total_tokens}}}"#
            ),
            source: UsageSource::Provider,
            pricing: Some(ModelPricing::new(1_000_000, 2_000_000)),
        }
    }

    fn open_service() -> Result<BillingService, String> {
        BillingService::open_in_memory().map_err(|err| err.to_string())
    }

    fn record(
        service: &mut BillingService,
        request: &BillingRequest,
    ) -> Result<RecordOutcome, String> {
        service
            .record_request(request)
            .map_err(|err| err.to_string())
    }

    #[test]
    fn duplicate_request_id_is_idempotent() -> Result<(), String> {
        let mut service = open_service()?;
        let request = base_request("req-1", "run-1", "sess-a", 100, 50);
        match record(&mut service, &request)? {
            RecordOutcome::Inserted {
                request_id,
                cost,
                session_revision,
                global_revision,
            } => {
                assert_eq!(request_id, "req-1");
                assert_eq!(cost.cost_usd_micros, 200);
                assert!(!cost.explicit_zero());
                assert_eq!(session_revision, 1);
                assert_eq!(global_revision, 1);
            }
            RecordOutcome::Duplicate { .. } => {
                return Err("first record must insert a row".to_owned());
            }
        }
        let before_session = service
            .session_totals("sess-a")
            .map_err(|err| err.to_string())?;
        let before_global = service.global_totals().map_err(|err| err.to_string())?;
        let before_snapshot = service.snapshot("sess-a").map_err(|err| err.to_string())?;
        match record(&mut service, &request)? {
            RecordOutcome::Duplicate { request_id } => assert_eq!(request_id, "req-1"),
            RecordOutcome::Inserted { .. } => {
                return Err("duplicate request must not insert another row".to_owned());
            }
        }
        assert_eq!(
            service
                .session_totals("sess-a")
                .map_err(|err| err.to_string())?,
            before_session
        );
        assert_eq!(
            service.global_totals().map_err(|err| err.to_string())?,
            before_global
        );
        let after_snapshot = service.snapshot("sess-a").map_err(|err| err.to_string())?;
        assert_eq!(after_snapshot, before_snapshot);
        assert_eq!(after_snapshot.session_rows.len(), 1);
        Ok(())
    }

    #[test]
    fn triggers_reject_update_and_delete_on_billed_usage() -> Result<(), String> {
        let mut service = open_service()?;
        record(
            &mut service,
            &base_request("req-1", "run-1", "sess-a", 100, 50),
        )?;
        let update = service.store.with_immediate_transaction(|tx| {
            tx.execute(
                "UPDATE billed_usage SET prompt_tokens = 999 WHERE request_id = 'req-1'",
                [],
            )?;
            Ok(())
        });
        match update {
            Err(SqliteError::Sqlite(err)) => {
                assert!(err.to_string().contains("append-only"));
            }
            Err(other) => return Err(format!("unexpected update error: {other}")),
            Ok(()) => return Err("UPDATE on billed_usage must be rejected".to_owned()),
        }
        let delete = service.store.with_immediate_transaction(|tx| {
            tx.execute("DELETE FROM billed_usage WHERE request_id = 'req-1'", [])?;
            Ok(())
        });
        match delete {
            Err(SqliteError::Sqlite(err)) => {
                assert!(err.to_string().contains("append-only"));
            }
            Err(other) => return Err(format!("unexpected delete error: {other}")),
            Ok(()) => return Err("DELETE on billed_usage must be rejected".to_owned()),
        }
        let snapshot = service.snapshot("sess-a").map_err(|err| err.to_string())?;
        let row = snapshot
            .session_rows
            .first()
            .ok_or_else(|| "expected persisted ledger row".to_owned())?;
        assert_eq!(row.prompt_tokens, 100);
        Ok(())
    }

    #[test]
    fn session_and_global_aggregates_sum_rows_across_sessions() -> Result<(), String> {
        let mut service = open_service()?;
        let entries = [
            ("req-1", "run-1", "sess-a", 100, 20),
            ("req-2", "run-1", "sess-a", 50, 10),
            ("req-3", "run-2", "sess-b", 7, 3),
            ("req-4", "run-2", "sess-b", 1, 1),
        ];
        for (request_id, run_id, session_id, prompt, completion) in entries {
            record(
                &mut service,
                &base_request(request_id, run_id, session_id, prompt, completion),
            )?;
        }
        let session_a = service
            .session_totals("sess-a")
            .map_err(|err| err.to_string())?;
        assert_eq!(
            session_a.totals,
            BilledTotals {
                request_count: 2,
                prompt_tokens: 150,
                completion_tokens: 30,
                total_tokens: 180,
                cost_usd_micros: 210,
            }
        );
        assert_eq!(session_a.session_id, "sess-a");
        let session_b = service
            .session_totals("sess-b")
            .map_err(|err| err.to_string())?;
        assert_eq!(
            session_b.totals,
            BilledTotals {
                request_count: 2,
                prompt_tokens: 8,
                completion_tokens: 4,
                total_tokens: 12,
                cost_usd_micros: 16,
            }
        );
        let global = service.global_totals().map_err(|err| err.to_string())?;
        assert_eq!(
            global.totals,
            BilledTotals {
                request_count: 4,
                prompt_tokens: 158,
                completion_tokens: 34,
                total_tokens: 192,
                cost_usd_micros: 226,
            }
        );
        let empty = service
            .session_totals("sess-none")
            .map_err(|err| err.to_string())?;
        assert_eq!(empty.totals.request_count, 0);
        assert_eq!(empty.revision, 0);
        Ok(())
    }

    #[test]
    fn revisions_bump_only_for_new_inserts() -> Result<(), String> {
        let mut service = open_service()?;
        let first = base_request("req-1", "run-1", "sess-a", 10, 5);
        match record(&mut service, &first)? {
            RecordOutcome::Inserted {
                session_revision,
                global_revision,
                ..
            } => {
                assert_eq!(session_revision, 1);
                assert_eq!(global_revision, 1);
            }
            RecordOutcome::Duplicate { .. } => {
                return Err("first insert must not be a duplicate".to_owned());
            }
        }
        assert_eq!(
            service
                .session_totals("sess-a")
                .map_err(|err| err.to_string())?
                .revision,
            1
        );
        assert_eq!(
            service
                .global_totals()
                .map_err(|err| err.to_string())?
                .revision,
            1
        );
        match record(&mut service, &first)? {
            RecordOutcome::Duplicate { .. } => {}
            RecordOutcome::Inserted { .. } => {
                return Err("duplicate must return duplicate outcome".to_owned());
            }
        }
        assert_eq!(
            service
                .session_totals("sess-a")
                .map_err(|err| err.to_string())?
                .revision,
            1
        );
        let second = base_request("req-2", "run-2", "sess-b", 20, 10);
        match record(&mut service, &second)? {
            RecordOutcome::Inserted {
                session_revision,
                global_revision,
                ..
            } => {
                assert_eq!(session_revision, 1);
                assert_eq!(global_revision, 2);
            }
            RecordOutcome::Duplicate { .. } => {
                return Err("second distinct request must insert".to_owned());
            }
        }
        assert_eq!(
            service
                .session_totals("sess-a")
                .map_err(|err| err.to_string())?
                .revision,
            1
        );
        assert_eq!(
            service
                .session_totals("sess-b")
                .map_err(|err| err.to_string())?
                .revision,
            1
        );
        assert_eq!(
            service
                .global_totals()
                .map_err(|err| err.to_string())?
                .revision,
            2
        );
        let mut invalid = base_request("req-invalid", "run-3", "sess-b", 1, 1);
        invalid.prompt_tokens = -1;
        assert!(record(&mut service, &invalid).is_err());
        assert_eq!(
            service
                .session_totals("sess-b")
                .map_err(|err| err.to_string())?
                .revision,
            1
        );
        assert_eq!(
            service
                .global_totals()
                .map_err(|err| err.to_string())?
                .revision,
            2
        );
        Ok(())
    }

    #[test]
    fn estimated_usage_records_source_and_explicit_zero_flag() -> Result<(), String> {
        let mut service = open_service()?;
        let mut request = base_request("req-est", "run-est", "sess-est", 300, 100);
        request.source = UsageSource::Estimated;
        request.pricing = None;
        request.raw_usage_json =
            r#"{"estimated":true,"prompt_tokens":300,"completion_tokens":100}"#.to_owned();
        match record(&mut service, &request)? {
            RecordOutcome::Inserted { cost, .. } => {
                assert_eq!(cost.cost_usd_micros, 0);
                assert!(cost.explicit_zero());
                assert!(cost.estimated());
                assert_eq!(cost.basis, CostBasis::MissingPricingExplicitZero);
            }
            RecordOutcome::Duplicate { .. } => {
                return Err("estimated usage must be inserted".to_owned());
            }
        }
        let snapshot = service
            .snapshot("sess-est")
            .map_err(|err| err.to_string())?;
        let row = snapshot
            .session_rows
            .first()
            .ok_or_else(|| "missing estimated ledger row".to_owned())?;
        assert_eq!(row.source, UsageSource::Estimated);
        assert_eq!(row.cost_usd_micros, 0);
        assert_eq!(row.raw_usage_json, request.raw_usage_json);
        assert_eq!(row.prompt_tokens, 300);
        assert_eq!(row.completion_tokens, 100);
        Ok(())
    }

    #[test]
    fn retry_requests_with_distinct_ids_are_both_counted() -> Result<(), String> {
        let mut service = open_service()?;
        let first = base_request("req-attempt-1", "run-1", "sess-a", 10, 5);
        let retry = base_request("req-attempt-2", "run-1", "sess-a", 10, 5);
        record(&mut service, &first)?;
        record(&mut service, &retry)?;
        let snapshot = service.snapshot("sess-a").map_err(|err| err.to_string())?;
        assert_eq!(snapshot.session_rows.len(), 2);
        assert_eq!(snapshot.session.totals.request_count, 2);
        assert_eq!(snapshot.session.totals.prompt_tokens, 20);
        assert_eq!(snapshot.session.totals.completion_tokens, 10);
        assert_eq!(snapshot.session.totals.total_tokens, 30);
        assert_eq!(snapshot.session.totals.cost_usd_micros, 40);
        assert_eq!(snapshot.session.revision, 2);
        Ok(())
    }

    #[test]
    fn restore_invariance_and_new_run_after_restore() -> Result<(), String> {
        let mut service = open_service()?;
        record(
            &mut service,
            &base_request("req-1", "run-1", "sess-a", 100, 50),
        )?;
        record(
            &mut service,
            &base_request("req-2", "run-1", "sess-a", 10, 5),
        )?;
        record(
            &mut service,
            &base_request("req-3", "run-2", "sess-b", 7, 3),
        )?;
        let before = service.snapshot("sess-a").map_err(|err| err.to_string())?;
        let before_global = service.global_totals().map_err(|err| err.to_string())?;
        // Checkpoint restore rewrites non-billing domain tables only; the ledger is untouched.
        service
            .store
            .with_immediate_transaction(|tx| {
                tx.execute_batch(
                    "DELETE FROM workspace_leases; \
                     DELETE FROM attempt_records; \
                     DELETE FROM recovery_transactions;",
                )?;
                Ok(())
            })
            .map_err(|err| err.to_string())?;
        let after = service.snapshot("sess-a").map_err(|err| err.to_string())?;
        assert_eq!(before, after);
        assert_eq!(
            service.global_totals().map_err(|err| err.to_string())?,
            before_global
        );
        match check_restore_invariance(&before, &after) {
            RestoreInvariance::Invariant => {}
            RestoreInvariance::Violated { differences } => {
                return Err(format!("restore changed billing state: {differences:?}"));
            }
        }
        let appended = base_request("req-4", "run-new", "sess-a", 40, 10);
        match record(&mut service, &appended)? {
            RecordOutcome::Inserted {
                session_revision,
                global_revision,
                ..
            } => {
                assert_eq!(session_revision, after.session.revision + 1);
                assert_eq!(global_revision, after.global.revision + 1);
            }
            RecordOutcome::Duplicate { .. } => {
                return Err("new run after restore must append normally".to_owned());
            }
        }
        let final_snapshot = service.snapshot("sess-a").map_err(|err| err.to_string())?;
        assert_eq!(
            final_snapshot.session_rows.len(),
            after.session_rows.len() + 1
        );
        assert_eq!(
            final_snapshot.session.totals.request_count,
            after.session.totals.request_count + 1
        );
        assert_eq!(
            final_snapshot.session.totals.prompt_tokens,
            after.session.totals.prompt_tokens + 40
        );
        assert_eq!(
            final_snapshot.session.totals.cost_usd_micros,
            after.session.totals.cost_usd_micros + 60
        );
        assert_eq!(
            final_snapshot.global.totals.request_count,
            after.global.totals.request_count + 1
        );
        assert_eq!(final_snapshot.global.revision, after.global.revision + 1);
        Ok(())
    }

    #[test]
    fn priced_cost_rounds_and_missing_pricing_is_explicit_zero() -> Result<(), String> {
        let pricing = ModelPricing::new(3_000_000, 15_000_000);
        let priced = priced_cost(Some(&pricing), 1_000, 500).map_err(|err| err.to_string())?;
        assert_eq!(priced.cost_usd_micros, 10_500);
        assert_eq!(priced.basis, CostBasis::Priced);
        assert!(!priced.explicit_zero());
        assert!(!priced.estimated());
        let rounded = pricing
            .cost_for_tokens(1, 0)
            .map_err(|err| err.to_string())?;
        assert_eq!(rounded.cost_usd_micros, 3);
        let half = ModelPricing::new(1_500_000, 0);
        let half_cost = priced_cost(Some(&half), 1, 0).map_err(|err| err.to_string())?;
        assert_eq!(half_cost.cost_usd_micros, 2);
        let missing = priced_cost(None, 1_000, 500).map_err(|err| err.to_string())?;
        assert_eq!(missing.cost_usd_micros, 0);
        assert!(missing.explicit_zero());
        assert!(missing.estimated());
        assert!(priced_cost(None, -1, 0).is_err());
        assert!(ModelPricing::new(-1, 0).cost_for_tokens(1, 0).is_err());
        Ok(())
    }
}
