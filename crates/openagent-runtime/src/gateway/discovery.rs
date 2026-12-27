//! Native model discovery across OpenAI/OpenAI-compatible, Anthropic, and Gemini.

use crate::agent::{apply_auth, build_client};
use crate::gateway::url::{normalize_openai_base, normalize_provider_root};
use crate::secrets::{redact_secrets, redact_with_values};
use openagent_protocol::messages::ApiKind;
use openagent_protocol::{
    AuthHeaderMode, ModelCapabilities, ModelConfig, ModelPricingMeta, ProviderId,
    ProviderSourceKind,
};
use serde_json::Value;
use std::collections::BTreeSet;
use std::io::Read as _;

pub(crate) const MAX_DISCOVERY_PAGES: usize = 20;
pub(crate) const MAX_PAGE_TOKEN_BYTES: usize = 4_096;
pub(crate) const MAX_DISCOVERY_MODELS: usize = 5_000;
const MAX_DISCOVERY_BODY_BYTES: u64 = 4 * 1024 * 1024;

fn scrub_with_key(text: &str, api_key: Option<&str>) -> String {
    match api_key.filter(|k| !k.is_empty()) {
        Some(k) => redact_with_values(text, &[k]),
        None => redact_secrets(text),
    }
}

fn read_bounded_bytes(mut resp: reqwest::blocking::Response, cap: u64) -> Result<Vec<u8>, String> {
    let mut buf = Vec::new();
    resp.by_ref()
        .take(cap.saturating_add(1))
        .read_to_end(&mut buf)
        .map_err(|e| format!("Failed to read response body: {e}"))?;
    if buf.len() as u64 > cap {
        return Err(format!("Response body exceeded {cap} byte limit"));
    }
    Ok(buf)
}

/// Returns the health probe endpoint for a provider connection mode, if defined.
pub fn health_endpoint(base_url: &str, source_kind: ProviderSourceKind) -> Option<String> {
    let url = crate::agent::parse_endpoint_url(base_url).ok()?;
    let origin = url.origin().ascii_serialization();
    let path = url.path().trim_end_matches('/');
    match source_kind {
        ProviderSourceKind::SelfHostedGateway => {
            let root = normalize_provider_root(&format!("{origin}{path}"));
            Some(format!("{root}/health"))
        }
        ProviderSourceKind::ManagedBackend => {
            let clean = format!("{origin}{path}");
            Some(format!("{}/health", normalize_openai_base(&clean)))
        }
        _ => None,
    }
}

/// Probes gateway health without following redirects or leaking credentials.
///
/// Unauthenticated `SelfHostedGateway` `/health` probes deliberately omit auth
/// headers so virtual keys are never sent to status endpoints. HTTP `404`/`405`
/// responses are treated as non-fatal so model discovery can still proceed on
/// gateways that do not expose `/health`.
pub fn probe_gateway_health(
    base_url: &str,
    source_kind: ProviderSourceKind,
    api_key: Option<&str>,
    auth_mode: AuthHeaderMode,
) -> Result<(), String> {
    let Some(url) = health_endpoint(base_url, source_kind) else {
        return Ok(());
    };
    let client = build_client(10)?;
    let req = if source_kind == ProviderSourceKind::SelfHostedGateway {
        client.get(&url)
    } else {
        apply_auth(client.get(&url), api_key, auth_mode, base_url)
    };
    let resp = req.send().map_err(|e| {
        scrub_with_key(
            &format!("Failed to reach health endpoint {url}: {e}"),
            api_key,
        )
    })?;
    let status = resp.status();
    if status.is_success() || matches!(status.as_u16(), 404 | 405) {
        return Ok(());
    }
    let body = read_bounded_bytes(resp, 16 * 1024)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    let scrubbed_body = scrub_with_key(&body, api_key);
    let excerpt: String = scrubbed_body.chars().take(200).collect();
    Err(format!("Health check failed (HTTP {status}): {excerpt}"))
}

