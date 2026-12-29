//! Task 4.6.1 remediation tests: additive `canonical_blocks` persistence across
//! all 5 production assistant-message writers.

use super::*;
use crate::gateway::transport::{
    ConversionDiagnostic, GatewayExecutionConfig, openai_messages_to_canonical_with_diagnostics,
};
use openagent_protocol::ProviderId;
use openagent_protocol::messages::{ApiKind, ContentBlock};

fn assert_canonical_blocks_valid_and_clean_roundtrip(
    transcript: &Value,
    assistant_index: usize,
) -> std::io::Result<Vec<ContentBlock>> {
    let msgs = transcript.as_array().ok_or_else(|| {
        std::io::Error::other(format!("transcript must be an array: {transcript}"))
    })?;
    let msg = msgs.get(assistant_index).ok_or_else(|| {
        std::io::Error::other(format!(
            "missing message at index {assistant_index}: {transcript}"
        ))
    })?;
    let raw_cb = msg
        .get("canonical_blocks")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            std::io::Error::other(format!(
                "assistant message {assistant_index} missing `canonical_blocks`: {msg}"
            ))
        })?;
    assert!(
        !raw_cb.is_empty(),
        "assistant message {assistant_index} must have non-empty `canonical_blocks`: {msg}"
    );
    let mut parsed = Vec::with_capacity(raw_cb.len());
    for val in raw_cb {
        let cb: ContentBlock = serde_json::from_value(val.clone())
            .map_err(|e| std::io::Error::other(format!("invalid ContentBlock JSON {val}: {e}")))?;
        cb.validate().map_err(|e| {
            std::io::Error::other(format!("ContentBlock failed validate(): {e}; block={cb:?}"))
        })?;
        parsed.push(cb);
    }
    let conv = openai_messages_to_canonical_with_diagnostics(msgs);
    assert!(
        !conv.diagnostics.iter().any(|d| matches!(
            d,
            ConversionDiagnostic::CorruptCanonicalBlocksFallback { .. }
        )),
        "unexpected CorruptCanonicalBlocksFallback: {:?}",
        conv.diagnostics
    );
    Ok(parsed)
}

#[test]
fn finish_without_tool_calls_persists_canonical_blocks_with_exact_order_and_provenance()
-> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let transcript_path = session.join("transcript.json");
    let sse = concat!(
        "data: {\"candidates\":[{\"content\":{\"parts\":[",
        "{\"text\":\"thinking step\",\"thought\":true}",
        "]}}]}\n\n",
        "data: {\"candidates\":[{\"content\":{\"parts\":[",
        "{\"text\":\"hello signed\",\"thoughtSignature\":\"sig-txt-1\"}",
        "]},\"finishReason\":\"STOP\"}]}\n\n"
    );
    let server = MockServer::start(vec![MockResponse::ok(sse)])?;
    let mut cfg = config(server.base_url.clone(), workspace, session);
    cfg.auth_mode = AuthHeaderMode::GoogleApiKeyHeader;
    cfg.api_key = Some("gm-test-key".to_owned());
    cfg.model = "gemini-2.5-pro".to_owned();
    cfg.gateway = Some(GatewayExecutionConfig {
        provider_id: ProviderId::new("prov-gem"),
        connection_id: Some("conn-gem-461".to_owned()),
        api_kind: ApiKind::GeminiGenerateContent,
        stream_stall_timeout_secs: 5,
        ..Default::default()
    });
    let events = run_events(&cfg, &MockExecutor::successful());
    let _ = server.finish();
    let (ok, err, _) = finished_outcome(&events);
    assert!(ok, "{err:?}");

    let transcript = load_transcript(&transcript_path).map_err(std::io::Error::other)?;
    let msgs = transcript
        .as_array()
        .ok_or_else(|| std::io::Error::other("transcript array"))?;
    let asst_idx = msgs
        .iter()
        .position(|m| m.get("role").and_then(Value::as_str) == Some("assistant"))
        .ok_or_else(|| std::io::Error::other("assistant message missing"))?;
    let asst = &msgs[asst_idx];
    assert!(
        asst.get("output_blocks").is_some(),
        "legacy output_blocks must stay intact: {asst}"
    );
    assert_eq!(
        asst.get("content").and_then(Value::as_str),
        Some("hello signed"),
        "flat content must stay intact: {asst}"
    );
    let blocks = assert_canonical_blocks_valid_and_clean_roundtrip(&transcript, asst_idx)?;
    assert_eq!(
        blocks.len(),
        2,
        "expected [Reasoning, Text], got {blocks:?}"
    );
    assert!(
        matches!(&blocks[0], ContentBlock::Reasoning(r) if r.text == "thinking step"),
        "expected Reasoning first, got {:?}",
        blocks[0]
    );
    assert!(
        matches!(
            &blocks[1],
            ContentBlock::Text(t)
                if t.text == "hello signed"
                    && t.thought_signature.as_deref() == Some("sig-txt-1")
                    && t.connection_id.as_deref() == Some("conn-gem-461")
                    && t.model_id.as_deref() == Some("gemini-2.5-pro")
        ),
        "expected signed Text second with exact provenance, got {:?}",
        blocks[1]
    );
    Ok(())
}

