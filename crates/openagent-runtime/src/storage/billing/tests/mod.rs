mod invariance;

use super::{BillingRequest, BillingService, ModelPricing, RecordOutcome};
use crate::db::{BilledTotals, SqliteError, UsageSource};

const PROMPT: &str = "openrouter";
const MODEL: &str = "test-model";
const OCCURRED_AT: i64 = 1_700_000_000;

pub(super) fn base_request(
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

pub(super) fn open_service() -> Result<BillingService, String> {
    BillingService::open_in_memory().map_err(|err| err.to_string())
}

pub(super) fn record(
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
