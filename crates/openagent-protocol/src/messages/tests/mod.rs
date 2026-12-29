mod continuation;
mod round_trip;
mod tool_result;
mod validation;

use crate::ids::ToolCallId;
use crate::messages::{CanonicalMessage, ContentBlock, OpaqueBlock};
use serde::Serialize;

pub(super) const GOLDEN_CONVERSATION: &str = r#"[
    {
        "id": "msg_user_1",
        "role": "user",
        "metadata": { "traceId": "trace-golden-001" },
        "blocks": [
            {
                "type": "text",
                "text": "Inspect the attached diagram and run the test suite.",
                "cache_control": { "type": "ephemeral", "ttl": "1h" },
                "annotations": [{ "type": "citation", "index": 0, "note": "vendor extension" }]
            },
            {
                "type": "image",
                "source": {
                    "type": "base64",
                    "media_type": "image/png",
                    "data": "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAusB9Y9ZQmcAAAAASUVORK5CYII=",
                    "vendorSourceTag": "vision-v2"
                },
                "cache_control": { "type": "ephemeral" }
            },
            {
                "type": "image",
                "source": {
                    "type": "url",
                    "url": "https://example.com/diagram.png",
                    "detail": "high"
                }
            }
        ]
    },
    {
        "id": "msg_assistant_1",
        "role": "assistant",
        "blocks": [
            {
                "type": "reasoning",
                "text": "I should inspect the workspace before launching tests.",
                "summaryFormat": "paragraph"
            },
            {
                "type": "opaque",
                "providerId": "anthropic-primary",
                "apiKind": "anthropic_messages",
                "blockType": "thinking",
                "rawJson": {
                    "type": "thinking",
                    "thinking": "The tool call needs the workspace test command.",
                    "signature": "EqQBCgIYAhIM1gbcDa9GJwZA2b3hGgxBdjrkzLoky3dl1pkiOpaqueSignature==",
                    "vendorMeta": { "signatureVersion": 4 }
                }
            },
            {
                "type": "opaque",
                "providerId": "anthropic-primary",
                "apiKind": "anthropic_messages",
                "blockType": "redacted_thinking",
                "rawJson": {
                    "type": "redacted_thinking",
                    "data": "EmwKAhgBEgy3vaRedactedCiphertextPayload"
                }
            },
            {
                "type": "opaque",
                "providerId": "openai-primary",
                "apiKind": "openai_responses",
                "blockType": "reasoning",
                "rawJson": {
                    "id": "rs_68c3d4f5e6a7b8c9",
                    "type": "reasoning",
                    "summary": [],
                    "encrypted_content": "gAAAAABnOpenAiReasoningCiphertext"
                }
            },
            {
                "type": "tool_call",
                "id": "toolu_01AbCdEf123456",
                "name": "bash",
                "arguments": { "command": "cargo test -j 1 --workspace", "timeout": 120 },
                "providerItemId": "fc_001"
            }
        ]
    },
    {
        "id": "msg_tool_1",
        "role": "tool",
        "blocks": [
            {
                "type": "tool_result",
                "toolCallId": "toolu_01AbCdEf123456",
                "content": "test result: ok. 42 passed; 0 failed",
                "isError": false,
                "cache_control": { "type": "ephemeral" },
                "providerResultMeta": { "latencyMs": 812 }
            },
            {
                "type": "opaque",
                "providerId": "anthropic-primary",
                "apiKind": "anthropic_messages",
                "blockType": "server_tool_use",
                "rawJson": {
                    "type": "server_tool_use",
                    "id": "srvtoolu_01UnknownBlock",
                    "name": "web_search",
                    "input": { "query": "rust canonical messages" }
                }
            }
        ]
    }
]"#;

pub(super) fn to_json<T: Serialize>(value: &T) -> Result<String, String> {
    serde_json::to_string(value).map_err(|error| error.to_string())
}

pub(super) fn from_json<T: serde::de::DeserializeOwned>(json: &str) -> Result<T, String> {
    serde_json::from_str(json).map_err(|error| error.to_string())
}

pub(super) fn golden_conversation() -> Result<Vec<CanonicalMessage>, String> {
    from_json(GOLDEN_CONVERSATION)
}

pub(super) fn find_opaque<'a>(
    message: &'a CanonicalMessage,
    block_type: &str,
) -> Option<&'a OpaqueBlock> {
    message.blocks.iter().find_map(|block| match block {
        ContentBlock::Opaque(opaque) if opaque.block_type == block_type => Some(opaque),
        _ => None,
    })
}

pub(super) fn find_tool_call_id(message: &CanonicalMessage) -> Option<&ToolCallId> {
    message.blocks.iter().find_map(|block| match block {
        ContentBlock::ToolCall(call) => Some(&call.id),
        _ => None,
    })
}

pub(super) fn find_tool_result_id(message: &CanonicalMessage) -> Option<&ToolCallId> {
    message.blocks.iter().find_map(|block| match block {
        ContentBlock::ToolResult(result) => Some(&result.tool_call_id),
        _ => None,
    })
}