#[test]
fn build_assistant_tool_call_message_persists_canonical_blocks_and_legacy_fields()
-> std::io::Result<()> {
    // 1. Gateway path with output_blocks (Reasoning + Text w/ sig + ToolCall w/ sig).
    let (ws_gw, ses_gw) = temp_dirs()?;
    let transcript_gw = ses_gw.join("transcript.json");
    let sse_call = concat!(
        "data: {\"candidates\":[{\"content\":{\"parts\":[",
        "{\"text\":\"plan first\",\"thought\":true}",
        "]}}]}\n\n",
        "data: {\"candidates\":[{\"content\":{\"parts\":[",
        "{\"text\":\"running bash\",\"thoughtSignature\":\"sig-pre\"}",
        "]}}]}\n\n",
        "data: {\"candidates\":[{\"content\":{\"parts\":[",
        "{\"functionCall\":{\"id\":\"fc-1\",\"name\":\"bash\",\"args\":{\"command\":\"echo hi\"}},\"thoughtSignature\":\"sig-fc\"}",
        "]},\"finishReason\":\"STOP\"}]}\n\n"
    );
    let sse_final = concat!(
        "data: {\"candidates\":[{\"content\":{\"parts\":[",
        "{\"text\":\"all done\"}",
        "]},\"finishReason\":\"STOP\"}]}\n\n"
    );
    let gw_server = MockServer::start(vec![
        MockResponse::ok(sse_call),
        MockResponse::ok(sse_final),
    ])?;
    let mut gw_cfg = config(gw_server.base_url.clone(), ws_gw, ses_gw);
    gw_cfg.auth_mode = AuthHeaderMode::GoogleApiKeyHeader;
    gw_cfg.api_key = Some("gm-key".to_owned());
    gw_cfg.model = "gemini-2.5-pro".to_owned();
    gw_cfg.gateway = Some(GatewayExecutionConfig {
        provider_id: ProviderId::new("prov-gem"),
        connection_id: Some("conn-gw-tc".to_owned()),
        api_kind: ApiKind::GeminiGenerateContent,
        stream_stall_timeout_secs: 5,
        ..Default::default()
    });
    let gw_events = run_events(&gw_cfg, &MockExecutor::successful());
    let _ = gw_server.finish();
    let (ok, err, _) = finished_outcome(&gw_events);
    assert!(ok, "{err:?}");

    let tr_gw = load_transcript(&transcript_gw).map_err(std::io::Error::other)?;
    let gw_msgs = tr_gw
        .as_array()
        .ok_or_else(|| std::io::Error::other("gw transcript array"))?;
    let gw_tc_idx = gw_msgs
        .iter()
        .position(|m| {
            m.get("role").and_then(Value::as_str) == Some("assistant")
                && m.get("tool_calls").and_then(Value::as_array).is_some()
        })
        .ok_or_else(|| std::io::Error::other("gw tool_call assistant message missing"))?;
    assert!(gw_msgs[gw_tc_idx].get("output_blocks").is_some());
    assert!(gw_msgs[gw_tc_idx].get("tool_calls").is_some());
    let gw_blocks = assert_canonical_blocks_valid_and_clean_roundtrip(&tr_gw, gw_tc_idx)?;
    assert_eq!(gw_blocks.len(), 3, "got {gw_blocks:?}");
    assert!(
        matches!(
            &gw_blocks[2],
            ContentBlock::ToolCall(tc)
                if tc.name == "bash"
                    && tc.thought_signature.as_deref() == Some("sig-fc")
                    && tc.connection_id.as_deref() == Some("conn-gw-tc")
                    && tc.model_id.as_deref() == Some("gemini-2.5-pro")
        ),
        "expected ToolCall at index 2 with exact provenance, got {:?}",
        gw_blocks[2]
    );

    // 2. Legacy flat SSE fallback path (no gateway, no output_blocks, no invented provenance).
    let (ws_leg, ses_leg) = temp_dirs()?;
    let transcript_leg = ses_leg.join("transcript.json");
    let leg_server = MockServer::start(vec![
        MockResponse::ok(sse_bash_call("call_leg_1", "echo legacy", None, None)),
        MockResponse::ok(json_final("legacy done", None)),
    ])?;
    let leg_cfg = config(leg_server.base_url.clone(), ws_leg, ses_leg);
    let leg_events = run_events(&leg_cfg, &MockExecutor::successful());
    let _ = leg_server.finish();
    let (ok, err, _) = finished_outcome(&leg_events);
    assert!(ok, "{err:?}");

    let tr_leg = load_transcript(&transcript_leg).map_err(std::io::Error::other)?;
    let leg_msgs = tr_leg
        .as_array()
        .ok_or_else(|| std::io::Error::other("legacy transcript array"))?;
    let leg_tc_idx = leg_msgs
        .iter()
        .position(|m| {
            m.get("role").and_then(Value::as_str) == Some("assistant")
                && m.get("tool_calls").and_then(Value::as_array).is_some()
        })
        .ok_or_else(|| std::io::Error::other("legacy tool_call assistant message missing"))?;
    assert!(leg_msgs[leg_tc_idx].get("tool_calls").is_some());
    let leg_blocks = assert_canonical_blocks_valid_and_clean_roundtrip(&tr_leg, leg_tc_idx)?;
    assert!(
        matches!(
            leg_blocks.last(),
            Some(ContentBlock::ToolCall(tc))
                if tc.id.as_str() == "call_leg_1"
                    && tc.name == "bash"
                    && tc.connection_id.is_none()
                    && tc.model_id.is_none()
        ),
        "expected legacy ToolCall without invented provenance, got {:?}",
        leg_blocks.last()
    );
    Ok(())
}

