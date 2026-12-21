//! Context window token estimation and transcript compaction.

use crate::store::{new_id, now_ms};
use crate::tools::tool_definitions_json;
use openagent_protocol::{ChatMessage, ContextMetrics, MessageId, MessageRole, SessionId};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::fmt::Write as _;

const DEFAULT_CONTEXT_LIMIT_TOKENS: u64 = 128_000;
const MIN_CONTEXT_LIMIT_TOKENS: u64 = 1_024;
const COMPACTED_SUMMARY_HEADER: &str = "[harness] Compacted Context Summary";
const MAX_OBJECTIVE_CHARS: usize = 400;
const MAX_ITEM_CHARS: usize = 160;
const MAX_SECTION_ITEMS: usize = 6;
const MAX_FILE_ITEMS: usize = 12;
const MAX_PLAN_ITEMS: usize = 10;
const MAX_NEXT_ACTIONS: usize = 4;

/// Fast character-based token estimate (~4 chars per token).
#[must_use]
pub fn estimate_tokens(text: &str) -> u64 {
    let chars = text.chars().count() as u64;
    chars.div_ceil(4)
}

/// Estimates request overhead tokens for a system prompt and serialized JSON tool definitions.
#[must_use]
pub fn estimate_request_overhead_tokens(system_prompt: &str, tool_definitions: &Value) -> u64 {
    let tool_tokens = serde_json::to_string(tool_definitions)
        .map(|serialized| estimate_tokens(&serialized))
        .unwrap_or(0);
    estimate_tokens(system_prompt).saturating_add(tool_tokens)
}

/// Computes a structured context utilization breakdown for the current session.
///
/// Uses actual serialized built-in tool definitions instead of a fixed constant overhead,
/// and honors `limit_tokens` (falling back to `128_000` only when `0`).
#[must_use]
pub fn compute_context_metrics(
    system_prompt: &str,
    memory_and_skills: &str,
    messages: &[ChatMessage],
    limit_tokens: u64,
) -> ContextMetrics {
    let tool_defs = tool_definitions_json();
    let system_tokens = estimate_request_overhead_tokens(system_prompt, &tool_defs);
    let memory_tokens = estimate_tokens(memory_and_skills);
    let (message_tokens, tool_tokens) = estimate_chat_messages_tokens(messages);

    ContextMetrics {
        system_tokens,
        memory_tokens,
        message_tokens,
        tool_tokens,
        limit_tokens: normalize_limit_tokens(limit_tokens),
    }
}

/// Computes context utilization metrics for a Freehand session from the serialized
/// tool schemas, optional raw `transcript.json`, fallback UI messages, and optional
/// provider-reported `last_context_tokens`.
///
/// When `provider_last_context_tokens > 0`, the returned buckets are proportionally
/// scaled so [`ContextMetrics::total_tokens`] equals `provider_last_context_tokens`.
#[must_use]
pub fn compute_freehand_context_metrics(
    system_prompt: &str,
    memory_and_skills: &str,
    tool_schemas_json: &str,
    transcript_json: Option<&str>,
    messages: &[ChatMessage],
    provider_last_context_tokens: u64,
    limit_tokens: u64,
) -> ContextMetrics {
    let tools_overhead = estimate_tokens(tool_schemas_json);
    let memory_tokens = estimate_tokens(memory_and_skills);

    let (system_tokens, message_tokens, tool_tokens) = match transcript_json {
        Some(raw) => match serde_json::from_str::<Value>(raw)
            .ok()
            .and_then(|value| value.as_array().cloned())
        {
            Some(items) => {
                let (mut sys_tokens, msg_tokens, tool_tokens, sys_text) =
                    estimate_transcript_tokens(&items);
                let trimmed_mem = memory_and_skills.trim();
                if !trimmed_mem.is_empty() && sys_text.contains(trimmed_mem) {
                    sys_tokens = sys_tokens.saturating_sub(memory_tokens);
                }
                (
                    sys_tokens.saturating_add(tools_overhead),
                    msg_tokens,
                    tool_tokens,
                )
            }
            None => (
                estimate_tokens(system_prompt).saturating_add(tools_overhead),
                estimate_tokens(raw),
                0,
            ),
        },
        None => {
            let (msg_tokens, tool_tokens) = estimate_chat_messages_tokens(messages);
            (
                estimate_tokens(system_prompt).saturating_add(tools_overhead),
                msg_tokens,
                tool_tokens,
            )
        }
    };

    let mut metrics = ContextMetrics {
        system_tokens,
        memory_tokens,
        message_tokens,
        tool_tokens,
        limit_tokens: normalize_limit_tokens(limit_tokens),
    };
    scale_to_provider_total(&mut metrics, provider_last_context_tokens);
    metrics
}

fn normalize_limit_tokens(limit_tokens: u64) -> u64 {
    if limit_tokens == 0 {
        DEFAULT_CONTEXT_LIMIT_TOKENS
    } else {
        limit_tokens.max(MIN_CONTEXT_LIMIT_TOKENS)
    }
}

