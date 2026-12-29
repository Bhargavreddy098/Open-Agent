//! Bounded zero-regex detectors (`PEM`, `AWS`, `JWT`) and shared outbound secret-protection gate
//! (`G6`, `GRC-1`, `GRC-2`, `GRC-8`).

use super::redact::{contains_secret_variant, redact_exact_variants};
use super::{MIN_EXACT_SCRUB_LEN, redact_with_values};
use serde_json::Value;

const REDACTED_MARKER: &str = "[REDACTED]";
const MAX_PEM_LABEL_BYTES: usize = 64;
const MAX_PEM_BLOCK_BYTES: usize = 16 * 1024;
const MAX_UNCLOSED_PEM_SCAN_BYTES: usize = 256 * 1024;
const MAX_JWT_PART_BYTES: usize = 4 * 1024;
const MAX_JWT_OVERSIZED_SCAN_BYTES: usize = 64 * 1024;
const MIN_SHORT_CRYPTO_BOUNDARY_LEN: usize = 3;
const MIN_SHORT_OUTBOUND_SCRUB_LEN: usize = 4;

/// Protected cryptographic metadata JSON keys whose values must NEVER be silently mutated.
const CRYPTO_META_KEYS: &[&str] = &[
    "thoughtSignature",
    "thought_signature",
    "signature",
    "redacted_thinking",
    "encrypted_content",
    "opaque_blocks",
    "opaqueBlocks",
];

/// Outcome of running the shared outbound secret-protection gate (`G6`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SecretProtectionOutcome {
    /// Safe redacted text with the number of `[REDACTED]` markers introduced.
    Scrubbed {
        /// Protected text safe for outbound dispatch, persistence, or display.
        text: String,
        /// Number of redaction substitutions applied.
        redacted_count: usize,
    },
    /// Secret material could not be safely scrubbed without mutating protected
    /// cryptographic metadata; callers must stop non-retryably.
    BlockOutbound {
        /// Static redacted reason safe for logs and harness notices.
        reason: String,
    },
}

