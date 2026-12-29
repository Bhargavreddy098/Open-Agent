//! Golden compile, SSE decode, continuation, streaming, fallback, and
//! cross-provider omission tests for all 4 concrete gateway adapters.

mod adapters;
mod anthropic_contract;
mod client;
mod decoder_limits_11;
mod fixtures_contract;
mod g2_schema_normalization;
mod gemini_contract;
pub(crate) mod mock_http;
mod openai_chat_contract;
mod openai_responses_contract;
mod r2_alias_roundtrip;
mod r3_replay_and_provenance;
mod r4_bounds_and_security;
mod r5_provider_protocol;
mod r6_d2_serde_usage;
mod r7_regressions;
mod r8_remediation;
mod refusal_and_convert;
mod streaming;
mod tool_result_multimodal;

use super::*;
use openagent_protocol::messages::{
    CanonicalRole, ContentBlock, OpaqueBlock, TextBlock, ToolCallBlock, ToolResultBlock,
};
use openagent_protocol::{AuthHeaderMode, MessageId, ModelCapabilities, ProviderId, ToolCallId};
use serde_json::json;
use std::collections::BTreeMap;

pub(super) fn target_for(
    provider_id: &str,
    api_kind: ApiKind,
    base_url: &str,
    model: &str,
) -> ProviderTarget {
    ProviderTarget {
        provider_id: ProviderId::new(provider_id),
        api_kind,
        base_url: base_url.to_owned(),
        auth_mode: match api_kind {
            ApiKind::AnthropicMessages => AuthHeaderMode::ApiKeyHeader,
            ApiKind::GeminiGenerateContent => AuthHeaderMode::GoogleApiKeyHeader,
            _ => AuthHeaderMode::Bearer,
        },
        provider_preset: None,
        model_id: model.to_owned(),
        capabilities: ModelCapabilities::conservative_for(api_kind, model),
    }
}

pub(super) fn sample_anthropic_conversation(pid: &str) -> Vec<CanonicalMessage> {
    let thinking = OpaqueBlock::new(
        pid,
        ApiKind::AnthropicMessages,
        "thinking",
        json!({
            "type": "thinking",
            "thinking": "Let me inspect Cargo.toml",
            "signature": "sig_opaque_abc123"
        }),
    );
    vec![
        CanonicalMessage {
            id: MessageId::new("m1"),
            role: CanonicalRole::User,
            blocks: vec![ContentBlock::Text(TextBlock::new("Check workspace"))],
            extra: BTreeMap::default(),
        },
        CanonicalMessage {
            id: MessageId::new("m2"),
            role: CanonicalRole::Assistant,
            blocks: vec![
                ContentBlock::Opaque(thinking),
                ContentBlock::ToolCall(ToolCallBlock {
                    id: ToolCallId::new("call_1"),
                    name: "bash".to_owned(),
                    arguments: json!({ "command": "ls" }),
                    raw_arguments: None,
                    thought_signature: None,
                    connection_id: None,
                    model_id: None,
                    item_id: None,
                    cache_control: None,
                    extra: BTreeMap::default(),
                }),
            ],
            extra: BTreeMap::default(),
        },
        CanonicalMessage {
            id: MessageId::new("m3"),
            role: CanonicalRole::Tool,
            blocks: vec![ContentBlock::ToolResult(ToolResultBlock {
                tool_call_id: ToolCallId::new("call_1"),
                tool_name: None,
                content: "Cargo.toml".into(),
                is_error: false,
                cache_control: None,
                extra: BTreeMap::default(),
            })],
            extra: BTreeMap::default(),
        },
    ]
}

#[test]
fn extract_function_tool_rejects_null_parameters() {
    let tool = json!({
        "type": "function",
        "function": {
            "name": "broken_tool",
            "description": "null schema",
            "parameters": null
        }
    });
    assert!(
        extract_function_tool(&tool).is_none(),
        "expected parameters: null to be rejected instead of returned as Value::Null"
    );
}
