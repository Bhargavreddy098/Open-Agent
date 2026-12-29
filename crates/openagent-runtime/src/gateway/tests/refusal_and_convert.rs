//! Task 4.6.1 tests: `ContentBlock::Refusal` across all 4 adapters and
//! additive `canonical_blocks` precedence in `transport::convert`.

use super::target_for;
use crate::gateway::accumulate::OutputBlock;
use crate::gateway::transport::{
    ConversionDiagnostic, MAX_TOOL_RESULT_SERIALIZED_BYTES,
    openai_messages_to_canonical_with_diagnostics, try_openai_messages_to_canonical_for_provider,
};
use crate::gateway::{CompileOptions, ProviderAdapter};
use openagent_protocol::MessageId;
use openagent_protocol::messages::{
    ApiKind, CanonicalMessage, CanonicalRole, ContentBlock, RefusalBlock, TextBlock,
};
use serde_json::{Value, json};

#[test]
fn refusal_block_roundtrips_and_never_silently_dropped_by_any_api_compiler()
-> Result<(), Box<dyn std::error::Error>> {
    let refusal_text = "I cannot help with that request.";
    let messages = vec![
        CanonicalMessage::new(
            MessageId::new("m1"),
            CanonicalRole::User,
            vec![ContentBlock::Text(TextBlock::new("Do something unsafe"))],
        ),
        CanonicalMessage::new(
            MessageId::new("m2"),
            CanonicalRole::Assistant,
            vec![ContentBlock::Refusal(RefusalBlock::new(refusal_text))],
        ),
    ];
    let opts = CompileOptions {
        stream: false,
        ..CompileOptions::default()
    };

    // 1. OpenAI Chat Completions emits assistant `refusal` and preserves the turn.
    let chat_target = target_for(
        "openai",
        ApiKind::OpenAiChatCompletions,
        "https://api.openai.com/v1",
        "gpt-4o",
    );
    let chat = ProviderAdapter::for_api_kind(ApiKind::OpenAiChatCompletions)
        .compile_checked(&chat_target, &messages, &opts, None)
        .map_err(|e| e.to_string())?;
    let chat_msgs = chat
        .body
        .get("messages")
        .and_then(Value::as_array)
        .ok_or("missing chat messages")?;
    let chat_asst = chat_msgs
        .iter()
        .find(|m| m.get("role").and_then(Value::as_str) == Some("assistant"))
        .ok_or("OpenAI Chat silently dropped refusal-only assistant turn")?;
    assert_eq!(
        chat_asst.get("refusal").and_then(Value::as_str),
        Some(refusal_text)
    );
    assert_eq!(chat_asst.get("content"), Some(&Value::Null));
    assert_eq!(
        chat.omitted_blocks.len(),
        0,
        "OpenAI Chat must not omit refusal blocks"
    );

    // 2. OpenAI Responses emits `{"type": "refusal", "refusal": ...}` on assistant message.
    let resp_target = target_for(
        "openai",
        ApiKind::OpenAiResponses,
        "https://api.openai.com/v1",
        "gpt-4o",
    );
    let resp = ProviderAdapter::for_api_kind(ApiKind::OpenAiResponses)
        .compile_checked(&resp_target, &messages, &opts, None)
        .map_err(|e| e.to_string())?;
    let resp_input = resp
        .body
        .get("input")
        .and_then(Value::as_array)
        .ok_or("missing responses input")?;
    let resp_asst = resp_input
        .iter()
        .find(|m| m.get("role").and_then(Value::as_str) == Some("assistant"))
        .ok_or("OpenAI Responses silently dropped refusal-only assistant turn")?;
    assert_eq!(
        resp_asst.get("content"),
        Some(&json!([{ "type": "refusal", "refusal": refusal_text }]))
    );
    assert_eq!(
        resp.omitted_blocks.len(),
        0,
        "OpenAI Responses must not omit refusal blocks"
    );

    // 3. Anthropic Messages records explicit OmittedBlock for refusal.
    let anth_target = target_for(
        "anthropic",
        ApiKind::AnthropicMessages,
        "https://api.anthropic.com",
        "claude-sonnet-4-20250514",
    );
    let anth = ProviderAdapter::for_api_kind(ApiKind::AnthropicMessages)
        .compile_checked(&anth_target, &messages, &opts, None)
        .map_err(|e| e.to_string())?;
    assert!(
        anth.omitted_blocks
            .iter()
            .any(|o| o.block_type == "refusal" && o.api_kind == ApiKind::AnthropicMessages),
        "Anthropic must emit explicit OmittedBlock for refusal, got {:?}",
        anth.omitted_blocks
    );

    // 4. Gemini GenerateContent records explicit OmittedBlock for refusal.
    let gem_target = target_for(
        "gemini",
        ApiKind::GeminiGenerateContent,
        "https://generativelanguage.googleapis.com",
        "gemini-2.5-pro",
    );
    let gem = ProviderAdapter::for_api_kind(ApiKind::GeminiGenerateContent)
        .compile_checked(&gem_target, &messages, &opts, None)
        .map_err(|e| e.to_string())?;
    assert!(
        gem.omitted_blocks
            .iter()
            .any(|o| o.block_type == "refusal" && o.api_kind == ApiKind::GeminiGenerateContent),
        "Gemini must emit explicit OmittedBlock for refusal, got {:?}",
        gem.omitted_blocks
    );

    // 5. Unexpected Refusal on User role is never silently dropped on any API.
    let user_refusal = vec![CanonicalMessage::new(
        MessageId::new("u_ref"),
        CanonicalRole::User,
        vec![
            ContentBlock::Text(TextBlock::new("hello")),
            ContentBlock::Refusal(RefusalBlock::new("unexpected user refusal")),
        ],
    )];
    for (target, api) in [
        (&chat_target, ApiKind::OpenAiChatCompletions),
        (&resp_target, ApiKind::OpenAiResponses),
        (&anth_target, ApiKind::AnthropicMessages),
        (&gem_target, ApiKind::GeminiGenerateContent),
    ] {
        let compiled = ProviderAdapter::for_api_kind(api)
            .compile_checked(target, &user_refusal, &opts, None)
            .map_err(|e| e.to_string())?;
        assert!(
            compiled
                .omitted_blocks
                .iter()
                .any(|o| o.block_type == "refusal" && o.api_kind == api),
            "{api:?} must emit OmittedBlock for unexpected user refusal, got {:?}",
            compiled.omitted_blocks
        );
    }

    Ok(())
}

