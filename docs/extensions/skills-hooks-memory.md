# Skills, lifecycle hooks, and memory

Reference for disk-discovered `SKILL.md` skills (`crates/openagent-runtime/src/skills.rs`, 181 lines), shell lifecycle hooks (`agent.rs` and `openagent-protocol/src/models.rs`), and persistent memory (`store.json` plus `<workspace>/AGENTS.md`).

For MCP stdio servers, see [`mcp.md`](mcp.md).

## Local skills (`skills.rs`)

### Discovery directories and precedence

`discover_skills(workspace_root, disabled_ids, active_ids)` scans immediate child directories containing `SKILL.md` (non-recursive). First-seen folder name (`id`) wins, so workspace skills shadow global skills with the same folder name.

1. `<workspace>/.agents/skills/<skill-id>/SKILL.md` (`scope: "workspace"`)
2. `<workspace>/.claude/skills/<skill-id>/SKILL.md` (`scope: "workspace"`)
3. `<home>/.agents/skills/<skill-id>/SKILL.md` (`scope: "global"`)
4. `<home>/.claude/skills/<skill-id>/SKILL.md` (`scope: "global"`)

`user_home_dir()` checks `USERPROFILE` then `HOME` (unlike `store.rs::default_data_dir()`, which checks `APPDATA` then `HOME`). Results sort ascending by `(scope, name)`, placing `"global"` before `"workspace"`.

I/O errors are silently skipped. There is no symlink check or path containment check in `discover_skills` or `read_skill_instructions`.

### Frontmatter format

`parse_frontmatter(raw)` requires a leading `---\n` or `---\r\n` fence and searches for closing `\n---` or `\r\n---`. It parses:

- `name:` as a single-line string (outer `"` or `'` stripped; falls back to folder name).
- `description:` as an inline string or folded/block scalar (`>`, `|`, or blank line) joining indented continuation lines with a single space.

```markdown
---
name: rust-pro
description: >
  Patterns for safe, idiomatic Rust
  across workspace crates.
---
# Body injected into the system prompt when active
```

### Enabled vs active state

- **Enabled** (`!disabled_skills.contains(id)`): opt-out list persisted as `disabledSkills` in `store.json`.
- **Active** (`active_skills.contains(id)`): opt-in list persisted as `activeSkills` in `store.json`.

When `build_active_skills_prompt(skills)` runs inside `agent.rs::build_initial_messages`, every skill with `enabled && active` has its frontmatter stripped and body truncated to **2,400 characters** per skill (no total cap across skills), appended as `\n\n### Active Skill: <name>\n<body>\n`.

`strip_frontmatter` searches only `rest.find("\n---")` rather than `.or_else(|| rest.find("\r\n---"))`.

## Lifecycle hooks

Hook types live in `openagent-protocol/src/models.rs` (`HookTrigger`, `HookConfig`, `HookExecutionRecord`). Execution lives in `agent.rs` (`execute_hooks` and `run_session_start_hooks`).

### Trigger matrix

| Trigger | Enum variant | Fired in code? | Notes |
| --- | --- | --- | --- |
| Before an allowed tool runs | `PreToolUse` | Yes (`agent.rs`) | Receives `tool_name`. Skipped on denied tools and inline subagent inner tools. |
| After an allowed tool runs | `PostToolUse` | Yes (`agent.rs`) | Receives `tool_name`. Skipped on denied tools and inline subagent inner tools. |
| On session start | `OnSessionStart` | Yes (`app.rs` via `run_session_start_hooks`) | Runs on a detached thread; failures logged to `stderr` after `redact_secrets`. Not called inside `run_agent_turn`. |
| When a turn finishes with no tool calls | `OnTurnEnd` | Yes (`agent.rs`) | Receives `""` as `tool_name`. Not fired on cancel, error, guard stop, or max turns. |

### Matching and execution

- Skips hooks where `!hook.enabled` or `hook.trigger != trigger`.
- Runs when `matcher` is empty after trim, equals `"*"`, or `tool_name.contains(matcher)`.
- Executes via `powershell.exe -NoProfile -Command <cmd>` (Windows) or `sh -c <cmd>` (POSIX) in `workspace_root` with no timeout.
- Captures trimmed `stdout` (falling back to `stderr`) truncated to 400 characters and emits `AgentEvent::HookExecuted`.
- `OpenAgentShell::apply_agent_event` currently ignores `AgentEvent::HookExecuted(_)`.
- **Settings -> Hooks** has no trigger selector and hardcodes new hooks to `HookTrigger::PostToolUse`.

## Persistent memory (`AGENTS.md`)

Managed in **Settings -> Memory (AGENTS.md)** and persisted by `OpenAgentShell::save_memory_files()`.

- **Global memory.** Stored at `settings.globalMemory` in `store.json` and injected into every session's system prompt (no character cap).
- **Project memory.** Reads and writes `<workspace_root>/AGENTS.md`. Truncated to **4,000 characters** when injected into the system prompt in `agent.rs`.
- Note: switching workspaces in `OpenAgentShell` (`pick_workspace_folder`, `open_workspace_path`, `select_workspace`) does not currently reload `AGENTS.md` into `SettingsView`.

## Unit tests

- `crates/openagent-runtime/src/lib.rs`: `parses_skill_frontmatter`.
- `crates/openagent-runtime/src/agent.rs`: `session_start_hooks_run_enabled_and_skip_disabled`.
