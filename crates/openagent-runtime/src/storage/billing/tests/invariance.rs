use super::super::{
    CostBasis, ModelPricing, RecordOutcome, RestoreInvariance, check_restore_invariance,
    priced_cost,
};
use super::{base_request, open_service, record};
use crate::db::UsageSource;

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