#[test]
fn subagent_persists_canonical_blocks_on_stop_and_tool_call_turns() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let sub_root = session.join("subagents");
    let server = MockServer::start(vec![
        // Parent turn 0: spawn subagent.
        MockResponse::ok(sse_tool_call(
            "p_spawn",
            "spawn_subagent",
            &json!({ "role": "checker", "task": "run echo" }),
            None,
        )),
        // Subagent turn 0: invalid tool call args (exercises writer #4).
        MockResponse::ok(
            json!({
                "choices": [{
                    "index": 0,
                    "finish_reason": "tool_calls",
                    "message": {
                        "role": "assistant",
                        "content": "bad args attempt",
                        "tool_calls": [{
                            "id": "sub_bad_1",
                            "type": "function",
                            "function": { "name": "bash", "arguments": "{broken" }
                        }]
                    }
                }]
            })
            .to_string(),
        ),
        // Subagent turn 1: valid tool call (exercises writer #5).
        MockResponse::ok(
            json!({
                "choices": [{
                    "index": 0,
                    "finish_reason": "tool_calls",
                    "message": {
                        "role": "assistant",
                        "content": "running check",
                        "tool_calls": [{
                            "id": "sub_ok_1",
                            "type": "function",
                            "function": { "name": "bash", "arguments": "{\"command\":\"echo sub\"}" }
                        }]
                    }
                }]
            })
            .to_string(),
        ),
        // Subagent turn 2: stop (exercises writer #3).
        MockResponse::ok(json_subagent_final("subagent finished", 10)),
        // Parent turn 1: final stop.
        MockResponse::ok(json_final("parent finished", None)),
    ])?;
    let mut cfg = config(server.base_url.clone(), workspace, session);
    cfg.model = "subagent-model-461".to_owned();
    cfg.gateway = Some(GatewayExecutionConfig {
        provider_id: ProviderId::new("prov-sub"),
        connection_id: Some("conn-sub-461".to_owned()),
        api_kind: ApiKind::OpenAiChatCompletions,
        stream_stall_timeout_secs: 5,
        ..Default::default()
    });
    let events = run_events(&cfg, &MockExecutor::successful());
    let _ = server.finish();
    let (ok, err, _) = finished_outcome(&events);
    assert!(ok, "{err:?}");

    let mut sub_dirs = std::fs::read_dir(&sub_root)?.filter_map(Result::ok);
    let sub_dir = sub_dirs
        .next()
        .ok_or_else(|| std::io::Error::other("missing subagent dir"))?
        .path();
    let sub_transcript =
        load_transcript(&sub_dir.join("transcript.json")).map_err(std::io::Error::other)?;
    let msgs = sub_transcript
        .as_array()
        .ok_or_else(|| std::io::Error::other("subagent transcript array"))?;
    let assistant_indices: Vec<usize> = msgs
        .iter()
        .enumerate()
        .filter_map(|(i, m)| {
            (m.get("role").and_then(Value::as_str) == Some("assistant")).then_some(i)
        })
        .collect();
    assert_eq!(
        assistant_indices.len(),
        3,
        "expected 3 subagent assistant turns (invalid args, valid tc, stop), got {sub_transcript}"
    );
    // #4 invalid args: rawArguments preserved, never coerced to `{}`.
    let bad_blocks =
        assert_canonical_blocks_valid_and_clean_roundtrip(&sub_transcript, assistant_indices[0])?;
    assert!(
        bad_blocks.iter().any(|b| matches!(
            b,
            ContentBlock::ToolCall(tc)
                if tc.id.as_str() == "sub_bad_1"
                    && tc.raw_arguments.as_deref() == Some("{broken")
                    && tc.arguments.is_null()
                    && tc.connection_id.as_deref() == Some("conn-sub-461")
                    && tc.model_id.as_deref() == Some("subagent-model-461")
        )),
        "expected InvalidRaw ToolCall in canonical_blocks: {bad_blocks:?}"
    );
    // #5 valid tool call.
    let ok_blocks =
        assert_canonical_blocks_valid_and_clean_roundtrip(&sub_transcript, assistant_indices[1])?;
    assert!(
        ok_blocks.iter().any(|b| matches!(
            b,
            ContentBlock::ToolCall(tc)
                if tc.id.as_str() == "sub_ok_1"
                    && tc.arguments == json!({ "command": "echo sub" })
                    && tc.raw_arguments.is_none()
        )),
        "expected valid ToolCall in canonical_blocks: {ok_blocks:?}"
    );
    // #3 final stop.
    let stop_blocks =
        assert_canonical_blocks_valid_and_clean_roundtrip(&sub_transcript, assistant_indices[2])?;
    assert_eq!(stop_blocks.len(), 1);
    assert!(
        matches!(
            &stop_blocks[0],
            ContentBlock::Text(t)
                if t.text == "subagent finished"
                    && t.connection_id.as_deref() == Some("conn-sub-461")
                    && t.model_id.as_deref() == Some("subagent-model-461")
        ),
        "expected Text on subagent stop with exact provenance, got {:?}",
        stop_blocks[0]
    );
    Ok(())
}

