use super::extract::{
    collapse_whitespace, extract_file_path_token, insert_file_bounded, is_architecture_line,
    is_decision_line, is_error_line, is_instruction_line, is_mutating_shell_segment,
    is_test_result_line, parse_diff_git_path, parse_tool_arguments, push_unique_bounded,
    split_shell_segments, truncate_chars, write_section,
};
use super::{
    COMPACTED_SUMMARY_HEADER, MAX_ITEM_CHARS, MAX_NEXT_ACTIONS, MAX_OBJECTIVE_CHARS,
    MAX_PLAN_ITEMS, MAX_SECTION_ITEMS,
};
use serde_json::Value;
use std::collections::BTreeSet;
use std::fmt::Write as _;

#[derive(Default)]
pub(super) struct SummaryAccumulator {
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
    pub(super) fn ingest_summary_message(&mut self, text: &str) {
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

    pub(super) fn ingest_system_message(&mut self, text: &str) {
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

    pub(super) fn ingest_user_message(&mut self, text: &str) {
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

    pub(super) fn ingest_assistant_message(&mut self, message: &Value, text: &str) {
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

    pub(super) fn ingest_tool_result(&mut self, text: &str) {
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

    pub(super) fn render(mut self, removed_count: usize) -> String {
        self.finalize_next_actions();

        let mut out = String::new();
        let _ = writeln!(out, "{COMPACTED_SUMMARY_HEADER}");
        let _ = writeln!(out, "{}", super::NON_AUTHORITATIVE_SUMMARY_TAG);
        let _ = writeln!(
            out,
            "({removed_count} earlier message(s) compacted to preserve context window.)"
        );

        let objective = self.original_objective.into_iter().collect::<Vec<String>>();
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
