//! Deterministic, collision-safe tool aliasing and reverse lookup.
//!
//! Ensures every wire tool name conforms to `^[a-zA-Z_][a-zA-Z0-9_-]{0,63}`
//! (required by Gemini/OpenAI/Anthropic), reserves core built-in tool names
//! verbatim, hashes **raw UTF-8** tool identities before ASCII sanitization so
//! Unicode names never collapse, and detects/resolves real hash collisions by
//! extending the SHA-256 hex digest deterministically over sorted inputs.

use crate::gateway::limits::DecodeError;
use openagent_protocol::messages::{CanonicalMessage, ContentBlock};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

/// Maximum wire tool name length accepted across all four supported APIs.
pub(crate) const MAX_WIRE_TOOL_NAME_LEN: usize = 64;

/// Core built-in tool names reserved verbatim (MCP/alias collisions steer away).
pub(crate) const CORE_TOOL_NAMES: &[&str] =
    &["bash", "update_plan", "spawn_subagent", "load_skill"];

/// Returns `true` when `name` matches `^[a-zA-Z_][a-zA-Z0-9_-]{0,63}$`.
pub(crate) fn is_valid_wire_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes.len() > MAX_WIRE_TOOL_NAME_LEN {
        return false;
    }
    let first = bytes[0];
    if !(first.is_ascii_alphabetic() || first == b'_') {
        return false;
    }
    bytes[1..]
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || *b == b'_' || *b == b'-')
}

/// Returns `true` when `name` is one of the reserved core built-in tools.
pub(crate) fn is_core_tool_name(name: &str) -> bool {
    CORE_TOOL_NAMES.contains(&name)
}

/// Computes the unambiguous length-prefixed raw identity string for an MCP tool
/// **before** any ASCII prefix sanitization so Unicode or delimiter characters
/// cannot collide.
pub(crate) fn raw_mcp_identity(server_key: &str, tool_name: &str) -> String {
    format!("{}:{server_key}:{tool_name}", server_key.len())
}

/// Sanitizes an arbitrary UTF-8 label into an ASCII prefix matching `[a-zA-Z_][a-zA-Z0-9_]*`.
fn sanitize_ascii_prefix(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len().min(MAX_WIRE_TOOL_NAME_LEN));
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push('_');
        }
    }
    if out.is_empty() {
        return "tool".to_owned();
    }
    let first = out.as_bytes()[0];
    if !(first.is_ascii_alphabetic() || first == b'_') {
        out.insert(0, '_');
    }
    out
}