fn estimate_chat_messages_tokens(messages: &[ChatMessage]) -> (u64, u64) {
    let mut message_tokens = 0u64;
    let mut tool_tokens = 0u64;

    for msg in messages {
        message_tokens = message_tokens.saturating_add(estimate_tokens(&msg.content));
        if let Some(reason) = &msg.reasoning {
            message_tokens = message_tokens.saturating_add(estimate_tokens(reason));
        }
        for tc in &msg.tool_calls {
            if let Some(res) = &tc.result {
                tool_tokens = tool_tokens.saturating_add(estimate_tokens(res));
            }
            if let Some(err) = &tc.error {
                tool_tokens = tool_tokens.saturating_add(estimate_tokens(err));
            }
        }
    }

    (message_tokens, tool_tokens)
}

fn estimate_transcript_tokens(messages: &[Value]) -> (u64, u64, u64, String) {
    let mut sys_tokens = 0u64;
    let mut msg_tokens = 0u64;
    let mut tool_tokens = 0u64;
    let mut sys_text = String::new();

    for message in messages {
        let serialized_tokens = serde_json::to_string(message)
            .map(|s| estimate_tokens(&s))
            .unwrap_or(0);
        match msg_role(message) {
            Some("system") => {
                sys_tokens = sys_tokens.saturating_add(serialized_tokens);
                let text = extract_message_text(message);
                if !text.is_empty() {
                    if !sys_text.is_empty() {
                        sys_text.push('\n');
                    }
                    sys_text.push_str(&text);
                }
            }
            Some("tool") => {
                tool_tokens = tool_tokens.saturating_add(serialized_tokens);
            }
            _ => {
                msg_tokens = msg_tokens.saturating_add(serialized_tokens);
            }
        }
    }

    (sys_tokens, msg_tokens, tool_tokens, sys_text)
}

fn scale_to_provider_total(metrics: &mut ContextMetrics, provider_total: u64) {
    if provider_total == 0 {
        return;
    }
    let est_total = metrics.total_tokens();
    if est_total == 0 {
        metrics.message_tokens = provider_total;
        return;
    }
    let total_u128 = u128::from(est_total);
    let target_u128 = u128::from(provider_total);
    let sys =
        u64::try_from((u128::from(metrics.system_tokens) * target_u128) / total_u128).unwrap_or(0);
    let mem =
        u64::try_from((u128::from(metrics.memory_tokens) * target_u128) / total_u128).unwrap_or(0);
    let msg =
        u64::try_from((u128::from(metrics.message_tokens) * target_u128) / total_u128).unwrap_or(0);
    let tool =
        u64::try_from((u128::from(metrics.tool_tokens) * target_u128) / total_u128).unwrap_or(0);
    let assigned = sys
        .saturating_add(mem)
        .saturating_add(msg)
        .saturating_add(tool);
    let remainder = provider_total.saturating_sub(assigned);

    metrics.system_tokens = sys;
    metrics.memory_tokens = mem;
    metrics.message_tokens = msg.saturating_add(remainder);
    metrics.tool_tokens = tool;
}

/// Compacts older non-system transcript messages into a structured 11-section context summary
/// while preserving leading `system` messages, at least `keep_recent` recent messages, and
/// complete `assistant.tool_calls` / `tool` result pairs.
///
/// Returns `(compacted_messages, removed_count)` on success.
///
/// # Errors
///
/// Returns an error string when no older non-system messages can be compacted without
/// violating `keep_recent` or splitting an `assistant.tool_calls` message from its matching
/// `tool` result messages.
pub fn compact_transcript(
    messages: &[Value],
    keep_recent: usize,
) -> Result<(Vec<Value>, usize), String> {
    let system_prefix_len = messages
        .iter()
        .take_while(|msg| msg_role(msg) == Some("system"))
        .count();

    if system_prefix_len >= messages.len() {
        return Err(
            "Nothing old enough to compact while preserving recent context and tool-call pairs."
                .to_owned(),
        );
    }

    let desired_split = messages
        .len()
        .saturating_sub(keep_recent)
        .max(system_prefix_len);
    let boundaries = clean_boundaries(messages, system_prefix_len);
    let split = boundaries
        .into_iter()
        .filter(|&idx| idx <= desired_split)
        .max()
        .unwrap_or(system_prefix_len);

    if split <= system_prefix_len {
        return Err(
            "Nothing old enough to compact while preserving recent context and tool-call pairs."
                .to_owned(),
        );
    }

    let system_msgs = &messages[..system_prefix_len];
    let older = &messages[system_prefix_len..split];
    let recent = &messages[split..];
    let removed_count = older.len();

    let summary_text = build_structured_summary(system_msgs, older);
    let summary_msg = json!({
        "role": "user",
        "content": summary_text,
    });

    let mut compacted = Vec::with_capacity(system_msgs.len() + 1 + recent.len());
    compacted.extend_from_slice(system_msgs);
    compacted.push(summary_msg);
    compacted.extend_from_slice(recent);

    Ok((compacted, removed_count))
}