/// Builds the native discovery endpoint URL and non-secret headers for `api_kind`.
pub fn discovery_endpoint(base_url: &str, api_kind: ApiKind) -> (String, Vec<(String, String)>) {
    match api_kind {
        ApiKind::AnthropicMessages => {
            let root = normalize_provider_root(base_url);
            (
                format!("{root}/v1/models"),
                vec![("anthropic-version".to_owned(), "2023-06-01".to_owned())],
            )
        }
        ApiKind::GeminiGenerateContent => {
            let root = normalize_provider_root(base_url);
            (format!("{root}/v1beta/models"), Vec::new())
        }
        ApiKind::OpenAiChatCompletions | ApiKind::OpenAiResponses => (
            format!("{}/models", normalize_openai_base(base_url)),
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
    let _ = crate::agent::parse_endpoint_url(base_url)?;
    let client = build_client(25)?;
    let (url, extra_headers) = discovery_endpoint(base_url, api_kind);
    let span = tracing::info_span!(
        "provider_discovery",
        provider = %provider_name,
        api_kind = %api_kind.as_str(),
        endpoint = %url
    );
    let _guard = span.enter();

    let mut all_models = Vec::new();
    let mut page_token: Option<String> = None;
    let mut seen_tokens: BTreeSet<String> = BTreeSet::new();
    let mut exhausted_pages = true;
    for _page in 0..MAX_DISCOVERY_PAGES {
        let page_url = match (api_kind, page_token.as_deref()) {
            (ApiKind::GeminiGenerateContent, Some(tok)) if !tok.is_empty() => {
                let mut parsed = reqwest::Url::parse(&url).map_err(|_| {
                    scrub_with_key(&format!("Invalid discovery URL: {url}"), api_key)
                })?;
                parsed.query_pairs_mut().append_pair("pageToken", tok);
                parsed.to_string()
            }
            _ => url.clone(),
        };
        let mut req = apply_auth(client.get(&page_url), api_key, auth_mode, base_url);
        for (k, v) in &extra_headers {
            req = req.header(k.as_str(), v.as_str());
        }
        let resp = req
            .send()
            .map_err(|e| scrub_with_key(&format!("Failed to reach {url}: {e}"), api_key))?;
        let status = resp.status();
        if !status.is_success() {
            let body = read_bounded_bytes(resp, 16 * 1024)
                .map(|b| String::from_utf8_lossy(&b).into_owned())
                .unwrap_or_default();
            let scrubbed_body = scrub_with_key(&body, api_key);
            let excerpt: String = scrubbed_body.chars().take(240).collect();
            return Err(format!("HTTP {status}: {excerpt}"));
        }
        let bytes = read_bounded_bytes(resp, MAX_DISCOVERY_BODY_BYTES)
            .map_err(|e| scrub_with_key(&e, api_key))?;
        let payload: Value = serde_json::from_slice(&bytes)
            .map_err(|e| scrub_with_key(&format!("Invalid models JSON payload: {e}"), api_key))?;
        let page_models =
            parse_models_payload(provider_name, provider_id, api_kind, base_url, &payload);
        if all_models.len().saturating_add(page_models.len()) > MAX_DISCOVERY_MODELS {
            tracing::warn!(
                provider = %provider_name,
                max_models = MAX_DISCOVERY_MODELS,
                "Discovery stopped after reaching aggregate model limit"
            );
            all_models.extend(
                page_models
                    .into_iter()
                    .take(MAX_DISCOVERY_MODELS - all_models.len()),
            );
            exhausted_pages = false;
            break;
        }
        all_models.extend(page_models);
        if api_kind != ApiKind::GeminiGenerateContent {
            exhausted_pages = false;
            break;
        }
        let next = payload
            .get("nextPageToken")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty());
        match next {
            Some(tok) if tok.len() > MAX_PAGE_TOKEN_BYTES => {
                tracing::warn!(
                    provider = %provider_name,
                    token_len = tok.len(),
                    "Gemini discovery nextPageToken exceeded limit; stopping pagination"
                );
                exhausted_pages = false;
                break;
            }
            Some(tok) => {
                if !seen_tokens.insert(tok.to_owned()) {
                    tracing::warn!(
                        provider = %provider_name,
                        "Gemini discovery returned cyclic nextPageToken; stopping pagination"
                    );
                    exhausted_pages = false;
                    break;
                }
                page_token = Some(tok.to_owned());
            }
            None => {
                exhausted_pages = false;
                break;
            }
        }
    }
    if exhausted_pages {
        tracing::warn!(
            provider = %provider_name,
            max_pages = MAX_DISCOVERY_PAGES,
            "Gemini discovery stopped after reaching page limit"
        );
    }
    all_models.sort_by(|a, b| {
        b.is_favorite
            .cmp(&a.is_favorite)
            .then_with(|| a.id.cmp(&b.id))
    });
    all_models.dedup_by(|a, b| a.id == b.id);
    Ok(all_models)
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
    _base_url: &str,
    payload: &Value,
) -> Vec<ModelConfig> {
    let Some(items) = payload.get("data").and_then(Value::as_array) else {
        return Vec::new();
    };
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
        if let Some(mods) = item
            .pointer("/architecture/input_modalities")
            .and_then(Value::as_array)
        {
            capabilities.vision_input = mods.iter().any(|m| m.as_str() == Some("image"));
        }
        if let Some(params) = item.get("supported_parameters").and_then(Value::as_array) {
            capabilities.tools = params.iter().any(|p| p.as_str() == Some("tools"));
            capabilities.parallel_tool_calls = params
                .iter()
                .any(|p| p.as_str() == Some("parallel_tool_calls"));
            capabilities.stream_usage = params.iter().any(|p| p.as_str() == Some("stream_options"));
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

    #[test]
    fn url_normalize_strips_query_fragment_and_handles_v1beta_case_insensitive() {
        let normalized =
            crate::agent::normalize_api_base("https://api.openai.com/v1?key=leaked#frag");
        assert!(
            !normalized.contains('?') && !normalized.contains('#'),
            "expected query/fragment stripped, got {normalized}"
        );
        let (g, _) = discovery_endpoint(
            "https://generativelanguage.googleapis.com/V1BETA",
            ApiKind::GeminiGenerateContent,
        );
        assert_eq!(g, "https://generativelanguage.googleapis.com/v1beta/models");
        let (a, _) = discovery_endpoint(
            "https://api.anthropic.com/anthropic",
            ApiKind::AnthropicMessages,
        );
        assert_eq!(a, "https://api.anthropic.com/v1/models");
    }

    #[test]
    fn discovery_supported_parameters_derives_parallel_tool_calls_and_stream_usage() {
        let payload = json!({
            "data": [{
                "id": "openai/gpt-4o",
                "name": "GPT-4o",
                "supported_parameters": ["tools", "temperature"]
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
        assert!(
            !models[0].capabilities.parallel_tool_calls,
            "expected parallel_tool_calls=false when absent from supported_parameters"
        );
        assert!(
            !models[0].capabilities.stream_usage,
            "expected stream_usage=false when stream_options absent from supported_parameters"
        );
    }

    #[test]
    fn localhost_bifrost_models_keep_stream_usage_enabled() {
        let payload = json!({
            "data": [
                { "id": "freepi/deepseek-v4.1-flash", "owned_by": "freepi" }
            ]
        });
        let models = parse_models_payload(
            "Bifrost (Local)",
            &ProviderId::new("prov-bf"),
            ApiKind::OpenAiChatCompletions,
            "http://127.0.0.1:8080/v1",
            &payload,
        );
        assert_eq!(models.len(), 1);
        assert!(models[0].capabilities.stream_usage);
        assert!(crate::agent::is_stream_options_error(
            400,
            "unknown field: stream_options"
        ));
    }

    #[test]
    fn health_endpoint_and_probe_respect_source_kind_and_no_redirects() -> Result<(), String> {
        use openagent_protocol::ProviderSourceKind;
        use std::io::{Read, Write};
        use std::net::TcpListener;

        assert_eq!(
            health_endpoint(
                "http://127.0.0.1:8080/v1",
                ProviderSourceKind::SelfHostedGateway
            )
            .as_deref(),
            Some("http://127.0.0.1:8080/health")
        );
        assert_eq!(
            health_endpoint(
                "http://127.0.0.1:8787/v1",
                ProviderSourceKind::ManagedBackend
            )
            .as_deref(),
            Some("http://127.0.0.1:8787/v1/health")
        );
        assert_eq!(
            health_endpoint("https://api.openai.com/v1", ProviderSourceKind::Byok),
            None
        );

        let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
        let addr = listener.local_addr().map_err(|e| e.to_string())?;
        let handle = std::thread::spawn(move || {
            let responses = [
                (200, r#"{"components":{"db_pings":"ok"},"status":"ok"}"#),
                (404, r#"{"error":"not found"}"#),
                (405, r#"{"error":"method not allowed"}"#),
                (503, r#"{"error":"down"}"#),
                (302, ""),
            ];
            for (idx, (code, body)) in responses.into_iter().enumerate() {
                let Ok((mut s, _)) = listener.accept() else {
                    break;
                };
                let mut buf = [0u8; 1024];
                let n = s.read(&mut buf).unwrap_or(0);
                if idx == 0 {
                    let req = String::from_utf8_lossy(&buf[..n]).to_lowercase();
                    assert!(
                        !req.contains("x-bf-vk") && !req.contains("bf-test-secret"),
                        "SelfHostedGateway /health probe must not send credentials: {req}"
                    );
                }
                let extra = if code == 302 {
                    "Location: http://127.0.0.1:1/steal\r\n"
                } else {
                    ""
                };
                let resp = format!(
                    "HTTP/1.1 {code} TEST\r\ncontent-type: application/json\r\n{extra}content-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = s.write_all(resp.as_bytes());
            }
        });

        let base = format!("http://{addr}/v1");
        assert!(
            probe_gateway_health(
                &base,
                ProviderSourceKind::SelfHostedGateway,
                Some("bf-test-secret"),
                AuthHeaderMode::BifrostVirtualKey
            )
            .is_ok()
        );
        // 404 and 405 on /health are non-fatal so discovery proceeds to /v1/models.
        for _ in 0..2 {
            assert!(
                probe_gateway_health(
                    &base,
                    ProviderSourceKind::SelfHostedGateway,
                    Some("bf-test-secret"),
                    AuthHeaderMode::BifrostVirtualKey
                )
                .is_ok()
            );
        }
        assert!(
            probe_gateway_health(
                &base,
                ProviderSourceKind::SelfHostedGateway,
                Some("bf-test-secret"),
                AuthHeaderMode::BifrostVirtualKey
            )
            .is_err()
        );
        let redir_err = probe_gateway_health(
            &base,
            ProviderSourceKind::SelfHostedGateway,
            Some("bf-test-secret"),
            AuthHeaderMode::BifrostVirtualKey,
        )
        .err()
        .unwrap_or_default();
        assert!(redir_err.contains("302"));
        assert!(!redir_err.contains("bf-test-secret"));
        let _ = handle.join();
        Ok(())
    }
}