#[test]
fn reasoning_strip_keeps_flat_and_canonical_blocks_consistent_and_strips_outbound()
-> std::io::Result<()> {
    // 1. Direct unit test: strip_reasoning_content_from_transcript strips both flat
    //    `reasoning_content` and `ContentBlock::Reasoning` inside `canonical_blocks`,
    //    removing `canonical_blocks` only when it becomes empty.
    let mut sample = json!([
        {
            "role": "assistant",
            "content": "kept text",
            "reasoning_content": "drop me",
            "canonical_blocks": [
                { "type": "reasoning", "text": "drop me" },
                { "type": "text", "text": "kept text" }
            ]
        },
        {
            "role": "assistant",
            "content": "",
            "canonical_blocks": [
                { "type": "reasoning", "text": "only reasoning" }
            ]
        },
        {
            "role": "user",
            "content": "untouched"
        }
    ]);
    let stripped = strip_reasoning_content_from_transcript(&mut sample);
    assert_eq!(
        stripped, 2,
        "both assistant messages had reasoning stripped"
    );
    assert!(sample[0].get("reasoning_content").is_none());
    assert_eq!(
        sample[0]
            .get("canonical_blocks")
            .and_then(Value::as_array)
            .map(Vec::len),
        Some(1),
        "non-reasoning canonical block must remain: {}",
        sample[0]
    );
    assert_eq!(
        sample[0]["canonical_blocks"][0]["type"].as_str(),
        Some("text")
    );
    assert!(
        sample[1].get("canonical_blocks").is_none(),
        "empty canonical_blocks after stripping should be removed: {}",
        sample[1]
    );

    // 2. End-to-end turn test: Q4 retains reasoning on disk in BOTH flat field and
    //    canonical_blocks after a 400 rejecting reasoning_content, while stripping
    //    both outbound on retry.
    let (workspace, session) = temp_dirs()?;
    let transcript_path = session.join("transcript.json");
    let initial = vec![
        json!({ "role": "user", "content": "hi" }),
        json!({
            "role": "assistant",
            "content": "prior",
            "reasoning_content": "prior thought",
            "canonical_blocks": [
                { "type": "reasoning", "text": "prior thought" },
                { "type": "text", "text": "prior" }
            ]
        }),
        json!({ "role": "user", "content": "go" }),
    ];
    let sse_tc_with_reasoning = concat!(
        "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"tc thought\"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_rc_1\",\"type\":\"function\",\"function\":{\"name\":\"bash\",\"arguments\":\"{\\\"command\\\":\\\"echo rc\\\"}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n",
        "data: [DONE]\n\n"
    );
    let sse_final_with_reasoning = concat!(
        "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"final thought\"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"done rc\"},\"finish_reason\":\"stop\"}]}\n\n",
        "data: [DONE]\n\n"
    );
    let server = MockServer::start(vec![
        MockResponse::status(
            400,
            r#"{"error":{"message":"unknown parameter reasoning_content"}}"#,
        ),
        MockResponse::ok(sse_tc_with_reasoning),
        MockResponse::ok(sse_final_with_reasoning),
    ])?;
    let mut cfg = config(server.base_url.clone(), workspace, session);
    cfg.initial_transcript = Some(initial);
    let events = run_events(&cfg, &MockExecutor::successful());
    let requests = server.finish();
    let (ok, err, _) = finished_outcome(&events);
    assert!(ok, "expected retry turn to succeed: {err:?}");
    assert_eq!(requests.len(), 3);

    for (req_idx, req) in requests.iter().enumerate().skip(1) {
        let msgs = req["messages"].as_array().cloned().unwrap_or_default();
        assert!(
            !msgs.iter().any(|m| m.get("reasoning_content").is_some()),
            "request {req_idx} must omit flat reasoning_content outbound: {msgs:?}"
        );
        assert!(
            !msgs.iter().any(|m| {
                m.get("canonical_blocks")
                    .and_then(Value::as_array)
                    .is_some_and(|cbs| {
                        cbs.iter()
                            .any(|cb| cb.get("type").and_then(Value::as_str) == Some("reasoning"))
                    })
            }),
            "request {req_idx} must omit Reasoning from canonical_blocks outbound: {msgs:?}"
        );
    }

    let on_disk = load_transcript(&transcript_path).map_err(std::io::Error::other)?;
    let msgs = on_disk
        .as_array()
        .ok_or_else(|| std::io::Error::other("transcript array"))?;
    let check_consistency = |msg: &Value, expected_reasoning: &str, label: &str| {
        let flat = msg.get("reasoning_content").and_then(Value::as_str);
        let canonical_reasoning = msg
            .get("canonical_blocks")
            .and_then(Value::as_array)
            .and_then(|cbs| {
                cbs.iter()
                    .find(|cb| cb.get("type").and_then(Value::as_str) == Some("reasoning"))
                    .and_then(|cb| cb.get("text").and_then(Value::as_str))
            });
        assert_eq!(
            flat, canonical_reasoning,
            "{label}: flat reasoning_content and canonical_blocks Reasoning must agree: {msg}"
        );
        assert_eq!(
            flat,
            Some(expected_reasoning),
            "{label}: Q4 must retain reasoning on disk: {msg}"
        );
    };
    let tc_msg = msgs
        .iter()
        .find(|m| m.get("tool_calls").is_some())
        .ok_or_else(|| std::io::Error::other("missing tool_call assistant message"))?;
    check_consistency(tc_msg, "tc thought", "tool_call turn");
    let final_msg = msgs
        .iter()
        .rev()
        .find(|m| m.get("role").and_then(Value::as_str) == Some("assistant"))
        .ok_or_else(|| std::io::Error::other("missing final assistant message"))?;
    check_consistency(final_msg, "final thought", "final stop turn");
    Ok(())
}

