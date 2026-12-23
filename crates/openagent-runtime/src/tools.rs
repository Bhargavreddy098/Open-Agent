//! Unified built-in tool registry, permission classifier, and workspace path containment.

use openagent_protocol::{
    BuiltinToolInfo, McpServerConfig, McpServerStatus, PermissionMode, PlanStatus, PlanStep,
    PluginPermissionPolicy, ToolApprovalDefault, ToolCallCategory,
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};
use std::time::Instant;

/// Permission outcome for a proposed tool call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolPolicy {
    /// Execute immediately without prompting.
    Allow,
    /// Prompt the user for approval first.
    Ask,
    /// Reject automatically under current policy.
    Deny,
}

/// Risk metadata displayed inside permission approval prompts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolRiskInfo {
    /// Short human-readable explanation of the action.
    pub reason: String,
    /// Suggested allow-rule pattern (e.g. `bash:cargo*`).
    pub suggested_rule: String,
}

/// Result returned from executing a single builtin tool.
#[derive(Clone, Debug)]
pub struct ToolExecutionOutput {
    /// Output text returned to the model and UI summary.
    pub output: String,
    /// Updated task plan when `update_plan` ran.
    pub plan: Option<Vec<PlanStep>>,
    /// Whether the tool succeeded.
    pub ok: bool,
    /// Whether the tool mutated files or ran a command (triggers UI git/file refresh).
    pub mutated: bool,
    /// Optional unified diff when applicable.
    pub diff: Option<String>,
    /// Lines added by this tool call.
    pub additions: u32,
    /// Lines removed by this tool call.
    pub deletions: u32,
    /// Process exit code when applicable.
    pub exit_code: Option<i32>,
    /// Wall-clock duration in milliseconds.
    pub duration_ms: u64,
    /// Semantic category of this tool execution.
    pub category: ToolCallCategory,
}

/// Returns structured metadata for all active built-in tools advertised to the model.
pub fn builtin_tools() -> Vec<BuiltinToolInfo> {
    let entries = [
        (
            "bash",
            "Execution",
            "Run a bash command via `bash -lc` directly in the workspace root for file ops, search, editing, Git, and verification.",
        ),
        (
            "update_plan",
            "Planning",
            "Optional extension to update the visible task checklist for multi-step work.",
        ),
        (
            "spawn_subagent",
            "Delegation",
            "Optional extension to spawn a bounded parallel subagent with `bash` under active permission policy (`mode`: `read_only` default or `write`).",
        ),
    ];
    entries
        .into_iter()
        .map(|(name, category, description)| BuiltinToolInfo {
            name: name.to_owned(),
            category: category.to_owned(),
            description: description.to_owned(),
            read_only: is_read_only_tool(name),
        })
        .collect()
}

/// Returns OpenAI-compatible JSON tool definitions for the three built-in tools.
pub fn tool_definitions_json() -> Value {
    json!([
        {
            "type": "function",
            "function": {
                "name": "bash",
                "description": "Run a bash command via `bash -lc` directly in the project working directory with current OS user permissions, returning combined stdout and stderr plus exit code.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "command": {
                            "type": "string",
                            "description": "Bash command to execute."
                        },
                        "timeout_s": {
                            "type": "integer",
                            "description": "Optional timeout in seconds (1..=86400). Defaults to 120.",
                            "minimum": 1,
                            "maximum": 86400
                        }
                    },
                    "required": ["command"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "update_plan",
                "description": "Update the visible task checklist for multi-step work (optional).",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "steps": {
                            "type": "array",
                            "items": {
                                "type": "object",
                                "properties": {
                                    "content": { "type": "string" },
                                    "status": {
                                        "type": "string",
                                        "enum": ["pending", "in_progress", "completed", "failed"]
                                    }
                                },
                                "required": ["content"]
                            }
                        }
                    },
                    "required": ["steps"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "spawn_subagent",
                "description": "Spawn a bounded parallel subagent with `bash` under the active permission policy (optional). Use `mode: \"read_only\"` (default) for parallel workspace inspection, or `mode: \"write\"` for isolated git worktree edits.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "role": { "type": "string", "description": "Short role title e.g. Codebase Researcher" },
                        "task": { "type": "string", "description": "Clear focused task for the subagent" },
                        "mode": {
                            "type": "string",
                            "enum": ["read_only", "write"],
                            "description": "Execution mode: 'read_only' (default) runs safely in parallel against the workspace; 'write' isolates code-modifying sub-agents in separate git worktrees (or serializes on non-git workspaces)."
                        }
                    },
                    "required": ["role", "task"]
                }
            }
        }
    ])
}

/// Maps an advertised model function name (`mcp__<id>__<tool>`) back to its target MCP server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedMcpTool {
    /// Sanitized `OpenAI` function name sent to the LLM.
    pub fn_name: String,
    /// Stable owning MCP server identifier.
    pub server_id: String,
    /// Human-readable server display name.
    pub server_name: String,
    /// Original tool name registered on the MCP server.
    pub tool_name: String,
}

