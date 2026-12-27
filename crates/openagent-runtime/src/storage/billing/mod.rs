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

mod error;
mod pricing;
mod schema;
mod types;

use std::path::Path;

use rusqlite::params;

use crate::db::{BilledUsage, SqliteStore};

pub use error::BillingError;
pub use pricing::{CostBasis, ModelPricing, PricedCost, priced_cost};
use schema::{
    GLOBAL_SCOPE, TransactionOutcome, bump_revision, ensure_billing_schema, fetch_revision,
    revision_value, session_scope, validate_request,
};
pub use types::{
    BillingRequest, BillingSnapshot, GlobalBilling, RecordOutcome, RestoreInvariance,
    SessionBilling, check_restore_invariance,
};

/// Append-only billing service wrapping the `SQLite` authority store.
pub struct BillingService {
    pub(super) store: SqliteStore,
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

#[cfg(test)]
mod tests;