#[test]
fn imp17_strip_reasoning_also_strips_output_blocks_reasoning_preventing_resurrection() {
    use crate::gateway::transport::openai_messages_to_canonical;

    let mut transcript = json!([
        {
            "role": "assistant",
            "content": "",
            "reasoning_content": "secret chain of thought",
            "output_blocks": [
                { "type": "reasoning", "data": "secret chain of thought" }
            ],
            "canonical_blocks": [
                { "type": "reasoning", "text": "secret chain of thought" }
            ]
        },
        {
            "role": "assistant",
            "content": "visible answer",
            "reasoning_content": "mixed thought",
            "output_blocks": [
                { "type": "reasoning", "data": "mixed thought" },
                { "type": "text", "data": { "text": "visible answer" } }
            ],
            "canonical_blocks": [
                { "type": "reasoning", "text": "mixed thought" },
                { "type": "text", "text": "visible answer" }
            ]
        }
    ]);
    let durable = transcript.clone();
    let stripped = strip_reasoning_content_from_transcript(&mut transcript);
    assert_eq!(stripped, 2);
    assert!(
        transcript[0].get("output_blocks").is_none(),
        "IMP-17: reasoning-only output_blocks must be removed: {}",
        transcript[0]
    );
    assert!(
        transcript[0].get("canonical_blocks").is_none(),
        "canonical_blocks must be removed when emptied"
    );
    assert_eq!(
        transcript[1]
            .get("output_blocks")
            .and_then(Value::as_array)
            .map(Vec::len),
        Some(1),
        "IMP-17: non-reasoning output_blocks entry must be preserved"
    );

    let msgs = openai_messages_to_canonical(transcript.as_array().map_or(&[][..], Vec::as_slice));
    let reasoning_count = msgs
        .iter()
        .flat_map(|m| m.blocks.iter())
        .filter(|b| matches!(b, ContentBlock::Reasoning(_)))
        .count();
    assert_eq!(
        reasoning_count, 0,
        "IMP-17: stripped transcript must yield 0 Reasoning blocks via openai_messages_to_canonical"
    );
    // Durable history remains untouched.
    assert!(durable[0].get("output_blocks").is_some());
    assert!(durable[0].get("reasoning_content").is_some());
}