/// Shared outbound secret-protection gate combining the global redaction registry,
/// caller-supplied `extra_secrets`, and bounded pattern detectors (`PEM`, `AWS`, `JWT`,
/// API keys, `Bearer`/auth headers, cookies, and query parameters).
///
/// When `protect_crypto_meta` is `true`, signed/encrypted/opaque metadata fields are NEVER
/// mutated; if secret material is detected inside one (or near unparseable crypto metadata),
/// [`SecretProtectionOutcome::BlockOutbound`] is returned so the caller stops non-retryably.
///
/// Exact-value scrubbing in general logs ignores values shorter than
/// [`MIN_EXACT_SCRUB_LEN`] (6 chars) to avoid corrupting ordinary prose; the
/// final outbound wire gate (`protect_crypto_meta = true`) additionally guards
/// short registered credentials (`4..=5` chars with word boundaries outside
/// JSON protocol-enum keys, and `1..=5` chars inside crypto metadata).
#[must_use]
pub fn protect_outbound_text(
    text: &str,
    extra_secrets: &[String],
    protect_crypto_meta: bool,
) -> SecretProtectionOutcome {
    let registered = crate::telemetry::registered_redaction_values();
    let short_registered = if protect_crypto_meta {
        crate::telemetry::registered_short_redaction_values()
    } else {
        Vec::new()
    };
    let mut secret_refs: Vec<&str> = Vec::with_capacity(registered.len() + extra_secrets.len());
    let mut short_refs: Vec<&str> = Vec::with_capacity(short_registered.len());
    for v in &registered {
        let trimmed = v.trim();
        if trimmed.len() >= MIN_EXACT_SCRUB_LEN {
            secret_refs.push(trimmed);
        }
    }
    for v in &short_registered {
        let trimmed = v.trim();
        if !trimmed.is_empty() && trimmed.len() < MIN_EXACT_SCRUB_LEN {
            short_refs.push(trimmed);
        }
    }
    for v in extra_secrets {
        let trimmed = v.trim();
        if trimmed.len() >= MIN_EXACT_SCRUB_LEN {
            secret_refs.push(trimmed);
        } else if protect_crypto_meta && !trimmed.is_empty() {
            short_refs.push(trimmed);
        }
    }

    if protect_crypto_meta && contains_crypto_meta_marker(text) {
        let trimmed = text.trim();
        if let Ok(mut value) = serde_json::from_str::<Value>(trimmed) {
            if json_crypto_meta_has_secret(&value, &secret_refs, &short_refs, false) {
                return SecretProtectionOutcome::BlockOutbound {
                    reason: "secret material detected inside protected cryptographic metadata; outbound blocked without mutating signed or opaque blocks".to_owned(),
                };
            }
            let mut redacted_count = 0usize;
            scrub_json_non_crypto(
                &mut value,
                &secret_refs,
                &short_refs,
                ShortScrubMode::Allow,
                &mut redacted_count,
            );
            let out = serde_json::to_string(&value).unwrap_or_else(|_| text.to_owned());
            let final_count = if out == text {
                0
            } else {
                redacted_count.max(1)
            };
            return SecretProtectionOutcome::Scrubbed {
                text: out,
                redacted_count: final_count,
            };
        }
        if text_has_any_secret(text, &secret_refs)
            || text_has_short_secret(text, &short_refs, MIN_SHORT_CRYPTO_BOUNDARY_LEN)
        {
            return SecretProtectionOutcome::BlockOutbound {
                reason: "secret material detected near unparseable cryptographic metadata; outbound blocked without mutation".to_owned(),
            };
        }
        return SecretProtectionOutcome::Scrubbed {
            text: text.to_owned(),
            redacted_count: 0,
        };
    }

    if protect_crypto_meta
        && !short_refs.is_empty()
        && let Ok(mut value) = serde_json::from_str::<Value>(text.trim())
    {
        let mut redacted_count = 0usize;
        scrub_json_non_crypto(
            &mut value,
            &secret_refs,
            &short_refs,
            ShortScrubMode::Allow,
            &mut redacted_count,
        );
        let out = serde_json::to_string(&value).unwrap_or_else(|_| text.to_owned());
        let final_count = if out == text {
            0
        } else {
            redacted_count.max(1)
        };
        return SecretProtectionOutcome::Scrubbed {
            text: out,
            redacted_count: final_count,
        };
    }

    let before_markers = text.matches(REDACTED_MARKER).count();
    let mut out = redact_with_values(text, &secret_refs);
    if protect_crypto_meta && !short_refs.is_empty() {
        out = redact_short_secrets_bounded(&out, &short_refs, MIN_SHORT_OUTBOUND_SCRUB_LEN);
    }
    let redacted_count = if out == text {
        0
    } else {
        let after_markers = out.matches(REDACTED_MARKER).count();
        after_markers.saturating_sub(before_markers).max(1)
    };
    SecretProtectionOutcome::Scrubbed {
        text: out,
        redacted_count,
    }
}

/// Convenience helper returning scrubbed text backed by the global redaction registry.
#[must_use]
pub fn scrub_text_with_registry(text: &str, extra_secrets: &[String]) -> String {
    match protect_outbound_text(text, extra_secrets, false) {
        SecretProtectionOutcome::Scrubbed { text, .. } => text,
        SecretProtectionOutcome::BlockOutbound { reason } => {
            format!("[harness] {reason}")
        }
    }
}

/// Applies bounded zero-regex redaction for PEM private keys, AWS access keys, and JWT tokens.
pub(super) fn redact_pem_aws_jwt(text: &str) -> String {
    let pem = redact_pem_private_keys(text);
    let aws = redact_aws_access_keys(&pem);
    redact_jwt_tokens(&aws)
}

fn contains_crypto_meta_marker(text: &str) -> bool {
    CRYPTO_META_KEYS.iter().any(|k| {
        if *k == "signature" {
            // Avoid triggering on ordinary prose containing the word "signature".
            text.contains("\"signature\"")
        } else {
            text.contains(k)
        }
    })
}

fn is_crypto_key(key: &str) -> bool {
    CRYPTO_META_KEYS.contains(&key)
}

fn is_image_data_url(s: &str) -> bool {
    let trimmed = s.trim_start();
    trimmed.starts_with("data:image/") && trimmed.contains(";base64,")
}

