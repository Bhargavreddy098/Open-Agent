# Skills, lifecycle hooks, and memory

Reference for Agent Skills (`crates/openagent-runtime/src/skills.rs`, 616 lines), lifecycle shell hooks (`agent.rs` and `freehand.rs`), and persistent memory (`store.json` plus `<workspace>/AGENTS.md`).

For plugin manifests, catalog entries, and the OpenAI marketplace, see [`plugins-and-openai-marketplace.md`](plugins-and-openai-marketplace.md). For MCP transports, see [`mcp.md`](mcp.md).

## Agent Skills (`skills.rs`)

### Discovery directories and precedence

`discover_all_skills(workspace_root, plugin_roots, disabled_ids, pinned_ids)` scans immediate child directories containing `SKILL.md`. First-seen folder ID wins:

1. Workspace: `.openagent/skills`, `.agents/skills`, and `.claude/skills` (`scope: "workspace"`).
2. Enabled installed plugins: `<data_dir>/plugins/<id>/skills` (`scope: "plugin"`).
3. Global user (`USERPROFILE` or `HOME`): `.openagent/skills`, `.agents/skills`, and `.claude/skills` (`scope: "global"`).

Symlink targets escaping their scanned root or skill directory are rejected via canonical path checks.

### Frontmatter and resources

`parse_skill_frontmatter()` handles LF and CRLF YAML frontmatter for `name`, `description` (inline or folded/block scalar), `license`, `compatibility`, `metadata`, and `allowed-tools`.

`read_skill_resource(skill, resource, max_chars)` reads `SKILL.md` (frontmatter stripped) or relative files under `references/`, `scripts/`, and `assets/` strictly contained inside the canonical skill directory. `list_skill_resources()` returns up to 64 relative resource paths.

### Progressive disclosure and dynamic loading

- **`Auto` (default):** Advertised in the compact `<available_skills>` index built by `build_skills_catalog_prompt()` (`MAX_SKILLS_CATALOG_CHARS = 12_000`). Full instructions load on demand when the model invokes `load_skill(skill_id, resource?)` inside `run_freehand_turn()`.
- **`Pinned`:** Full instructions injected directly into `memory_context` (`MAX_PER_SKILL_CHARS = 2_400`, `MAX_TOTAL_PINNED_SKILLS_CHARS = 12_000`).
- **`Disabled`:** Excluded from both the catalog and dynamic loading.

Six gap-fill skills ship under `plugins/skills/`: `codebase-exploration`, `task-planning`, `refactoring-guide`, `git-pr-automation`, `documentation-writer`, and `ui-ux-design`. Existing `.agents/skills/` folders remain reused directly.

### UI surface

**Settings -> Skills** (`SettingsSection::Skills`) provides search, scope filtering (`All`, `workspace`, `plugin`, `global`), mode toggling (`Auto`/`Pinned` and `Enabled`/`Disabled`), expandable metadata details (`path`, `plugin_id`, `license`, `compatibility`, `allowed_tools`), and `Rescan`. No 60-item cap applies. The chat composer displays enabled skill readiness in Freehand mode.

## Lifecycle hooks

`execute_hooks_with_timeout()` in `agent.rs` runs enabled hooks matching `trigger` and `matcher` with a 30 s wall-clock timeout and `CREATE_NO_WINDOW` on Windows. Output is trimmed `stdout` (falling back to `stderr`) truncated to 400 characters.

- `OnSessionStart`: Runs via `run_session_start_hooks()` on a detached thread in `app.rs`.
- `PreToolUse` and `PostToolUse`: Fire inside `run_freehand_turn()` around `bash` and resolved MCP calls.
- `OnTurnEnd`: Fires inside `run_freehand_turn()` when a turn finishes without tool calls.

`OpenAgentShell::apply_agent_event()` stores the newest 30 `AgentEvent::HookExecuted` records for display in **Settings -> Hooks**. **Settings -> Hooks** provides trigger selection across all four `HookTrigger` variants.

## Persistent memory (`AGENTS.md`)

Managed in **Settings -> Memory (AGENTS.md)**. Global memory lives in `store.json` (`settings.globalMemory`), and project memory reads and writes `<workspace_root>/AGENTS.md` (truncated to `4_000` characters on injection). Switching workspaces reloads `<workspace_root>/AGENTS.md` into `SettingsView` and re-runs `rescan_skills()`.

## Automated tests

- `skills::tests::parses_crlf_frontmatter_and_agent_skills_fields`
- `skills::tests::read_skill_resource_blocks_traversal_and_reads_valid_reference`
- `skills::tests::progressive_catalog_is_bounded_and_excludes_disabled`
- `skills::tests::bundled_gap_fill_skills_have_valid_frontmatter`
- `freehand::tests::freehand_dispatches_load_skill_and_blocks_traversal`
- `agent::tests::session_start_hooks_run_enabled_and_skip_disabled`
- `crates/openagent-runtime/src/lib.rs`: `parses_skill_frontmatter`
