use super::arg_str;
use openagent_protocol::{BuiltinToolInfo, McpServerStatus, ToolCallCategory};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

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
        (
            "read_artifact",
            "Artifacts",
            "Read a bounded UTF-8 slice of a session-scoped stored artifact by its 64-hex content ID.",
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

/// Returns OpenAI-compatible JSON tool definitions for the built-in tools.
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
        },
        {
            "type": "function",
            "function": {
                "name": "read_artifact",
                "description": "Read a bounded UTF-8 slice of a stored artifact belonging to the current workspace, session, and agent scope.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "artifact_id": {
                            "type": "string",
                            "description": "Exact 64-character lowercase SHA-256 hex artifact identifier."
                        },
                        "offset": {
                            "type": "integer",
                            "description": "Optional starting byte offset (defaults to 0).",
                            "minimum": 0
                        },
                        "max_bytes": {
                            "type": "integer",
                            "description": "Optional maximum bytes to return (1..=65536).",
                            "minimum": 1,
                            "maximum": 65536
                        }
                    },
                    "required": ["artifact_id"]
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
    /// Original JSON Schema advertised by the MCP server for pre-approval argument validation.
    pub input_schema: Option<Value>,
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
        "read_artifact".to_owned(),
        "load_skill".to_owned(),
    ]);

    if let Some(arr) = base.as_array_mut() {
        for srv in mcp_statuses {
            let server_key = if srv.id.trim().is_empty() {
                srv.name.as_str()
            } else {
                srv.id.as_str()
            };
            for tool in &srv.tools {
                let fn_name = crate::gateway::alias::allocate_mcp_alias(
                    server_key,
                    &tool.name,
                    &mut used_names,
                );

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
                    input_schema: (!tool.input_schema.is_null()).then(|| tool.input_schema.clone()),
                });
            }
        }

        if has_enabled_skills {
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
    matches!(name, "update_plan" | "spawn_subagent" | "read_artifact")
}
