# Tier 1: plugins and extensions

This directory documents the local extension contracts loaded by `openagent-runtime` without recompiling Rust.

- **Skills.** Discovered from `<workspace>/.agents/skills/*/SKILL.md`, `<workspace>/.claude/skills/*/SKILL.md`, and user-level directories (`USERPROFILE`/`HOME`). See [`docs/extensions/skills-hooks-memory.md`](../docs/extensions/skills-hooks-memory.md).
- **MCP servers.** Pooled stdio JSON-RPC 2.0 servers (`initialize` -> `notifications/initialized` -> `tools/list` / `tools/call`) managed in **Settings -> MCP Runtime**. See [`docs/extensions/mcp.md`](../docs/extensions/mcp.md).
- **Lifecycle hooks.** Shell hooks for `PreToolUse`, `PostToolUse`, `OnSessionStart`, and `OnTurnEnd`. See [`docs/extensions/skills-hooks-memory.md`](../docs/extensions/skills-hooks-memory.md).
- **Persistent memory.** Global preferences in `store.json` plus project `<workspace>/AGENTS.md`. See [`docs/extensions/skills-hooks-memory.md`](../docs/extensions/skills-hooks-memory.md).
