//! Tool action verbs, headlines, subtitles, parameter summaries, and truncation helpers.

use openagent_protocol::{ToolCallCategory, ToolCallRecord, ToolStatus};
use serde_json::Value;

pub(super) fn arg_str<'a>(record: &'a ToolCallRecord, key: &str) -> Option<&'a str> {
    record.args.get(key).and_then(Value::as_str)
}

/// Concise semantic verb reflecting the tool category and running/completed state.
pub(super) fn format_tool_verb(record: &ToolCallRecord) -> &'static str {
    let running = matches!(record.status, ToolStatus::Running);
    match record.category {
        ToolCallCategory::FileRead => {
            if running {
                "Reading"
            } else {
                "Read"
            }
        }
        ToolCallCategory::FileEdit => {
            if running {
                "Editing"
            } else {
                "Edited"
            }
        }
        ToolCallCategory::FileSearch => {
            if running {
                "Searching"
            } else {
                "Searched"
            }
        }
        ToolCallCategory::Terminal => {
            if running {
                "Running"
            } else {
                "Ran"
            }
        }
        ToolCallCategory::Verification => {
            if running {
                "Verifying"
            } else {
                "Verified"
            }
        }
        ToolCallCategory::Git => "Git",
        ToolCallCategory::Mcp => "MCP",
        ToolCallCategory::Skill => "Skill",
        ToolCallCategory::Subagent => {
            if running {
                "Spawning"
            } else {
                "Subagent"
            }
        }
        ToolCallCategory::Planning => "Plan",
        ToolCallCategory::Other | _ => "Tool",
    }
}

pub(super) fn format_tool_headline(record: &ToolCallRecord) -> String {
    match record.category {
        ToolCallCategory::FileEdit | ToolCallCategory::FileRead => {
            if let Some(p) = arg_str(record, "path") {
                return p.to_owned();
            }
            if let Some(pat) = arg_str(record, "pattern") {
                return pat.to_owned();
            }
        }
        ToolCallCategory::FileSearch => {
            if let Some(q) = arg_str(record, "query") {
                return format!("\"{q}\"");
            }
        }
        ToolCallCategory::Terminal | ToolCallCategory::Verification => {
            if let Some(cmd) = arg_str(record, "command") {
                return cmd.to_owned();
            }
        }
        ToolCallCategory::Subagent => {
            if let Some(role) = arg_str(record, "role") {
                return role.to_owned();
            }
        }
        ToolCallCategory::Mcp => {
            if let Some((_, tool)) = record.name.rsplit_once("__") {
                return tool.replace('_', " ");
            }
        }
        _ => {}
    }
    record.name.replace('_', " ")
}

pub(super) fn format_tool_subtitle(record: &ToolCallRecord) -> Option<String> {
    if let (Some(s), Some(e)) = (
        record.args.get("start_line").and_then(Value::as_u64),
        record.args.get("end_line").and_then(Value::as_u64),
    ) {
        return Some(format!("L{s}–{e}"));
    }
    if record.category == ToolCallCategory::FileSearch
        && let Some(p) = arg_str(record, "path")
        && !p.is_empty()
    {
        return Some(p.to_owned());
    }
    if record.category == ToolCallCategory::Git
        && let Some(staged) = record.args.get("staged").and_then(Value::as_bool)
        && staged
    {
        return Some("staged".to_owned());
    }
    None
}

/// Formats simple scalar arguments as key-value pairs; returns `None` when nested JSON
/// is better displayed verbatim.
pub(super) fn format_args_kv(record: &ToolCallRecord) -> Option<Vec<(String, String)>> {
    if record.args.is_empty() || record.args.len() > 8 {
        return None;
    }
    let mut pairs = Vec::with_capacity(record.args.len());
    for (k, v) in &record.args {
        let display = match v {
            Value::String(s) if !s.contains('\n') && s.chars().count() <= 140 => s.clone(),
            Value::Number(n) => n.to_string(),
            Value::Bool(b) => b.to_string(),
            Value::Null => "null".to_owned(),
            _ => return None,
        };
        pairs.push((k.clone(), display));
    }
    Some(pairs)
}

pub(super) fn format_args_compact(record: &ToolCallRecord) -> String {
    serde_json::to_string_pretty(&record.args)
        .map_or_else(|_| "{}".to_owned(), |s| truncate_preview(&s, 900))
}

pub(super) fn truncate_preview(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        text.to_owned()
    } else {
        let head: String = text.chars().take(max_chars).collect();
        format!("{head}\n… (truncated)")
    }
}