fn msg_role(message: &Value) -> Option<&str> {
    message.get("role").and_then(Value::as_str)
}

fn clean_boundaries(messages: &[Value], start: usize) -> Vec<usize> {
    let mut boundaries = Vec::new();
    let mut pending: Vec<String> = Vec::new();

    for (idx, message) in messages.iter().enumerate() {
        if idx >= start && pending.is_empty() && msg_role(message) != Some("tool") {
            boundaries.push(idx);
        }
        update_pending_tool_calls(message, &mut pending);
    }
    if pending.is_empty() {
        boundaries.push(messages.len());
    }

    boundaries
}

fn update_pending_tool_calls(message: &Value, pending: &mut Vec<String>) {
    match msg_role(message) {
        Some("assistant") => {
            if let Some(calls) = message.get("tool_calls").and_then(Value::as_array) {
                for call in calls {
                    if let Some(id) = call.get("id").and_then(Value::as_str) {
                        pending.push(id.to_owned());
                    }
                }
            }
        }
        Some("tool") => {
            if let Some(call_id) = message.get("tool_call_id").and_then(Value::as_str) {
                if let Some(pos) = pending.iter().position(|id| id == call_id) {
                    pending.remove(pos);
                }
            }
        }
        _ => {}
    }
}

#[derive(Default)]
struct SummaryAccumulator {
    original_objective: Option<String>,
    important_instructions: Vec<String>,
    project_architecture: Vec<String>,
    files_inspected: BTreeSet<String>,
    files_modified: BTreeSet<String>,
    decisions_taken: Vec<String>,
    test_results: Vec<String>,
    errors_found: Vec<String>,
    completed_tasks: Vec<String>,
    pending_tasks: Vec<String>,
    next_actions: Vec<String>,
    last_user_intent: Option<String>,
    last_assistant_note: Option<String>,
    saw_plan_update: bool,
}

impl SummaryAccumulator {
    fn ingest_summary_message(&mut self, text: &str) {
        let mut current_section = "";
        for line in text.lines() {
            let trimmed = line.trim();
            if let Some(heading) = trimmed.strip_prefix("## ") {
                current_section = heading.trim();
                continue;
            }
            let Some(item) = trimmed.strip_prefix("- ") else {
                continue;
            };
            let item = item.trim();
            if item.is_empty() || item.eq_ignore_ascii_case("None recorded.") {
                continue;
            }
            match current_section {
                "Original User Objective" if self.original_objective.is_none() => {
                    self.original_objective = Some(truncate_chars(item, MAX_OBJECTIVE_CHARS));
                }
                "Important Instructions" => {
                    push_unique_bounded(
                        &mut self.important_instructions,
                        item,
                        MAX_SECTION_ITEMS,
                        MAX_ITEM_CHARS,
                    );
                }
                "Project Architecture" => {
                    push_unique_bounded(
                        &mut self.project_architecture,
                        item,
                        MAX_SECTION_ITEMS,
                        MAX_ITEM_CHARS,
                    );
                }
                "Files Inspected" => insert_file_bounded(&mut self.files_inspected, item),
                "Files Modified" => insert_file_bounded(&mut self.files_modified, item),
                "Decisions Taken" => {
                    push_unique_bounded(
                        &mut self.decisions_taken,
                        item,
                        MAX_SECTION_ITEMS,
                        MAX_ITEM_CHARS,
                    );
                }
                "Test Results" => {
                    push_unique_bounded(
                        &mut self.test_results,
                        item,
                        MAX_SECTION_ITEMS,
                        MAX_ITEM_CHARS,
                    );
                }
                "Errors Found" => {
                    push_unique_bounded(
                        &mut self.errors_found,
                        item,
                        MAX_SECTION_ITEMS,
                        MAX_ITEM_CHARS,
                    );
                }
                "Completed Tasks" if !self.saw_plan_update => {
                    push_unique_bounded(
                        &mut self.completed_tasks,
                        item,
                        MAX_PLAN_ITEMS,
                        MAX_ITEM_CHARS,
                    );
                }
                "Pending Tasks" if !self.saw_plan_update => {
                    push_unique_bounded(
                        &mut self.pending_tasks,
                        item,
                        MAX_PLAN_ITEMS,
                        MAX_ITEM_CHARS,
                    );
                }
                "Next Actions" => {
                    push_unique_bounded(
                        &mut self.next_actions,
                        item,
                        MAX_NEXT_ACTIONS,
                        MAX_ITEM_CHARS,
                    );
                }
                _ => {}
            }
        }
    }