fn is_word_boundary(bytes: &[u8], idx: usize, len: usize) -> bool {
    let prev_ok = idx == 0 || !bytes[idx - 1].is_ascii_alphanumeric();
    let end = idx + len;
    let next_ok = end == bytes.len() || !bytes[end].is_ascii_alphanumeric();
    prev_ok && next_ok
}

fn text_has_short_secret(text: &str, short_refs: &[&str], min_boundary_len: usize) -> bool {
    let trimmed_text = text.trim();
    for secret in short_refs {
        if secret.len() < min_boundary_len {
            if trimmed_text == *secret {
                return true;
            }
            continue;
        }
        let bytes = text.as_bytes();
        let mut cursor = 0usize;
        while let Some(rel) = text.get(cursor..).and_then(|s| s.find(secret)) {
            let start = cursor + rel;
            if is_word_boundary(bytes, start, secret.len()) {
                return true;
            }
            cursor = start + secret.len();
        }
    }
    false
}

fn redact_short_secrets_bounded(text: &str, short_refs: &[&str], min_len: usize) -> String {
    let mut sorted: Vec<&str> = short_refs
        .iter()
        .copied()
        .filter(|s| s.len() >= min_len)
        .collect();
    if sorted.is_empty() {
        return text.to_owned();
    }
    sorted.sort_by_key(|s| std::cmp::Reverse(s.len()));
    let mut out = text.to_owned();
    for secret in sorted {
        let mut cursor = 0usize;
        while cursor < out.len() {
            let Some(rel) = out.get(cursor..).and_then(|s| s.find(secret)) else {
                break;
            };
            let start = cursor + rel;
            if is_word_boundary(out.as_bytes(), start, secret.len()) {
                out.replace_range(start..start + secret.len(), REDACTED_MARKER);
                cursor = start + REDACTED_MARKER.len();
            } else {
                cursor = start + secret.len();
            }
        }
    }
    out
}

fn text_has_any_secret(text: &str, secret_refs: &[&str]) -> bool {
    for secret in secret_refs {
        if contains_secret_variant(text, secret) {
            return true;
        }
    }
    if is_image_data_url(text) {
        return false;
    }
    redact_with_values(text, secret_refs) != text
}

fn json_crypto_meta_has_secret(
    value: &Value,
    secret_refs: &[&str],
    short_refs: &[&str],
    in_crypto: bool,
) -> bool {
    match value {
        Value::String(s) => {
            in_crypto
                && (text_has_any_secret(s, secret_refs)
                    || text_has_short_secret(s, short_refs, MIN_SHORT_CRYPTO_BOUNDARY_LEN))
        }
        Value::Array(items) => items
            .iter()
            .any(|item| json_crypto_meta_has_secret(item, secret_refs, short_refs, in_crypto)),
        Value::Object(map) => map.iter().any(|(k, v)| {
            let child_crypto = in_crypto || is_crypto_key(k);
            json_crypto_meta_has_secret(v, secret_refs, short_refs, child_crypto)
        }),
        _ => false,
    }
}

fn is_protocol_enum_key(key: &str) -> bool {
    matches!(
        key,
        "role"
            | "type"
            | "tool_choice"
            | "finish_reason"
            | "stop_reason"
            | "name"
            | "status"
            | "method"
            | "event"
            | "format"
            | "mode"
            | "encoding"
    )
}

#[derive(Clone, Copy)]
enum ShortScrubMode {
    Allow,
    SkipForEnumKey,
}