#[test]
fn convert_precedence_prefers_canonical_then_output_then_flat_with_is_error() {
    let canonical_signed =
        ContentBlock::Text(TextBlock::new("from canonical").with_signature_provenance(
            Some("conn_exact".to_owned()),
            Some("model_exact".to_owned()),
        ));
    let mut signed_with_sig = canonical_signed;
    if let ContentBlock::Text(t) = &mut signed_with_sig {
        t.thought_signature = Some("sig_canon".to_owned());
    }
    let output_refusal = OutputBlock::Refusal("legacy output refusal".to_owned());
    let transcript = vec![
        // 0: canonical_blocks wins over output_blocks and flat fields.
        json!({
            "role": "assistant",
            "content": "flat ignored",
            "output_blocks": [output_refusal],
            "canonical_blocks": [signed_with_sig],
        }),
        // 1: corrupt canonical_blocks falls back to output_blocks (preserving OutputBlock::Refusal).
        json!({
            "role": "assistant",
            "content": "flat ignored too",
            "canonical_blocks": [{ "type": "refusal", "refusal": "   " }],
            "output_blocks": [OutputBlock::Refusal("recovered refusal".to_owned())],
        }),
        // 2: tool with camelCase `isError: true`.
        json!({
            "role": "tool",
            "tool_call_id": "tc_camel",
            "content": "boom",
            "isError": true,
        }),
        // 3: tool with snake_case `is_error: true`.
        json!({
            "role": "tool",
            "tool_call_id": "tc_snake",
            "content": "boom2",
            "is_error": true,
        }),
        // 4: tool with empty tool_call_id must NOT be silently dropped.
        json!({
            "role": "tool",
            "tool_call_id": "",
            "content": "orphaned tool output",
        }),
        // 5: oversized structured JSON must NOT be blanked to `""`.
        json!({
            "role": "tool",
            "tool_call_id": "tc_oversized",
            "content": { "blob": "Z".repeat(MAX_TOOL_RESULT_SERIALIZED_BYTES + 1024) },
        }),
    ];

    let conv = openai_messages_to_canonical_with_diagnostics(&transcript);
    assert_eq!(conv.messages.len(), 6, "no message may be silently dropped");

    // Check 0: canonical_blocks won and kept exact provenance.
    assert!(matches!(
        conv.messages[0].blocks.first(),
        Some(ContentBlock::Text(t))
            if t.text == "from canonical"
                && t.thought_signature.as_deref() == Some("sig_canon")
                && t.connection_id.as_deref() == Some("conn_exact")
                && t.model_id.as_deref() == Some("model_exact")
    ));

    // Check 1: corrupt canonical_blocks emitted diagnostic and fell back to output_blocks.
    assert!(conv.diagnostics.iter().any(|d| matches!(
        d,
        ConversionDiagnostic::CorruptCanonicalBlocksFallback { message_index: 1 }
    )));
    assert_eq!(
        conv.messages[1].blocks,
        vec![ContentBlock::Refusal(RefusalBlock::new(
            "recovered refusal"
        ))]
    );

    // Check 2 & 3: both isError and is_error preserved.
    assert!(matches!(
        conv.messages[2].blocks.first(),
        Some(ContentBlock::ToolResult(tr)) if tr.is_error && tr.tool_call_id.as_str() == "tc_camel"
    ));
    assert!(matches!(
        conv.messages[3].blocks.first(),
        Some(ContentBlock::ToolResult(tr)) if tr.is_error && tr.tool_call_id.as_str() == "tc_snake"
    ));

    // Check 4: empty tool_call_id preserved instead of dropped.
    assert!(matches!(
        conv.messages[4].blocks.first(),
        Some(ContentBlock::ToolResult(tr))
            if tr.tool_call_id.as_str().is_empty() && tr.content.as_text() == "orphaned tool output"
    ));

    // Check 5: oversized structured JSON preserved (not blanked) and diagnostic emitted.
    assert!(conv.diagnostics.iter().any(|d| matches!(
        d,
        ConversionDiagnostic::StructuredToolResultLimitExceeded { tool_call_id, .. }
            if tool_call_id == "tc_oversized"
    )));
    assert!(matches!(
        conv.messages[5].blocks.first(),
        Some(ContentBlock::ToolResult(tr)) if !tr.content.is_empty() && tr.content.as_text().contains("ZZZ")
    ));

    // Fallible converter still returns Err on oversized structured JSON.
    assert!(try_openai_messages_to_canonical_for_provider(&transcript[5..], None).is_err());
}