/// Computes lowercase SHA-256 hex digest of raw UTF-8 bytes.
fn sha256_hex(raw: &str) -> String {
    use std::fmt::Write;
    let mut hasher = Sha256::new();
    hasher.update(raw.as_bytes());
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(64);
    for byte in digest {
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex
}

/// Formats a bounded content-addressed alias with `hash_len` hex characters.
fn format_hashed_alias(prefix: &str, hash_hex: &str, hash_len: usize) -> String {
    let effective_hash_len = hash_len.min(hash_hex.len()).min(MAX_WIRE_TOOL_NAME_LEN - 2);
    let max_prefix_len = MAX_WIRE_TOOL_NAME_LEN
        .saturating_sub(effective_hash_len)
        .saturating_sub(1);
    let mut clean_prefix = prefix
        .chars()
        .take(max_prefix_len)
        .collect::<String>()
        .trim_end_matches('_')
        .to_owned();
    if clean_prefix.is_empty() {
        clean_prefix.push('t');
    }
    let first = clean_prefix.as_bytes()[0];
    if !(first.is_ascii_alphabetic() || first == b'_') {
        clean_prefix.insert(0, '_');
        if clean_prefix.len() > max_prefix_len {
            clean_prefix.truncate(max_prefix_len);
        }
    }
    format!("{clean_prefix}_{}", &hash_hex[..effective_hash_len])
}

/// Generates a deterministic, collision-safe alias for an MCP tool `(server_key, tool_name)`
/// given an existing set of reserved/used wire names.
pub(crate) fn allocate_mcp_alias(
    server_key: &str,
    tool_name: &str,
    used_wire_names: &mut BTreeSet<String>,
) -> String {
    let raw_id = raw_mcp_identity(server_key, tool_name);
    let srv_prefix = sanitize_ascii_prefix(server_key);
    let tool_prefix = sanitize_ascii_prefix(tool_name);
    let combined = format!("mcp__{srv_prefix}__{tool_prefix}");
    let digest = sha256_hex(&raw_id);

    // Preserve concise valid ASCII MCP names ONLY when sanitization is completely
    // lossless and unambiguous (no case/punctuation folding or `__` delimiters).
    let lossless = srv_prefix == server_key
        && tool_prefix == tool_name
        && !server_key.contains("__")
        && !tool_name.contains("__");
    if lossless
        && is_valid_wire_name(&combined)
        && !is_core_tool_name(&combined)
        && !used_wire_names.contains(&combined)
    {
        used_wire_names.insert(combined.clone());
        return combined;
    }

    for hash_len in [8_usize, 12, 16, 20, 24, 32, 48, 62] {
        let candidate = format_hashed_alias(&combined, &digest, hash_len);
        if is_valid_wire_name(&candidate)
            && !is_core_tool_name(&candidate)
            && !used_wire_names.contains(&candidate)
        {
            used_wire_names.insert(candidate.clone());
            return candidate;
        }
    }

    // Extreme fallback: full-digest prefix + monotonic deterministic suffix.
    let mut seq = 0_usize;
    loop {
        let suffix = format!("_{seq}");
        let max_hash = (MAX_WIRE_TOOL_NAME_LEN - suffix.len() - 2).min(digest.len());
        let candidate = format!("m_{}{suffix}", &digest[..max_hash]);
        if !used_wire_names.contains(&candidate) {
            used_wire_names.insert(candidate.clone());
            return candidate;
        }
        seq += 1;
    }
}

/// Bidirectional deterministic mapping between canonical original tool names
/// and wire-safe aliases (`<= 64` chars, `[a-zA-Z_][a-zA-Z0-9_-]*`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ToolAliasMap {
    forward: BTreeMap<String, String>,
    reverse: BTreeMap<String, String>,
    ambiguous_wires: BTreeSet<String>,
}

