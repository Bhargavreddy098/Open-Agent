# Built-in tools, extension routing, and permissions (`tools.rs`)

`crates/openagent-runtime/src/tools.rs` is the single built-in tool registry, dynamic extension tool builder, workspace path containment helper, and permission classifier for OpenAgent's Freehand harness.

## Core built-in tools (3)

Parity between `builtin_tools()`, `tool_definitions_json()`, and `is_read_only_tool()` is enforced by `builtin_tools_matches_advertised_definitions` in `crates/openagent-runtime/src/lib.rs` and `tools::tests::builtin_tools_and_definitions_stay_in_sync`.

| Tool | UI category | `ToolCallCategory` | Read-only | Required args | Optional args | Execution path |
| --- | --- | --- | --- | --- | --- | --- |
| `bash` | Execution | `Verification` or `Terminal` | No | `command` | `timeout_s` (`1..=86400`, default `120`) | Executed via `BashExecutor` (`HostShellExecutor` runs native host `bash -lc`). |
| `update_plan` | Planning | `Planning` | Yes | `steps` | `status` per step | Executed via `execute_tool("update_plan", ...)`; emits `AgentEvent::PlanUpdate`. |
| `spawn_subagent` | Delegation | `Subagent` | Yes | `role`, `task` | `mode` (`read_only` default or `write`) | Dispatched in `freehand.rs` (`run_bounded_subagent`), non-recursive, restricted to `bash`. |

## Dynamic extension tools (`build_extension_tool_definitions`)

`build_extension_tool_definitions(mcp_statuses, has_enabled_skills)` returns `(Value, Vec<ResolvedMcpTool>)` combining the 3 core tools with:

- **MCP tools:** Named `mcp__<sanitized_server_id>__<sanitized_tool_name>` using stable `srv.id` (falling back to `srv.name` if empty), deduplicated with `_2`, `_3`, ... suffixes on collision, and prefixed with `[MCP: <server_name>]`. Each entry produces a `ResolvedMcpTool` mapping `fn_name` directly back to `(server_id, server_name, tool_name)`.
- **`load_skill(skill_id, resource?)`:** Added once when at least one skill is enabled. Reads `SKILL.md` or a strictly contained relative file under `references/`, `scripts/`, or `assets/`.

`tool_definitions_with_mcp(mcp_statuses)` delegates to `build_extension_tool_definitions(mcp_statuses, false).0`.

## Category and verification classification

`classify_tool_category(name, args)` maps `mcp__*` to `ToolCallCategory::Mcp`, `load_skill` and `skill__*` to `ToolCallCategory::Skill`, `update_plan` to `Planning`, `spawn_subagent` to `Subagent`, `bash` to `Verification` (when `is_verification_command()` matches) or `Terminal`, and unknown names to `Other`.

`is_likely_mutating_bash_command(command)` guards `SubagentMode::ReadOnly` subagents without restricting top-level Freehand `bash` calls.

## Permission evaluation

### Core tools (`evaluate_permission`)

Rules run top to bottom:

1. `is_read_only_tool(tool_name)` (`update_plan`, `spawn_subagent`) -> `Allow`.
2. `PermissionMode::Plan` -> `Deny`.
3. `PermissionMode::Bypass && bypass_enabled` -> `Allow`.
4. `session_allowed.contains(tool_name)` -> `Allow`.
5. `persistent_rules` matching via `match_rule` -> `Allow` (legacy `run_command` rules continue to match `bash`).
6. `PermissionMode::Auto` and safe non-chained `bash` prefix -> `Allow`.
7. Otherwise -> `Ask`.

Session grants are scoped by the Freehand loop: "Allow session"/"Allow always" insert the exact `bash:<command>` rule rather than the bare tool name, and `freehand.rs::session_grant_covers()` (mirroring `match_rule` semantics, scoped `tool:arg` form only) upgrades a later `Ask` to `Allow` when a grant covers the command. Because entries are no longer bare tool names, step 4's exact `contains(tool_name)` never matches a scoped entry on its own; the same scoped-grant check also applies inside `run_bounded_subagent()`'s bash path.

### MCP tools (`evaluate_mcp_permission`)

Rules run top to bottom:

1. Plugin `denied_tools` matching `tool_name` (`*`, exact, or prefix`*`) -> `Deny`.
2. `PermissionMode::Plan` -> `Deny`.
3. `server.default_policy == Deny` or plugin `default_mcp_policy == Deny` -> `Deny`.
4. `PermissionMode::Bypass && bypass_enabled` -> `Allow`.
5. `session_allowed` matching `slug_name`, `mcp__<server_id>:<tool_name>`, or `mcp__<server_id>:*` -> `Allow`.
6. `persistent_rules` matching `*`, `slug_name`, `mcp__<server_id>:<tool_name>`, `mcp__<server_id>:*`, or prefix`*` -> `Allow`.
7. Plugin `allowed_tools` matching `tool_name` -> `Allow`.
8. `server.default_policy == Allow` or plugin `default_mcp_policy == Allow` -> `Allow`.
9. Otherwise -> `Ask`.

### Risk classification

- `classify_tool_risk("bash", args)` returns `"Run bash command: ..."` and suggested rule `"bash:{first_token}*"`.
- `classify_mcp_tool_risk(server_id, server_name, tool_name)` returns `"Call MCP tool `<tool_name>` on server `<server_name>`"` and suggested rule `"mcp__<server_id>:<tool_name>"`.

## Workspace path containment (`resolve_contained_path`)

Empty paths resolve to `root`. Absolute paths canonicalize and must stay within `root`. Relative paths reject `..` traversal, `RootDir`, and `Prefix`. `skills.rs` adds canonicalized symlink containment on top of `resolve_contained_path()`.
