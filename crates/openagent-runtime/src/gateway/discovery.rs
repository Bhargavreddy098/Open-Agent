//! Native model discovery across OpenAI/OpenAI-compatible, Anthropic, and Gemini.

use crate::agent::{build_client, try_apply_auth};
use crate::gateway::url::{normalize_openai_base, normalize_provider_root};
use crate::secrets::scrub_text_with_registry;
use openagent_protocol::messages::ApiKind;
use openagent_protocol::{
    AuthHeaderMode, ModelCapabilities, ModelConfig, ModelPricingMeta, ProviderId,
    ProviderSourceKind,
};
use serde_json::Value;
use std::collections::BTreeSet;
use std::fmt;
use std::io::Read as _;

pub(crate) const MAX_DISCOVERY_PAGES: usize = 20;
pub(crate) const MAX_PAGE_TOKEN_BYTES: usize = 4_096;
pub(crate) const MAX_DISCOVERY_MODELS: usize = 5_000;
pub(crate) const MAX_DISCOVERY_BODY_BYTES: usize = 4 * 1024 * 1024;
const MAX_DISCOVERY_BODY_BYTES_U64: u64 = 4 * 1024 * 1024;
pub(crate) const MAX_HEALTH_BODY_BYTES: u64 = 16 * 1024;

/// Typed error returned when resolving a provider readiness endpoint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReadinessEndpointError {
    /// `SelfHostedGateway` exposes unauthenticated liveness only, never readiness.
    UnsupportedForSelfHostedGateway,
    /// Provider source kind does not define a readiness endpoint.
    UnsupportedSourceKind(ProviderSourceKind),
    /// Base URL failed endpoint validation.
    InvalidBaseUrl(String),
}

impl fmt::Display for ReadinessEndpointError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedForSelfHostedGateway => f.write_str(
                "readiness endpoint is unsupported for SelfHostedGateway; use liveness_endpoint",
            ),
            Self::UnsupportedSourceKind(kind) => {
                write!(f, "readiness endpoint is unsupported for {kind:?}")
            }
            Self::InvalidBaseUrl(msg) => write!(f, "invalid base URL for readiness: {msg}"),
        }
    }
}

impl std::error::Error for ReadinessEndpointError {}

/// Returns the unauthenticated D7 liveness endpoint URL for `source_kind`, if defined.
pub fn liveness_endpoint(source_kind: ProviderSourceKind, base_url: &str) -> Option<String> {
    let url = crate::agent::parse_endpoint_url(base_url).ok()?;
    let origin = url.origin().ascii_serialization();
    let path = url.path().trim_end_matches('/');
    match source_kind {
        ProviderSourceKind::SelfHostedGateway => {
            let root = normalize_provider_root(&format!("{origin}{path}"));
            Some(format!("{root}/health"))
        }
        ProviderSourceKind::ManagedBackend => Some(format!("{origin}/healthz")),
        _ => None,
    }
}

/// Returns the D7 readiness endpoint URL (`{origin}/v1/health`) for `ManagedBackend`.
///
/// # Errors
///
/// Rejects `SelfHostedGateway`, unsupported source kinds, and invalid base URLs.
pub fn readiness_endpoint(
    source_kind: ProviderSourceKind,
    base_url: &str,
) -> Result<String, ReadinessEndpointError> {
    match source_kind {
        ProviderSourceKind::ManagedBackend => {
            let url = crate::agent::parse_endpoint_url(base_url)
                .map_err(ReadinessEndpointError::InvalidBaseUrl)?;
            let origin = url.origin().ascii_serialization();
            Ok(format!("{origin}/v1/health"))
        }
        ProviderSourceKind::SelfHostedGateway => {
            Err(ReadinessEndpointError::UnsupportedForSelfHostedGateway)
        }
        other => Err(ReadinessEndpointError::UnsupportedSourceKind(other)),
    }
}

