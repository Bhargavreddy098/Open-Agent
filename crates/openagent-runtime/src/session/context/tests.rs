use super::*;
use crate::tools::tool_definitions_json;
use openagent_protocol::{ChatMessage, MessageId, MessageRole, SessionId};
use serde_json::json;

fn make_chat_message(id: &str, role: MessageRole, content: &str) -> ChatMessage {
    ChatMessage {
        id: MessageId::new(id),
        session_id: SessionId::new("sess_1"),
        role,
        content: content.to_owned(),
        reasoning: None,
        tool_calls: Vec::new(),
        plan: Vec::new(),
        created_at: 0,
        model: None,
        error: None,
        is_streaming: false,
    }
}

#[test]
fn compacts_older_messages_and_keeps_recent() {
    let sid = SessionId::new("sess_1");
    let msgs: Vec<ChatMessage> = (0..6)
        .map(|i| {
            make_chat_message(
                &format!("m{i}"),
                if i % 2 == 0 {
                    MessageRole::User
                } else {
                    MessageRole::Assistant
                },
                &format!("Message number {i}"),
            )
        })
        .collect();

    let (out, count) = compact_messages(&sid, &msgs, 2);
    assert_eq!(count, 4);
    assert_eq!(out.len(), 3);
    assert_eq!(out[0].role, MessageRole::System);
    assert!(out[0].content.contains("Message number 0"));
    assert_eq!(out[1].id.as_str(), "m4");
    assert_eq!(out[2].id.as_str(), "m5");
}

#[test]
fn compute_context_metrics_uses_real_tool_overhead_and_limit() {
    let sys = "system prompt";
    let tool_defs = tool_definitions_json();
    let expected_overhead = estimate_request_overhead_tokens(sys, &tool_defs);
    assert_ne!(
        expected_overhead,
        estimate_tokens(sys).saturating_add(1_400)
    );

    let metrics = compute_context_metrics(sys, "memory", &[], 64_000);
    assert_eq!(metrics.system_tokens, expected_overhead);
    assert_eq!(metrics.memory_tokens, estimate_tokens("memory"));
    assert_eq!(metrics.limit_tokens, 64_000);

    let fallback = compute_context_metrics(sys, "", &[], 0);
    assert_eq!(fallback.limit_tokens, DEFAULT_CONTEXT_LIMIT_TOKENS);
}

#[test]
fn freehand_metrics_prefers_provider_total_and_scales_exact_sum() {
    let transcript = serde_json::to_string(&json!([
        { "role": "system", "content": "System rules\nAGENTS.md memory block" },
        { "role": "user", "content": "Fix the bug in crates/openagent-runtime/src/context.rs" },
        { "role": "tool", "tool_call_id": "c1", "content": "test result: ok. 12 passed; 0 failed" }
    ]))
    .unwrap_or_default();

    let estimated = compute_freehand_context_metrics(
        "System rules",
        "AGENTS.md memory block",
        "[{\"name\":\"bash\"}]",
        Some(&transcript),
        &[],
        0,
        200_000,
    );
    assert!(estimated.total_tokens() > 0);
    assert_eq!(estimated.limit_tokens, 200_000);

    let grounded = compute_freehand_context_metrics(
        "System rules",
        "AGENTS.md memory block",
        "[{\"name\":\"bash\"}]",
        Some(&transcript),
        &[],
        5_432,
        200_000,
    );
    assert_eq!(grounded.total_tokens(), 5_432);
    assert_eq!(grounded.limit_tokens, 200_000);
}

