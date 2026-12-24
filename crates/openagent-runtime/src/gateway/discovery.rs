//! Native model discovery across OpenAI/OpenAI-compatible, Anthropic, and Gemini.

use crate::agent::{apply_auth, build_client, normalize_api_base};
use crate::secrets::redact_secrets;
use openagent_protocol::messages::ApiKind;
use openagent_protocol::{
    AuthHeaderMode, ModelCapabilities, ModelConfig, ModelPricingMeta, ProviderId,
};
use serde_json::Value;

/// Builds the native discovery endpoint URL and non-secret headers for `api_kind`.
pub fn discovery_endpoint(base_url: &str, api_kind: ApiKind) -> (String, Vec<(String, String)>) {
    let trimmed = base_url.trim().trim_end_matches('/');
    match api_kind {
        ApiKind::AnthropicMessages => {
            let root = trimmed.strip_suffix("/v1").unwrap_or(trimmed);
            (
                format!("{root}/v1/models"),
                vec![("anthropic-version".to_owned(), "2023-06-01".to_owned())],
            )
        }
        ApiKind::GeminiGenerateContent => {
            let root = trimmed
                .strip_suffix("/v1beta")
                .or_else(|| trimmed.strip_suffix("/v1"))
                .unwrap_or(trimmed);
            (format!("{root}/v1beta/models"), Vec::new())
        }
        ApiKind::OpenAiChatCompletions | ApiKind::OpenAiResponses => (
            format!("{}/models", normalize_api_base(base_url)),
            Vec::new(),
        ),
    }
}

/// Fetches models from a provider using its native discovery endpoint and auth mode.
///
/// Never embeds API keys in URL query strings.
///
/// # Errors
///
/// Returns a secret-scrubbed error string on transport, HTTP, or JSON failures.
pub fn discover_provider_models(
    provider_name: &str,
    provider_id: &ProviderId,
    base_url: &str,
    api_kind: ApiKind,
    api_key: Option<&str>,
    auth_mode: AuthHeaderMode,
) -> Result<Vec<ModelConfig>, String> {
    let client = build_client(25)?;
    let (url, extra_headers) = discovery_endpoint(base_url, api_kind);
    let span = tracing::info_span!(
        "provider_discovery",
        provider = %provider_name,
        api_kind = %api_kind.as_str(),
        endpoint = %url
    );
    let _guard = span.enter();

    let mut req = apply_auth(client.get(&url), api_key, auth_mode, base_url);
    for (k, v) in extra_headers {
        req = req.header(k, v);
    }
    let resp = req
        .send()
        .map_err(|e| redact_secrets(&format!("Failed to reach {url}: {e}")))?;
    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().unwrap_or_default();
        return Err(redact_secrets(&format!(
            "HTTP {status}: {}",
            body.chars().take(240).collect::<String>()
        )));
    }
    let payload: Value = resp
        .json()
        .map_err(|e| format!("Invalid models JSON payload: {e}"))?;
    Ok(parse_models_payload(
        provider_name,
        provider_id,
        api_kind,
        base_url,
        &payload,
    ))
}

/// Pure parser turning a provider `/models` JSON payload into [`ModelConfig`] rows.
pub fn parse_models_payload(
    provider_name: &str,
    provider_id: &ProviderId,
    api_kind: ApiKind,
    base_url: &str,
    payload: &Value,
) -> Vec<ModelConfig> {
    let mut models = match api_kind {
        ApiKind::AnthropicMessages => parse_anthropic_models(provider_name, provider_id, payload),
        ApiKind::GeminiGenerateContent => parse_gemini_models(provider_name, provider_id, payload),
        ApiKind::OpenAiChatCompletions | ApiKind::OpenAiResponses => {
            parse_openai_models(provider_name, provider_id, api_kind, base_url, payload)
        }
    };
    models.sort_by(|a, b| {
        b.is_favorite
            .cmp(&a.is_favorite)
            .then_with(|| a.id.cmp(&b.id))
    });
    models
}

