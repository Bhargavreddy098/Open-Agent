use super::{MIN_EXACT_SCRUB_LEN, TOKEN_PREFIXES};

/// Masks a secret token for safe UI display (never reveals the full key).
pub fn mask_secret(key: &str) -> String {
    let trimmed = key.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= 10 {
        return "••••••••".to_owned();
    }
    let prefix: String = chars[..6].iter().collect();
    let suffix: String = chars[chars.len() - 4..].iter().collect();
    format!("{prefix}••••••{suffix}")
}

/// Redacts recognizable API key/token patterns and `Bearer` headers from error messages and logs.
pub fn redact_secrets(text: &str) -> String {
    let mut out = text.to_owned();
    for prefix in TOKEN_PREFIXES {
        let mut cursor = 0usize;
        while cursor < out.len() {
            let Some(rel) = out.get(cursor..).and_then(|s| s.find(prefix)) else {
                break;
            };
            let start = cursor + rel;
            let tail_start = start + prefix.len();
            let tail = out.get(tail_start..).unwrap_or("");
            let token_bytes: usize = tail
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
                .map(char::len_utf8)
                .sum();
            let token_chars = tail
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
                .count();
            if token_chars < 8 {
                cursor = tail_start;
                continue;
            }
            let end = tail_start + token_bytes;
            out.replace_range(start..end, "[REDACTED]");
            cursor = start + "[REDACTED]".len();
        }
    }
    let out = super::protect::redact_pem_aws_jwt(&out);
    let out = redact_bearer_tokens(&out);
    redact_auth_headers_and_query_keys(&out)
}

/// Redacts exact secret values (`>= 6` chars, longest-first) across raw, JSON-escaped
/// (`\/`), and URL-encoded forms without running broad pattern detectors.
pub(super) fn redact_exact_variants(text: &str, values: &[&str]) -> String {
    let mut out = text.to_owned();
    let mut sorted: Vec<&str> = values
        .iter()
        .map(|v| v.trim())
        .filter(|v| v.len() >= MIN_EXACT_SCRUB_LEN)
        .collect();
    sorted.sort_by_key(|v| std::cmp::Reverse(v.len()));
    for secret in sorted {
        if out.contains(secret) {
            out = out.replace(secret, "[REDACTED]");
        }
        // Scrub JSON-escaped forward slashes (`\/`).
        let json_escaped = secret.replace('/', r"\/");
        if json_escaped != secret && out.contains(&json_escaped) {
            out = out.replace(&json_escaped, "[REDACTED]");
        }
        // Scrub URL-encoded forms (both uppercase and lowercase hex digits).
        let (url_upper, url_lower) = url_encode_variants(secret);
        if url_upper != secret && out.contains(&url_upper) {
            out = out.replace(&url_upper, "[REDACTED]");
        }
        if url_lower != url_upper && url_lower != secret && out.contains(&url_lower) {
            out = out.replace(&url_lower, "[REDACTED]");
        }
    }
    out
}

/// Returns `true` when `text` contains `secret` in exact, JSON-escaped (`\/`), or URL-encoded form.
pub(super) fn contains_secret_variant(text: &str, secret: &str) -> bool {
    if text.contains(secret) {
        return true;
    }
    let json_escaped = secret.replace('/', r"\/");
    if json_escaped != secret && text.contains(&json_escaped) {
        return true;
    }
    let (url_upper, url_lower) = url_encode_variants(secret);
    (url_upper != secret && text.contains(&url_upper))
        || (url_lower != url_upper && url_lower != secret && text.contains(&url_lower))
}

/// Redacts exact secret values (`>= 6` chars, longest-first) before running
/// recognizable token-pattern redaction so compound secrets cannot be split.
pub fn redact_with_values(text: &str, values: &[&str]) -> String {
    let out = redact_exact_variants(text, values);
    redact_secrets(&out)
}

