use super::{BTreeMap, Path, PathBuf, register_redaction_value};

/// Known provider environment variable names inspected for UI detection hints.
pub const KNOWN_PROVIDER_ENV_VARS: &[&str] = &[
    "OPENAI_API_KEY",
    "ANTHROPIC_API_KEY",
    "GEMINI_API_KEY",
    "OPENROUTER_API_KEY",
    "DEEPSEEK_API_KEY",
];

/// Returns the names (never values) of known provider env vars currently set
/// in the process environment or development `.env` file.
pub fn detected_provider_env_vars() -> Vec<String> {
    KNOWN_PROVIDER_ENV_VARS
        .iter()
        .copied()
        .filter(|name| lookup_env_or_dev_dotenv(name).is_some())
        .map(str::to_owned)
        .collect()
}

pub(super) fn env_fallback_for_url(base_url: &str) -> Option<String> {
    env_fallback_for_target(
        base_url,
        openagent_protocol::AuthHeaderMode::Bearer,
        openagent_protocol::ProviderSourceKind::Byok,
    )
    .map(|(val, _)| val)
}

pub(super) fn env_fallback_for_target(
    base_url: &str,
    auth_mode: openagent_protocol::AuthHeaderMode,
    source_kind: openagent_protocol::ProviderSourceKind,
) -> Option<(String, &'static str)> {
    use crate::agent::{host_matches_domain, is_loopback_endpoint, parse_endpoint_url};
    use openagent_protocol::{AuthHeaderMode, ProviderSourceKind};

    if auth_mode == AuthHeaderMode::None {
        return None;
    }
    let url = parse_endpoint_url(base_url).ok()?;
    let is_https = url.scheme() == "https";

    let candidates: &[&str] = if source_kind == ProviderSourceKind::SelfHostedGateway
        && auth_mode == AuthHeaderMode::BifrostVirtualKey
        && is_loopback_endpoint(base_url)
    {
        &["BIFROST_VIRTUAL_KEY"]
    } else if !is_https {
        // Never leak BYOK API keys over plaintext HTTP.
        &[]
    } else if host_matches_domain(base_url, "api.openai.com") {
        &["OPENAI_API_KEY"]
    } else if host_matches_domain(base_url, "api.anthropic.com") {
        &["ANTHROPIC_API_KEY"]
    } else if host_matches_domain(base_url, "generativelanguage.googleapis.com") {
        &["GEMINI_API_KEY"]
    } else if host_matches_domain(base_url, "openrouter.ai") {
        &["OPENROUTER_API_KEY"]
    } else if host_matches_domain(base_url, "api.deepseek.com") {
        &["DEEPSEEK_API_KEY"]
    } else {
        // Never leak provider or Bifrost keys to unrelated custom, spoofed,
        // or non-loopback self-hosted URLs.
        &[]
    };
    for name in candidates {
        if let Some(trimmed) = lookup_env_or_dev_dotenv(name) {
            register_redaction_value(&trimmed);
            return Some((trimmed, name));
        }
    }
    None
}

/// Parses simple `KEY=VALUE` lines from a `.env` file body.
///
/// Ignores blank lines, `#` comments, strips optional matching quotes, and
/// skips malformed lines without panicking.
pub fn parse_dotenv_entries(content: &str) -> Vec<(String, String)> {
    let mut entries = Vec::new();
    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line.strip_prefix("export ").map_or(line, str::trim);
        let Some((key, val)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        if key.is_empty() || !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            continue;
        }
        let raw_val = val.trim();
        let unquoted = if (raw_val.starts_with('"') && raw_val.ends_with('"') && raw_val.len() >= 2)
            || (raw_val.starts_with('\'') && raw_val.ends_with('\'') && raw_val.len() >= 2)
        {
            &raw_val[1..raw_val.len() - 1]
        } else {
            raw_val
        };
        entries.push((key.to_owned(), unquoted.to_owned()));
    }
    entries
}

/// Returns the explicit dev `.env` path (`OPENAGENT_ENV_FILE` if set, otherwise
/// `app_config_dir.join(".env")`). Never resolves against a user workspace.
pub fn dev_env_file_path(app_config_dir: &Path) -> PathBuf {
    if let Ok(explicit) = std::env::var("OPENAGENT_ENV_FILE") {
        let trimmed = explicit.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    app_config_dir.join(".env")
}

/// Loads variables from the explicit application config `.env` file **in debug
/// (development) builds only**.
///
/// - Never reads from the selected workspace directory.
/// - Never overrides already-exported process environment variables.
/// - Registers loaded credential-like values in the runtime redaction registry.
/// - Release builds compile this function as a strict no-op returning `None`.
#[cfg(debug_assertions)]
pub fn load_dev_env_file(app_config_dir: &Path) -> Option<PathBuf> {
    let path = dev_env_file_path(app_config_dir);
    let content = std::fs::read_to_string(&path).ok()?;
    for (key, value) in parse_dotenv_entries(&content) {
        if std::env::var_os(&key).is_some() || value.is_empty() {
            continue;
        }
        let upper = key.to_ascii_uppercase();
        if upper.contains("KEY") || upper.contains("TOKEN") || upper.contains("SECRET") {
            register_redaction_value(&value);
        }
        // SAFETY NOTE: `unsafe_code = "forbid"` applies in this crate. Instead
        // of calling `std::env::set_var` (unsafe in Rust 2024), store loaded
        // dev `.env` entries in a process-local `OnceLock<Mutex<BTreeMap<...>>>`
        // consulted by `env_fallback_for_target`!
        dev_env_cache()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(key, value);
    }
    Some(path)
}

/// Release-build no-op: automatic `.env` loading is disabled in release builds.
#[cfg(not(debug_assertions))]
pub fn load_dev_env_file(_app_config_dir: &Path) -> Option<PathBuf> {
    None
}

#[cfg(debug_assertions)]
fn dev_env_cache() -> &'static std::sync::Mutex<BTreeMap<String, String>> {
    static CACHE: std::sync::OnceLock<std::sync::Mutex<BTreeMap<String, String>>> =
        std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new(BTreeMap::new()))
}

#[cfg(all(test, debug_assertions))]
pub(super) fn insert_dev_env_for_test(key: &str, value: &str) {
    dev_env_cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(key.to_owned(), value.to_owned());
}

#[cfg(debug_assertions)]
pub(super) fn lookup_env_or_dev_dotenv(name: &str) -> Option<String> {
    if let Ok(val) = std::env::var(name) {
        let trimmed = val.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_owned());
        }
    }
    let cache = dev_env_cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    cache
        .get(name)
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

#[cfg(not(debug_assertions))]
pub(super) fn lookup_env_or_dev_dotenv(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
}
