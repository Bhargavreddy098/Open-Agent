use super::*;
use openagent_protocol::{
    AgentExecutionState, MessageId, PermissionId, PermissionRequest, RunUsage, SessionId,
    ToolCallCategory, ToolCallId, ToolCallRecord, ToolStatus,
};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

fn env() -> RunEnvelope<()> {
    RunEnvelope::new("sess-1", "run-1", 7, ())
}

fn make_tool_event(id: &str, result: Option<String>) -> AgentEvent {
    AgentEvent::ToolUpdate {
        message_id: MessageId::from("msg-1"),
        record: ToolCallRecord {
            id: ToolCallId::from(id),
            name: "bash".to_owned(),
            category: ToolCallCategory::Terminal,
            args: BTreeMap::new(),
            status: ToolStatus::Completed,
            result,
            error: None,
            duration_ms: Some(12),
            exit_code: Some(0),
            diff: None,
            additions: 0,
            deletions: 0,
            server_name: None,
            retry_count: 0,
        },
    }
}

#[test]
fn bridge_coalesces_adjacent_deltas_without_reordering_tool_updates() {
    let bridge = RunEventBridge::new();
    let e = env();

    assert!(bridge.send_agent_event(
        &e,
        AgentEvent::Token {
            message_id: MessageId::from("msg-1"),
            delta: "a".to_owned(),
        },
    ));
    assert!(bridge.send_agent_event(
        &e,
        AgentEvent::Token {
            message_id: MessageId::from("msg-1"),
            delta: "b".to_owned(),
        },
    ));
    assert!(bridge.send_agent_event(&e, make_tool_event("call-1", Some("ok".to_owned()))));
    assert!(bridge.send_agent_event(
        &e,
        AgentEvent::Token {
            message_id: MessageId::from("msg-1"),
            delta: "c".to_owned(),
        },
    ));

    let batch = bridge.drain();
    assert_eq!(batch.items.len(), 3);
    assert!(matches!(
        &batch.items[0].payload,
        BridgeItem::Delta {
            message_id,
            kind: DeltaKind::Text,
            text,
            preview_truncated: false,
        } if message_id == "msg-1" && text == "ab"
    ));
    assert!(matches!(
        &batch.items[1].payload,
        BridgeItem::Control(ControlEvent::ToolUpdate(_))
    ));
    assert!(matches!(
        &batch.items[2].payload,
        BridgeItem::Delta {
            message_id,
            kind: DeltaKind::Text,
            text,
            ..
        } if message_id == "msg-1" && text == "c"
    ));
}

#[test]
fn bridge_enforces_4mib_run_and_16mib_aggregate_caps_and_sets_preview_truncated() {
    let budget = AggregateBridgeBudget::default();
    assert_eq!(budget.limit_bytes(), AGGREGATE_UI_BRIDGE_BYTES);

    let e = env();
    let b1 = RunEventBridge::with_budget(budget.clone());
    let b2 = RunEventBridge::with_budget(budget.clone());
    let b3 = RunEventBridge::with_budget(budget.clone());
    let b4 = RunEventBridge::with_budget(budget.clone());

    let chunk = "x".repeat(MAX_DELTA_COALESCE_BYTES);
    for bridge in [&b1, &b2, &b3, &b4] {
        for i in 0..80 {
            let msg_id = format!("msg-{i}");
            let _ = bridge.push_delta(&e, msg_id, DeltaKind::Text, chunk.clone());
        }
        assert!(
            bridge.retained_bytes() <= MAX_BRIDGE_BYTES,
            "single bridge exceeded 4 MiB cap: {}",
            bridge.retained_bytes()
        );
    }
    assert!(
        budget.used_bytes() <= AGGREGATE_UI_BRIDGE_BYTES,
        "aggregate budget exceeded 16 MiB cap: {}",
        budget.used_bytes()
    );
    assert!(budget.used_bytes() > 0);

    // Fifth bridge shares the saturated 16 MiB aggregate budget.
    let b5 = RunEventBridge::with_budget(budget.clone());
    let _ = b5.push_delta(&e, "msg-overflow", DeltaKind::Text, "overflow-delta");
    assert!(budget.used_bytes() <= AGGREGATE_UI_BRIDGE_BYTES);

    // Oversized ToolUpdate on a fresh bridge after freeing b1..b4.
    drop(b1);
    drop(b2);
    drop(b3);
    drop(b4);
    let drained_b5 = b5.drain();
    assert!(drained_b5.preview_truncated);
    drop(b5);
    assert_eq!(budget.used_bytes(), 0);

    let tool_bridge = RunEventBridge::with_budget(budget.clone());
    let huge_output = "y".repeat(MAX_DISPLAY_TOOL_UPDATE_BYTES * 3);
    assert!(tool_bridge.send_agent_event(&e, make_tool_event("call-big", Some(huge_output))));
    assert!(tool_bridge.send_agent_event(
        &e,
        AgentEvent::MessageEnd {
            message_id: MessageId::from("msg-1"),
            error: None,
        },
    ));
    let batch = tool_bridge.drain();
    assert!(batch.preview_truncated);
    assert_eq!(batch.items.len(), 2);
    assert!(matches!(
        &batch.items[0].payload,
        BridgeItem::Control(ControlEvent::ToolUpdate(AgentEvent::ToolUpdate {
            record,
            ..
        })) if record.result.as_ref().is_some_and(|r| r.len() <= MAX_DISPLAY_TOOL_UPDATE_BYTES)
    ));
    assert!(matches!(
        &batch.items[1].payload,
        BridgeItem::Control(ControlEvent::MessageEnd {
            message_id,
            preview_truncated: true,
        }) if message_id == "msg-1"
    ));
    assert_eq!(budget.used_bytes(), 0);
}