fn url_encode_variants(input: &str) -> (String, String) {
    let mut upper = String::with_capacity(input.len());
    let mut lower = String::with_capacity(input.len());
    for &b in input.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            let ch = b as char;
            upper.push(ch);
            lower.push(ch);
        } else {
            use std::fmt::Write;
            let _ = write!(upper, "%{b:02X}");
            let _ = write!(lower, "%{b:02x}");
        }
    }
    (upper, lower)
}

fn redact_bearer_tokens(text: &str) -> String {
    let mut out = text.to_owned();
    for needle in [b"bearer ".as_slice(), b"basic ".as_slice()] {
        let mut cursor = 0usize;
        while cursor + needle.len() <= out.len() {
            let found = out.as_bytes()[cursor..]
                .windows(needle.len())
                .position(|w| w.eq_ignore_ascii_case(needle));
            let Some(rel) = found else {
                break;
            };
            let tok_start = cursor + rel + needle.len();
            let tail = out.get(tok_start..).unwrap_or("");
            let tok_chars = tail
                .chars()
                .take_while(|c| {
                    c.is_ascii_alphanumeric() || matches!(*c, '-' | '_' | '.' | '+' | '/' | '=')
                })
                .count();
            let tok_bytes: usize = tail
                .chars()
                .take_while(|c| {
                    c.is_ascii_alphanumeric() || matches!(*c, '-' | '_' | '.' | '+' | '/' | '=')
                })
                .map(char::len_utf8)
                .sum();
            if tok_chars < 12 {
                cursor = tok_start;
                continue;
            }
            let end = tok_start + tok_bytes;
            out.replace_range(tok_start..end, "[REDACTED]");
            cursor = tok_start + "[REDACTED]".len();
        }
    }
    out
}

/// Header names whose bearer-style token values are scrubbed from logs and
/// errors even when the value is not a registered secret.
const AUTH_HEADER_NAMES: &[&str] = &[
    "x-bf-vk",
    "x-api-key",
    "x-goog-api-key",
    "proxy-authorization",
    "set-cookie",
    "cookie",
];

/// Skips ASCII whitespace, quotes, and escaped quote runs (e.g. `\"`, `\\"`)
/// around header names and values without swallowing unrelated backslashes.
fn skip_header_delims(bytes: &[u8]) -> usize {
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() || b == b'"' || b == b'\'' {
            i += 1;
        } else if b == b'\\' {
            let mut j = i;
            while j < bytes.len() && bytes[j] == b'\\' {
                j += 1;
            }
            if bytes
                .get(j)
                .is_some_and(|next| *next == b'"' || *next == b'\'')
            {
                i = j + 1;
            } else {
                break;
            }
        } else {
            break;
        }
    }
    i
}

/// Detects an optional leading quote (plain `"`/`'` or escaped `\"`/`\\"`).
/// Returns the byte offset immediately after the opening quote (or after
/// leading ASCII whitespace if unquoted) plus `(backslash_count, quote_byte)`.
fn detect_opening_quote(bytes: &[u8]) -> (usize, Option<(usize, u8)>) {
    let mut i = 0usize;
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    if i >= bytes.len() {
        return (i, None);
    }
    if bytes[i] == b'"' || bytes[i] == b'\'' {
        return (i + 1, Some((0, bytes[i])));
    }
    if bytes[i] == b'\\' {
        let mut j = i;
        while j < bytes.len() && bytes[j] == b'\\' {
            j += 1;
        }
        if let Some(&q) = bytes.get(j)
            && (q == b'"' || q == b'\'')
        {
            return (j + 1, Some((j - i, q)));
        }
    }
    (i, None)
}

