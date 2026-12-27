//! Pure helper functions for URL normalization, terminal prompts, and task labels.

use openagent_protocol::ToolCallRecord;
use std::path::{Path, PathBuf};

/// Sentinel line emitted by the runtime terminal wrapper; must match the
/// `openagent-runtime` `shell_exec` sentinel so `cd` can be tracked.
pub(super) const CWD_SENTINEL: &str = "__OPENAGENT_CWD__";

pub(super) fn looks_like_url(raw: &str) -> bool {
    if raw.is_empty() || raw.chars().any(char::is_whitespace) {
        return false;
    }
    raw.starts_with("http://")
        || raw.starts_with("https://")
        || raw.starts_with("localhost")
        || raw.starts_with("127.0.0.1")
        || (raw.contains('.') && !raw.ends_with('.'))
}

pub(super) fn normalize_url(raw: &str) -> String {
    let s = raw.trim();
    if s.starts_with("http://") || s.starts_with("https://") {
        s.to_owned()
    } else {
        format!("http://{s}")
    }
}

pub(super) fn format_prompt(cwd: &Path) -> String {
    let label = cwd
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
        .map_or_else(|| cwd.display().to_string(), str::to_owned);
    if cfg!(target_os = "windows") {
        format!("PS {label}>")
    } else {
        format!("{label} $")
    }
}

pub(super) fn split_cwd_sentinel(stdout: &str) -> (String, Option<PathBuf>) {
    let mut lines: Vec<&str> = Vec::new();
    let mut next_cwd = None;
    for line in stdout.lines() {
        if let Some(path_str) = line.strip_prefix(CWD_SENTINEL) {
            let trimmed = path_str.trim();
            if !trimmed.is_empty() {
                next_cwd = Some(PathBuf::from(trimmed));
            }
        } else {
            lines.push(line);
        }
    }
    (lines.join("\n").trim_end().to_owned(), next_cwd)
}

pub(super) fn truncate_task_label(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.chars().count() > 40 {
        let prefix: String = trimmed.chars().take(40).collect();
        format!("{prefix}…")
    } else {
        trimmed.to_owned()
    }
}

pub(super) fn task_label(task: &ToolCallRecord) -> String {
    for key in ["command", "path", "query", "pattern"] {
        if let Some(val) = task.args.get(key).and_then(|value| value.as_str())
            && !val.trim().is_empty()
        {
            return truncate_task_label(val);
        }
    }
    task.name.replace('_', " ")
}
