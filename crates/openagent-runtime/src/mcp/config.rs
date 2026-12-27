//! MCP configuration helpers: timeouts, session keys, secret interpolation,
//! fingerprinting, and disconnected/error status constructors.

use crate::secrets::{redact_with_values, scoped_secret_key};
use openagent_protocol::{McpConnectionState, McpServerConfig, McpServerStatus};
use std::collections::BTreeMap;
use std::time::Duration;

const DEFAULT_TIMEOUT_MS: u64 = 15_000;
const MIN_TIMEOUT_MS: u64 = 50;
const MAX_TIMEOUT_MS: u64 = 300_000;

pub(super) fn status_disconnected(
    config: &McpServerConfig,
    status: &str,
    error: Option<String>,
) -> McpServerStatus {
    McpServerStatus {
        id: config.id.clone(),
        name: config.name.clone(),
        status: status.to_owned(),
        state: McpConnectionState::Disconnected,
        latency_ms: None,
        server_version: None,
        protocol_version: None,
        plugin_id: config.plugin_id.clone(),
        tools: Vec::new(),
        error,
    }
}

pub(super) fn status_error(
    config: &McpServerConfig,
    status: &str,
    latency_ms: Option<u64>,
    error: &str,
    secret_values: &[String],
) -> McpServerStatus {
    let refs: Vec<&str> = secret_values.iter().map(String::as_str).collect();
    McpServerStatus {
        id: config.id.clone(),
        name: config.name.clone(),
        status: status.to_owned(),
        state: McpConnectionState::Error,
        latency_ms,
        server_version: None,
        protocol_version: None,
        plugin_id: config.plugin_id.clone(),
        tools: Vec::new(),
        error: Some(redact_with_values(error, &refs)),
    }
}

pub(super) fn effective_timeout(timeout_ms: u64) -> Duration {
    let ms = if timeout_ms == 0 {
        DEFAULT_TIMEOUT_MS
    } else {
        timeout_ms.clamp(MIN_TIMEOUT_MS, MAX_TIMEOUT_MS)
    };
    Duration::from_millis(ms)
}

pub(super) fn session_key(config: &McpServerConfig) -> String {
    let id = config.id.trim();
    if id.is_empty() {
        format!("{}|{}", config.command.trim(), config.args.join("\u{1f}"))
    } else {
        id.to_owned()
    }
}

pub(super) fn resolve_secret_var(
    config: &McpServerConfig,
    secrets: &BTreeMap<String, String>,
    env_var: &str,
) -> Option<String> {
    let name = env_var.trim();
    if name.is_empty() {
        return None;
    }
    if let Some(pid) = config.plugin_id.as_deref().filter(|s| !s.trim().is_empty()) {
        let key = scoped_secret_key("plugin", pid, name);
        if let Some(val) = secrets.get(&key).filter(|v| !v.trim().is_empty()) {
            return Some(val.clone());
        }
    }
    let mcp_key = scoped_secret_key("mcp", &config.id, name);
    if let Some(val) = secrets.get(&mcp_key).filter(|v| !v.trim().is_empty()) {
        return Some(val.clone());
    }
    if let Some(val) = secrets.get(name).filter(|v| !v.trim().is_empty()) {
        return Some(val.clone());
    }
    std::env::var(name)
        .ok()
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
}

pub(super) fn collect_secret_values(
    config: &McpServerConfig,
    secrets: &BTreeMap<String, String>,
) -> Vec<String> {
    let mut vals = Vec::new();
    for env_var in &config.secret_env_refs {
        if let Some(v) = resolve_secret_var(config, secrets, env_var) {
            vals.push(v);
        }
    }
    for v in secrets.values() {
        if !v.trim().is_empty() {
            vals.push(v.clone());
        }
    }
    vals
}

pub(super) fn resolve_http_headers(
    config: &McpServerConfig,
    secrets: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for (k, v) in &config.headers {
        out.insert(k.clone(), interpolate_env_template(v, config, secrets));
    }
    out
}

pub(super) fn interpolate_env_template(
    template: &str,
    config: &McpServerConfig,
    secrets: &BTreeMap<String, String>,
) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let after_open = &rest[start + 2..];
        let Some(end) = after_open.find('}') else {
            out.push_str(&rest[start..]);
            return out;
        };
        let var_name = &after_open[..end];
        if let Some(val) = resolve_secret_var(config, secrets, var_name) {
            out.push_str(&val);
        }
        rest = &after_open[end + 1..];
    }
    out.push_str(rest);
    out
}

pub(super) fn config_fingerprint(
    config: &McpServerConfig,
    secrets: &BTreeMap<String, String>,
) -> String {
    let mut secret_hash: u64 = 14_695_981_039_346_656_037;
    for env_var in &config.secret_env_refs {
        let val = resolve_secret_var(config, secrets, env_var).unwrap_or_default();
        for byte in env_var.bytes().chain([0]).chain(val.bytes()) {
            secret_hash ^= u64::from(byte);
            secret_hash = secret_hash.wrapping_mul(1_099_511_628_211);
        }
    }
    format!(
        "{:?}|{}|{}|{}|{:?}|{:?}|{secret_hash}",
        config.transport,
        config.command.trim(),
        config.args.join("\u{1f}"),
        config.url.trim(),
        config.env,
        config.headers,
    )
}