/// Builds combined tool definitions including discovered tools from connected MCP servers.
pub fn tool_definitions_with_mcp(mcp_statuses: &[McpServerStatus]) -> Value {
    build_extension_tool_definitions(mcp_statuses, false).0
}

/// Builds tool definitions for the 3 core tools plus connected MCP tools and optional `load_skill`.
pub fn build_extension_tool_definitions(
    mcp_statuses: &[McpServerStatus],
    has_enabled_skills: bool,
) -> (Value, Vec<ResolvedMcpTool>) {
    let mut base = tool_definitions_json();
    let mut resolved = Vec::new();
    let mut used_names = BTreeSet::from([
        "bash".to_owned(),
        "update_plan".to_owned(),
        "spawn_subagent".to_owned(),
    ]);

    if let Some(arr) = base.as_array_mut() {
        for srv in mcp_statuses {
            let server_key = if srv.id.trim().is_empty() {
                srv.name.as_str()
            } else {
                srv.id.as_str()
            };
            let server_slug = sanitize_tool_segment(server_key);
            for tool in &srv.tools {
                let candidate =
                    format!("mcp__{server_slug}__{}", sanitize_tool_segment(&tool.name));
                let mut fn_name = candidate.clone();
                let mut suffix = 2usize;
                while used_names.contains(&fn_name) {
                    fn_name = format!("{candidate}_{suffix}");
                    suffix += 1;
                }
                used_names.insert(fn_name.clone());

                let params = if tool.input_schema.is_object() {
                    tool.input_schema.clone()
                } else {
                    json!({ "type": "object", "properties": {} })
                };
                arr.push(json!({
                    "type": "function",
                    "function": {
                        "name": fn_name,
                        "description": format!("[MCP: {}] {}", srv.name, tool.description),
                        "parameters": params
                    }
                }));
                resolved.push(ResolvedMcpTool {
                    fn_name,
                    server_id: srv.id.clone(),
                    server_name: srv.name.clone(),
                    tool_name: tool.name.clone(),
                });
            }
        }

        if has_enabled_skills && !used_names.contains("load_skill") {
            used_names.insert("load_skill".to_owned());
            arr.push(json!({
                "type": "function",
                "function": {
                    "name": "load_skill",
                    "description": "Load full instructions or a contained reference file for an enabled Agent Skill listed in <available_skills> when relevant to the task.",
                    "parameters": {
                        "type": "object",
                        "properties": {
                            "skill_id": {
                                "type": "string",
                                "description": "Exact skill ID from <available_skills>."
                            },
                            "resource": {
                                "type": "string",
                                "description": "Optional relative file inside the skill directory (e.g. `references/guide.md`). Omit to read SKILL.md."
                            }
                        },
                        "required": ["skill_id"]
                    }
                }
            }));
        }
    }
    (base, resolved)
}

fn sanitize_tool_segment(raw: &str) -> String {
    raw.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect()
}

/// Classifies a tool invocation into a semantic UI category.
pub fn classify_tool_category(name: &str, args: &BTreeMap<String, Value>) -> ToolCallCategory {
    if name.starts_with("mcp__") {
        return ToolCallCategory::Mcp;
    }
    if name == "load_skill" || name.starts_with("skill__") {
        return ToolCallCategory::Skill;
    }
    match name {
        "update_plan" => ToolCallCategory::Planning,
        "spawn_subagent" => ToolCallCategory::Subagent,
        "bash" => {
            let cmd = arg_str(args, "command").unwrap_or("");
            if is_verification_command(cmd) {
                ToolCallCategory::Verification
            } else {
                ToolCallCategory::Terminal
            }
        }
        _ => ToolCallCategory::Other,
    }
}

/// Returns `true` when a shell command looks like a build, test, lint, or typecheck step.
pub fn is_verification_command(cmd: &str) -> bool {
    let lower = cmd.trim().to_lowercase();
    [
        "cargo test",
        "cargo check",
        "cargo clippy",
        "cargo build",
        "bun test",
        "bun run typecheck",
        "bun run lint",
        "npm test",
        "pnpm test",
        "pytest",
        "go test",
        "vitest",
        "jest",
        "tsc",
    ]
    .iter()
    .any(|prefix| lower.contains(prefix))
}

/// Returns `true` when the tool is read-only and never modifies files or executes arbitrary commands.
pub fn is_read_only_tool(name: &str) -> bool {
    matches!(name, "update_plan" | "spawn_subagent")
}

/// Conservatively checks whether a bash command is likely to mutate repository files or git state.
///
/// Intended strictly as a guard for [`openagent_protocol::SubagentMode::ReadOnly`] subagents.
/// Top-level Freehand `bash` calls are not restricted by this helper.
///
/// Allows common read-only inspection commands (such as `ls`, `dir`, `cat`, `head`, `tail`,
/// `Get-Content`, `rg`, `grep`, `find`, `sed -n`, `git status`, `git diff`, `git log`,
/// `cargo check`, and `cargo test`) as well as safe redirections to `/dev/null`, `nul`, `$null`,
/// or standard descriptors (`2>&1`, `1>&2`, `>&2`).
#[must_use]
pub fn is_likely_mutating_bash_command(command: &str) -> bool {
    is_likely_mutating_bash_command_depth(command, 0)
}