    fn ingest_system_message(&mut self, text: &str) {
        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if is_instruction_line(trimmed) {
                push_unique_bounded(
                    &mut self.important_instructions,
                    trimmed,
                    MAX_SECTION_ITEMS,
                    MAX_ITEM_CHARS,
                );
            }
            if is_architecture_line(trimmed) {
                push_unique_bounded(
                    &mut self.project_architecture,
                    trimmed,
                    MAX_SECTION_ITEMS,
                    MAX_ITEM_CHARS,
                );
            }
        }
    }

    fn ingest_user_message(&mut self, text: &str) {
        let trimmed = text.trim();
        if trimmed.is_empty() || trimmed.starts_with("[harness]") {
            return;
        }
        let collapsed = collapse_whitespace(trimmed);
        if self.original_objective.is_none() {
            self.original_objective = Some(truncate_chars(&collapsed, MAX_OBJECTIVE_CHARS));
        } else {
            self.last_user_intent = Some(truncate_chars(&collapsed, MAX_ITEM_CHARS));
        }
        for line in trimmed.lines() {
            let line = line.trim();
            if is_instruction_line(line) {
                push_unique_bounded(
                    &mut self.important_instructions,
                    line,
                    MAX_SECTION_ITEMS,
                    MAX_ITEM_CHARS,
                );
            }
        }
        self.scan_paths_in_text(trimmed, false);
    }

    fn ingest_assistant_message(&mut self, message: &Value, text: &str) {
        let trimmed = text.trim();
        if !trimmed.is_empty() {
            let collapsed = collapse_whitespace(trimmed);
            self.last_assistant_note = Some(truncate_chars(&collapsed, MAX_ITEM_CHARS));
            for line in trimmed.lines() {
                let line = line.trim();
                if line.is_empty() {
                    continue;
                }
                if is_architecture_line(line) {
                    push_unique_bounded(
                        &mut self.project_architecture,
                        line,
                        MAX_SECTION_ITEMS,
                        MAX_ITEM_CHARS,
                    );
                }
                if is_decision_line(line) {
                    push_unique_bounded(
                        &mut self.decisions_taken,
                        line,
                        MAX_SECTION_ITEMS,
                        MAX_ITEM_CHARS,
                    );
                }
                if is_test_result_line(line) {
                    push_unique_bounded(
                        &mut self.test_results,
                        line,
                        MAX_SECTION_ITEMS,
                        MAX_ITEM_CHARS,
                    );
                }
                if is_error_line(line) {
                    push_unique_bounded(
                        &mut self.errors_found,
                        line,
                        MAX_SECTION_ITEMS,
                        MAX_ITEM_CHARS,
                    );
                }
            }
            self.scan_paths_in_text(trimmed, false);
        }

        if let Some(calls) = message.get("tool_calls").and_then(Value::as_array) {
            for call in calls {
                self.ingest_tool_call(call);
            }
        }
    }

    fn ingest_tool_call(&mut self, call: &Value) {
        let Some(func) = call.get("function") else {
            return;
        };
        let name = func.get("name").and_then(Value::as_str).unwrap_or("");
        let args = parse_tool_arguments(func.get("arguments"));

        match name {
            "bash" => {
                if let Some(command) = args.get("command").and_then(Value::as_str) {
                    self.ingest_bash_command(command);
                }
            }
            "update_plan" => {
                if let Some(steps) = args.get("steps").and_then(Value::as_array) {
                    self.saw_plan_update = true;
                    self.completed_tasks.clear();
                    self.pending_tasks.clear();
                    for step in steps {
                        let content = step
                            .get("content")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .trim();
                        if content.is_empty() {
                            continue;
                        }
                        let status = step
                            .get("status")
                            .and_then(Value::as_str)
                            .unwrap_or("pending");
                        if status == "completed" {
                            push_unique_bounded(
                                &mut self.completed_tasks,
                                content,
                                MAX_PLAN_ITEMS,
                                MAX_ITEM_CHARS,
                            );
                        } else {
                            let label = format!("[{status}] {content}");
                            push_unique_bounded(
                                &mut self.pending_tasks,
                                &label,
                                MAX_PLAN_ITEMS,
                                MAX_ITEM_CHARS,
                            );
                        }
                    }
                }
            }
            "spawn_subagent" => {
                let role = args
                    .get("role")
                    .and_then(Value::as_str)
                    .unwrap_or("subagent");
                let task = args.get("task").and_then(Value::as_str).unwrap_or("");
                if !task.is_empty() {
                    let note = format!("Delegated to {role}: {task}");
                    push_unique_bounded(
                        &mut self.decisions_taken,
                        &note,
                        MAX_SECTION_ITEMS,
                        MAX_ITEM_CHARS,
                    );
                }
            }
            _ => {
                if let Ok(raw) = serde_json::to_string(&args) {
                    self.scan_paths_in_text(&raw, false);
                }
            }
        }
    }

    fn ingest_bash_command(&mut self, command: &str) {
        for segment in split_shell_segments(command) {
            let trimmed = segment.trim();
            if trimmed.is_empty() {
                continue;
            }
            let lower = trimmed.to_ascii_lowercase();
            let mutating = is_mutating_shell_segment(&lower);
            self.scan_paths_in_text(trimmed, mutating);
            if lower.contains("cargo test")
                || lower.contains("cargo clippy")
                || lower.contains("cargo check")
                || lower.contains("guardrails")
            {
                let note = format!("Ran: {trimmed}");
                push_unique_bounded(
                    &mut self.test_results,
                    &note,
                    MAX_SECTION_ITEMS,
                    MAX_ITEM_CHARS,
                );
            }
        }
    }

    fn ingest_tool_result(&mut self, text: &str) {
        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some(diff_path) = parse_diff_git_path(trimmed) {
                insert_file_bounded(&mut self.files_modified, &diff_path);
            }
            let lower = trimmed.to_ascii_lowercase();
            if lower.starts_with("modified:")
                || lower.starts_with("updated ")
                || lower.starts_with("wrote ")
                || lower.starts_with("created ")
                || lower.starts_with("deleted ")
            {
                self.scan_paths_in_text(trimmed, true);
            }
            if is_test_result_line(trimmed) {
                push_unique_bounded(
                    &mut self.test_results,
                    trimmed,
                    MAX_SECTION_ITEMS,
                    MAX_ITEM_CHARS,
                );
            }
            if is_error_line(trimmed) {
                push_unique_bounded(
                    &mut self.errors_found,
                    trimmed,
                    MAX_SECTION_ITEMS,
                    MAX_ITEM_CHARS,
                );
            }
        }
    }

    fn scan_paths_in_text(&mut self, text: &str, mutating: bool) {
        for token in text.split_whitespace() {
            if let Some(path) = extract_file_path_token(token) {
                if mutating {
                    insert_file_bounded(&mut self.files_modified, &path);
                } else {
                    insert_file_bounded(&mut self.files_inspected, &path);
                }
            }
        }
    }

    fn finalize_next_actions(&mut self) {
        if let Some(intent) = self.last_user_intent.take() {
            push_unique_bounded(
                &mut self.next_actions,
                &intent,
                MAX_NEXT_ACTIONS,
                MAX_ITEM_CHARS,
            );
        }
        if let Some(first_pending) = self.pending_tasks.first() {
            let item = format!("Continue {first_pending}");
            push_unique_bounded(
                &mut self.next_actions,
                &item,
                MAX_NEXT_ACTIONS,
                MAX_ITEM_CHARS,
            );
        }
        if self.next_actions.is_empty() {
            if let Some(note) = self.last_assistant_note.take() {
                push_unique_bounded(
                    &mut self.next_actions,
                    &note,
                    MAX_NEXT_ACTIONS,
                    MAX_ITEM_CHARS,
                );
            }
        }
    }

    fn render(mut self, removed_count: usize) -> String {
        self.finalize_next_actions();

        let mut out = String::new();
        let _ = writeln!(out, "{COMPACTED_SUMMARY_HEADER}");
        let _ = writeln!(
            out,
            "({removed_count} earlier message(s) compacted to preserve context window.)"
        );

        let objective = self
            .original_objective
            .into_iter()
            .collect::<Vec<String>>();
        write_section(&mut out, "Original User Objective", &objective);
        write_section(
            &mut out,
            "Important Instructions",
            &self.important_instructions,
        );
        write_section(&mut out, "Project Architecture", &self.project_architecture);

        let inspected: Vec<String> = self.files_inspected.into_iter().collect();
        let modified: Vec<String> = self.files_modified.into_iter().collect();
        write_section(&mut out, "Files Inspected", &inspected);
        write_section(&mut out, "Files Modified", &modified);
        write_section(&mut out, "Decisions Taken", &self.decisions_taken);
        write_section(&mut out, "Test Results", &self.test_results);
        write_section(&mut out, "Errors Found", &self.errors_found);
        write_section(&mut out, "Completed Tasks", &self.completed_tasks);
        write_section(&mut out, "Pending Tasks", &self.pending_tasks);
        write_section(&mut out, "Next Actions", &self.next_actions);

        out
    }
}

