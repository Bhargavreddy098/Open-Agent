use super::{
    BilledTotals, BilledUsage, OptionalExtension, Row, SqliteError, SqliteStore, UsageSource,
    conversion_err, params,
};

// ---------------------------------------------------------------------------
// Billed usage
// ---------------------------------------------------------------------------

const BILLING_SELECT: &str = "SELECT request_id, run_id, session_id, provider, model, \
    prompt_tokens, completion_tokens, total_tokens, cost_usd_micros, source, occurred_at, \
    raw_usage_json FROM billed_usage";

fn billing_from_row(row: &Row<'_>) -> rusqlite::Result<BilledUsage> {
    let source_text: String = row.get(9)?;
    let source = UsageSource::parse(&source_text).map_err(|err| conversion_err(9, err))?;
    Ok(BilledUsage {
        request_id: row.get(0)?,
        run_id: row.get(1)?,
        session_id: row.get(2)?,
        provider: row.get(3)?,
        model: row.get(4)?,
        prompt_tokens: row.get(5)?,
        completion_tokens: row.get(6)?,
        total_tokens: row.get(7)?,
        cost_usd_micros: row.get(8)?,
        source,
        occurred_at: row.get(10)?,
        raw_usage_json: row.get(11)?,
    })
}

fn validate_billed_usage(usage: &BilledUsage) -> Result<(), SqliteError> {
    for (field, value) in [
        ("request_id", usage.request_id.as_str()),
        ("run_id", usage.run_id.as_str()),
        ("session_id", usage.session_id.as_str()),
        ("provider", usage.provider.as_str()),
        ("model", usage.model.as_str()),
    ] {
        if value.is_empty() {
            return Err(SqliteError::InvalidBilledUsage {
                reason: format!("{field} must not be empty"),
            });
        }
    }
    if usage.prompt_tokens < 0 || usage.completion_tokens < 0 || usage.total_tokens < 0 {
        return Err(SqliteError::InvalidBilledUsage {
            reason: "token counts must be non-negative".to_owned(),
        });
    }
    if usage.cost_usd_micros < 0 {
        return Err(SqliteError::InvalidBilledUsage {
            reason: "cost must be non-negative".to_owned(),
        });
    }
    serde_json::from_str::<serde_json::Value>(&usage.raw_usage_json).map_err(|err| {
        SqliteError::InvalidBilledUsage {
            reason: format!("raw_usage_json is not valid JSON: {err}"),
        }
    })?;
    Ok(())
}

fn totals_from_row(row: &Row<'_>) -> rusqlite::Result<BilledTotals> {
    Ok(BilledTotals {
        request_count: row.get(0)?,
        prompt_tokens: row.get(1)?,
        completion_tokens: row.get(2)?,
        total_tokens: row.get(3)?,
        cost_usd_micros: row.get(4)?,
    })
}

impl SqliteStore {
    /// Append a billed usage row. Duplicate `request_id` inserts are ignored idempotently and
    /// return `Ok(false)`; a first insert returns `Ok(true)`.
    ///
    /// # Errors
    ///
    /// Returns [`SqliteError::InvalidBilledUsage`] when fields are invalid or `raw_usage_json`
    /// is not valid JSON, or a `SQLite` error.
    pub fn insert_billed_usage(&mut self, usage: &BilledUsage) -> Result<bool, SqliteError> {
        validate_billed_usage(usage)?;
        let changed = self.conn.execute(
            "INSERT OR IGNORE INTO billed_usage (request_id, run_id, session_id, provider, model, \
             prompt_tokens, completion_tokens, total_tokens, cost_usd_micros, source, occurred_at, \
             raw_usage_json) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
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
        Ok(changed == 1)
    }

    /// Look up a billed usage row by request ID.
    ///
    /// # Errors
    ///
    /// Returns a `SQLite` or row conversion error.
    pub fn usage_for_request(&self, request_id: &str) -> Result<Option<BilledUsage>, SqliteError> {
        let sql = format!("{BILLING_SELECT} WHERE request_id = ?1");
        Ok(self
            .conn
            .query_row(&sql, params![request_id], billing_from_row)
            .optional()?)
    }

    /// List ledger rows for a session in occurrence order.
    ///
    /// # Errors
    ///
    /// Returns a `SQLite` or row conversion error.
    pub fn usage_rows_for_session(
        &self,
        session_id: &str,
    ) -> Result<Vec<BilledUsage>, SqliteError> {
        let sql = format!(
            "{BILLING_SELECT} WHERE session_id = ?1 ORDER BY occurred_at ASC, request_id ASC"
        );
        let mut statement = self.conn.prepare(&sql)?;
        let rows = statement.query_map(params![session_id], billing_from_row)?;
        let mut usage = Vec::new();
        for row in rows {
            usage.push(row?);
        }
        Ok(usage)
    }

    /// Derive billed totals for a session directly from the append-only ledger.
    ///
    /// # Errors
    ///
    /// Returns a `SQLite` error.
    pub fn usage_totals_for_session(&self, session_id: &str) -> Result<BilledTotals, SqliteError> {
        Ok(self.conn.query_row(
            "SELECT COUNT(*), COALESCE(SUM(prompt_tokens), 0), \
             COALESCE(SUM(completion_tokens), 0), COALESCE(SUM(total_tokens), 0), \
             COALESCE(SUM(cost_usd_micros), 0) FROM billed_usage WHERE session_id = ?1",
            params![session_id],
            totals_from_row,
        )?)
    }

    /// Derive global billed totals directly from the append-only ledger.
    ///
    /// # Errors
    ///
    /// Returns a `SQLite` error.
    pub fn usage_totals_global(&self) -> Result<BilledTotals, SqliteError> {
        Ok(self.conn.query_row(
            "SELECT COUNT(*), COALESCE(SUM(prompt_tokens), 0), \
             COALESCE(SUM(completion_tokens), 0), COALESCE(SUM(total_tokens), 0), \
             COALESCE(SUM(cost_usd_micros), 0) FROM billed_usage",
            [],
            totals_from_row,
        )?)
    }
}