impl ToolAliasMap {
    /// Builds a deterministic alias map from a collection of original names.
    ///
    /// Inputs are sorted and deduplicated first so alias assignment is stable
    /// across turns regardless of declaration order.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn build_from_names<I, S>(names: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut sorted: BTreeSet<String> = BTreeSet::new();
        for name in names {
            let trimmed = name.as_ref().trim();
            if !trimmed.is_empty() {
                sorted.insert(trimmed.to_owned());
            }
        }
        Self::build_internal(&sorted, sha256_hex)
    }

    /// Builds a deterministic alias map spanning both currently declared tool
    /// definitions and historical `ToolCall.name` / `ToolResult.tool_name` entries.
    pub(crate) fn build_from_tools_and_history(
        tools: &[Value],
        messages: &[CanonicalMessage],
    ) -> Self {
        let mut sorted = BTreeSet::new();
        for tool in tools {
            let func = tool.get("function").unwrap_or(tool);
            if let Some(name) = func.get("name").and_then(Value::as_str).map(str::trim)
                && !name.is_empty()
            {
                sorted.insert(name.to_owned());
            }
        }
        for msg in messages {
            for block in &msg.blocks {
                match block {
                    ContentBlock::ToolCall(tc) => {
                        let name = tc.name.trim();
                        if !name.is_empty() {
                            sorted.insert(name.to_owned());
                        }
                    }
                    ContentBlock::ToolResult(tr) => {
                        if let Some(name) = tr.tool_name.as_deref().map(str::trim)
                            && !name.is_empty()
                        {
                            sorted.insert(name.to_owned());
                        }
                    }
                    ContentBlock::Text(_)
                    | ContentBlock::Image(_)
                    | ContentBlock::Reasoning(_)
                    | ContentBlock::Refusal(_)
                    | ContentBlock::Opaque(_) => {}
                }
            }
        }
        Self::build_internal(&sorted, sha256_hex)
    }

    /// Clones this map and extends it with any tool names from `tools` and
    /// `messages` not already present, without mutating `&self` (`HR1-8`).
    ///
    /// Preserves every existing mapping verbatim and assigns deterministic,
    /// collision-safe wire names to newly discovered tools (including
    /// disconnected MCP tools referenced only in history).
    pub(crate) fn extended_with_tools_and_history(
        &self,
        tools: &[Value],
        messages: &[CanonicalMessage],
    ) -> Result<Self, String> {
        let mut sorted = BTreeSet::new();
        for tool in tools {
            let func = tool.get("function").unwrap_or(tool);
            if let Some(name) = func.get("name").and_then(Value::as_str).map(str::trim)
                && !name.is_empty()
            {
                sorted.insert(name.to_owned());
            }
        }
        for msg in messages {
            for block in &msg.blocks {
                match block {
                    ContentBlock::ToolCall(tc) => {
                        let name = tc.name.trim();
                        if !name.is_empty() {
                            sorted.insert(name.to_owned());
                        }
                    }
                    ContentBlock::ToolResult(tr) => {
                        if let Some(name) = tr.tool_name.as_deref().map(str::trim)
                            && !name.is_empty()
                        {
                            sorted.insert(name.to_owned());
                        }
                    }
                    ContentBlock::Text(_)
                    | ContentBlock::Image(_)
                    | ContentBlock::Reasoning(_)
                    | ContentBlock::Refusal(_)
                    | ContentBlock::Opaque(_) => {}
                }
            }
        }

        let mut forward = self.forward.clone();
        let mut reverse = self.reverse.clone();
        let ambiguous_wires = self.ambiguous_wires.clone();

        for name in sorted {
            if forward.contains_key(&name) {
                continue;
            }
            if is_core_tool_name(&name) {
                if let Some(owner) = reverse.get(&name)
                    && owner != &name
                {
                    return Err(format!(
                        "core tool `{name}` collides with existing alias for `{owner}`"
                    ));
                }
                forward.insert(name.clone(), name.clone());
                reverse.insert(name.clone(), name);
                continue;
            }
            if ambiguous_wires.contains(&name) {
                return Err(format!("tool name `{name}` collides with ambiguous alias"));
            }
            if is_valid_wire_name(&name) && !reverse.contains_key(&name) {
                forward.insert(name.clone(), name.clone());
                reverse.insert(name.clone(), name);
                continue;
            }
            let prefix = sanitize_ascii_prefix(&name);
            let digest = sha256_hex(&name);
            let mut chosen = None;
            for hash_len in [8_usize, 12, 16, 20, 24, 32, 48, 62] {
                let candidate = format_hashed_alias(&prefix, &digest, hash_len);
                if is_valid_wire_name(&candidate)
                    && !is_core_tool_name(&candidate)
                    && !reverse.contains_key(&candidate)
                    && !ambiguous_wires.contains(&candidate)
                {
                    chosen = Some(candidate);
                    break;
                }
            }
            let alias = chosen.ok_or_else(|| {
                format!("unable to allocate collision-free wire alias for `{name}`")
            })?;
            forward.insert(name.clone(), alias.clone());
            reverse.insert(alias, name);
        }

        Ok(Self {
            forward,
            reverse,
            ambiguous_wires,
        })
    }

    fn build_internal<H>(sorted_names: &BTreeSet<String>, hash_fn: H) -> Self
    where
        H: Fn(&str) -> String,
    {
        let mut forward = BTreeMap::new();
        let mut reverse = BTreeMap::new();

        // Pass 1: reserve core built-ins verbatim.
        for &core in CORE_TOOL_NAMES {
            if sorted_names.contains(core) {
                forward.insert(core.to_owned(), core.to_owned());
                reverse.insert(core.to_owned(), core.to_owned());
            }
        }

        // Pass 2: assign already-valid non-core names verbatim if unreserved.
        let mut remaining = Vec::new();
        for name in sorted_names {
            if forward.contains_key(name) {
                continue;
            }
            if is_valid_wire_name(name) && !is_core_tool_name(name) && !reverse.contains_key(name) {
                forward.insert(name.clone(), name.clone());
                reverse.insert(name.clone(), name.clone());
            } else {
                remaining.push(name.clone());
            }
        }

        // Pass 3: content-addressed aliases with collision detection & extension.
        for name in remaining {
            let prefix = sanitize_ascii_prefix(&name);
            let digest = hash_fn(&name);
            let mut chosen = None;
            for hash_len in [8_usize, 12, 16, 20, 24, 32, 48, 62] {
                let candidate = format_hashed_alias(&prefix, &digest, hash_len);
                if is_valid_wire_name(&candidate)
                    && !is_core_tool_name(&candidate)
                    && !reverse.contains_key(&candidate)
                {
                    chosen = Some(candidate);
                    break;
                }
            }
            let alias = chosen.unwrap_or_else(|| {
                let mut seq = 0_usize;
                loop {
                    let suffix = format!("_{seq}");
                    let max_hash = (MAX_WIRE_TOOL_NAME_LEN - suffix.len() - 2).min(digest.len());
                    let candidate = format!("t_{}{suffix}", &digest[..max_hash]);
                    if !reverse.contains_key(&candidate) && !is_core_tool_name(&candidate) {
                        return candidate;
                    }
                    seq += 1;
                }
            });
            forward.insert(name.clone(), alias.clone());
            reverse.insert(alias, name);
        }

        Self {
            forward,
            reverse,
            ambiguous_wires: BTreeSet::new(),
        }
    }

    /// Returns the wire-safe alias for `original`, or `original` when empty/untracked.
    #[cfg(test)]
    pub(crate) fn to_wire<'a>(&'a self, original: &'a str) -> &'a str {
        self.forward.get(original).map_or(original, String::as_str)
    }

    /// Returns the wire-safe alias for `original`, rejecting untracked names
    /// that are not already valid wire tool names.
    pub(crate) fn try_to_wire<'a>(&'a self, original: &'a str) -> Result<&'a str, DecodeError> {
        if let Some(alias) = self.forward.get(original) {
            return Ok(alias.as_str());
        }
        if is_valid_wire_name(original) && !self.reverse.contains_key(original) {
            Ok(original)
        } else {
            Err(DecodeError::Protocol(format!(
                "untracked invalid or colliding wire tool name `{original}`"
            )))
        }
    }

    /// Strictly resolves a wire tool name back to its canonical original name.
    ///
    /// Rejects unknown or ambiguous aliases so callers never dispatch the wrong tool.
    pub(crate) fn resolve_wire_strict(&self, wire: &str) -> Result<&str, DecodeError> {
        if self.ambiguous_wires.contains(wire) {
            return Err(DecodeError::Protocol(format!(
                "ambiguous tool alias `{wire}`"
            )));
        }
        self.reverse
            .get(wire)
            .map(String::as_str)
            .ok_or_else(|| DecodeError::Protocol(format!("unknown tool alias `{wire}`")))
    }

    /// Returns `true` when any registered wire alias strictly extends `prefix`.
    ///
    /// Prevents streaming decoders from resolving a fragmented name prefix
    /// (e.g. `"read"`) into the wrong canonical tool before `"read_file"` completes.
    pub(crate) fn has_proper_wire_prefix(&self, prefix: &str) -> bool {
        self.reverse
            .keys()
            .any(|wire| wire.len() > prefix.len() && wire.starts_with(prefix))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openagent_protocol::messages::{CanonicalRole, TextBlock, ToolCallBlock};
    use openagent_protocol::{MessageId, ToolCallId};
    use serde_json::json;

    #[test]
    fn alias_map_resolves_forced_hash_collision_unicode_core_collision_and_duplicates() {
        let mut names = vec![
            "bash".to_owned(),
            "alpha_unicode_日本語".to_owned(),
            "alpha_unicode_한국어".to_owned(),
            "alpha_unicode_日本語".to_owned(), // duplicate
            "a".repeat(90),
        ];
        names.sort();
        let sorted: BTreeSet<String> = names.into_iter().collect();

        // Force identical SHA-256 digest prefix across all entries to prove collision resolution.
        let forced = ToolAliasMap::build_internal(&sorted, |_| "deadbeef".repeat(8));
        assert_eq!(forced.to_wire("bash"), "bash");
        let w_jp = forced.to_wire("alpha_unicode_日本語");
        let w_kr = forced.to_wire("alpha_unicode_한국어");
        let long_name = "a".repeat(90);
        let w_long = forced.to_wire(&long_name);
        assert_ne!(
            w_jp, w_kr,
            "forced collision must resolve deterministically"
        );
        assert_ne!(w_jp, w_long);
        assert_ne!(w_kr, w_long);
        for wire in [w_jp, w_kr, w_long] {
            assert!(is_valid_wire_name(wire), "invalid wire name: {wire}");
        }
        assert_eq!(
            forced.resolve_wire_strict(w_jp).ok(),
            Some("alpha_unicode_日本語")
        );
        assert_eq!(
            forced.resolve_wire_strict(w_kr).ok(),
            Some("alpha_unicode_한국어")
        );
    }

    #[test]
    fn alias_map_rejects_unknown_or_ambiguous_alias() {
        let mut map = ToolAliasMap::build_from_names(["bash", "read_file"]);
        assert!(matches!(
            map.resolve_wire_strict("nonexistent"),
            Err(DecodeError::Protocol(_))
        ));
        map.ambiguous_wires.insert("read_file".to_owned());
        assert!(matches!(
            map.resolve_wire_strict("read_file"),
            Err(DecodeError::Protocol(_))
        ));
    }

    #[test]
    fn alias_map_preserves_stability_across_disconnected_mcp_history() {
        let long_tool = format!("mcp__server__{}", "query_".repeat(15));
        let history = vec![CanonicalMessage {
            id: MessageId::new("m1"),
            role: CanonicalRole::Assistant,
            blocks: vec![
                ContentBlock::Text(TextBlock::new("Calling historical tool")),
                ContentBlock::ToolCall(ToolCallBlock {
                    id: ToolCallId::new("call_1"),
                    name: long_tool.clone(),
                    arguments: json!({}),
                    raw_arguments: None,
                    thought_signature: None,
                    connection_id: None,
                    model_id: None,
                    item_id: None,
                    cache_control: None,
                    extra: BTreeMap::default(),
                }),
            ],
            extra: BTreeMap::default(),
        }];
        let active_tools = vec![json!({
            "type": "function",
            "function": { "name": long_tool, "parameters": { "type": "object", "properties": {} } }
        })];
        let map_with_tool = ToolAliasMap::build_from_tools_and_history(&active_tools, &history);
        let map_history_only = ToolAliasMap::build_from_tools_and_history(&[], &history);
        assert_eq!(
            map_with_tool.to_wire(&long_tool),
            map_history_only.to_wire(&long_tool)
        );
    }

    #[test]
    fn allocate_mcp_alias_handles_unicode_without_collapsing() {
        let mut used = BTreeSet::new();
        let a = allocate_mcp_alias("srv", "ツールA", &mut used);
        let b = allocate_mcp_alias("srv", "ツールB", &mut used);
        assert_ne!(a, b);
        assert!(is_valid_wire_name(&a));
        assert!(is_valid_wire_name(&b));
        assert!(!is_core_tool_name(&a));
    }

    #[test]
    fn allocate_mcp_alias_is_order_independent_for_lossy_ascii_names() {
        let mut used_ab = BTreeSet::new();
        let a1 = allocate_mcp_alias("a:b", "c", &mut used_ab);
        let b1 = allocate_mcp_alias("a_b", "c", &mut used_ab);

        let mut used_ba = BTreeSet::new();
        let b2 = allocate_mcp_alias("a_b", "c", &mut used_ba);
        let a2 = allocate_mcp_alias("a:b", "c", &mut used_ba);

        assert_eq!(a1, a2, "lossy ASCII alias must not depend on order");
        assert_eq!(b1, b2, "lossless ASCII alias must not depend on order");
        assert_ne!(a1, b1);
    }
}
