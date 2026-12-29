//! Integration tests for Phase 2 Task 8 `GatewayClient` synchronous facades,
//! bounded channel drain-before-terminal ordering, cancellation at every stage,
//! sink panic/drop safety, shutdown behavior, `probe`, `discover`, and
//! `complete`.

mod bounds;
mod cancel;
mod coverage;
mod lifecycle;
mod ops;
mod ops_security;
mod stream;

use crate::gateway::client::{
    DeadlineConfig, DecodeMode, GatewayClient, GatewayError, GatewayLimits, GatewayRequest,
    GatewayRuntime,
};
use crate::gateway::{CompiledProviderRequest, ProviderTarget};
use openagent_protocol::messages::ApiKind;
use openagent_protocol::{AuthHeaderMode, ModelCapabilities, ProviderId, ProviderSourceKind};
use serde_json::json;
use std::sync::Arc;

use crate::gateway::client::Credential;

fn test_target(base_url: &str, auth_mode: AuthHeaderMode) -> ProviderTarget {
    ProviderTarget {
        provider_id: ProviderId::new("prov-test"),
        api_kind: ApiKind::OpenAiChatCompletions,
        base_url: base_url.to_owned(),
        auth_mode,
        provider_preset: None,
        model_id: "gpt-test".to_owned(),
        capabilities: ModelCapabilities::conservative_for(
            ApiKind::OpenAiChatCompletions,
            "gpt-test",
        ),
    }
}

fn test_request(
    base_url: &str,
    source_kind: ProviderSourceKind,
    auth_mode: AuthHeaderMode,
    credential: Credential,
    mode: DecodeMode,
) -> GatewayRequest {
    let target = test_target(base_url, auth_mode);
    let url = format!("{base_url}/chat/completions");
    let compiled = CompiledProviderRequest {
        url,
        headers: Vec::new(),
        body: json!({
            "model": "gpt-test",
            "stream": matches!(mode, DecodeMode::Stream),
            "messages": [{ "role": "user", "content": "hi" }],
        }),
        omitted_blocks: Vec::new(),
        tool_result_representations: Vec::new(),
        aliases: Arc::default(),
        connection_id: None,
    };
    GatewayRequest {
        source_kind,
        target,
        compiled,
        credential,
        mode,
        deadlines: DeadlineConfig::default(),
        retain_raw_body: false,
    }
}

fn openai_delta_frame(
    id: &str,
    text: &str,
    finish: Option<&str>,
    usage: Option<(u64, u64)>,
) -> Vec<u8> {
    let mut obj = json!({
        "id": id,
        "choices": [{
            "index": 0,
            "delta": { "content": text },
            "finish_reason": finish,
        }],
    });
    if let Some((prompt, completion)) = usage {
        obj["usage"] = json!({
            "prompt_tokens": prompt,
            "completion_tokens": completion,
        });
    }
    format!("data: {obj}\n\n").into_bytes()
}

fn make_client(
    limits: GatewayLimits,
) -> Result<(Arc<GatewayRuntime>, Arc<GatewayClient>), GatewayError> {
    let rt = GatewayRuntime::new()?;
    let client = GatewayClient::new(Arc::clone(&rt), limits);
    Ok((rt, client))
}