fn scrub_json_non_crypto(
    value: &mut Value,
    secret_refs: &[&str],
    short_refs: &[&str],
    short_mode: ShortScrubMode,
    redacted_count: &mut usize,
) {
    match value {
        Value::String(s) => {
            if is_image_data_url(s) {
                // Check exact, JSON-escaped (\/), and URL-encoded registered secrets,
                // while skipping broad pattern scans on raw base64 image pixels.
                let scrubbed = redact_exact_variants(s, secret_refs);
                if scrubbed != *s {
                    *redacted_count = redacted_count.saturating_add(1);
                    *s = scrubbed;
                }
                return;
            }
            let before = s.matches(REDACTED_MARKER).count();
            let mut scrubbed = redact_with_values(s, secret_refs);
            if matches!(short_mode, ShortScrubMode::Allow) && !short_refs.is_empty() {
                scrubbed = redact_short_secrets_bounded(
                    &scrubbed,
                    short_refs,
                    MIN_SHORT_OUTBOUND_SCRUB_LEN,
                );
            }
            if scrubbed != *s {
                let after = scrubbed.matches(REDACTED_MARKER).count();
                *redacted_count =
                    redacted_count.saturating_add(after.saturating_sub(before).max(1));
                *s = scrubbed;
            }
        }
        Value::Array(items) => {
            for item in items {
                scrub_json_non_crypto(item, secret_refs, short_refs, short_mode, redacted_count);
            }
        }
        Value::Object(map) => {
            for (k, v) in map.iter_mut() {
                if !is_crypto_key(k) {
                    let child_mode = if is_protocol_enum_key(k) {
                        ShortScrubMode::SkipForEnumKey
                    } else {
                        short_mode
                    };
                    scrub_json_non_crypto(v, secret_refs, short_refs, child_mode, redacted_count);
                }
            }
        }
        _ => {}
    }
}

fn is_pem_or_pgp_continuation_line(line: &str) -> bool {
    let trimmed = line.trim_end_matches('\r');
    if trimmed.is_empty() {
        return false;
    }
    if trimmed.starts_with("Version:")
        || trimmed.starts_with("Comment:")
        || trimmed.starts_with("Charset:")
        || trimmed.starts_with("Hash:")
    {
        return true;
    }
    if let Some(rest) = trimmed.strip_prefix('=') {
        return rest.len() == 4
            && rest
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/');
    }
    trimmed
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=' | b'-' | b'_'))
}

fn extend_unclosed_pem_tail(text: &str, mut pos: usize) -> usize {
    let hard_limit = pos
        .saturating_add(MAX_UNCLOSED_PEM_SCAN_BYTES)
        .min(text.len());
    while pos < hard_limit {
        let line_end = text
            .get(pos..hard_limit)
            .and_then(|s| s.find('\n'))
            .map_or(hard_limit, |rel| pos + rel);
        let line = text.get(pos..line_end).unwrap_or("");
        if !is_pem_or_pgp_continuation_line(line) {
            break;
        }
        pos = (line_end + 1).min(hard_limit);
    }
    pos
}