/// Finds the end offset of a `Cookie:` or `Set-Cookie:` header value, stopping
/// at newlines, escaped newlines (`\r`/`\n`), or the matching closing quote.
fn find_cookie_value_end(bytes: &[u8], open_quote: Option<(usize, u8)>) -> usize {
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\r' || b == b'\n' {
            return i;
        }
        if b == b'\\'
            && let Some(&next) = bytes.get(i + 1)
            && (next == b'r' || next == b'n')
        {
            return i;
        }
        if let Some((esc_len, quote)) = open_quote {
            if esc_len == 0 {
                if b == quote {
                    let mut backslashes = 0usize;
                    let mut k = i;
                    while k > 0 && bytes[k - 1] == b'\\' {
                        backslashes += 1;
                        k -= 1;
                    }
                    if backslashes % 2 == 0 {
                        return i;
                    }
                }
            } else if b == b'\\' {
                let mut j = i;
                while j < bytes.len() && bytes[j] == b'\\' {
                    j += 1;
                }
                if j - i >= esc_len && bytes.get(j) == Some(&quote) {
                    return i;
                }
                i = j;
                continue;
            }
        }
        i += 1;
    }
    bytes.len()
}

/// Redacts every cookie value across `;`-separated pairs in `Cookie:` or
/// `Set-Cookie:` headers while preserving known non-secret `Set-Cookie`
/// attributes (`Path`, `Domain`, `Expires`, `Max-Age`, `SameSite`, `HttpOnly`,
/// `Secure`, `Partitioned`, `Priority`).
fn redact_cookie_header_value(raw: &str, is_set_cookie: bool) -> String {
    let mut parts = Vec::new();
    for (idx, part) in raw.split(';').enumerate() {
        let lead_len = part.len() - part.trim_start().len();
        let trimmed_start = &part[lead_len..];
        let trimmed = trimmed_start.trim_end();
        let trail = &trimmed_start[trimmed.len()..];
        let lead = &part[..lead_len];
        if trimmed.is_empty() {
            parts.push(part.to_owned());
            continue;
        }
        if is_set_cookie && idx > 0 {
            if let Some((attr_name, attr_val)) = trimmed.split_once('=') {
                let key = attr_name.trim().to_ascii_lowercase();
                let is_safe_attr = (matches!(
                    key.as_str(),
                    "path" | "domain" | "max-age" | "samesite" | "priority"
                ) && !attr_val.contains(','))
                    || (key == "expires" && attr_val.matches(',').count() <= 1);
                if is_safe_attr {
                    parts.push(part.to_owned());
                } else {
                    parts.push(format!("{lead}{attr_name}=[REDACTED]{trail}"));
                }
            } else {
                let lower = trimmed.to_ascii_lowercase();
                if matches!(lower.as_str(), "httponly" | "secure" | "partitioned") {
                    parts.push(part.to_owned());
                } else {
                    parts.push(format!("{lead}[REDACTED]{trail}"));
                }
            }
            continue;
        }
        if let Some((cookie_name, _cookie_val)) = trimmed.split_once('=') {
            parts.push(format!("{lead}{cookie_name}=[REDACTED]{trail}"));
        } else {
            parts.push(format!("{lead}[REDACTED]{trail}"));
        }
    }
    parts.join(";")
}

