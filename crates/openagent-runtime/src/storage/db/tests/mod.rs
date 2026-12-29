mod attempt_claims;
mod attempts_billing_recovery;
mod migration_v4;
mod schema_and_leases;
mod writer_and_reconcile;

use super::{
    APP_SCHEMA_VERSION, AttemptRecord, AttemptState, BilledUsage, Db, LeaseOwner, LeaseRequest,
    LeaseState, LivenessEvidence, RecoveryTransaction, RecoveryTxnState, RetryClass, SqliteError,
    UsageSource,
    migrations::{MIGRATIONS, SCHEMA_MIGRATIONS_SQL, migration_checksum},
};
use rusqlite::Connection;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

pub(super) struct TempDbDir {
    root: PathBuf,
}

impl TempDbDir {
    fn new(label: &str) -> Result<Self, SqliteError> {
        let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |duration| duration.as_nanos());
        let root = std::env::temp_dir().join(format!(
            "openagent-db-{label}-{}-{stamp}-{seq}",
            std::process::id()
        ));
        fs::create_dir_all(&root)?;
        Ok(Self { root })
    }

    fn file_path(&self) -> PathBuf {
        self.root.join("authority.sqlite")
    }
}

impl Drop for TempDbDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

pub(super) fn open_temp(label: &str) -> Result<(TempDbDir, Db), SqliteError> {
    let dir = TempDbDir::new(label)?;
    let db = Db::open(dir.file_path())?;
    Ok((dir, db))
}

pub(super) fn test_failure(reason: &str) -> SqliteError {
    SqliteError::MigrationHistoryCorrupt {
        reason: reason.to_owned(),
    }
}

pub(super) fn owner(session: &str, run: Option<&str>, pid: u32, boot: &str) -> LeaseOwner {
    LeaseOwner {
        session_id: session.to_owned(),
        run_id: run.map(str::to_owned),
        process_id: pid,
        boot_id: boot.to_owned(),
    }
}

pub(super) fn request(
    lease_id: &str,
    workspace_id: &str,
    lease_owner: &LeaseOwner,
) -> LeaseRequest {
    LeaseRequest {
        lease_id: lease_id.to_owned(),
        workspace_id: workspace_id.to_owned(),
        owner: lease_owner.clone(),
    }
}

pub(super) fn attempt(
    attempt_id: &str,
    run_id: &str,
    class: RetryClass,
    now_ts: i64,
) -> AttemptRecord {
    AttemptRecord {
        attempt_id: attempt_id.to_owned(),
        run_id: run_id.to_owned(),
        agent_scope: "main".to_owned(),
        logical_turn_id: None,
        tool_call_id: Some(format!("tc-{attempt_id}")),
        attempt_seq: 1,
        is_latest: true,
        claim_owner: None,
        claimed_at: None,
        target: "bash".to_owned(),
        class,
        state: AttemptState::Prepared,
        dispatch_count: 0,
        idempotency_key: None,
        outcome_status: None,
        created_at: now_ts,
        updated_at: now_ts,
    }
}

pub(super) fn billed(
    request_id: &str,
    run_id: &str,
    session_id: &str,
    prompt_tokens: i64,
    completion_tokens: i64,
    cost_usd_micros: i64,
) -> BilledUsage {
    BilledUsage {
        request_id: request_id.to_owned(),
        run_id: run_id.to_owned(),
        session_id: session_id.to_owned(),
        provider: "openrouter".to_owned(),
        model: "test-model".to_owned(),
        prompt_tokens,
        completion_tokens,
        total_tokens: prompt_tokens + completion_tokens,
        cost_usd_micros,
        source: UsageSource::Provider,
        occurred_at: 500,
        raw_usage_json: format!(
            r#"{{"prompt_tokens":{prompt_tokens},"completion_tokens":{completion_tokens}}}"#
        ),
    }
}

pub(super) fn recovery_txn(txn_id: &str) -> RecoveryTransaction {
    RecoveryTransaction {
        txn_id: txn_id.to_owned(),
        kind: "apply_review".to_owned(),
        state: RecoveryTxnState::Prepared,
        manifest_json: r#"{"files":[]}"#.to_owned(),
        created_at: 100,
        updated_at: 100,
    }
}