fn scrub_with_key(text: &str, api_key: Option<&str>) -> String {
    match api_key.filter(|k| !k.is_empty()) {
        Some(k) => scrub_text_with_registry(text, &[k.to_owned()]),
        None => scrub_text_with_registry(text, &[]),
    }
}

fn read_bounded_bytes(mut resp: reqwest::blocking::Response, cap: u64) -> Result<Vec<u8>, String> {
    if resp.content_length().is_some_and(|len| len > cap) {
        return Err(format!("Response body exceeded {cap} byte limit"));
    }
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

/// Probes gateway liveness without following redirects or leaking credentials.
///
/// Unauthenticated liveness probes (`SelfHostedGateway` `/health`,
/// `ManagedBackend` `/healthz`) deliberately omit auth headers so virtual keys
/// or device tokens are never sent to status endpoints. HTTP `404`/`405`
/// responses are treated as non-fatal so model discovery can still proceed on
/// gateways that do not expose liveness endpoints.
pub fn probe_gateway_health(
    base_url: &str,
    source_kind: ProviderSourceKind,
    api_key: Option<&str>,
    _auth_mode: AuthHeaderMode,
) -> Result<(), String> {
    let Some(url) = liveness_endpoint(source_kind, base_url) else {
        return Ok(());
    };
    let parsed_base = crate::agent::parse_endpoint_url(base_url)?;
    let parsed_target = crate::agent::parse_endpoint_url(&url)?;
    if parsed_base.origin() != parsed_target.origin() {
        return Err("Liveness endpoint origin mismatch".to_owned());
    }
    let client = build_client(10)?;
    let resp = client.get(&url).send().map_err(|e| {
        scrub_with_key(
            &format!("Failed to reach health endpoint {url}: {e}"),
            api_key,
        )
    })?;
    let status = resp.status();
    if status.is_success() {
        let _ = read_bounded_bytes(resp, MAX_HEALTH_BODY_BYTES)
            .map_err(|e| scrub_with_key(&e, api_key))?;
        return Ok(());
    }
    if matches!(status.as_u16(), 404 | 405) {
        return Ok(());
    }
    let body = read_bounded_bytes(resp, MAX_HEALTH_BODY_BYTES)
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
        let mut req = try_apply_auth(client.get(&page_url), api_key, auth_mode, base_url)
            .map_err(|e| e.to_string())?;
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
        let bytes = read_bounded_bytes(resp, MAX_DISCOVERY_BODY_BYTES_U64)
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
    base_url: &str,
    payload: &Value,
) -> Vec<ModelConfig> {
    let Some(items) = payload.get("data").and_then(Value::as_array) else {
        return Vec::new();
    };
    let is_openrouter = crate::agent::host_matches_domain(base_url, "openrouter.ai");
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
            let has = |needle: &str| params.iter().any(|p| p.as_str() == Some(needle));
            let has_reasoning = has("reasoning") || has("include_reasoning");
            if is_openrouter {
                capabilities.tools = has("tools");
                capabilities.parallel_tool_calls = has("parallel_tool_calls");
                capabilities.stream_usage = has("stream_options");
                capabilities.reasoning = has_reasoning;
                capabilities.supports_temperature = has("temperature");
                capabilities.supports_top_p = has("top_p");
                capabilities.supports_stop = has("stop");
            } else {
                // Non-OpenRouter catalogs may omit OpenRouter parameter names;
                // merge conservatively without overwriting existing capabilities to false.
                capabilities.tools |= has("tools");
                capabilities.parallel_tool_calls |= has("parallel_tool_calls");
                capabilities.stream_usage |= has("stream_options");
                capabilities.reasoning |= has_reasoning;
                capabilities.supports_temperature |= has("temperature");
                capabilities.supports_top_p |= has("top_p");
                capabilities.supports_stop |= has("stop");
            }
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
#[path = "discovery_tests.rs"]
mod tests;