fn is_likely_mutating_bash_command_depth(command: &str, depth: usize) -> bool {
    if command.trim().is_empty() {
        return false;
    }
    if has_unsafe_redirection(command) {
        return true;
    }
    split_unquoted_segments(command)
        .iter()
        .any(|seg| is_mutating_segment(seg, depth))
}

fn has_unsafe_redirection(command: &str) -> bool {
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    let mut chars = command.char_indices().peekable();

    while let Some((idx, ch)) = chars.next() {
        if in_single {
            if ch == '\'' {
                in_single = false;
            }
            continue;
        }
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' => escaped = true,
            '\'' if !in_double => in_single = true,
            '"' => in_double = !in_double,
            '>' if !in_double => {
                let mut target_start = idx + ch.len_utf8();
                if let Some(&(_, next_ch)) = chars.peek().filter(|&&(_, c)| c == '>' || c == '|') {
                    chars.next();
                    target_start += next_ch.len_utf8();
                }
                let rest = command.get(target_start..).unwrap_or("");
                if !is_safe_redirect_target(rest) {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

fn is_safe_redirect_target(rest: &str) -> bool {
    let trimmed = rest.trim_start();
    if let Some(after_fd) = trimmed
        .strip_prefix("&1")
        .or_else(|| trimmed.strip_prefix("&2"))
        .or_else(|| trimmed.strip_prefix("&-"))
    {
        return after_fd.chars().next().is_none_or(is_redirect_delimiter);
    }
    let token_end = trimmed.find(is_redirect_delimiter).unwrap_or(trimmed.len());
    let raw_token = trimmed.get(..token_end).unwrap_or("");
    let unquoted = strip_outer_quotes(raw_token).to_ascii_lowercase();
    matches!(unquoted.as_str(), "/dev/null" | "nul" | "$null")
}

fn is_redirect_delimiter(c: char) -> bool {
    c.is_whitespace() || matches!(c, ';' | '|' | '&' | ')')
}

fn strip_outer_quotes(s: &str) -> &str {
    if let Some(inner) = s.strip_prefix('"').and_then(|v| v.strip_suffix('"')) {
        return inner;
    }
    if let Some(inner) = s.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')) {
        return inner;
    }
    s
}

fn split_unquoted_segments(command: &str) -> Vec<&str> {
    let mut segments = Vec::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    let mut seg_start = 0;
    let mut chars = command.char_indices().peekable();

    while let Some((idx, ch)) = chars.next() {
        if in_single {
            if ch == '\'' {
                in_single = false;
            }
            continue;
        }
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' => escaped = true,
            '\'' if !in_double => in_single = true,
            '"' => in_double = !in_double,
            ';' | '|' | '&' | '\n' | '\r' | '(' | ')' | '`' if !in_double => {
                push_trimmed_segment(command, seg_start, idx, &mut segments);
                let double_op = (ch == '|' || ch == '&')
                    && chars.peek().is_some_and(|&(_, next_ch)| next_ch == ch);
                if double_op {
                    chars.next();
                    seg_start = idx + ch.len_utf8() * 2;
                } else {
                    seg_start = idx + ch.len_utf8();
                }
            }
            '$' if !in_double && chars.peek().is_some_and(|&(_, next_ch)| next_ch == '(') => {
                push_trimmed_segment(command, seg_start, idx, &mut segments);
                chars.next();
                seg_start = idx + ch.len_utf8() + '('.len_utf8();
            }
            _ => {}
        }
    }
    if let Some(tail) = command.get(seg_start..) {
        let trimmed = tail.trim();
        if !trimmed.is_empty() {
            segments.push(trimmed);
        }
    }
    segments
}

fn push_trimmed_segment<'a>(command: &'a str, start: usize, end: usize, out: &mut Vec<&'a str>) {
    if let Some(slice) = command.get(start..end) {
        let trimmed = slice.trim();
        if !trimmed.is_empty() {
            out.push(trimmed);
        }
    }
}

fn tokenize_segment(segment: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    let mut in_token = false;

    for ch in segment.chars() {
        if in_single {
            if ch == '\'' {
                in_single = false;
            } else {
                current.push(ch);
            }
            continue;
        }
        if escaped {
            current.push(ch);
            escaped = false;
            in_token = true;
            continue;
        }
        match ch {
            '\\' => {
                escaped = true;
                in_token = true;
            }
            '\'' if !in_double => {
                in_single = true;
                in_token = true;
            }
            '"' => {
                in_double = !in_double;
                in_token = true;
            }
            c if c.is_whitespace() && !in_double => {
                if in_token {
                    tokens.push(std::mem::take(&mut current));
                    in_token = false;
                }
            }
            c => {
                current.push(c);
                in_token = true;
            }
        }
    }
    if in_token {
        tokens.push(current);
    }
    tokens
}

fn is_env_assignment(token: &str) -> bool {
    let Some((name, _)) = token.split_once('=') else {
        return false;
    };
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn command_basename(token: &str) -> String {
    let base = token
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(token)
        .to_ascii_lowercase();
    base.strip_suffix(".exe").unwrap_or(&base).to_owned()
}

fn skip_command_wrappers(tokens: &[String]) -> &[String] {
    let mut idx = 0;
    while let Some(tok) = tokens.get(idx) {
        if is_env_assignment(tok) {
            idx += 1;
            continue;
        }
        let base = command_basename(tok);
        if matches!(
            base.as_str(),
            "env" | "command" | "exec" | "sudo" | "nohup" | "time"
        ) {
            idx += 1;
            continue;
        }
        break;
    }
    tokens.get(idx..).unwrap_or(&[])
}

fn is_direct_mutating_command(cmd: &str) -> bool {
    matches!(
        cmd,
        "rm" | "rmdir"
            | "unlink"
            | "mv"
            | "cp"
            | "mkdir"
            | "touch"
            | "chmod"
            | "chown"
            | "chgrp"
            | "ln"
            | "install"
            | "truncate"
            | "dd"
            | "tee"
            | "patch"
            | "shred"
            | "mktemp"
            | "rsync"
            | "scp"
            | "unzip"
            | "set-content"
            | "add-content"
            | "out-file"
            | "remove-item"
            | "new-item"
            | "move-item"
            | "copy-item"
            | "rename-item"
            | "clear-content"
            | "expand-archive"
            | "compress-archive"
    )
}

fn contains_any_needle(text: &str, needles: &[&str]) -> bool {
    let lower = text.to_ascii_lowercase();
    needles.iter().any(|needle| lower.contains(needle))
}

fn is_mutating_segment(segment: &str, depth: usize) -> bool {
    const PS_WRITE_NEEDLES: &[&str] = &[
        "writealltext",
        "writeallbytes",
        "writealllines",
        "appendalltext",
        "appendalllines",
        "set-content",
        "add-content",
        "out-file",
        "remove-item",
        "new-item",
        "move-item",
        "copy-item",
        "rename-item",
        "clear-content",
    ];
    const NODE_WRITE_NEEDLES: &[&str] = &[
        "writefilesync",
        "appendfilesync",
        "unlinksync",
        "rmsync",
        "rmdirsync",
        "mkdirsync",
        "renamesync",
        "writefile(",
        "appendfile(",
    ];

    let tokens = tokenize_segment(segment);
    let effective = skip_command_wrappers(&tokens);
    let Some(cmd_tok) = effective.first() else {
        return false;
    };
    let args = effective.get(1..).unwrap_or(&[]);
    let cmd = command_basename(cmd_tok);

    if is_direct_mutating_command(&cmd) {
        return true;
    }

    match cmd.as_str() {
        "sed" => args
            .iter()
            .any(|a| a == "--in-place" || a.starts_with("--in-place=") || a.starts_with("-i")),
        "perl" => args.iter().any(|a| {
            a.strip_prefix('-')
                .is_some_and(|rest| !rest.starts_with('-') && rest.contains('i'))
        }),
        "awk" | "gawk" => {
            args.windows(2).any(|w| w[0] == "-i" && w[1] == "inplace")
                || args.iter().any(|a| a == "-iinplace")
        }
        "find" => args.iter().any(|a| {
            matches!(
                a.as_str(),
                "-delete" | "-ok" | "-okdir" | "-fprint" | "-fprint0" | "-fprintf" | "-fls"
            )
        }),
        "git" => is_mutating_git_subcommand(args),
        "cargo" => is_mutating_cargo_subcommand(args),
        "npm" | "pnpm" | "yarn" | "bun" => is_mutating_pkg_subcommand(args),
        "pip" | "pip3" | "uv" => args.iter().find(|a| !a.starts_with('-')).is_some_and(|s| {
            matches!(
                s.to_ascii_lowercase().as_str(),
                "install" | "uninstall" | "sync"
            )
        }),
        "bash" | "sh" | "zsh" => is_mutating_nested_shell(args, false, depth),
        "pwsh" | "powershell" => {
            contains_any_needle(segment, PS_WRITE_NEEDLES)
                || is_mutating_nested_shell(args, true, depth)
        }
        "node" => contains_any_needle(segment, NODE_WRITE_NEEDLES),
        _ => false,
    }
}

fn is_mutating_nested_shell(args: &[String], powershell: bool, depth: usize) -> bool {
    if depth >= 3 {
        return false;
    }
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        let lower = arg.to_ascii_lowercase();
        let is_cmd_flag = if powershell {
            matches!(lower.as_str(), "-c" | "-command")
        } else {
            matches!(lower.as_str(), "-c" | "-lc" | "-ic")
        };
        if is_cmd_flag
            && iter
                .next()
                .is_some_and(|inner| is_likely_mutating_bash_command_depth(inner, depth + 1))
        {
            return true;
        }
    }
    false
}

fn is_mutating_git_subcommand(args: &[String]) -> bool {
    let mut idx = 0;
    while let Some(arg) = args.get(idx) {
        if matches!(
            arg.as_str(),
            "-C" | "-c" | "--git-dir" | "--work-tree" | "--namespace" | "--config-env"
        ) {
            idx += 2;
            continue;
        }
        if arg.starts_with('-') {
            idx += 1;
            continue;
        }
        let subcmd = arg.to_ascii_lowercase();
        let rest = args.get(idx + 1..).unwrap_or(&[]);
        return match subcmd.as_str() {
            "add" | "am" | "apply" | "cherry-pick" | "clean" | "clone" | "commit" | "checkout"
            | "init" | "merge" | "mv" | "pull" | "push" | "rebase" | "reset" | "restore"
            | "revert" | "rm" | "stash" | "switch" => true,
            "worktree" => rest.iter().find(|a| !a.starts_with('-')).is_some_and(|w| {
                matches!(
                    w.to_ascii_lowercase().as_str(),
                    "add" | "remove" | "prune" | "move" | "lock" | "unlock" | "repair"
                )
            }),
            "branch" => rest.iter().any(|a| {
                matches!(
                    a.as_str(),
                    "-d" | "-D" | "-m" | "-M" | "-c" | "-C" | "--delete" | "--move" | "--copy"
                )
            }),
            "tag" => {
                let explicitly_mutating = rest.iter().any(|a| {
                    matches!(
                        a.as_str(),
                        "-d" | "--delete" | "-a" | "-s" | "-f" | "--force"
                    )
                });
                let read_flag = rest
                    .iter()
                    .any(|a| matches!(a.as_str(), "-l" | "--list" | "-v" | "--verify"));
                explicitly_mutating || (!read_flag && rest.iter().any(|a| !a.starts_with('-')))
            }
            _ => false,
        };
    }
    false
}

fn is_mutating_cargo_subcommand(args: &[String]) -> bool {
    let mut idx = 0;
    while let Some(arg) = args.get(idx) {
        if arg.starts_with('+') || arg.starts_with('-') {
            idx += 1;
            continue;
        }
        let subcmd = arg.to_ascii_lowercase();
        let rest = args.get(idx + 1..).unwrap_or(&[]);
        return match subcmd.as_str() {
            "fix" | "add" | "remove" | "rm" | "update" | "publish" | "install" | "uninstall"
            | "new" | "init" | "clean" | "vendor" => true,
            "fmt" => !rest.iter().any(|a| a == "--check"),
            _ => false,
        };
    }
    false
}

fn is_mutating_pkg_subcommand(args: &[String]) -> bool {
    args.iter()
        .find(|a| !a.starts_with('-'))
        .is_some_and(|subcmd| {
            matches!(
                subcmd.to_ascii_lowercase().as_str(),
                "install"
                    | "i"
                    | "add"
                    | "remove"
                    | "rm"
                    | "uninstall"
                    | "update"
                    | "upgrade"
                    | "publish"
                    | "init"
                    | "create"
                    | "link"
                    | "unlink"
            )
        })
}

/// Classifies the risk and suggested allow-rule for a tool call.
pub fn classify_tool_risk(name: &str, args: &BTreeMap<String, Value>) -> ToolRiskInfo {
    match name {
        "bash" => {
            let cmd = arg_str(args, "command").unwrap_or("").trim();
            let first = cmd.split_whitespace().next().unwrap_or("");
            let truncated: String = cmd.chars().take(120).collect();
            let suggested = if first.is_empty() {
                "bash".to_owned()
            } else {
                format!("bash:{first}*")
            };
            ToolRiskInfo {
                reason: format!("Run bash command: {truncated}"),
                suggested_rule: suggested,
            }
        }
        _ => ToolRiskInfo {
            reason: format!("Execute tool {name}"),
            suggested_rule: name.to_owned(),
        },
    }
}

/// Classifies risk and returns a scoped allow rule for a resolved MCP tool call.
pub fn classify_mcp_tool_risk(server_id: &str, server_name: &str, tool_name: &str) -> ToolRiskInfo {
    ToolRiskInfo {
        reason: format!("Call MCP tool `{tool_name}` on server `{server_name}`"),
        suggested_rule: format!("mcp__{server_id}:{tool_name}"),
    }
}

/// Evaluates permission for a resolved MCP tool call with server and plugin scopes.
///
/// Legacy ad-hoc matcher, kept exported for compatibility and direct tests.
/// The Freehand harness decides MCP calls through the pure policy resolver
/// (`crate::policy::resolve_tool_permission`), which mirrors this ordering:
/// plugin `denied_tools` and `Deny` defaults become explicit deny rules,
/// `allowed_tools` and `Allow` defaults become allow rules, and server-scoped
/// session/persistent entries match natively because the resolver action uses
/// the `mcp__<server_id>` tool name with the original MCP tool name as target.
/// The one deliberate delta is bare slug-form entries (`mcp__<id>__<tool>`),
/// which the frozen rule grammar does not express; see
/// `docs/development/policy.md`.
#[allow(clippy::too_many_arguments)]
pub fn evaluate_mcp_permission(
    mode: PermissionMode,
    bypass_enabled: bool,
    server: &McpServerConfig,
    tool_name: &str,
    slug_name: &str,
    plugin_policy: Option<&PluginPermissionPolicy>,
    session_allowed: &BTreeSet<String>,
    persistent_rules: &[String],
) -> ToolPolicy {
    if let Some(policy) = plugin_policy
        && policy
            .denied_tools
            .iter()
            .any(|pat| match_mcp_pattern(pat, tool_name))
    {
        return ToolPolicy::Deny;
    }
    if matches!(mode, PermissionMode::Plan) {
        return ToolPolicy::Deny;
    }
    if matches!(server.default_policy, ToolApprovalDefault::Deny)
        || plugin_policy.is_some_and(|p| matches!(p.default_mcp_policy, ToolApprovalDefault::Deny))
    {
        return ToolPolicy::Deny;
    }
    if matches!(mode, PermissionMode::Bypass) && bypass_enabled {
        return ToolPolicy::Allow;
    }
    let server_wildcard = format!("mcp__{}:*", server.id);
    let server_exact = format!("mcp__{}:{tool_name}", server.id);
    if session_allowed.contains(slug_name)
        || session_allowed.contains(&server_exact)
        || session_allowed.contains(&server_wildcard)
    {
        return ToolPolicy::Allow;
    }
    if persistent_rules.iter().any(|rule| {
        let trimmed = rule.trim();
        trimmed == "*"
            || trimmed == slug_name
            || trimmed == server_exact
            || trimmed == server_wildcard
            || trimmed.strip_suffix('*').is_some_and(|prefix| {
                server_exact.starts_with(prefix) || slug_name.starts_with(prefix)
            })
    }) {
        return ToolPolicy::Allow;
    }
    if let Some(policy) = plugin_policy
        && policy
            .allowed_tools
            .iter()
            .any(|pat| match_mcp_pattern(pat, tool_name))
    {
        return ToolPolicy::Allow;
    }
    if matches!(server.default_policy, ToolApprovalDefault::Allow)
        || plugin_policy.is_some_and(|p| matches!(p.default_mcp_policy, ToolApprovalDefault::Allow))
    {
        return ToolPolicy::Allow;
    }
    ToolPolicy::Ask
}

fn match_mcp_pattern(pattern: &str, tool_name: &str) -> bool {
    let trimmed = pattern.trim();
    if trimmed.is_empty() {
        return false;
    }
    if trimmed == "*" {
        return true;
    }
    if let Some(prefix) = trimmed.strip_suffix('*') {
        return tool_name.starts_with(prefix);
    }
    trimmed == tool_name
}

/// Evaluates whether a tool call can execute automatically, needs approval, or is denied.
///
/// Legacy ad-hoc matcher, kept exported for compatibility and direct tests.
/// The Freehand harness decides tool calls through the pure policy resolver
/// (`crate::policy::resolve_tool_permission`), which mirrors this ordering and
/// this rule grammar (see `match_rule` and `crate::policy` rule matching):
/// read-only auto-allow, Plan denial, the Bypass gate, session allowances,
/// persistent allow rules (including legacy `run_command` aliases), and the
/// Auto safe-command heuristic. The harness keeps the Auto heuristic live via
/// [`is_safe_auto_bash_command`], which gates the resolver's `Auto` mode
/// default; see `docs/development/policy.md`.
pub fn evaluate_permission(
    mode: PermissionMode,
    bypass_enabled: bool,
    tool_name: &str,
    args: &BTreeMap<String, Value>,
    session_allowed: &BTreeSet<String>,
    persistent_rules: &[String],
) -> ToolPolicy {
    if is_read_only_tool(tool_name) {
        return ToolPolicy::Allow;
    }
    if matches!(mode, PermissionMode::Plan) {
        return ToolPolicy::Deny;
    }
    if matches!(mode, PermissionMode::Bypass) && bypass_enabled {
        return ToolPolicy::Allow;
    }
    if session_allowed.contains(tool_name) {
        return ToolPolicy::Allow;
    }
    if persistent_rules
        .iter()
        .any(|rule| match_rule(rule, tool_name, args))
    {
        return ToolPolicy::Allow;
    }
    if matches!(mode, PermissionMode::Auto)
        && tool_name == "bash"
        && is_safe_auto_bash_command(arg_str(args, "command").unwrap_or(""))
    {
        return ToolPolicy::Allow;
    }
    ToolPolicy::Ask
}

/// Returns `true` when an Auto-mode bash command is a safe, non-chained
/// inspection prefix (`git status`, `git diff`, `git log`, `cargo check`,
/// `cargo test`, `npm test`, `ls`, `dir`).
///
/// Chained commands (containing `;`, `|`, `&`, `<`, `>`, backticks, newlines,
/// or `$(...)`) are never safe. This single implementation backs both the
/// legacy [`evaluate_permission`] evaluator and the Freehand resolver-driven
/// Auto-mode gate in `freehand.rs`: the pure policy resolver's `Auto` mode
/// default allows execution, so the harness downgrades a mode-default allow
/// for a non-safe command back to a default ask, preserving pre-wiring
/// behavior. See `docs/development/policy.md`.
#[must_use]
pub fn is_safe_auto_bash_command(command: &str) -> bool {
    let cmd = command.trim().to_lowercase();
    let has_shell_chain = cmd
        .chars()
        .any(|c| matches!(c, ';' | '|' | '&' | '>' | '<' | '`' | '\n' | '\r'))
        || cmd.contains("$(");
    !has_shell_chain
        && [
            "git status",
            "git diff",
            "git log",
            "cargo check",
            "cargo test",
            "npm test",
            "ls",
            "dir",
        ]
        .iter()
        .any(|prefix| cmd.starts_with(prefix))
}

fn match_rule(rule: &str, tool_name: &str, args: &BTreeMap<String, Value>) -> bool {
    let trimmed = rule.trim();
    if trimmed.is_empty() {
        return false;
    }
    // Preserve backward compatibility with saved `run_command` rules from earlier versions.
    let matches_tool =
        |pat: &str| pat == "*" || pat == tool_name || (tool_name == "bash" && pat == "run_command");
    if matches_tool(trimmed) {
        return true;
    }
    if let Some((pat_tool, pat_arg)) = trimmed.split_once(':') {
        if !matches_tool(pat_tool) {
            return false;
        }
        let target = if tool_name == "bash" {
            arg_str(args, "command").unwrap_or("")
        } else {
            arg_str(args, "path").unwrap_or("")
        };
        if let Some(prefix) = pat_arg.strip_suffix('*') {
            return target.trim_start().starts_with(prefix);
        }
        return target == pat_arg;
    }
    false
}

/// Resolves a user/model path strictly inside `root`, rejecting directory traversal.
pub fn resolve_contained_path(root: &Path, raw: &str) -> Result<PathBuf, String> {
    let candidate = Path::new(raw.trim());
    if raw.trim().is_empty() {
        return Ok(root.to_path_buf());
    }
    if candidate.is_absolute() {
        let root_canon = root.canonicalize().map_err(|e| e.to_string())?;
        let resolved = if candidate.exists() {
            candidate.canonicalize().map_err(|e| e.to_string())?
        } else {
            let parent = candidate
                .parent()
                .ok_or_else(|| "Invalid absolute path".to_owned())?;
            let name = candidate
                .file_name()
                .ok_or_else(|| "Invalid filename".to_owned())?;
            parent.canonicalize().map_err(|e| e.to_string())?.join(name)
        };
        if !resolved.starts_with(&root_canon) {
            return Err("Access denied: path escapes workspace root.".to_owned());
        }
        return Ok(resolved);
    }

    let mut clean = PathBuf::new();
    for comp in candidate.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if !clean.pop() {
                    return Err("Access denied: relative path escapes workspace root.".to_owned());
                }
            }
            Component::Normal(part) => clean.push(part),
            Component::RootDir | Component::Prefix(_) => {
                return Err("Access denied: invalid path prefix.".to_owned());
            }
        }
    }
    Ok(root.join(clean))
}