fn build_structured_summary(system_msgs: &[Value], older: &[Value]) -> String {
    let mut acc = SummaryAccumulator::default();

    for sys_msg in system_msgs {
        acc.ingest_system_message(&extract_message_text(sys_msg));
    }

    for message in older {
        let text = extract_message_text(message);
        match msg_role(message) {
            Some("system") => acc.ingest_system_message(&text),
            Some("user") => {
                if text.trim_start().starts_with(COMPACTED_SUMMARY_HEADER) {
                    acc.ingest_summary_message(&text);
                } else {
                    acc.ingest_user_message(&text);
                }
            }
            Some("assistant") => acc.ingest_assistant_message(message, &text),
            Some("tool") => acc.ingest_tool_result(&text),
            _ => {}
        }
    }

    acc.render(older.len())
}

fn write_section(out: &mut String, heading: &str, items: &[String]) {
    let _ = writeln!(out, "\n## {heading}");
    if items.is_empty() {
        let _ = writeln!(out, "- None recorded.");
        return;
    }
    for item in items {
        let _ = writeln!(out, "- {item}");
    }
}

fn extract_message_text(message: &Value) -> String {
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

fn parse_tool_arguments(value: Option<&Value>) -> Value {
    match value {
        Some(Value::String(raw)) => serde_json::from_str::<Value>(raw).unwrap_or(Value::Null),
        Some(other) => other.clone(),
        None => Value::Null,
    }
}

fn split_shell_segments(command: &str) -> Vec<&str> {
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

fn is_mutating_shell_segment(lower: &str) -> bool {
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

fn parse_diff_git_path(line: &str) -> Option<String> {
    let rest = line.strip_prefix("diff --git ")?;
    let second = rest.split_whitespace().nth(1)?;
    let normalized = second.strip_prefix("b/").unwrap_or(second);
    extract_file_path_token(normalized)
}

fn extract_file_path_token(token: &str) -> Option<String> {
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
        .trim_end_matches(|ch: char| matches!(ch, '.' | ':' | ',' | ';'))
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

fn insert_file_bounded(set: &mut BTreeSet<String>, path: &str) {
    if set.len() < MAX_FILE_ITEMS {
        set.insert(truncate_chars(path, MAX_ITEM_CHARS));
    }
}

fn push_unique_bounded(target: &mut Vec<String>, raw: &str, max_items: usize, max_chars: usize) {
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

fn collapse_whitespace(text: &str) -> String {
    text.split_whitespace().collect::<Vec<&str>>().join(" ")
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let mut iter = text.chars();
    let collected: String = iter.by_ref().take(max_chars).collect();
    if iter.next().is_some() {
        format!("{collected}...")
    } else {
        collected
    }
}

fn is_instruction_line(line: &str) -> bool {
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

fn is_architecture_line(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    lower.contains("architecture")
        || lower.contains("tier ")
        || lower.contains("crates/")
        || lower.contains("features/")
        || lower.contains("apps/")
        || lower.contains("workspace")
}

fn is_decision_line(line: &str) -> bool {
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

fn is_test_result_line(line: &str) -> bool {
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

fn is_error_line(line: &str) -> bool {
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

/// Compacts older conversation turns into a concise system summary message while
/// preserving the most recent `keep_recent` messages verbatim.
#[must_use]
pub fn compact_messages(
    session_id: &SessionId,
    messages: &[ChatMessage],
    keep_recent: usize,
) -> (Vec<ChatMessage>, usize) {
    if messages.len() <= keep_recent.saturating_add(1) {
        return (messages.to_vec(), 0);
    }
    let split = messages.len().saturating_sub(keep_recent);
    let older = &messages[..split];
    let recent = &messages[split..];

    let mut summary = String::from("## Compacted Conversation Summary\n");
    let mut objective: Option<String> = None;
    let mut entries = Vec::new();
    let mut errors = Vec::new();
    let mut tool_names = BTreeSet::new();
    let mut latest_plan = Vec::new();
    let mut tool_count = 0usize;

    for msg in older {
        let role = match msg.role {
            MessageRole::User => "User",
            MessageRole::Assistant => "Assistant",
            MessageRole::System | _ => "System",
        };
        let collapsed = collapse_whitespace(&msg.content);
        if !collapsed.is_empty() {
            if objective.is_none() && msg.role == MessageRole::User {
                objective = Some(truncate_chars(&collapsed, MAX_OBJECTIVE_CHARS));
            }
            if entries.len() < MAX_PLAN_ITEMS {
                entries.push(format!(
                    "- **{role}**: {}",
                    truncate_chars(&collapsed, 240)
                ));
            }
        }
        if let Some(err) = &msg.error {
            push_unique_bounded(&mut errors, err, MAX_SECTION_ITEMS, MAX_ITEM_CHARS);
        }
        for tc in &msg.tool_calls {
            tool_names.insert(tc.name.clone());
            if let Some(err) = &tc.error {
                let note = format!("{}: {err}", tc.name);
                push_unique_bounded(&mut errors, &note, MAX_SECTION_ITEMS, MAX_ITEM_CHARS);
            }
        }
        tool_count = tool_count.saturating_add(msg.tool_calls.len());
        if !msg.plan.is_empty() {
            latest_plan.clone_from(&msg.plan);
        }
    }

    if let Some(obj) = objective {
        let _ = writeln!(summary, "\n### Original Objective\n{obj}");
    }
    if !entries.is_empty() {
        let _ = writeln!(summary, "\n### Key Exchanges");
        for entry in entries {
            let _ = writeln!(summary, "{entry}");
        }
    }
    if !latest_plan.is_empty() {
        let _ = writeln!(summary, "\n### Plan Snapshot");
        for step in latest_plan.iter().take(MAX_PLAN_ITEMS) {
            let _ = writeln!(
                summary,
                "- [{:?}] {}",
                step.status,
                truncate_chars(&step.content, MAX_ITEM_CHARS)
            );
        }
    }
    if !errors.is_empty() {
        let _ = writeln!(summary, "\n### Errors Observed");
        for err in errors {
            let _ = writeln!(summary, "- {err}");
        }
    }
    if tool_count > 0 {
        let names = tool_names.into_iter().collect::<Vec<String>>().join(", ");
        let _ = writeln!(
            summary,
            "\n*{tool_count} earlier tool invocation(s) compacted ({names}). Restore a checkpoint to inspect full history.*"
        );
    }

    let summary_msg = ChatMessage {
        id: MessageId::new(new_id("msg")),
        session_id: session_id.clone(),
        role: MessageRole::System,
        content: summary,
        reasoning: None,
        tool_calls: Vec::new(),
        plan: Vec::new(),
        created_at: now_ms(),
        model: None,
        error: None,
        is_streaming: false,
    };

    let mut compacted = Vec::with_capacity(1 + recent.len());
    compacted.push(summary_msg);
    compacted.extend_from_slice(recent);
    (compacted, split)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_chat_message(id: &str, role: MessageRole, content: &str) -> ChatMessage {
        ChatMessage {
            id: MessageId::new(id),
            session_id: SessionId::new("sess_1"),
            role,
            content: content.to_owned(),
            reasoning: None,
            tool_calls: Vec::new(),
            plan: Vec::new(),
            created_at: 0,
            model: None,
            error: None,
            is_streaming: false,
        }
    }

    #[test]
    fn compacts_older_messages_and_keeps_recent() {
        let sid = SessionId::new("sess_1");
        let msgs: Vec<ChatMessage> = (0..6)
            .map(|i| {
                make_chat_message(
                    &format!("m{i}"),
                    if i % 2 == 0 {
                        MessageRole::User
                    } else {
                        MessageRole::Assistant
                    },
                    &format!("Message number {i}"),
                )
            })
            .collect();

        let (out, count) = compact_messages(&sid, &msgs, 2);
        assert_eq!(count, 4);
        assert_eq!(out.len(), 3);
        assert_eq!(out[0].role, MessageRole::System);
        assert!(out[0].content.contains("Message number 0"));
        assert_eq!(out[1].id.as_str(), "m4");
        assert_eq!(out[2].id.as_str(), "m5");
    }

    #[test]
    fn compute_context_metrics_uses_real_tool_overhead_and_limit() {
        let sys = "system prompt";
        let tool_defs = tool_definitions_json();
        let expected_overhead = estimate_request_overhead_tokens(sys, &tool_defs);
        assert_ne!(expected_overhead, estimate_tokens(sys).saturating_add(1_400));

        let metrics = compute_context_metrics(sys, "memory", &[], 64_000);
        assert_eq!(metrics.system_tokens, expected_overhead);
        assert_eq!(metrics.memory_tokens, estimate_tokens("memory"));
        assert_eq!(metrics.limit_tokens, 64_000);

        let fallback = compute_context_metrics(sys, "", &[], 0);
        assert_eq!(fallback.limit_tokens, DEFAULT_CONTEXT_LIMIT_TOKENS);
    }

    #[test]
    fn freehand_metrics_prefers_provider_total_and_scales_exact_sum() {
        let transcript = serde_json::to_string(&json!([
            { "role": "system", "content": "System rules\nAGENTS.md memory block" },
            { "role": "user", "content": "Fix the bug in crates/openagent-runtime/src/context.rs" },
            { "role": "tool", "tool_call_id": "c1", "content": "test result: ok. 12 passed; 0 failed" }
        ]))
        .unwrap_or_default();

        let estimated = compute_freehand_context_metrics(
            "System rules",
            "AGENTS.md memory block",
            "[{\"name\":\"bash\"}]",
            Some(&transcript),
            &[],
            0,
            200_000,
        );
        assert!(estimated.total_tokens() > 0);
        assert_eq!(estimated.limit_tokens, 200_000);

        let grounded = compute_freehand_context_metrics(
            "System rules",
            "AGENTS.md memory block",
            "[{\"name\":\"bash\"}]",
            Some(&transcript),
            &[],
            5_432,
            200_000,
        );
        assert_eq!(grounded.total_tokens(), 5_432);
        assert_eq!(grounded.limit_tokens, 200_000);
    }

    #[test]
    fn compact_transcript_preserves_system_and_never_splits_tool_pairs() {
        let messages = vec![
            json!({ "role": "system", "content": "Always follow AGENTS.md rules.\nMemory block" }),
            json!({ "role": "user", "content": "Inspect the context module and fix metrics." }),
            json!({
                "role": "assistant",
                "content": "",
                "tool_calls": [
                    {
                        "id": "call_1",
                        "type": "function",
                        "function": {
                            "name": "bash",
                            "arguments": "{\"command\":\"cat crates/openagent-runtime/src/context.rs\"}"
                        }
                    },
                    {
                        "id": "call_2",
                        "type": "function",
                        "function": {
                            "name": "update_plan",
                            "arguments": "{\"steps\":[{\"content\":\"Read context.rs\",\"status\":\"completed\"},{\"content\":\"Update metrics\",\"status\":\"pending\"}]}"
                        }
                    }
                ]
            }),
            json!({ "role": "tool", "tool_call_id": "call_1", "content": "error: hardcoded 1400 found\ntest result: FAILED. 1 failed" }),
            json!({ "role": "tool", "tool_call_id": "call_2", "content": "Plan updated." }),
            json!({ "role": "assistant", "content": "Decided to replace hardcoded overhead with real tool JSON tokens." }),
            json!({ "role": "user", "content": "Now run tests." }),
        ];

        // keep_recent=4 would land inside the tool results (index 3); must walk back to index 2.
        let (out, removed) = match compact_transcript(&messages, 4) {
            Ok(pair) => pair,
            Err(err) => {
                assert!(err.is_empty(), "unexpected compaction error: {err}");
                return;
            }
        };
        assert_eq!(removed, 1);
        assert_eq!(out[0]["role"], "system");
        assert_eq!(out[0]["content"], messages[0]["content"]);
        assert_eq!(out[1]["role"], "user");
        assert_eq!(out[2]["role"], "assistant");
        assert_eq!(out[3]["role"], "tool");
        assert_eq!(out[3]["tool_call_id"], "call_1");
        assert_eq!(out[4]["role"], "tool");
        assert_eq!(out[4]["tool_call_id"], "call_2");
    }

    #[test]
    fn compact_transcript_emits_all_eleven_sections_with_extracted_details() {
        let messages = vec![
            json!({ "role": "system", "content": "You must never use unsafe code.\nFour-tier crates/ layout." }),
            json!({ "role": "user", "content": "Fix context metrics and add compaction." }),
            json!({
                "role": "assistant",
                "content": "Decided to keep compute_context_metrics compatible.",
                "tool_calls": [
                    {
                        "id": "c1",
                        "type": "function",
                        "function": {
                            "name": "bash",
                            "arguments": "{\"command\":\"cat crates/openagent-runtime/src/context.rs\"}"
                        }
                    },
                    {
                        "id": "c2",
                        "type": "function",
                        "function": {
                            "name": "bash",
                            "arguments": "{\"command\":\"sed -i 's/1400/real/' crates/openagent-runtime/src/context.rs\"}"
                        }
                    },
                    {
                        "id": "c3",
                        "type": "function",
                        "function": {
                            "name": "update_plan",
                            "arguments": "{\"steps\":[{\"content\":\"Audit context.rs\",\"status\":\"completed\"},{\"content\":\"Verify clippy\",\"status\":\"pending\"}]}"
                        }
                    }
                ]
            }),
            json!({ "role": "tool", "tool_call_id": "c1", "content": "ok" }),
            json!({ "role": "tool", "tool_call_id": "c2", "content": "modified: crates/openagent-runtime/src/context.rs\nerror: missing doc comment\ntest result: ok. 5 passed; 0 failed" }),
            json!({ "role": "tool", "tool_call_id": "c3", "content": "Plan updated." }),
            json!({ "role": "user", "content": "Summarize and continue." }),
            json!({ "role": "assistant", "content": "Ready to verify." }),
        ];

        let (out, removed) = match compact_transcript(&messages, 2) {
            Ok(pair) => pair,
            Err(err) => {
                assert!(err.is_empty(), "unexpected compaction error: {err}");
                return;
            }
        };
        assert_eq!(removed, 5);
        let summary = out[1]["content"].as_str().unwrap_or("");
        for heading in [
            "## Original User Objective",
            "## Important Instructions",
            "## Project Architecture",
            "## Files Inspected",
            "## Files Modified",
            "## Decisions Taken",
            "## Test Results",
            "## Errors Found",
            "## Completed Tasks",
            "## Pending Tasks",
            "## Next Actions",
        ] {
            assert!(summary.contains(heading), "missing heading: {heading}");
        }
        assert!(summary.contains("Fix context metrics and add compaction."));
        assert!(summary.contains("crates/openagent-runtime/src/context.rs"));
        assert!(summary.contains("test result: ok. 5 passed; 0 failed"));
        assert!(summary.contains("error: missing doc comment"));
        assert!(summary.contains("Audit context.rs"));
        assert!(summary.contains("[pending] Verify clippy"));
        assert!(summary.contains("Decided to keep compute_context_metrics compatible."));
    }

    #[test]
    fn compact_transcript_rejects_when_nothing_removable() {
        let messages = vec![
            json!({ "role": "system", "content": "sys" }),
            json!({ "role": "user", "content": "hello" }),
        ];
        assert!(compact_transcript(&messages, 2).is_err());
    }
}
