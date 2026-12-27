use rusqlite::{OptionalExtension, Transaction, params};

use crate::db::SqliteError;

use super::error::BillingError;
use super::types::BillingRequest;

/// Scope key used for the global aggregate revision.
pub(super) const GLOBAL_SCOPE: &str = "global";

/// Schema for this module's aggregate revision table.
const BILLING_SCHEMA_SQL: &str = "
CREATE TABLE IF NOT EXISTS billing_revisions (
    scope TEXT PRIMARY KEY,
    revision INTEGER NOT NULL CHECK (revision >= 0)
);
";

pub(super) enum TransactionOutcome {
    Inserted {
        session_revision: i64,
        global_revision: i64,
    },
    Duplicate,
}

pub(super) fn ensure_billing_schema(tx: &Transaction<'_>) -> Result<(), SqliteError> {
    tx.execute_batch(BILLING_SCHEMA_SQL)?;
    Ok(())
}

pub(super) fn session_scope(session_id: &str) -> String {
    format!("session:{session_id}")
}

pub(super) fn fetch_revision(tx: &Transaction<'_>, scope: &str) -> Result<i64, SqliteError> {
    let revision = tx
        .query_row(
            "SELECT revision FROM billing_revisions WHERE scope = ?1",
            params![scope],
            |row| row.get(0),
        )
        .optional()?;
    Ok(revision.unwrap_or(0))
}

pub(super) fn bump_revision(tx: &Transaction<'_>, scope: &str) -> Result<i64, SqliteError> {
    tx.execute(
        "INSERT INTO billing_revisions (scope, revision) VALUES (?1, 1) \
         ON CONFLICT(scope) DO UPDATE SET revision = billing_revisions.revision + 1",
        params![scope],
    )?;
    fetch_revision(tx, scope)
}

pub(super) fn revision_value(value: i64) -> Result<u64, BillingError> {
    u64::try_from(value).map_err(|_| BillingError::InvalidStoredValue {
        reason: format!("revision {value} is negative"),
    })
}

pub(super) fn validate_request(request: &BillingRequest) -> Result<(), BillingError> {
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
