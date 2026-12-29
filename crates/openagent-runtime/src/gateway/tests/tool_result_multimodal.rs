//! Tests for Task 4.6.2: multimodal `ToolResultContent`, Gemini 3+ gating,
//! `P8` downgrade/typed-error handling, and per-turn wire-byte caps.

use super::target_for;
use crate::gateway::{CompileError, CompileOptions, ProviderAdapter, ToolResultRepresentation};
use openagent_protocol::messages::{
    ApiKind, CanonicalMessage, CanonicalRole, ContentBlock, MAX_TOOL_RESULT_DECODED_IMAGE_BYTES,
    OMITTED_IMAGE_TOOL_RESULT_PLACEHOLDER, ToolCallBlock, ToolResultBlock, ToolResultContent,
    ToolResultPart,
};
use openagent_protocol::{MessageId, ToolCallId};
use serde_json::json;
use std::collections::BTreeMap;

fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0];
        let b1 = chunk.get(1).copied().unwrap_or(0);
        let b2 = chunk.get(2).copied().unwrap_or(0);
        let n = (u32::from(b0) << 16) | (u32::from(b1) << 8) | u32::from(b2);
        out.push(TABLE[((n >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((n >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(n & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn mixed_tool_conversation(img_b64: &str) -> Vec<CanonicalMessage> {
    vec![
        CanonicalMessage::new(
            MessageId::new("u1"),
            CanonicalRole::User,
            vec![ContentBlock::Text(
                openagent_protocol::messages::TextBlock::new("take screenshot"),
            )],
        ),
        CanonicalMessage::new(
            MessageId::new("a1"),
            CanonicalRole::Assistant,
            vec![ContentBlock::ToolCall(ToolCallBlock::new(
                ToolCallId::new("call_shot"),
                "screenshot",
                json!({}),
            ))],
        ),
        CanonicalMessage {
            id: MessageId::new("t1"),
            role: CanonicalRole::Tool,
            blocks: vec![ContentBlock::ToolResult(ToolResultBlock {
                tool_call_id: ToolCallId::new("call_shot"),
                tool_name: Some("screenshot".to_owned()),
                content: ToolResultContent::Blocks(vec![
                    ToolResultPart::Text {
                        text: "captured main window".to_owned(),
                    },
                    ToolResultPart::Image {
                        media_type: "image/png".to_owned(),
                        data: img_b64.to_owned(),
                    },
                ]),
                is_error: false,
                cache_control: None,
                extra: BTreeMap::default(),
            })],
            extra: BTreeMap::default(),
        },
    ]
}

#[test]
fn gemini_multimodal_tool_result_gated_to_gemini_3_plus_and_keeps_response()
-> Result<(), Box<dyn std::error::Error>> {
    let img_b64 = encode_base64(b"fake-png-content");
    let msgs = mixed_tool_conversation(&img_b64);

    // Gemini 3+ with vision_input emits functionResponse.parts AND sibling response object.
    let mut g3 = target_for(
        "prov-gm",
        ApiKind::GeminiGenerateContent,
        "https://generativelanguage.googleapis.com",
        "gemini-3-flash-preview",
    );
    g3.capabilities.vision_input = true;
    let compiled_g3 = ProviderAdapter::GeminiGenerateContent.compile_checked(
        &g3,
        &msgs,
        &CompileOptions::default(),
        None,
    )?;
    let fr_g3 = &compiled_g3.body["contents"][2]["parts"][0]["functionResponse"];
    assert_eq!(fr_g3["name"], "screenshot");
    assert_eq!(fr_g3["response"]["content"], "captured main window");
    assert_eq!(fr_g3["response"]["isError"], false);
    assert_eq!(fr_g3["parts"][0]["inlineData"]["mimeType"], "image/png");
    assert_eq!(fr_g3["parts"][0]["inlineData"]["data"], img_b64);
    assert_eq!(compiled_g3.omitted_blocks, []);

    // Gemini 2.5 MUST NOT emit functionResponse.parts — applies P8 downgrade.
    let mut g25 = target_for(
        "prov-gm",
        ApiKind::GeminiGenerateContent,
        "https://generativelanguage.googleapis.com",
        "gemini-2.5-pro",
    );
    g25.capabilities.vision_input = true;
    let compiled_g25 = ProviderAdapter::GeminiGenerateContent.compile_checked(
        &g25,
        &msgs,
        &CompileOptions::default(),
        None,
    )?;
    let fr_g25 = &compiled_g25.body["contents"][2]["parts"][0]["functionResponse"];
    assert!(
        fr_g25.get("parts").is_none(),
        "gemini-2.5 must not emit functionResponse.parts: {fr_g25}"
    );
    let content_str = fr_g25["response"]["content"].as_str().unwrap_or("");
    assert!(content_str.contains("captured main window"));
    assert!(content_str.contains(OMITTED_IMAGE_TOOL_RESULT_PLACEHOLDER));
    assert!(!content_str.contains(&img_b64));
    assert!(compiled_g25.tool_result_representations.iter().any(|r| {
        matches!(
            r,
            ToolResultRepresentation::PartialUnsupportedMedia {
                omitted_images: 1,
                ..
            }
        )
    }));
    assert!(
        !compiled_g25.omitted_blocks.is_empty(),
        "P8 downgrade must emit an OmittedBlock diagnostic"
    );

    // Gemini 2.5 with require_lossless_tool_results returns typed error.
    let strict_opts = CompileOptions {
        require_lossless_tool_results: true,
        ..CompileOptions::default()
    };
    let err =
        ProviderAdapter::GeminiGenerateContent.compile_checked(&g25, &msgs, &strict_opts, None);
    assert!(
        matches!(
            err,
            Err(CompileError::UnsupportedMultimodalToolResult {
                api_kind: ApiKind::GeminiGenerateContent,
                ..
            })
        ),
        "expected UnsupportedMultimodalToolResult for gemini-2.5 strict mode, got {err:?}"
    );

    Ok(())
}

#[test]
fn p8_openai_chat_mixed_tool_result_preserves_text_and_emits_partial_or_typed_error()
-> Result<(), Box<dyn std::error::Error>> {
    let img_b64 = encode_base64(b"png-chat-test");
    let msgs = mixed_tool_conversation(&img_b64);
    let mut chat = target_for(
        "prov-oa",
        ApiKind::OpenAiChatCompletions,
        "https://api.openai.com/v1",
        "gpt-4o",
    );
    chat.capabilities.vision_input = true;

    // Default (lenient) P8 downgrade: keeps text, inserts placeholder, never leaks base64,
    // emits PartialUnsupportedMedia AND OmittedBlock diagnostic.
    let compiled = ProviderAdapter::OpenAiChatCompletions.compile_checked(
        &chat,
        &msgs,
        &CompileOptions::default(),
        None,
    )?;
    let tool_msg = &compiled.body["messages"][2];
    assert_eq!(tool_msg["role"], "tool");
    let content = tool_msg["content"].as_str().unwrap_or("");
    assert!(content.contains("captured main window"), "{content}");
    assert!(
        content.contains(OMITTED_IMAGE_TOOL_RESULT_PLACEHOLDER),
        "{content}"
    );
    assert!(
        !content.contains(&img_b64),
        "must not leak base64: {content}"
    );
    assert!(compiled.tool_result_representations.iter().any(|r| {
        matches!(
            r,
            ToolResultRepresentation::PartialUnsupportedMedia {
                tool_call_id,
                omitted_images: 1,
                ..
            } if tool_call_id == "call_shot"
        )
    }));
    assert!(
        compiled
            .omitted_blocks
            .iter()
            .any(|o| o.block_type == "tool_result_image"),
        "expected tool_result_image OmittedBlock, got {:?}",
        compiled.omitted_blocks
    );

    // Strict mode: returns typed error.
    let strict_opts = CompileOptions {
        require_lossless_tool_results: true,
        ..CompileOptions::default()
    };
    let err =
        ProviderAdapter::OpenAiChatCompletions.compile_checked(&chat, &msgs, &strict_opts, None);
    assert!(
        matches!(
            err,
            Err(CompileError::UnsupportedMultimodalToolResult {
                api_kind: ApiKind::OpenAiChatCompletions,
                ..
            })
        ),
        "expected UnsupportedMultimodalToolResult for openai_chat strict mode, got {err:?}"
    );

    Ok(())
}

#[test]
fn multimodal_caps_allow_4x1mib_decoded_within_6mib_wire_and_reject_over_cap()
-> Result<(), Box<dyn std::error::Error>> {
    let one_mib_b64 = encode_base64(&vec![0x42u8; MAX_TOOL_RESULT_DECODED_IMAGE_BYTES]);
    let mut ant = target_for(
        "prov-ant",
        ApiKind::AnthropicMessages,
        "https://api.anthropic.com",
        "claude-sonnet-4-20250514",
    );
    ant.capabilities.vision_input = true;

    // 4 x 1 MiB images in one tool result (5.33 MiB base64 <= 6 MiB wire cap) succeeds.
    let four_parts: Vec<ToolResultPart> = (0..4)
        .map(|_| ToolResultPart::Image {
            media_type: "image/png".to_owned(),
            data: one_mib_b64.clone(),
        })
        .collect();
    let ok_msgs = vec![
        CanonicalMessage::new(
            MessageId::new("u1"),
            CanonicalRole::User,
            vec![ContentBlock::Text(
                openagent_protocol::messages::TextBlock::new("go"),
            )],
        ),
        CanonicalMessage::new(
            MessageId::new("a1"),
            CanonicalRole::Assistant,
            vec![ContentBlock::ToolCall(ToolCallBlock::new(
                ToolCallId::new("c1"),
                "shot",
                json!({}),
            ))],
        ),
        CanonicalMessage::new(
            MessageId::new("t1"),
            CanonicalRole::Tool,
            vec![ContentBlock::ToolResult(ToolResultBlock::new(
                "c1",
                ToolResultContent::Blocks(four_parts),
            ))],
        ),
    ];
    let compiled_ok = ProviderAdapter::AnthropicMessages.compile_checked(
        &ant,
        &ok_msgs,
        &CompileOptions::default(),
        None,
    )?;
    assert_eq!(
        compiled_ok.body["messages"][2]["content"][0]["content"]
            .as_array()
            .map(Vec::len),
        Some(4)
    );

    // 5 x 1 MiB images across two tool results in one turn (~6.67 MiB base64 > 6 MiB) MUST fail!
    let over_msgs = vec![
        CanonicalMessage::new(
            MessageId::new("u1"),
            CanonicalRole::User,
            vec![ContentBlock::Text(
                openagent_protocol::messages::TextBlock::new("go"),
            )],
        ),
        CanonicalMessage::new(
            MessageId::new("a1"),
            CanonicalRole::Assistant,
            vec![
                ContentBlock::ToolCall(ToolCallBlock::new("c1", "shot", json!({}))),
                ContentBlock::ToolCall(ToolCallBlock::new("c2", "shot", json!({}))),
            ],
        ),
        CanonicalMessage::new(
            MessageId::new("t1"),
            CanonicalRole::Tool,
            vec![
                ContentBlock::ToolResult(ToolResultBlock::new(
                    "c1",
                    ToolResultContent::Blocks(
                        (0..3)
                            .map(|_| ToolResultPart::Image {
                                media_type: "image/png".to_owned(),
                                data: one_mib_b64.clone(),
                            })
                            .collect(),
                    ),
                )),
                ContentBlock::ToolResult(ToolResultBlock::new(
                    "c2",
                    ToolResultContent::Blocks(
                        (0..2)
                            .map(|_| ToolResultPart::Image {
                                media_type: "image/png".to_owned(),
                                data: one_mib_b64.clone(),
                            })
                            .collect(),
                    ),
                )),
            ],
        ),
    ];
    let err = ProviderAdapter::AnthropicMessages.compile_checked(
        &ant,
        &over_msgs,
        &CompileOptions::default(),
        None,
    );
    assert!(
        matches!(err, Err(CompileError::MultimodalLimitExceeded { .. })),
        "expected MultimodalLimitExceeded for >6 MiB wire bytes/turn, got {err:?}"
    );
    Ok(())
}

#[test]
fn anthropic_and_responses_encode_multimodal_tool_results_and_downgrade_without_vision()
-> Result<(), Box<dyn std::error::Error>> {
    let img_b64 = encode_base64(b"wire-shape-png");
    let msgs = mixed_tool_conversation(&img_b64);

    // Anthropic with vision_input emits image block with base64 source.
    let mut ant = target_for(
        "prov-ant",
        ApiKind::AnthropicMessages,
        "https://api.anthropic.com",
        "claude-sonnet-4-20250514",
    );
    ant.capabilities.vision_input = true;
    let ant_ok = ProviderAdapter::AnthropicMessages.compile_checked(
        &ant,
        &msgs,
        &CompileOptions::default(),
        None,
    )?;
    let ant_parts = &ant_ok.body["messages"][2]["content"][0]["content"];
    assert_eq!(ant_parts[0]["type"], "text");
    assert_eq!(ant_parts[1]["type"], "image");
    assert_eq!(ant_parts[1]["source"]["type"], "base64");
    assert_eq!(ant_parts[1]["source"]["media_type"], "image/png");
    assert_eq!(ant_parts[1]["source"]["data"], img_b64);

    // Anthropic without vision_input applies P8 downgrade or strict error.
    ant.capabilities.vision_input = false;
    let ant_down = ProviderAdapter::AnthropicMessages.compile_checked(
        &ant,
        &msgs,
        &CompileOptions::default(),
        None,
    )?;
    assert!(ant_down.body["messages"][2]["content"][0]["content"].is_string());
    assert!(
        ant_down
            .tool_result_representations
            .iter()
            .any(|r| matches!(
                r,
                ToolResultRepresentation::PartialUnsupportedMedia {
                    omitted_images: 1,
                    ..
                }
            ))
    );
    assert!(matches!(
        ProviderAdapter::AnthropicMessages.compile_checked(
            &ant,
            &msgs,
            &CompileOptions {
                require_lossless_tool_results: true,
                ..CompileOptions::default()
            },
            None,
        ),
        Err(CompileError::UnsupportedMultimodalToolResult {
            api_kind: ApiKind::AnthropicMessages,
            ..
        })
    ));

    // OpenAI Responses with vision_input emits input_text + input_image data URI.
    let mut resp = target_for(
        "prov-oa",
        ApiKind::OpenAiResponses,
        "https://api.openai.com/v1",
        "gpt-4o",
    );
    resp.capabilities.vision_input = true;
    let resp_ok = ProviderAdapter::OpenAiResponses.compile_checked(
        &resp,
        &msgs,
        &CompileOptions::default(),
        None,
    )?;
    let resp_out = &resp_ok.body["input"][2]["output"];
    assert_eq!(resp_out[0]["type"], "input_text");
    assert_eq!(resp_out[1]["type"], "input_image");
    assert_eq!(
        resp_out[1]["image_url"],
        format!("data:image/png;base64,{img_b64}")
    );

    // OpenAI Responses without vision_input applies P8 downgrade or strict error.
    resp.capabilities.vision_input = false;
    let resp_down = ProviderAdapter::OpenAiResponses.compile_checked(
        &resp,
        &msgs,
        &CompileOptions::default(),
        None,
    )?;
    assert!(resp_down.body["input"][2]["output"].is_string());
    assert!(
        resp_down
            .tool_result_representations
            .iter()
            .any(|r| matches!(
                r,
                ToolResultRepresentation::PartialUnsupportedMedia {
                    omitted_images: 1,
                    ..
                }
            ))
    );
    assert!(matches!(
        ProviderAdapter::OpenAiResponses.compile_checked(
            &resp,
            &msgs,
            &CompileOptions {
                require_lossless_tool_results: true,
                ..CompileOptions::default()
            },
            None,
        ),
        Err(CompileError::UnsupportedMultimodalToolResult {
            api_kind: ApiKind::OpenAiResponses,
            ..
        })
    ));

    Ok(())
}

#[test]
fn convert_multimodal_tool_result_preserves_valid_and_redacts_invalid() {
    use crate::gateway::transport;

    let valid_b64 = "iVBORw0KGgoAAAANSUhEUgAAAA==";
    let valid_msgs = vec![json!({
        "role": "tool",
        "tool_call_id": "call_img",
        "name": "screenshot",
        "content": [
            { "type": "text", "text": "captured screen" },
            { "type": "image_url", "image_url": { "url": format!("data:image/png;base64,{valid_b64}") } }
        ]
    })];
    let valid_res = transport::openai_messages_to_canonical_with_diagnostics(&valid_msgs);
    assert_eq!(valid_res.messages.len(), 1);
    assert_eq!(valid_res.diagnostics, []);
    let tr = valid_res.messages[0].blocks.iter().find_map(|b| match b {
        ContentBlock::ToolResult(t) => Some(t),
        _ => None,
    });
    assert!(tr.is_some());
    if let Some(tr) = tr {
        assert!(tr.content.has_images(), "expected preserved image block");
        let text = tr.content.as_text();
        assert!(text.contains("captured screen"), "{text}");
        assert!(
            !text.contains(valid_b64),
            "raw base64 image payload must not leak into text: {text}"
        );
    }

    let invalid_msgs = vec![json!({
        "role": "tool",
        "tool_call_id": "call_bad_img",
        "name": "screenshot",
        "content": [
            { "type": "text", "text": "captured screen" },
            { "type": "image_url", "image_url": { "url": "data:image/svg+xml;base64,PHN2Zy8+" } }
        ]
    })];
    let invalid_res = transport::openai_messages_to_canonical_with_diagnostics(&invalid_msgs);
    assert!(invalid_res.diagnostics.iter().any(|d| matches!(
        d,
        transport::ConversionDiagnostic::UnsupportedMultimodalToolResult { .. }
    )));
    if let Some(ContentBlock::ToolResult(tr)) = invalid_res.messages[0].blocks.first() {
        let text = tr.content.as_text();
        assert!(text.contains("captured screen"), "{text}");
        assert!(text.contains("omitted multimodal image payload"), "{text}");
        assert!(
            !text.contains("PHN2Zy8+"),
            "raw base64 SVG payload must not leak into text: {text}"
        );
    }
}
