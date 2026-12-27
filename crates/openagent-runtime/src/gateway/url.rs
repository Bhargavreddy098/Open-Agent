//! Provider base URL normalization helpers shared across adapters and discovery.
//!
//! Deliberately separates OpenAI-compatible base normalization (which appends
//! `/v1` or `/api/v1`) from provider root stripping (used by Anthropic Messages
//! and Gemini Native endpoints, plus health probes).

use reqwest::Url;

/// Splits a raw URL string into `(origin_without_userinfo, path_without_query_or_fragment)`
/// when possible, guaranteeing embedded credentials (`user:pass@`), `?query`, and
/// `#fragment` are never retained and suffix checks never touch hostnames.
fn split_origin_and_path(raw: &str) -> Option<(String, String)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(parsed) = Url::parse(trimmed)
        && matches!(parsed.scheme(), "http" | "https")
        && parsed.host().is_some()
    {
        let origin = parsed.origin().ascii_serialization();
        let path = parsed.path().trim_end_matches('/').to_owned();
        return Some((origin, path));
    }
    let without_frag = trimmed.split('#').next().unwrap_or(trimmed);
    let without_query = without_frag.split('?').next().unwrap_or(without_frag);
    let (scheme, rest) = without_query.split_once("://")?;
    let (authority_raw, path_raw) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, ""),
    };
    let authority = authority_raw
        .rsplit_once('@')
        .map_or(authority_raw, |(_, host)| host);
    let origin = format!("{scheme}://{authority}");
    let path = path_raw.trim_end_matches('/').to_owned();
    Some((origin, path))
}

/// Strips any embedded userinfo, `?query`, `#fragment`, and trailing slashes.
pub(crate) fn strip_query_and_fragment(raw: &str) -> String {
    let Some((origin, path)) = split_origin_and_path(raw) else {
        let without_frag = raw.trim().split('#').next().unwrap_or("");
        let without_query = without_frag.split('?').next().unwrap_or("");
        return without_query.trim_end_matches('/').to_owned();
    };
    format!("{origin}{path}")
}

/// Normalizes an OpenAI-compatible provider base URL, stripping userinfo,
/// query/fragment components, and appending `/api/v1` (for `openrouter.ai`) or
/// `/v1` when absent from the path.
pub(crate) fn normalize_openai_base(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "https://openrouter.ai/api/v1".to_owned();
    }
    let Some((origin, path)) = split_origin_and_path(trimmed) else {
        let clean = strip_query_and_fragment(trimmed);
        return if clean.is_empty() {
            "https://openrouter.ai/api/v1".to_owned()
        } else {
            format!("{clean}/v1")
        };
    };
    let path_lower = path.to_ascii_lowercase();
    let origin_lower = origin.to_ascii_lowercase();
    if path_lower.ends_with("/v1")
        || path_lower.ends_with("/api/v1")
        || path_lower.ends_with("/openai/v1")
        || path_lower.ends_with("/v1beta/openai")
    {
        format!("{origin}{path}")
    } else if origin_lower.contains("openrouter.ai") && !path_lower.contains("/api") {
        format!("{origin}{path}/api/v1")
    } else {
        format!("{origin}{path}/v1")
    }
}

/// Strips trailing API-version/protocol path suffixes (`/v1beta/openai`,
/// `/v1alpha`, `/v1beta`, `/responses`, `/anthropic`, `/v1`) case-insensitively
/// from the URL **path** only (never touching single-label hostnames such as
/// `https://v1` or `https://anthropic`), along with userinfo, `?query`, and
/// `#fragment`.
pub(crate) fn normalize_provider_root(raw: &str) -> String {
    const SUFFIXES: &[&str] = &[
        "/v1beta/openai",
        "/v1alpha",
        "/v1beta",
        "/responses",
        "/anthropic",
        "/v1",
    ];
    let Some((origin, mut path)) = split_origin_and_path(raw) else {
        return strip_query_and_fragment(raw);
    };
    loop {
        let lower = path.to_ascii_lowercase();
        let mut stripped = false;
        for suffix in SUFFIXES {
            if lower.ends_with(suffix) {
                let new_len = path.len() - suffix.len();
                path.truncate(new_len);
                path = path.trim_end_matches('/').to_owned();
                stripped = true;
                break;
            }
        }
        if !stripped {
            break;
        }
    }
    format!("{origin}{path}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn openai_base_strips_query_fragment_and_preserves_version_paths() {
        assert_eq!(
            normalize_openai_base("https://api.openai.com/v1?key=leaked#frag"),
            "https://api.openai.com/v1"
        );
        assert_eq!(
            normalize_openai_base("https://user:pass@api.openai.com/v1?key=leaked#frag"),
            "https://api.openai.com/v1"
        );
        assert_eq!(
            normalize_openai_base("https://user:pass@api.openai.com"),
            "https://api.openai.com/v1"
        );
        assert_eq!(normalize_openai_base("https://v1"), "https://v1/v1");
        assert_eq!(
            normalize_openai_base("https://openrouter.ai?foo=bar"),
            "https://openrouter.ai/api/v1"
        );
        assert_eq!(
            normalize_openai_base("http://127.0.0.1:8080/"),
            "http://127.0.0.1:8080/v1"
        );
        assert_eq!(
            normalize_openai_base("https://generativelanguage.googleapis.com/V1BETA/OPENAI/"),
            "https://generativelanguage.googleapis.com/V1BETA/OPENAI"
        );
    }

    #[test]
    fn provider_root_strips_known_suffixes_case_insensitively() {
        assert_eq!(
            normalize_provider_root("https://generativelanguage.googleapis.com/V1BETA?key=secret"),
            "https://generativelanguage.googleapis.com"
        );
        assert_eq!(
            normalize_provider_root("https://api.anthropic.com/anthropic/v1/"),
            "https://api.anthropic.com"
        );
        assert_eq!(
            normalize_provider_root("https://api.openai.com/v1/responses#x"),
            "https://api.openai.com"
        );
        assert_eq!(
            normalize_provider_root("https://generativelanguage.googleapis.com/v1alpha"),
            "https://generativelanguage.googleapis.com"
        );
        assert_eq!(normalize_provider_root("https://v1"), "https://v1");
        assert_eq!(
            normalize_provider_root("https://anthropic/v1"),
            "https://anthropic"
        );
        assert_eq!(
            normalize_provider_root("https://user:pass@v1beta/v1beta?key=secret"),
            "https://v1beta"
        );
    }
}