#[test]
fn compact_transcript_preserves_system_and_never_splits_tool_pairs() {
    let messages = vec![
        json!({ "role": "system", "content": "Always follow AGENTS.md rules.\nMemory block" }),
        json!({ "role": "user", "content": "Inspect the context module and fix metrics." }),
        json!({
            "role": "assistant",
            "content": "",
            "tool_calls": [
                {
                    "id": "call_1",
                    "type": "function",
                    "function": {
                        "name": "bash",
                        "arguments": "{\"command\":\"cat crates/openagent-runtime/src/context.rs\"}"
                    }
                },
                {
                    "id": "call_2",
                    "type": "function",
                    "function": {
                        "name": "update_plan",
                        "arguments": "{\"steps\":[{\"content\":\"Read context.rs\",\"status\":\"completed\"},{\"content\":\"Update metrics\",\"status\":\"pending\"}]}"
                    }
                }
            ]
        }),
        json!({ "role": "tool", "tool_call_id": "call_1", "content": "error: hardcoded 1400 found\ntest result: FAILED. 1 failed" }),
        json!({ "role": "tool", "tool_call_id": "call_2", "content": "Plan updated." }),
        json!({ "role": "assistant", "content": "Decided to replace hardcoded overhead with real tool JSON tokens." }),
        json!({ "role": "user", "content": "Now run tests." }),
    ];

    // keep_recent=4 would land inside the tool results (index 3); must walk back to index 2.
    let (out, removed) = match compact_transcript(&messages, 4) {
        Ok(pair) => pair,
        Err(err) => {
            assert!(err.is_empty(), "unexpected compaction error: {err}");
            return;
        }
    };
    assert_eq!(removed, 1);
    assert_eq!(out[0]["role"], "system");
    assert_eq!(out[0]["content"], messages[0]["content"]);
    assert_eq!(out[1]["role"], "user");
    assert_eq!(out[2]["role"], "assistant");
    assert_eq!(out[3]["role"], "tool");
    assert_eq!(out[3]["tool_call_id"], "call_1");
    assert_eq!(out[4]["role"], "tool");
    assert_eq!(out[4]["tool_call_id"], "call_2");
}

#[test]
fn compact_transcript_emits_all_eleven_sections_with_extracted_details() {
    let messages = vec![
        json!({ "role": "system", "content": "You must never use unsafe code.\nFour-tier crates/ layout." }),
        json!({ "role": "user", "content": "Fix context metrics and add compaction." }),
        json!({
            "role": "assistant",
            "content": "Decided to keep compute_context_metrics compatible.",
            "tool_calls": [
                {
                    "id": "c1",
                    "type": "function",
                    "function": {
                        "name": "bash",
                        "arguments": "{\"command\":\"cat crates/openagent-runtime/src/context.rs\"}"
                    }
                },
                {
                    "id": "c2",
                    "type": "function",
                    "function": {
                        "name": "bash",
                        "arguments": "{\"command\":\"sed -i 's/1400/real/' crates/openagent-runtime/src/context.rs\"}"
                    }
                },
                {
                    "id": "c3",
                    "type": "function",
                    "function": {
                        "name": "update_plan",
                        "arguments": "{\"steps\":[{\"content\":\"Audit context.rs\",\"status\":\"completed\"},{\"content\":\"Verify clippy\",\"status\":\"pending\"}]}"
                    }
                }
            ]
        }),
        json!({ "role": "tool", "tool_call_id": "c1", "content": "ok" }),
        json!({ "role": "tool", "tool_call_id": "c2", "content": "modified: crates/openagent-runtime/src/context.rs\nerror: missing doc comment\ntest result: ok. 5 passed; 0 failed" }),
        json!({ "role": "tool", "tool_call_id": "c3", "content": "Plan updated." }),
        json!({ "role": "user", "content": "Summarize and continue." }),
        json!({ "role": "assistant", "content": "Ready to verify." }),
    ];

    let (out, removed) = match compact_transcript(&messages, 2) {
        Ok(pair) => pair,
        Err(err) => {
            assert!(err.is_empty(), "unexpected compaction error: {err}");
            return;
        }
    };
    assert_eq!(removed, 5);
    let summary = out[1]["content"].as_str().unwrap_or("");
    for heading in [
        "## Original User Objective",
        "## Important Instructions",
        "## Project Architecture",
        "## Files Inspected",
        "## Files Modified",
        "## Decisions Taken",
        "## Test Results",
        "## Errors Found",
        "## Completed Tasks",
        "## Pending Tasks",
        "## Next Actions",
    ] {
        assert!(summary.contains(heading), "missing heading: {heading}");
    }
    assert!(summary.contains("Fix context metrics and add compaction."));
    assert!(summary.contains("crates/openagent-runtime/src/context.rs"));
    assert!(summary.contains("test result: ok. 5 passed; 0 failed"));
    assert!(summary.contains("error: missing doc comment"));
    assert!(summary.contains("Audit context.rs"));
    assert!(summary.contains("[pending] Verify clippy"));
    assert!(summary.contains("Decided to keep compute_context_metrics compatible."));
}

#[test]
fn compact_transcript_rejects_when_nothing_removable() {
    let messages = vec![
        json!({ "role": "system", "content": "sys" }),
        json!({ "role": "user", "content": "hello" }),
    ];
    assert!(compact_transcript(&messages, 2).is_err());
}
