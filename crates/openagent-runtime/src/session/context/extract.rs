use super::{MAX_FILE_ITEMS, MAX_ITEM_CHARS};
use serde_json::Value;
use std::collections::BTreeSet;
use std::fmt::Write as _;

pub(super) fn write_section(out: &mut String, heading: &str, items: &[String]) {
    let _ = writeln!(out, "\n## {heading}");
    if items.is_empty() {
        let _ = writeln!(out, "- None recorded.");
        return;
    }
    for item in items {
        let _ = writeln!(out, "- {item}");
    }
}

pub(super) fn extract_message_text(message: &Value) -> String {
    match message.get("content") {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(blocks)) => {
            let mut combined = String::new();
            for block in blocks {
                if let Some(text) = block.get("text").and_then(Value::as_str) {
                    if !combined.is_empty() {
                        combined.push('\n');
                    }
                    combined.push_str(text);
                } else if matches!(
                    block.get("type").and_then(Value::as_str),
                    Some("image_url" | "input_image" | "image")
                ) {
                    if !combined.is_empty() {
                        combined.push('\n');
                    }
                    combined.push_str("[image]");
                }
            }
            combined
        }
        _ => String::new(),
    }
}

pub(super) fn parse_tool_arguments(value: Option<&Value>) -> Value {
    match value {
        Some(Value::String(raw)) => serde_json::from_str::<Value>(raw).unwrap_or(Value::Null),
        Some(other) => other.clone(),
        None => Value::Null,
    }
}

pub(super) fn split_shell_segments(command: &str) -> Vec<&str> {
    let mut segments = Vec::new();
    let mut start = 0usize;
    let bytes = command.as_bytes();
    let mut idx = 0usize;
    while idx < bytes.len() {
        let is_sep = matches!(bytes[idx], b';' | b'|' | b'\n')
            || (bytes[idx] == b'&' && bytes.get(idx + 1) == Some(&b'&'));
        if is_sep {
            segments.push(&command[start..idx]);
            if bytes[idx] == b'&' || (bytes[idx] == b'|' && bytes.get(idx + 1) == Some(&b'|')) {
                idx += 2;
            } else {
                idx += 1;
            }
            start = idx;
            continue;
        }
        idx += 1;
    }
    if start <= command.len() {
        segments.push(&command[start..]);
    }
    segments
}

pub(super) fn is_mutating_shell_segment(lower: &str) -> bool {
    lower.contains(" >")
        || lower.contains(">>")
        || lower.contains("tee ")
        || lower.contains("sed -i")
        || lower.contains("perl -i")
        || lower.contains("set-content")
        || lower.contains("add-content")
        || lower.contains("out-file")
        || lower.starts_with("cp ")
        || lower.starts_with("mv ")
        || lower.starts_with("rm ")
        || lower.starts_with("touch ")
        || lower.contains("apply_patch")
        || lower.contains("git add")
        || lower.contains("write_text")
        || lower.contains("write_bytes")
}

pub(super) fn parse_diff_git_path(line: &str) -> Option<String> {
    let rest = line.strip_prefix("diff --git ")?;
    let second = rest.split_whitespace().nth(1)?;
    let normalized = second.strip_prefix("b/").unwrap_or(second);
    extract_file_path_token(normalized)
}

pub(super) fn extract_file_path_token(token: &str) -> Option<String> {
    let trimmed = token.trim_matches(|ch: char| {
        matches!(
            ch,
            '"' | '\'' | '`' | '(' | ')' | ',' | ';' | '[' | ']' | '<' | '>' | '{' | '}'
        )
    });
    if trimmed.is_empty()
        || trimmed.starts_with('-')
        || trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
    {
        return None;
    }
    let stripped = trimmed
        .split_once(':')
        .filter(|(left, right)| {
            !left.is_empty()
                && left.len() > 1
                && right.chars().all(|c| c.is_ascii_digit() || c == ':')
        })
        .map_or(trimmed, |(left, _)| left);
    let cleaned = stripped
        .trim_end_matches(['.', ':', ',', ';'])
        .replace('\\', "/");
    let cleaned = cleaned.strip_prefix("./").unwrap_or(&cleaned);
    if cleaned.len() < 3 || !cleaned.chars().any(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    let has_known_ext = [
        ".rs", ".toml", ".md", ".json", ".yaml", ".yml", ".ps1", ".sh", ".mjs", ".js", ".ts",
        ".txt", ".lock",
    ]
    .iter()
    .any(|ext| cleaned.to_ascii_lowercase().ends_with(ext));
    let has_path_sep = cleaned.contains('/') && !cleaned.ends_with('/');

    if has_known_ext || (has_path_sep && !cleaned.contains('=')) {
        Some(truncate_chars(cleaned, MAX_ITEM_CHARS))
    } else {
        None
    }
}

pub(super) fn insert_file_bounded(set: &mut BTreeSet<String>, path: &str) {
    if set.len() < MAX_FILE_ITEMS {
        set.insert(truncate_chars(path, MAX_ITEM_CHARS));
    }
}

pub(super) fn push_unique_bounded(
    target: &mut Vec<String>,
    raw: &str,
    max_items: usize,
    max_chars: usize,
) {
    if target.len() >= max_items {
        return;
    }
    let collapsed = collapse_whitespace(raw);
    if collapsed.is_empty() {
        return;
    }
    let bounded = truncate_chars(&collapsed, max_chars);
    if !target.iter().any(|existing| existing == &bounded) {
        target.push(bounded);
    }
}

pub(super) fn collapse_whitespace(text: &str) -> String {
    text.split_whitespace().collect::<Vec<&str>>().join(" ")
}

pub(super) fn truncate_chars(text: &str, max_chars: usize) -> String {
    let mut iter = text.chars();
    let collected: String = iter.by_ref().take(max_chars).collect();
    if iter.next().is_some() {
        format!("{collected}...")
    } else {
        collected
    }
}

pub(super) fn is_instruction_line(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    lower.contains("must ")
        || lower.contains("never ")
        || lower.contains("do not ")
        || lower.contains("don't ")
        || lower.contains("always ")
        || lower.contains("only edit")
        || lower.contains("no unsafe")
        || lower.contains("agents.md")
        || lower.contains("strict")
        || lower.contains("permission policy")
}

pub(super) fn is_architecture_line(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    lower.contains("architecture")
        || lower.contains("tier ")
        || lower.contains("crates/")
        || lower.contains("features/")
        || lower.contains("apps/")
        || lower.contains("workspace")
}

pub(super) fn is_decision_line(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    lower.contains("decided")
        || lower.contains("decision:")
        || lower.contains("chose ")
        || lower.contains("will use ")
        || lower.contains("replaced ")
        || lower.contains("switched to")
        || lower.contains("kept ")
        || lower.contains("preserved ")
        || lower.contains("approach:")
}

pub(super) fn is_test_result_line(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    lower.contains("test result:")
        || lower.contains("passed;")
        || lower.contains("0 failed")
        || lower.contains("guardrails")
        || lower.contains("exit code:")
        || lower.contains("cargo test")
        || lower.contains("cargo clippy")
        || lower.contains("finished `")
        || lower.contains("pass:")
        || lower.contains("fail:")
}

pub(super) fn is_error_line(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    lower.contains("error[e")
        || lower.contains("error:")
        || lower.contains("failed")
        || lower.contains("panic")
        || lower.contains("timed out")
        || lower.contains("cannot find")
        || lower.contains("mismatched types")
        || lower.contains("permission denied")
        || lower.contains("not found")
        || lower.contains("exception")
}
