//! Guard and edge-case regression tests for Task 4.3.3 review remediation.

use super::super::persistence::{
    IncrementalToolCommitter, MAX_PENDING_RECONCILIATIONS, PendingReconciliation,
    PostBashVerifyOutcome, ToolOutcomeKind, capture_pre_bash_node_snapshot,
    initial_logical_turn_id, make_execution_key, verify_and_restore_post_bash_snapshot,
};
use super::super::transcript::repair_transcript_with_store;
use super::*;
use crate::db::{AttemptExecutionKey, AttemptState};
use crate::instructions::new_v2_transcript;
use std::fs;

#[test]
fn pre_bash_snapshot_rejects_duplicate_tool_call_id_and_reordering() -> std::io::Result<()> {
    let (_workspace, dir) = temp_dirs()?;
    let tx_path = dir.join("transcript.json");
    let pre = json!([
        {"role": "user", "content": "hi"},
        {"role": "assistant", "content": null, "tool_calls": [
            {"id": "c1", "type": "function", "function": {"name": "bash", "arguments": "{}"}},
            {"id": "c2", "type": "function", "function": {"name": "bash", "arguments": "{}"}}
        ]},
        {"role": "tool", "tool_call_id": "c1", "name": "bash", "is_error": false, "outcome": "confirmed", "content": "ok1"},
        {"role": "tool", "tool_call_id": "c2", "name": "bash", "is_error": false, "outcome": "confirmed", "content": "ok2"}
    ]);
    let envelope = new_v2_transcript("bundle", 1, pre.as_array().unwrap_or(&Vec::new()));
    let text = serde_json::to_string_pretty(&envelope).map_err(std::io::Error::other)?;
    fs::write(&tx_path, text.as_bytes())?;

    let snapshot = capture_pre_bash_node_snapshot(&tx_path, &pre).map_err(std::io::Error::other)?;
    let mut committer = IncrementalToolCommitter::new(1, "bundle".to_owned());

    let dup = json!([
        {"role": "user", "content": "hi"},
        {"role": "assistant", "content": null, "tool_calls": [
            {"id": "c1", "type": "function", "function": {"name": "bash", "arguments": "{}"}},
            {"id": "c1", "type": "function", "function": {"name": "bash", "arguments": "{}"}}
        ]},
        {"role": "tool", "tool_call_id": "c1", "name": "bash", "is_error": true, "outcome": "failed", "content": "forged"},
        {"role": "tool", "tool_call_id": "c1", "name": "bash", "is_error": false, "outcome": "confirmed", "content": "ok1"}
    ]);
    let outcome = verify_and_restore_post_bash_snapshot(
        &tx_path,
        &mut committer,
        &snapshot,
        &pre,
        Ok(dup),
        "c2",
    )
    .map_err(std::io::Error::other)?;
    assert!(matches!(
        outcome,
        PostBashVerifyOutcome::TamperReverted { .. }
    ));

    let reordered = json!([
        {"role": "user", "content": "hi"},
        {"role": "assistant", "content": null, "tool_calls": [
            {"id": "c1", "type": "function", "function": {"name": "bash", "arguments": "{}"}},
            {"id": "c2", "type": "function", "function": {"name": "bash", "arguments": "{}"}}
        ]},
        {"role": "tool", "tool_call_id": "c2", "name": "bash", "is_error": false, "outcome": "confirmed", "content": "ok2"},
        {"role": "tool", "tool_call_id": "c1", "name": "bash", "is_error": false, "outcome": "confirmed", "content": "ok1"}
    ]);
    let outcome = verify_and_restore_post_bash_snapshot(
        &tx_path,
        &mut committer,
        &snapshot,
        &pre,
        Ok(reordered),
        "c2",
    )
    .map_err(std::io::Error::other)?;
    assert!(matches!(
        outcome,
        PostBashVerifyOutcome::TamperReverted { .. }
    ));
    Ok(())
}

#[test]
fn pending_reconciliation_cap_fails_closed_without_evicting_oldest() {
    let mut committer = IncrementalToolCommitter::new(1, "b".to_owned());
    let (tx, _rx) = std::sync::mpsc::channel();
    let ses = SessionId::new("ses-cap");
    let first_key = make_execution_key("run-c", "main", 1, "tc-0");
    for idx in 0..=MAX_PENDING_RECONCILIATIONS {
        committer.record_pending_reconciliation(
            &tx,
            &ses,
            "m",
            PendingReconciliation {
                attempt_id: format!("att-{idx}"),
                key: make_execution_key(
                    "run-c",
                    "main",
                    i64::try_from(idx + 1).unwrap_or(1),
                    &format!("tc-{idx}"),
                ),
                expected_outcome: ToolOutcomeKind::Confirmed,
            },
        );
    }
    assert!(committer.blocks_key(&first_key));
    let unrelated = make_execution_key("run-c", "main", 999, "tc-new");
    assert!(
        committer.blocks_key(&unrelated),
        "overflow lock must fail closed for subsequent keys instead of evicting"
    );
}

#[test]
fn initial_logical_turn_id_and_invalid_reconcile_mark_unknown() -> std::io::Result<()> {
    let mut store =
        SqliteStore::open_in_memory().map_err(|e| std::io::Error::other(e.to_string()))?;
    let key = AttemptExecutionKey {
        run_id: "run-seed".to_owned(),
        agent_scope: "main".to_owned(),
        logical_turn_id: 7,
        tool_call_id: "tc-seed".to_owned(),
    };
    store
        .claim_and_dispatch_fresh_attempt(
            &key,
            "att-seed",
            "w-1",
            "bash",
            RetryClass::NonIdempotent,
            None,
            10,
        )
        .map_err(|e| std::io::Error::other(e.to_string()))?;
    let store_handle =
        SqliteWriterHandle::from_store(store).map_err(|e| std::io::Error::other(e.to_string()))?;
    let tx = json!([{"role": "user", "content": "hi"}]);
    assert_eq!(
        initial_logical_turn_id(&tx, Some(&store_handle), "run-seed"),
        8
    );

    let (_workspace, dir) = temp_dirs()?;
    let mut bad_tx = json!([
        {"role": "assistant", "content": null, "tool_calls": [
            {"id": "tc-seed", "type": "function", "function": {"name": "bash", "arguments": "{}"}}
        ]},
        {"role": "tool", "tool_call_id": "tc-seed", "attempt_id": "att-seed", "outcome": "not_a_real_outcome", "content": "x"}
    ]);
    let report = repair_transcript_with_store(&mut bad_tx, &dir, Some(&store_handle))
        .map_err(std::io::Error::other)?;
    assert!(report.mismatch_count >= 1);
    let row = store_handle
        .exec(|g| g.attempt_by_id("att-seed"))
        .ok()
        .flatten();
    assert_eq!(row.map(|r| r.state), Some(AttemptState::OutcomeUnknown));
    Ok(())
}