/// Executes a single stateless builtin tool (`update_plan`).
///
/// `bash` is executed through the harness [`crate::BashExecutor`] and `spawn_subagent`
/// is dispatched by the harness turn runner.
pub fn execute_tool(
    name: &str,
    args: &BTreeMap<String, Value>,
    _workspace_root: &Path,
) -> ToolExecutionOutput {
    let span = tracing::info_span!("tool_call", tool = %name);
    let _span_guard = span.enter();
    let start = Instant::now();
    let category = classify_tool_category(name, args);
    let mut out = match name {
        "update_plan" => exec_update_plan(args),
        "bash" => err_out("`bash` must be executed through the active BashExecutor."),
        "spawn_subagent" => {
            err_out("`spawn_subagent` must be dispatched through the harness subagent runner.")
        }
        _ => err_out(&format!("Unknown tool: {name}")),
    };
    out.duration_ms = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
    out.category = category;
    tracing::debug!(tool = %name, ok = out.ok, duration_ms = out.duration_ms, "tool call finished");
    out
}

fn exec_update_plan(args: &BTreeMap<String, Value>) -> ToolExecutionOutput {
    let mut steps = Vec::new();
    if let Some(items) = args.get("steps").and_then(Value::as_array) {
        for (idx, item) in items.iter().enumerate() {
            let content = item
                .get("content")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_owned();
            if content.is_empty() {
                continue;
            }
            let status = match item
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("pending")
            {
                "in_progress" => PlanStatus::InProgress,
                "completed" => PlanStatus::Completed,
                "failed" => PlanStatus::Failed,
                _ => PlanStatus::Pending,
            };
            steps.push(PlanStep {
                id: format!("step_{}", idx + 1),
                content,
                status,
            });
        }
    }
    let summary = format!("Updated plan with {} step(s).", steps.len());
    ToolExecutionOutput {
        output: summary,
        plan: Some(steps),
        ok: true,
        mutated: false,
        diff: None,
        additions: 0,
        deletions: 0,
        exit_code: None,
        duration_ms: 0,
        category: ToolCallCategory::Planning,
    }
}