#[test]
fn approval_slot_and_once_terminal_bypass_full_control_queue() {
    let bridge = RunEventBridge::new();
    let e = env();

    for _ in 0..MAX_CONTROL_ITEMS {
        assert!(
            bridge.send_agent_event(&e, AgentEvent::StateChange(AgentExecutionState::Streaming))
        );
    }
    assert_eq!(bridge.control_len(), MAX_CONTROL_ITEMS);

    assert!(bridge.send_agent_event(
        &e,
        AgentEvent::PermissionNeeded {
            request: PermissionRequest {
                id: PermissionId::from("perm-1"),
                session_id: SessionId::from("sess-1"),
                tool_name: "bash".to_owned(),
                reason: "run command".to_owned(),
                suggested_rule: String::new(),
                origin: None,
                cwd: None,
                policy_generation: None,
                effective_sandbox: None,
                run_id: Some("run-1".to_owned()),
                tool_call_id: None,
                args_digest: None,
                subagent_chain: Vec::new(),
            },
        },
    ));

    assert!(bridge.send_agent_event(
        &e,
        AgentEvent::Finished {
            ok: true,
            error: None,
            session_allowed: BTreeSet::new(),
            new_permanent_rules: Vec::new(),
            run_usage: RunUsage::default(),
        },
    ));
    // Second terminal event must be rejected/ignored.
    assert!(!bridge.push_terminal(e.with_payload(TerminalEvent::Failed {
        message: "duplicate".to_owned(),
    })));

    let batch = bridge.drain();
    assert!(batch.approval.is_some());
    assert_eq!(batch.items.len(), MAX_CONTROL_ITEMS);
    assert!(matches!(
        batch.terminal,
        Some(RunEnvelope {
            payload: TerminalEvent::Finished(AgentEvent::Finished { ok: true, .. }),
            ..
        })
    ));
    // Strictly once-delivered even across drain boundaries.
    assert!(
        !bridge.push_terminal(e.with_payload(TerminalEvent::Cancelled {
            message: "after-drain".to_owned(),
        }))
    );
}

#[test]
fn bridge_close_unblocks_waiting_worker_without_deadlock() {
    let bridge = Arc::new(RunEventBridge::new());
    let e = env();
    for _ in 0..MAX_CONTROL_ITEMS {
        assert!(
            bridge.send_agent_event(&e, AgentEvent::StateChange(AgentExecutionState::Streaming))
        );
    }

    let started = Arc::new(AtomicBool::new(false));
    let finished = Arc::new(AtomicBool::new(false));
    let bridge_prod = Arc::clone(&bridge);
    let started_prod = Arc::clone(&started);
    let finished_prod = Arc::clone(&finished);

    let handle = std::thread::spawn(move || {
        started_prod.store(true, Ordering::Release);
        let pushed = bridge_prod.push_control(RunEnvelope::new(
            "sess-1",
            "run-1",
            7,
            ControlEvent::StateChange(AgentEvent::StateChange(AgentExecutionState::Completed)),
        ));
        finished_prod.store(true, Ordering::Release);
        pushed
    });

    while !started.load(Ordering::Acquire) {
        std::thread::yield_now();
    }
    std::thread::sleep(Duration::from_millis(30));
    assert!(!finished.load(Ordering::Acquire));

    let close_at = Instant::now();
    bridge.close();
    let pushed = handle.join().unwrap_or(true);
    let elapsed = close_at.elapsed();

    assert!(!pushed);
    assert!(finished.load(Ordering::Acquire));
    assert!(
        elapsed < Duration::from_millis(500),
        "blocked worker took too long to unblock: {elapsed:?}"
    );
    let batch = bridge.drain();
    assert!(batch.closed);
}

#[test]
fn imp32a_oversized_harness_notice_and_tool_strings_are_truncated_without_breaking_stream() {
    use crate::agent::{HarnessNotice, HarnessNoticeKind};

    let bridge = RunEventBridge::new();
    let e = env();
    let huge_notice = "n".repeat(MAX_BRIDGE_BYTES + 1024);
    assert!(bridge.send_agent_event(
        &e,
        AgentEvent::HarnessNotice(HarnessNotice {
            kind: HarnessNoticeKind::CrossStoreReconciliationPending,
            message: huge_notice,
        }),
    ));

    let mut huge_tool = make_tool_event("id-".repeat(MAX_BRIDGE_BYTES / 2).as_str(), None);
    if let AgentEvent::ToolUpdate { record, .. } = &mut huge_tool {
        record.name = "tool-".repeat(MAX_BRIDGE_BYTES / 3);
        record.server_name = Some("srv-".repeat(MAX_BRIDGE_BYTES / 3));
    }
    assert!(bridge.send_agent_event(&e, huge_tool));
    assert!(bridge.send_agent_event(
        &e,
        AgentEvent::Finished {
            ok: true,
            error: None,
            session_allowed: BTreeSet::new(),
            new_permanent_rules: Vec::new(),
            run_usage: RunUsage::default(),
        },
    ));

    let batch = bridge.drain();
    assert_eq!(batch.items.len(), 2);
    assert!(matches!(
        &batch.items[0].payload,
        BridgeItem::Control(ControlEvent::Other(AgentEvent::HarnessNotice(n)))
            if n.message.len() < MAX_BRIDGE_BYTES
    ));
    assert!(matches!(
        &batch.items[1].payload,
        BridgeItem::Control(ControlEvent::ToolUpdate(AgentEvent::ToolUpdate { record, .. }))
            if record.name.len() <= MAX_DISPLAY_TOOL_UPDATE_BYTES
    ));
    assert!(matches!(
        batch.terminal,
        Some(RunEnvelope {
            payload: TerminalEvent::Finished(_),
            ..
        })
    ));
}
