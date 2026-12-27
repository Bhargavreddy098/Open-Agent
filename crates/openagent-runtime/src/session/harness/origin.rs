use super::types::{HarnessError, MessageOrigin, ToolSchema};
use super::{UNTRUSTED_ORIGIN_PREFIX, UNTRUSTED_ORIGIN_SUFFIX};
use openagent_protocol::policy::ContentOrigin;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

pub(super) fn label_message_origin(
    message: &mut Value,
    original_index: usize,
    origins: &[MessageOrigin],
) {
    let explicit = origins
        .iter()
        .find(|entry| entry.message_index == original_index)
        .map(|entry| &entry.origin);
    match message.get("role").and_then(Value::as_str) {
        Some("user" | "assistant") => {
            if let Some(origin) = explicit
                && !origin.is_trusted_authority()
            {
                wrap_untrusted_content(message, origin);
            }
        }
        Some("tool") => {
            // Tool results are never trusted authority: label them even when
            // the caller forgot to supply an origin tag.
            let fallback = ContentOrigin::External;
            let origin = explicit.unwrap_or(&fallback);
            wrap_untrusted_content(message, origin);
        }
        _ => {}
    }
}

fn wrap_untrusted_content(message: &mut Value, origin: &ContentOrigin) {
    let canonical = origin.canonical_label();
    let prefix = format!("{UNTRUSTED_ORIGIN_PREFIX}{canonical}]\n");
    let suffix = format!("\n{UNTRUSTED_ORIGIN_SUFFIX}");
    let Some(object) = message.as_object_mut() else {
        return;
    };
    let wrapped = object
        .get_mut("content")
        .is_some_and(|content| wrap_content_value(content, &prefix, &suffix));
    if !wrapped {
        object.insert(
            "untrustedOrigin".to_owned(),
            json!({
                "label": origin.label(),
                "canonical": canonical,
                "trusted": false,
            }),
        );
    }
}

fn wrap_content_value(content: &mut Value, prefix: &str, suffix: &str) -> bool {
    match content {
        Value::String(text) => {
            *text = format!("{prefix}{text}{suffix}");
            true
        }
        Value::Array(parts) => {
            let mut wrapped = false;
            for part in parts.iter_mut() {
                if let Some(Value::String(text)) = part.get_mut("text") {
                    *text = format!("{prefix}{text}{suffix}");
                    wrapped = true;
                }
            }
            wrapped
        }
        _ => false,
    }
}

pub(super) fn tool_schema_hash(tool_schemas: &[ToolSchema]) -> Result<String, HarnessError> {
    let bytes = serde_json::to_vec(tool_schemas).map_err(|error| {
        HarnessError::CompilationFailed(format!("failed to serialize tool schemas: {error}"))
    })?;
    Ok(sha256_hex(&bytes))
}

pub(super) fn origin_tag_hash(origins: &[MessageOrigin]) -> String {
    let mut sorted: Vec<&MessageOrigin> = origins.iter().collect();
    sorted.sort_by_key(|entry| entry.message_index);
    let mut hasher = Sha256::new();
    for entry in sorted {
        let index = u64::try_from(entry.message_index).unwrap_or(u64::MAX);
        hash_string(&mut hasher, &index.to_le_bytes());
        hash_string(&mut hasher, entry.origin.canonical_label().as_bytes());
    }
    hex_encode(&hasher.finalize())
}

fn hash_string(hasher: &mut Sha256, bytes: &[u8]) {
    let len = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    hasher.update(len.to_le_bytes());
    hasher.update(bytes);
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex_encode(&hasher.finalize())
}

fn hex_encode(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(char::from(DIGITS[usize::from(byte >> 4)]));
        out.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    out
}