fn arg_str<'a>(args: &'a BTreeMap<String, Value>, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str)
}

fn err_out(msg: &str) -> ToolExecutionOutput {
    ToolExecutionOutput {
        output: msg.to_owned(),
        plan: None,
        ok: false,
        mutated: false,
        diff: None,
        additions: 0,
        deletions: 0,
        exit_code: None,
        duration_ms: 0,
        category: ToolCallCategory::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_tools_and_definitions_stay_in_sync() {
        let infos = builtin_tools();
        let defs = tool_definitions_json();
        let Some(arr) = defs.as_array() else {
            assert!(
                defs.is_array(),
                "tool_definitions_json must return an array"
            );
            return;
        };

        assert_eq!(infos.len(), arr.len());
        for (info, def) in infos.iter().zip(arr.iter()) {
            let def_name = def
                .get("function")
                .and_then(|f| f.get("name"))
                .and_then(Value::as_str);
            assert_eq!(def_name, Some(info.name.as_str()));
            assert_eq!(info.read_only, is_read_only_tool(&info.name));
        }

        let spawn_params = arr
            .iter()
            .find(|d| {
                d.get("function")
                    .and_then(|f| f.get("name"))
                    .and_then(Value::as_str)
                    == Some("spawn_subagent")
            })
            .and_then(|d| d.get("function"))
            .and_then(|f| f.get("parameters"));
        let mode_schema = spawn_params
            .and_then(|p| p.get("properties"))
            .and_then(|p| p.get("mode"));
        assert_eq!(
            mode_schema
                .and_then(|m| m.get("type"))
                .and_then(Value::as_str),
            Some("string")
        );
        assert_eq!(
            mode_schema.and_then(|m| m.get("enum")),
            Some(&json!(["read_only", "write"]))
        );
        let required = spawn_params
            .and_then(|p| p.get("required"))
            .and_then(Value::as_array);
        assert!(required.is_some_and(|req| {
            !req.iter().any(|v| v.as_str() == Some("mode"))
                && req.iter().any(|v| v.as_str() == Some("role"))
                && req.iter().any(|v| v.as_str() == Some("task"))
        }));
    }

    #[test]
    fn read_only_bash_guard_allows_inspection_commands() {
        let allowed = [
            "",
            "ls -la",
            "dir",
            "cat crates/openagent-runtime/src/tools.rs",
            "head -n 20 Cargo.toml",
            "tail -n 20 Cargo.toml",
            "Get-Content Cargo.toml",
            "rg \"spawn_subagent\" crates/",
            "rg \"a > b\" crates/",
            "rg \"git commit\" crates/",
            "grep -rn \"fn main\" apps/",
            "find . -name '*.rs'",
            "sed -n '1,40p' Cargo.toml",
            "git status",
            "git diff --stat",
            "git log -n 10 --oneline",
            "git branch",
            "git worktree list",
            "git -C /repo status",
            "cargo check",
            "cargo test --workspace",
            "cargo fmt --check",
            "rg foo crates/ 2>/dev/null",
            "cargo check 2>&1",
            "git status 1>&2",
            "ls >/dev/null",
            "echo ok >> /dev/null",
            "echo ok >nul",
            "echo ok >$null",
            "cat Cargo.toml | grep openagent",
            "git log -n 5 --oneline 2>&1 | head -n 5",
        ];
        for cmd in allowed {
            assert!(
                !is_likely_mutating_bash_command(cmd),
                "expected read-only command to be allowed: {cmd}"
            );
        }
    }

    #[test]
    fn read_only_bash_guard_blocks_mutating_commands() {
        let blocked = [
            "echo hi > out.txt",
            "echo hi >> out.txt",
            "cat a.txt > b.txt",
            "echo hi &> out.txt",
            "echo hi >/dev/null/extra",
            "rm -rf target/tmp",
            "/usr/bin/rm foo.txt",
            "FOO=bar env cp a.txt b.txt",
            "mv a.txt b.txt",
            "cp a.txt b.txt",
            "mkdir new_dir",
            "touch foo.rs",
            "chmod +x script.sh",
            "chown user:group file",
            "cat a.txt | tee b.txt",
            "sed -i 's/a/b/' file.rs",
            "sed --in-place 's/a/b/' file.rs",
            "perl -pi -e 's/a/b/' file.rs",
            "find . -name '*.tmp' -delete",
            "git commit -m 'msg'",
            "git -C /repo commit -m 'msg'",
            "git push origin main",
            "git checkout -- .",
            "git reset --hard",
            "git apply patch.diff",
            "git stash",
            "git worktree add ../wt",
            "git branch -D old",
            "git tag v1.0",
            "cargo fix --allow-dirty",
            "cargo fmt",
            "npm install lodash",
            "Set-Content foo.txt 'hi'",
            "Out-File foo.txt",
            "Remove-Item foo.txt",
            "New-Item foo.txt",
            "powershell -NoProfile -Command \"[System.IO.File]::WriteAllText('a.txt','b')\"",
            "bash -lc \"rm -f temp.txt\"",
            "git status && rm foo.txt",
            "node -e \"require('fs').writeFileSync('a','b')\"",
        ];
        for cmd in blocked {
            assert!(
                is_likely_mutating_bash_command(cmd),
                "expected mutating command to be blocked: {cmd}"
            );
        }
    }
}