fn redact_pem_private_keys(text: &str) -> String {
    const BEGIN_PREFIX: &str = "-----BEGIN ";
    const END_PREFIX: &str = "-----END ";
    const SUFFIXES: &[&str] = &["PRIVATE KEY BLOCK-----", "PRIVATE KEY-----"];

    if !text.contains(BEGIN_PREFIX) {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0usize;
    while cursor < text.len() {
        let Some(rel) = text.get(cursor..).and_then(|s| s.find(BEGIN_PREFIX)) else {
            out.push_str(&text[cursor..]);
            break;
        };
        let start = cursor + rel;
        out.push_str(&text[cursor..start]);

        let label_start = start + BEGIN_PREFIX.len();
        let search_end = (label_start + MAX_PEM_LABEL_BYTES + 24).min(text.len());
        let header_slice = text.get(label_start..search_end).unwrap_or("");
        let matched = SUFFIXES
            .iter()
            .filter_map(|suffix| header_slice.find(suffix).map(|pos| (pos, *suffix)))
            .min_by_key(|(pos, _)| *pos);
        let Some((suffix_rel, suffix)) = matched else {
            out.push_str(BEGIN_PREFIX);
            cursor = label_start;
            continue;
        };
        let label = &header_slice[..suffix_rel];
        if label.contains('\n') || label.contains('\r') || !label.is_ascii() {
            out.push_str(BEGIN_PREFIX);
            cursor = label_start;
            continue;
        }
        let after_header = label_start + suffix_rel + suffix.len();
        let end_needle = format!("{END_PREFIX}{label}{suffix}");
        let body_limit = after_header
            .saturating_add(MAX_PEM_BLOCK_BYTES)
            .min(text.len());
        let end_pos = if let Some(pos) = text
            .get(after_header..body_limit)
            .and_then(|s| s.find(&end_needle))
        {
            after_header + pos + end_needle.len()
        } else {
            let extended = extend_unclosed_pem_tail(text, body_limit);
            if let Some(pos) = text
                .get(body_limit..extended)
                .and_then(|s| s.find(&end_needle))
            {
                body_limit + pos + end_needle.len()
            } else {
                extended
            }
        };
        out.push_str(REDACTED_MARKER);
        cursor = end_pos;
    }
    out
}

fn is_aws_key_prefix(slice: &str) -> bool {
    matches!(slice, "AKIA" | "ASIA" | "ABIA" | "ACCA")
}

fn redact_aws_access_keys(text: &str) -> String {
    let bytes = text.as_bytes();
    if bytes.len() < 20
        || (!text.contains("AKIA")
            && !text.contains("ASIA")
            && !text.contains("ABIA")
            && !text.contains("ACCA"))
    {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if i + 20 <= bytes.len()
            && let Some(prefix) = text.get(i..i + 4)
            && is_aws_key_prefix(prefix)
        {
            let prev_ok = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
            let next_ok = i + 20 == bytes.len() || !bytes[i + 20].is_ascii_alphanumeric();
            let tail_ok = bytes[i + 4..i + 20]
                .iter()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit());
            if prev_ok && next_ok && tail_ok {
                out.push_str(REDACTED_MARKER);
                i += 20;
                continue;
            }
        }
        let ch = text[i..].chars().next().unwrap_or('\0');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn is_base64url_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'-' || b == b'_'
}

fn is_jwt_json_prefix(bytes: &[u8], start: usize) -> bool {
    matches!(
        bytes.get(start..start + 3),
        Some(b"eyJ" | b"eyA" | b"eyI" | b"eyK" | b"eyL" | b"ew0" | b"ewo" | b"ewk" | b"ewp")
    )
}

fn scan_jwt_part(bytes: &[u8], start: usize, max_normal: usize) -> (usize, bool) {
    let mut i = start;
    while i < bytes.len() && is_base64url_byte(bytes[i]) && i - start < max_normal {
        i += 1;
    }
    let mut oversized = false;
    if i - start >= max_normal && i < bytes.len() && is_base64url_byte(bytes[i]) {
        oversized = true;
        let hard_cap = start
            .saturating_add(MAX_JWT_OVERSIZED_SCAN_BYTES)
            .min(bytes.len());
        while i < hard_cap && is_base64url_byte(bytes[i]) {
            i += 1;
        }
    }
    (i, oversized)
}

fn scan_jwt_end(bytes: &[u8], start: usize) -> Option<usize> {
    if !is_jwt_json_prefix(bytes, start) {
        return None;
    }
    let (mut i, p1_over) = scan_jwt_part(bytes, start, MAX_JWT_PART_BYTES);
    if i - start < 11 {
        return None;
    }
    if bytes.get(i) != Some(&b'.') {
        return p1_over.then_some(i);
    }
    i += 1;
    let part2_begin = i;
    if !is_jwt_json_prefix(bytes, part2_begin) {
        return p1_over.then_some(i);
    }
    let (mut j, p2_over) = scan_jwt_part(bytes, part2_begin, MAX_JWT_PART_BYTES);
    if j - part2_begin < 11 {
        return None;
    }
    if bytes.get(j) != Some(&b'.') {
        return (p1_over || p2_over).then_some(j);
    }
    j += 1;
    let part3_begin = j;
    let (k, _p3_over) = scan_jwt_part(bytes, part3_begin, MAX_JWT_PART_BYTES);
    let sig_len = k - part3_begin;
    if sig_len >= 8 {
        return Some(k);
    }
    // Unsigned `alg: none` JWT (`hdr.payload.` with trailing boundary).
    if sig_len == 0 && (k == bytes.len() || !bytes[k].is_ascii_alphanumeric()) {
        return Some(k);
    }
    // Oversized header/payload with short/truncated signature: redact conservatively.
    if p1_over || p2_over {
        return Some(k);
    }
    None
}

fn redact_jwt_tokens(text: &str) -> String {
    if !text.contains("ey") && !text.contains("ew") {
        return text.to_owned();
    }
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'e'
            && let Some(end) = scan_jwt_end(bytes, i)
        {
            out.push_str(REDACTED_MARKER);
            i = end;
            continue;
        }
        let ch = text[i..].chars().next().unwrap_or('\0');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}