fn parse_openai_models(
    provider_name: &str,
    provider_id: &ProviderId,
    api_kind: ApiKind,
    base_url: &str,
    payload: &Value,
) -> Vec<ModelConfig> {
    let Some(items) = payload.get("data").and_then(Value::as_array) else {
        return Vec::new();
    };
    let is_local = base_url.contains("127.0.0.1") || base_url.contains("localhost");
    let mut models = Vec::with_capacity(items.len());
    for item in items {
        let Some(id) = item.get("id").and_then(Value::as_str) else {
            continue;
        };
        let name = item
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or(id)
            .to_owned();
        let context_length = item
            .get("context_length")
            .or_else(|| item.get("max_input_tokens"))
            .and_then(Value::as_u64);
        let max_output_tokens = item
            .get("max_output_tokens")
            .or_else(|| item.pointer("/top_provider/max_completion_tokens"))
            .and_then(Value::as_u64);
        let mut capabilities = ModelCapabilities::conservative_for(api_kind, id);
        if is_local && api_kind == ApiKind::OpenAiChatCompletions {
            capabilities.stream_usage = false;
        }
        if let Some(mods) = item
            .pointer("/architecture/input_modalities")
            .and_then(Value::as_array)
        {
            capabilities.vision_input = mods.iter().any(|m| m.as_str() == Some("image"));
        }
        if let Some(params) = item.get("supported_parameters").and_then(Value::as_array) {
            capabilities.tools = params.iter().any(|p| p.as_str() == Some("tools"));
            capabilities.reasoning = params
                .iter()
                .any(|p| matches!(p.as_str(), Some("reasoning" | "include_reasoning")));
            capabilities.supports_temperature =
                params.iter().any(|p| p.as_str() == Some("temperature"));
            capabilities.supports_top_p = params.iter().any(|p| p.as_str() == Some("top_p"));
            capabilities.supports_stop = params.iter().any(|p| p.as_str() == Some("stop"));
        }
        let pricing = parse_openrouter_pricing(item.get("pricing"));
        models.push(ModelConfig {
            id: id.to_owned(),
            name,
            provider: provider_name.to_owned(),
            provider_id: provider_id.clone(),
            context_length,
            max_output_tokens,
            context_limit_override: None,
            capabilities,
            pricing,
            is_favorite: id.to_lowercase().contains("deepseek"),
        });
    }
    models
}

fn parse_anthropic_models(
    provider_name: &str,
    provider_id: &ProviderId,
    payload: &Value,
) -> Vec<ModelConfig> {
    let Some(items) = payload.get("data").and_then(Value::as_array) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            let id = item.get("id").and_then(Value::as_str)?;
            let name = item
                .get("display_name")
                .or_else(|| item.get("name"))
                .and_then(Value::as_str)
                .unwrap_or(id)
                .to_owned();
            let max_output_tokens = item.get("max_tokens").and_then(Value::as_u64);
            let capabilities = ModelCapabilities::conservative_for(ApiKind::AnthropicMessages, id);
            Some(ModelConfig {
                id: id.to_owned(),
                name,
                provider: provider_name.to_owned(),
                provider_id: provider_id.clone(),
                context_length: item
                    .get("context_window")
                    .and_then(Value::as_u64)
                    .or(Some(200_000)),
                max_output_tokens,
                context_limit_override: None,
                capabilities,
                pricing: None,
                is_favorite: id.to_lowercase().contains("sonnet"),
            })
        })
        .collect()
}

fn parse_gemini_models(
    provider_name: &str,
    provider_id: &ProviderId,
    payload: &Value,
) -> Vec<ModelConfig> {
    let Some(items) = payload.get("models").and_then(Value::as_array) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            if let Some(methods) = item
                .get("supportedGenerationMethods")
                .and_then(Value::as_array)
            {
                let supports_gen = methods
                    .iter()
                    .any(|m| m.as_str() == Some("generateContent"));
                if !supports_gen {
                    return None;
                }
            }
            let raw_name = item.get("name").and_then(Value::as_str)?;
            let id = raw_name.strip_prefix("models/").unwrap_or(raw_name);
            let display = item
                .get("displayName")
                .and_then(Value::as_str)
                .unwrap_or(id)
                .to_owned();
            let context_length = item.get("inputTokenLimit").and_then(Value::as_u64);
            let max_output_tokens = item.get("outputTokenLimit").and_then(Value::as_u64);
            let capabilities =
                ModelCapabilities::conservative_for(ApiKind::GeminiGenerateContent, id);
            Some(ModelConfig {
                id: id.to_owned(),
                name: display,
                provider: provider_name.to_owned(),
                provider_id: provider_id.clone(),
                context_length,
                max_output_tokens,
                context_limit_override: None,
                capabilities,
                pricing: None,
                is_favorite: id.to_lowercase().contains("flash"),
            })
        })
        .collect()
}