/// Redacts `Authorization: Bearer`, `x-bf-vk`, `x-api-key`,
/// `x-goog-api-key`, `Proxy-Authorization`, `Cookie`, and `Set-Cookie` header
/// values and Gemini `?key=` / `&key=` query parameter values from `text` even
/// for unregistered values.
fn redact_auth_headers_and_query_keys(text: &str) -> String {
    let mut out = text.to_owned();
    // Use ASCII lowercasing so byte offsets always match `out` verbatim even
    // when Unicode characters expand under full `to_lowercase()` (e.g. 'İ').
    let mut lower = out.to_ascii_lowercase();

    for name in AUTH_HEADER_NAMES {
        let name_lower = name.to_ascii_lowercase();
        let is_cookie = name_lower == "cookie";
        let is_set_cookie = name_lower == "set-cookie";
        let mut cursor = 0usize;
        while cursor < lower.len() {
            let Some(rel) = lower
                .get(cursor..)
                .and_then(|s| s.find(name_lower.as_str()))
            else {
                break;
            };
            let start = cursor + rel;
            if start > 0 {
                let prev = lower.as_bytes()[start - 1];
                if prev.is_ascii_alphanumeric() || prev == b'-' || prev == b'_' {
                    cursor = start + name.len();
                    continue;
                }
            }
            let after_name = start + name.len();
            let after_bytes = lower.as_bytes().get(after_name..).unwrap_or(&[]);
            let pre_colon = skip_header_delims(after_bytes);
            if after_bytes.get(pre_colon) != Some(&b':') {
                cursor = after_name;
                continue;
            }
            let value_start = after_name + pre_colon + 1;
            let tail = out.get(value_start..).unwrap_or("");
            if is_cookie || is_set_cookie {
                let (open_offset, open_quote) = detect_opening_quote(tail.as_bytes());
                let val_start = value_start + open_offset;
                let val_tail = out.get(val_start..).unwrap_or("");
                let val_len = find_cookie_value_end(val_tail.as_bytes(), open_quote);
                if val_len == 0 {
                    cursor = val_start;
                    continue;
                }
                let raw_val = &val_tail[..val_len];
                let redacted = redact_cookie_header_value(raw_val, is_set_cookie);
                let val_end = val_start + val_len;
                out.replace_range(val_start..val_end, &redacted);
                lower.replace_range(val_start..val_end, &redacted.to_ascii_lowercase());
                cursor = val_start + redacted.len();
                continue;
            }
            let token_start = value_start + skip_header_delims(tail.as_bytes());
            let token_tail = out.get(token_start..).unwrap_or("");
            let tok_chars = token_tail
                .chars()
                .take_while(|c| {
                    c.is_ascii_alphanumeric()
                        || matches!(*c, '-' | '_' | '.' | '+' | '/' | '=' | ';')
                })
                .count();
            if tok_chars < 6 {
                cursor = token_start;
                continue;
            }
            let tok_bytes: usize = token_tail
                .chars()
                .take_while(|c| {
                    c.is_ascii_alphanumeric()
                        || matches!(*c, '-' | '_' | '.' | '+' | '/' | '=' | ';')
                })
                .map(char::len_utf8)
                .sum();
            let end = token_start + tok_bytes;
            out.replace_range(token_start..end, "[REDACTED]");
            lower.replace_range(token_start..end, "[redacted]");
            cursor = token_start + "[REDACTED]".len();
        }
    }

    // Scrub query parameter values (`key=`, `api_key=`, `token=`, `access_token=`, `pageToken=`).
    for key_marker in [
        "key=",
        "api_key=",
        "token=",
        "access_token=",
        "pageToken=",
        "page_token=",
    ] {
        let key_marker_lower = key_marker.to_ascii_lowercase();
        let mut cursor = 0usize;
        while cursor < lower.len() {
            let Some(rel) = lower
                .get(cursor..)
                .and_then(|s| s.find(key_marker_lower.as_str()))
            else {
                break;
            };
            let key_start = cursor + rel;
            if key_start > 0 {
                let prev = lower.get(key_start - 1..key_start);
                if prev != Some("?") && prev != Some("&") {
                    cursor = key_start + key_marker.len();
                    continue;
                }
            }
            let value_start = key_start + key_marker.len();
            let tail = out.get(value_start..).unwrap_or("");
            let tok_chars = tail
                .chars()
                .take_while(|c| {
                    c.is_ascii_alphanumeric()
                        || matches!(*c, '-' | '_' | '.' | '+' | '/' | '=' | '%')
                })
                .count();
            if tok_chars < 6 {
                cursor = value_start;
                continue;
            }
            let tok_bytes: usize = tail
                .chars()
                .take_while(|c| {
                    c.is_ascii_alphanumeric()
                        || matches!(*c, '-' | '_' | '.' | '+' | '/' | '=' | '%')
                })
                .map(char::len_utf8)
                .sum();
            let end = value_start + tok_bytes;
            out.replace_range(value_start..end, "[REDACTED]");
            lower.replace_range(value_start..end, "[redacted]");
            cursor = value_start + "[REDACTED]".len();
        }
    }

    out
}
