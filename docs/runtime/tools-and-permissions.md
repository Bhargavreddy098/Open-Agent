# Built-in tools, path containment, and permissions (`tools.rs`)

`crates/openagent-runtime/src/tools.rs` is the single built-in tool registry and permission classifier for Open-Agent's foundational Freehand harness. It exposes exactly three model-callable built-in tools: `bash`, `update_plan`, and `spawn_subagent`.

File reading, searching, editing, Git operations, command execution, and verification are all performed through `bash`. `update_plan` and `spawn_subagent` are optional, model-controlled Open-Agent extensions.

## Public types

- `ToolPolicy`: `Allow`, `Ask`, `Deny`.
- `ToolRiskInfo`: `{ reason: String, suggested_rule: String }`.
- `ToolExecutionOutput`: `{ output, plan, ok, mutated, diff, additions, deletions, exit_code, duration_ms, category }`.

## Built-in tool catalog

Parity between `builtin_tools()`, `tool_definitions_json()`, and `is_read_only_tool()` is enforced by `builtin_tools_matches_advertised_definitions` in `crates/openagent-runtime/src/lib.rs`. `freehand_tool_definitions()` delegates directly to `tool_definitions_json()`.

| Tool | UI category | `ToolCallCategory` | Read-only | Required args | Optional args | Execution path |
| --- | --- | --- | --- | --- | --- | --- |
| `bash` | Execution | `Verification` or `Terminal` | No | `command` | `timeout_s` (`1..=86400`, default `120`) | Executed via `BashExecutor` (`HostShellExecutor` runs native host `bash -lc`). |
| `update_plan` | Planning | `Planning` | Yes | `steps` | `status` per step | Executed via `execute_tool("update_plan", ...)`; emits `AgentEvent::PlanUpdate`. |
| `spawn_subagent` | Delegation | `Subagent` | Yes | `role`, `task` | none | Dispatched in `freehand.rs` (`run_bounded_subagent`), bounded and non-recursive, restricted to `bash` under active policy. |

## Tool category and verification classification

`classify_tool_category(tool_name, args)` maps built-in names above, `mcp__*` to `Mcp`, `skill__*` to `Skill`, and unknown names to `Other`.

For `bash`, `is_verification_command(command)` promotes the category to `Verification` when the trimmed, lowercased command contains any of:

`cargo test`, `cargo check`, `cargo clippy`, `cargo build`, `bun test`, `bun run typecheck`, `bun run lint`, `npm test`, `pnpm test`, `pytest`, `go test`, `vitest`, `jest`, `tsc`.

## Workspace path containment (`resolve_contained_path`)

`resolve_contained_path(root, raw)` remains exported and unit-tested for strict workspace containment: empty paths resolve to `root`, absolute paths canonicalize and must stay within `root`, and relative paths reject `..` traversal, `RootDir`, and `Prefix`.

## Permission evaluation (`evaluate_permission`)

Rules execute strictly top to bottom:

1. `is_read_only_tool(tool_name)` (`update_plan`, `spawn_subagent`) → `Allow`.
2. `PermissionMode::Plan` → `Deny`.
3. `PermissionMode::Bypass && bypass_enabled` → `Allow`.
4. `session_allowed.contains(tool_name)` → `Allow`.
5. `persistent_rules` matching via `match_rule` → `Allow`.
6. `PermissionMode::Auto` and `tool_name == "bash"` with no shell chaining/redirection characters (`;`, `|`, `&`, `>`, `<`, `` ` ``, `\n`, `\r`, `$(`) and a safe prefix (`git status`, `git diff`, `git log`, `cargo check`, `cargo test`, `npm test`, `ls`, `dir`) → `Allow`.
7. Otherwise → `Ask`.

### Rule syntax (`match_rule`)

- Empty rule returns `false`.
- `"*"` matches all tools. Exact tool name (`"bash"`) matches that tool regardless of arguments. Legacy `"run_command"` rules continue to match `"bash"` for backward compatibility.
- `pat_tool:pat_arg` splits on the first `:`. Target is `args["command"]` for `bash` and `args["path"]` otherwise. Trailing `*` matches by trimmed prefix; otherwise exact equality.

### Risk classification (`classify_tool_risk`)

| Tool | `reason` | `suggested_rule` |
| --- | --- | --- |
| `bash` | `"Run bash command: {first 120 chars}"` | `"bash:{first_token}*"` (or `"bash"` if empty) |
| Any other tool | `"Execute tool {name}"` | `"{name}"` |