/// Parses OpenRouter-style string USD/token pricing (`"0.000003"`) into
/// integer micro-dollars per million tokens.
fn parse_openrouter_pricing(value: Option<&Value>) -> Option<ModelPricingMeta> {
    let obj = value?.as_object()?;
    let prompt = parse_usd_per_token_to_micros_per_mtok(obj.get("prompt")?)?;
    let completion = parse_usd_per_token_to_micros_per_mtok(obj.get("completion")?)?;
    let cached = obj
        .get("input_cache_read")
        .and_then(parse_usd_per_token_to_micros_per_mtok);
    let cache_write = obj
        .get("input_cache_write")
        .and_then(parse_usd_per_token_to_micros_per_mtok);
    let meta = ModelPricingMeta {
        input_usd_micros_per_million: prompt,
        cached_input_usd_micros_per_million: cached,
        cache_write_usd_micros_per_million: cache_write,
        output_usd_micros_per_million: completion,
    };
    meta.is_valid().then_some(meta)
}

#[allow(clippy::cast_possible_truncation)]
fn parse_usd_per_token_to_micros_per_mtok(val: &Value) -> Option<i64> {
    let per_token = match val {
        Value::String(s) => s.trim().parse::<f64>().ok()?,
        Value::Number(n) => n.as_f64()?,
        _ => return None,
    };
    if !per_token.is_finite() || per_token < 0.0 {
        return None;
    }
    // 1 USD/token * 1_000_000 tokens/Mtok * 1_000_000 micro-USD/USD = 1e12 micro-USD/Mtok.
    let micros = (per_token * 1_000_000_000_000.0).round();
    #[allow(clippy::cast_precision_loss)]
    let max_micros = i64::MAX as f64;
    if !micros.is_finite() || micros < 0.0 || micros > max_micros {
        return None;
    }
    Some(micros as i64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_openrouter_pricing_and_capabilities() {
        let payload = json!({
            "data": [{
                "id": "anthropic/claude-sonnet-4",
                "name": "Claude Sonnet 4",
                "context_length": 200_000,
                "top_provider": { "max_completion_tokens": 16384 },
                "architecture": { "input_modalities": ["text", "image"] },
                "supported_parameters": ["tools", "reasoning", "temperature"],
                "pricing": { "prompt": "0.000003", "completion": "0.000015" }
            }]
        });
        let models = parse_models_payload(
            "OpenRouter",
            &ProviderId::new("prov-or"),
            ApiKind::OpenAiChatCompletions,
            "https://openrouter.ai/api/v1",
            &payload,
        );
        assert_eq!(models.len(), 1);
        let m = &models[0];
        assert_eq!(m.context_length, Some(200_000));
        assert_eq!(m.max_output_tokens, Some(16_384));
        assert!(m.capabilities.vision_input);
        assert!(m.capabilities.reasoning);
        assert!(!m.capabilities.supports_top_p);
        assert_eq!(
            m.pricing.map(|p| p.input_usd_micros_per_million),
            Some(3_000_000)
        );
    }

    #[test]
    fn parses_gemini_and_filters_non_generate_content_models() {
        let payload = json!({
            "models": [
                {
                    "name": "models/gemini-2.5-flash",
                    "displayName": "Gemini 2.5 Flash",
                    "inputTokenLimit": 1_048_576,
                    "outputTokenLimit": 65536,
                    "supportedGenerationMethods": ["generateContent", "countTokens"]
                },
                {
                    "name": "models/text-embedding-004",
                    "supportedGenerationMethods": ["embedContent"]
                }
            ]
        });
        let models = parse_models_payload(
            "Gemini",
            &ProviderId::new("prov-gm"),
            ApiKind::GeminiGenerateContent,
            "https://generativelanguage.googleapis.com",
            &payload,
        );
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].id, "gemini-2.5-flash");
        assert_eq!(models[0].context_length, Some(1_048_576));
        assert_eq!(models[0].max_output_tokens, Some(65_536));
    }

    #[test]
    fn discovery_endpoint_matches_native_paths() {
        let (u, h) = discovery_endpoint("https://api.anthropic.com", ApiKind::AnthropicMessages);
        assert_eq!(u, "https://api.anthropic.com/v1/models");
        assert_eq!(h[0].0, "anthropic-version");

        let (g, _) = discovery_endpoint(
            "https://generativelanguage.googleapis.com",
            ApiKind::GeminiGenerateContent,
        );
        assert_eq!(g, "https://generativelanguage.googleapis.com/v1beta/models");
    }
}