#[test]
fn gateway_stream_result_exposes_served_connection_id() -> Result<(), String> {
    use std::collections::BTreeMap;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::AtomicBool;

    let spawn_one_shot = |status: u16, content_type: &'static str, body: &'static str| {
        let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| format!("bind: {e}"))?;
        let addr = listener
            .local_addr()
            .map_err(|e| format!("local_addr: {e}"))?;
        let handle = std::thread::spawn(move || {
            if let Ok((mut s, _)) = listener.accept() {
                let mut buf = [0u8; 4096];
                let _ = s.read(&mut buf);
                let resp = format!(
                    "HTTP/1.1 {status} Status\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = s.write_all(resp.as_bytes());
            }
        });
        Ok::<_, String>((format!("http://{addr}/v1"), handle))
    };

    let make_target = |pid: &str, url: String, conn: Option<&str>| {
        crate::gateway::transport::ProviderFallbackTarget {
            target: target_for(pid, ApiKind::OpenAiChatCompletions, &url, "gpt-test"),
            source_kind: openagent_protocol::ProviderSourceKind::Byok,
            connection_id: conn.map(str::to_owned),
            api_key: Some("sk-test".to_owned()),
            pricing: None,
        }
    };
    let user_msg = vec![CanonicalMessage {
        id: MessageId::new("u1"),
        role: CanonicalRole::User,
        blocks: vec![ContentBlock::Text(TextBlock::new("hi"))],
        extra: BTreeMap::default(),
    }];
    let cancel = AtomicBool::new(false);
    let sse_ok = "data: {\"choices\":[{\"delta\":{\"content\":\"ok\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";

    // Case 1: primary fails (503) with conn-primary; fallback succeeds with conn-fb-1.
    let (u1, h1) = spawn_one_shot(503, "application/json", r#"{"error":"down"}"#)?;
    let (u2, h2) = spawn_one_shot(200, "text/event-stream", sse_ok)?;
    let gw_cfg = crate::gateway::transport::GatewayExecutionConfig {
        provider_id: openagent_protocol::ProviderId::new("prov-primary"),
        connection_id: Some("conn-primary".to_owned()),
        api_kind: ApiKind::OpenAiChatCompletions,
        stream_stall_timeout_secs: 5,
        ..Default::default()
    };
    let out1 = crate::gateway::transport::execute_gateway_stream(
        make_target("prov-primary", u1, Some("conn-primary")),
        &[make_target("prov-fb", u2, Some("  conn-fb-1  "))],
        &user_msg,
        "sys",
        &[],
        &gw_cfg,
        0,
        None,
        &cancel,
        |_| {},
    )?;
    let _ = h1.join();
    let _ = h2.join();
    assert_eq!(out1.served_connection_id.as_deref(), Some("conn-fb-1"));

    // Case 2: primary fails (503) with conn-primary; fallback has NO connection_id.
    // Must NEVER leak primary's `gw_cfg.connection_id`.
    let (u3, h3) = spawn_one_shot(503, "application/json", r#"{"error":"down"}"#)?;
    let (u4, h4) = spawn_one_shot(200, "text/event-stream", sse_ok)?;
    let out2 = crate::gateway::transport::execute_gateway_stream(
        make_target("prov-primary", u3, Some("conn-primary")),
        &[make_target("prov-fb", u4, Some("   "))],
        &user_msg,
        "sys",
        &[],
        &gw_cfg,
        0,
        None,
        &cancel,
        |_| {},
    )?;
    let _ = h3.join();
    let _ = h4.join();
    assert_eq!(
        out2.served_connection_id, None,
        "fallback without connection_id must never inherit primary connection_id"
    );
    Ok(())
}

#[test]
fn output_blocks_to_canonical_preserves_order_and_validates_every_block() {
    use crate::gateway::ToolCallArguments;
    use crate::gateway::accumulate::CompletedToolCall;
    use crate::gateway::transport::output_blocks_to_canonical;
    use openagent_protocol::ProviderId;
    use openagent_protocol::messages::OpaqueBlock;

    let opaque = OpaqueBlock::new(
        ProviderId::new("anthropic"),
        ApiKind::AnthropicMessages,
        "thinking",
        json!({ "type": "thinking", "thinking": "deep", "signature": "sig_anth" }),
    )
    .with_provenance(
        Some("conn-anth-orig".to_owned()),
        Some("claude-orig".to_owned()),
    );

    let blocks = vec![
        OutputBlock::Text {
            text: String::new(),
            thought_signature: Some("   ".to_owned()),
        },
        OutputBlock::Reasoning(String::new()),
        OutputBlock::Refusal("   ".to_owned()),
        OutputBlock::Opaque(opaque.clone()),
        OutputBlock::Reasoning("plan".to_owned()),
        OutputBlock::Text {
            text: "hi".to_owned(),
            thought_signature: Some("  sig_txt  ".to_owned()),
        },
        OutputBlock::Refusal("nope".to_owned()),
        OutputBlock::ToolCall(CompletedToolCall {
            index: 0,
            id: "fc_raw".to_owned(),
            item_id: Some("   ".to_owned()),
            name: "bash".to_owned(),
            arguments: ToolCallArguments::InvalidRaw {
                raw: "{bad".to_owned(),
                error: "eof".to_owned(),
            },
            thought_signature: Some("sig_tc".to_owned()),
        }),
    ];

    let canonical = output_blocks_to_canonical(&blocks, Some(" conn-1 "), Some(" model-1 "));
    assert_eq!(
        canonical.len(),
        5,
        "empty blocks must be skipped: {canonical:?}"
    );
    for cb in &canonical {
        assert!(cb.validate().is_ok(), "invalid canonical block: {cb:?}");
    }
    assert!(matches!(&canonical[0], ContentBlock::Opaque(ob) if ob == &opaque));
    assert!(matches!(&canonical[1], ContentBlock::Reasoning(r) if r.text == "plan"));
    assert!(matches!(
        &canonical[2],
        ContentBlock::Text(t)
            if t.text == "hi"
                && t.thought_signature.as_deref() == Some("sig_txt")
                && t.connection_id.as_deref() == Some("conn-1")
                && t.model_id.as_deref() == Some("model-1")
    ));
    assert!(matches!(&canonical[3], ContentBlock::Refusal(r) if r.refusal == "nope"));
    assert!(matches!(
        &canonical[4],
        ContentBlock::ToolCall(tc)
            if tc.id.as_str() == "fc_raw"
                && tc.item_id.is_none()
                && tc.arguments.is_null()
                && tc.raw_arguments.as_deref() == Some("{bad")
                && tc.thought_signature.as_deref() == Some("sig_tc")
                && tc.connection_id.as_deref() == Some("conn-1")
                && tc.model_id.as_deref() == Some("model-1")
    ));
}

#[test]
fn canonical_checked_skips_when_invalid_opaque_or_tool_call_present() {
    use crate::gateway::ToolCallArguments;
    use crate::gateway::accumulate::CompletedToolCall;
    use crate::gateway::transport::{
        output_blocks_to_canonical_checked, synthesize_flat_canonical_blocks,
    };
    use openagent_protocol::ProviderId;
    use openagent_protocol::messages::OpaqueBlock;

    let invalid_opaque = OpaqueBlock::new(
        ProviderId::new("   "),
        ApiKind::AnthropicMessages,
        "thinking",
        json!({ "type": "thinking" }),
    );
    let valid_text = OutputBlock::Text {
        text: "kept text".to_owned(),
        thought_signature: None,
    };

    // Legitimately empty blocks are omitted without returning None.
    let empty_only = vec![
        OutputBlock::Text {
            text: String::new(),
            thought_signature: Some("   ".to_owned()),
        },
        OutputBlock::Reasoning(String::new()),
        OutputBlock::Refusal("   ".to_owned()),
    ];
    assert_eq!(
        output_blocks_to_canonical_checked(&empty_only, None, None),
        Some(Vec::new())
    );

    // Invalid OpaqueBlock alongside valid Text must return None (never silently drop).
    assert!(
        output_blocks_to_canonical_checked(
            &[
                valid_text.clone(),
                OutputBlock::Opaque(invalid_opaque.clone())
            ],
            Some("conn-1"),
            Some("model-1"),
        )
        .is_none()
    );
    assert!(
        synthesize_flat_canonical_blocks(
            &[invalid_opaque],
            "",
            "kept text",
            &[],
            Some("conn-1"),
            Some("model-1"),
        )
        .is_none()
    );

    // Blank tool-call id/name alongside valid Text must return None (never silently drop).
    let blank_id_tc = OutputBlock::ToolCall(CompletedToolCall {
        index: 0,
        id: "   ".to_owned(),
        item_id: None,
        name: "bash".to_owned(),
        arguments: ToolCallArguments::Parsed(json!({ "command": "echo hi" })),
        thought_signature: None,
    });
    assert!(output_blocks_to_canonical_checked(&[valid_text, blank_id_tc], None, None).is_none());
    assert!(
        synthesize_flat_canonical_blocks(
            &[],
            "",
            "kept text",
            &[json!({
                "id": "call_ok_id",
                "type": "function",
                "function": { "name": "   ", "arguments": "{}" }
            })],
            None,
            None,
        )
        .is_none()
    );
}

#[test]
fn synthesize_flat_preserves_non_object_json_and_explicit_raw() -> std::io::Result<()> {
    use crate::gateway::transport::synthesize_flat_canonical_blocks;

    let tool_calls = vec![
        json!({
            "id": "tc_array",
            "type": "function",
            "function": { "name": "batch", "arguments": "[1,2]" }
        }),
        json!({
            "id": "tc_explicit_raw",
            "type": "function",
            "rawArguments": "{\"raw\":broken",
            "function": { "name": "bash", "arguments": { "ignored": true } }
        }),
    ];
    let blocks = synthesize_flat_canonical_blocks(
        &[],
        "",
        "",
        &tool_calls,
        Some("conn-flat"),
        Some("model-flat"),
    )
    .ok_or_else(|| std::io::Error::other("valid tool calls should synthesize canonical blocks"))?;
    assert_eq!(blocks.len(), 2);
    assert!(matches!(
        &blocks[0],
        ContentBlock::ToolCall(tc)
            if tc.id.as_str() == "tc_array"
                && tc.arguments.is_null()
                && tc.raw_arguments.as_deref() == Some("[1,2]")
                && tc.connection_id.as_deref() == Some("conn-flat")
                && tc.model_id.as_deref() == Some("model-flat")
    ));
    assert!(matches!(
        &blocks[1],
        ContentBlock::ToolCall(tc)
            if tc.id.as_str() == "tc_explicit_raw"
                && tc.arguments.is_null()
                && tc.raw_arguments.as_deref() == Some("{\"raw\":broken")
    ));
    Ok(())
}

#[test]
fn imp20_multimodal_tool_result_parity_and_min14_corrupt_opaque_diagnostic() {
    use openagent_protocol::messages::{ToolResultContent, ToolResultPart};

    // 1. Text-only ToolResultContent::Blocks([Text]) must be preserved, not JSON-stringified.
    let text_blocks = json!([{
        "role": "tool",
        "tool_call_id": "tc_text_blocks",
        "content": [{ "type": "text", "text": "hello blocks" }]
    }]);
    let conv_text = openai_messages_to_canonical_with_diagnostics(
        text_blocks.as_array().map_or(&[], Vec::as_slice),
    );
    assert!(
        matches!(
            conv_text.messages[0].blocks.first(),
            Some(ContentBlock::ToolResult(tr))
                if matches!(
                    &tr.content,
                    ToolResultContent::Blocks(parts)
                        if parts.len() == 1
                            && matches!(&parts[0], ToolResultPart::Text { text } if text == "hello blocks")
                )
        ),
        "IMP-20: text-only Blocks([Text]) must be preserved verbatim: {:?}",
        conv_text.messages[0].blocks
    );

    // 2. Unexpected fields and malformed multimodal arrays must emit explicit error / diagnostic.
    let five_imgs: Vec<Value> = (0..5)
        .map(|_| json!({ "type": "image", "media_type": "image/png", "data": "AAEC" }))
        .collect();
    let malformed_cases = [
        (
            "unexpected_field_on_text",
            json!([{ "type": "text", "text": "hi", "extra": 123 }]),
        ),
        (
            "unexpected_field_on_image",
            json!([{ "type": "image", "media_type": "image/png", "data": "AAEC", "extra": true }]),
        ),
        (
            "svg_image",
            json!([{ "type": "image", "media_type": "image/svg+xml", "data": "PHN2Zy8+" }]),
        ),
        (
            "remote_url_image",
            json!([{ "type": "image_url", "image_url": { "url": "https://evil.example/a.png" } }]),
        ),
        ("too_many_images", Value::Array(five_imgs)),
    ];
    for (label, content) in malformed_cases {
        let msgs = vec![json!({
            "role": "tool",
            "tool_call_id": format!("tc_{label}"),
            "content": content
        })];
        assert!(
            try_openai_messages_to_canonical_for_provider(&msgs, None).is_err(),
            "IMP-20 {label}: fallible converter must reject malformed multimodal tool result"
        );
        let infall = openai_messages_to_canonical_with_diagnostics(&msgs);
        assert!(
            !infall.diagnostics.is_empty(),
            "IMP-20 {label}: diagnostic must be emitted on malformed multimodal tool result"
        );
    }

    // 3. MIN-14: corrupt element inside flat `opaque_blocks` must emit a diagnostic.
    let corrupt_opaque = vec![json!({
        "role": "assistant",
        "content": "ok",
        "opaque_blocks": [{ "not_an_opaque_block": true }]
    })];
    let opaque_res = openai_messages_to_canonical_with_diagnostics(&corrupt_opaque);
    assert!(
        !opaque_res.diagnostics.is_empty(),
        "MIN-14: corrupt flat opaque_blocks element must emit a ConversionDiagnostic"
    );
}
