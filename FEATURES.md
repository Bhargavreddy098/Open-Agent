# FEATURES.md

Catalog of implemented features in `openagent` (`2.0.0`), grounded directly in current workspace source files. For architectural boundaries, see [`ARCHITECTURE.md`](ARCHITECTURE.md). For module specs, see [`docs/README.md`](docs/README.md).

## 1. Shell and navigation

Implemented in `apps/desktop/src/` and `features/workspace/src/`.

- **Frameless title bar** (`title_bar.rs`, `56px` tall). Sidebar toggle, `openagent` mark/home button, workspace folder picker, git branch pill with changed-file count, Command Palette pill (`Ctrl+K`), active agent state pill, theme toggle, settings button, inspector toggle, conditional `Add provider` CTA, and custom minimize/maximize/close controls with drag spacers.
- **Left sidebar** (`sidebar.rs`, `268px` wide). `New session` button, live session search, collapsible `WORKSPACES` list with add button, `SESSIONS` list with `Active`/`Archived` toggle, and footer showing provider status, `Settings`, and keyboard shortcuts button.
- **Command Palette** (`palette.rs`, `Ctrl+K`). Searchable modal (`560px` wide, max 18 visible results) with 20 `PaletteCommand` variants (19 static commands including `Settings: Plugins & MCP`, `Settings: OpenAI Plugins`, `Settings: Skills`, `Extensions: Browse Plugin Catalog`, `Extensions: Rescan Skills`, and `Extensions: Reconnect MCP Servers`, plus up to 10 recent sessions). `Enter` runs the first filtered item.
- **Bottom Status Bar** (`app.rs`, toggled by `show_status_bar`). Shows `agent_state_pill`, `Terminal` button, `MCP <connected>` pulsing indicator (opens **Settings -> Plugins & MCP**), active subagent count, `ctx <used> / <limit>`, and active permission mode label.

## 2. Chat workspace and agent UI

Implemented in `features/chat/src/chat_view.rs` and `features/chat/src/tool_cards.rs`.

- **Onboarding banner.** Shown when no provider/model is configured, linking to **Settings -> Providers & Models**.
- **Welcome view.** Headline (`What can I help with?`), composer, 4 quick-prompt chips, `ExecutionEnv` selector pills (`Local`, `Worktree`, `SSH`, `Cloud`, UI-only state), and folder picker pill.
- **Prompt composer.**
  - Multi-file attachment picker (`<= 24 KiB` UTF-8 files appended inline by `app.rs`).
  - Permission mode cycle pill (`Ask` -> `Accept edits` -> `Plan mode` -> `Auto mode` -> `Ask`).
  - Reasoning effort cycle pill (`Low` -> `Medium` -> `High`).
  - Inline model picker popover (up to 40 discovered models, DeepSeek sorted first).
  - Send / Stop button (`ArrowUp` / `SquareStop`). Both `send_on_enter` and `auto_scroll` are wired.
- **Context bar.** Workspace name, enabled skill readiness badge (visible in Freehand mode), utilization bar (`info` `<65%`, `warning` `>=65%`, `danger` `>=85%`), token estimate (includes dynamic MCP and `load_skill` tool schema overhead), and **Compact** button.
- **Transcript.** Right-aligned user bubbles, left-aligned assistant rows with `openagent_mark`, `TextView::markdown`, `COMPACTED CONTEXT` banner, collapsible reasoning, and inline error banners.
- **Task plan timeline.** Collapsible rail with `completed / total` badge, progress bar, and live spinner on `InProgress` steps.
- **Expandable tool call cards.** Category badges (`Read`, `Edit`, `Search`, `Command`, `Git`, `MCP`, `Skill`, `Subagent`, `Verify`, `Plan`, `Tool`), file-type icons, MCP pulsing dot, `+add`/`-del`, `PASS`/`FAIL` or `exit N`, retry count, duration, parameters, diff preview, output, and error block with **Retry action** button.
- **Inline permission approval card.** `Allow once`, `Allow session`, `Always allow` (persists `suggested_rule`, including scoped `mcp__<server_id>:<tool>` rules), and `Deny`.

## 3. Right inspector hub

Implemented in `features/inspector/src/inspector_view.rs` (`300px` wide).

- **Overview.** Search/URL bar, overflow menu, action rows, **Subagents** list, and **Background Tasks** list.
- **Review and Git Diff** (`Changes`, `Review`). `Diff`/`Summary` toggle, branch and short HEAD badge, `Unified`/`Split` diff toggle, `Stage all`, inline commit input, clickable changed-files list, and recent 12 commits.
- **Files and Editor** (`Files`, `Editor`). Background DFS (max 250 files), file icons, and `TextareaState` editor with `Save` button.
- **Integrated Terminal** (`Terminal`). Runs commands via `powershell.exe` (Windows) or `sh` (POSIX), persists CWD with `__OPENAGENT_CWD__`, supports `clear`/`cls`, shows exit codes, and refreshes git state.
- **Worktrees** (`Worktrees`). Lists worktrees, creates `../wt-<slug>` branches, and switches worktrees.
- **Checkpoints** (`Checkpoints`). Saves named snapshots (max 25 per session) and restores them.
- **Automations** (`Automations`). Ships 3 defaults (`Run workspace tests`, `Lint with Clippy`, `Review uncommitted diff`) dispatched via `send_prompt`.
- **Browser** (`Preview`). Opens normalized URLs in the OS default browser via `cx.open_url()`.
- **Side Question** (`SideQuestion`). Forwards `[Side question] <text>` to the active chat session.

## 4. Settings screen (12 sections)

Implemented in `features/settings/src/settings_view.rs` and `features/settings/src/extensions_view.rs`.

| Section | Variant | Capabilities |
| --- | --- | --- |
| General | `General` | `Send on Enter`, `Auto-scroll transcript`, `Max agent steps per turn`, `Extra system prompt instructions`, `FreehandConfig` timeouts/budgets/pricing. |
| Appearance | `Appearance` | `Light`, `Dark`, `System` (`System` resolves to `Light`). |
| Providers & Models | `Gateway` | Read-only managed model card with automatic backend catalog sync, optional direct BYOK provider presets (`OpenAI`, `Anthropic`, `Gemini`, `OpenRouter`, `Custom`) with OS-keychain keys, `Save & Fetch Models`, saved provider cards, and searchable model list (top 80). |
| Permissions | `Permissions` | Default mode pills (`Ask`, `Accept edits`, `Plan`, `Auto`), saved allow rules list, and a Trusted Workspaces list with per-workspace Revoke. |
| Environment | `Environment` | Resolved host `bash` path, `rg` check, path boundary info, `store.json` path, and active 3 core built-in tools from `builtin_tools()`. |
| Plugins & MCP | `Mcp` | Unified home for plugins and MCP servers. **Installed & Servers** tab manages local/Git/catalog plugins (embedded MCP `Handshake`, policy pills, encrypted secret inputs, update, enable/disable, remove) alongside standalone custom Stdio and Streamable HTTP MCP servers. **Catalog** tab lists 11 real integration categories with host prerequisite checks. |
| OpenAI Plugins | `OpenAiPlugins` | Dedicated section synced from `https://github.com/openai/plugins.git` via Windows-safe sparse checkout. Search, 10-category filter, Install, Update, On/Off, MCP `Handshake`, and Remove. Runs on the same unified runtime. |
| Skills | `Skills` | Dedicated Agent Skills browser with search, scope filtering (`All`, `workspace`, `plugin`, `global`), mode toggle (`Auto`/`Pinned`, `Enabled`/`Disabled`), expandable metadata details, and `Rescan`. No 60-item cap. |
| Hooks | `Hooks` | Trigger selector (`Pre-tool use`, `Post-tool use`, `Session start`, `Turn end`), hook form, toggle, delete, and recent `HookExecuted` history panel. |
| Memory (`AGENTS.md`) | `Memory` | Edit and save `Global memory` (`store.json`) and `Project AGENTS.md` (`<workspace>/AGENTS.md`). |
| Keyboard shortcuts | `Shortcuts` | Static reference table of 7 shortcuts. |
| About | `About` | Version (`2.0.0`), `store.json` path, OS keychain status plus any session-only credential warning. |

## 5. Active runtime capabilities

- **Freehand direct host harness** (`crates/openagent-runtime/src/freehand.rs`). Sole active desktop loop with `HostShellExecutor`, editable `transcript.json`, auto-revert, cost/token budgets, dynamic MCP tool execution, on-demand `load_skill`, scoped MCP permissions, and timed lifecycle hooks.
- **MCP transports** (`crates/openagent-runtime/src/mcp.rs`). Both `Stdio` (line-delimited and `Content-Length` framing, real timeouts, per-server locks, `CREATE_NO_WINDOW`) and `Http` (Streamable HTTP, JSON and SSE replies, `Mcp-Session-Id`, encrypted `${ENV_VAR}` header interpolation).
- **Hook triggers.** `PreToolUse`, `PostToolUse`, `OnSessionStart`, and `OnTurnEnd` all execute with a 30 s timeout and appear in **Settings -> Hooks**.

## 6. Keyboard shortcuts

Bound globally in `apps/desktop/src/lib.rs`:

| Shortcut | Action | Handler |
| --- | --- | --- |
| `Ctrl + K` | Toggle Command Palette | `shell::TogglePalette` |
| `Ctrl + N` | New session | `shell::NewSession` |
| `Ctrl + B` | Toggle left sidebar | `shell::ToggleSidebar` |
| `Ctrl + J` | Toggle right inspector | `shell::ToggleInspector` |
| `Ctrl + ,` | Toggle Settings | `shell::ToggleSettings` |
| `Enter` | Send message (composer), run command (terminal), select first item (palette) | `InputEvent::PressEnter` |
| `Esc` | Close Command Palette | `shell::CloseOverlay` |

## 7. Automated tests

The workspace carries unit tests across the protocol, runtime, and feature crates. See [`docs/development/guardrails-and-testing.md`](docs/development/guardrails-and-testing.md) for coverage and the commands that reproduce current counts on demand.
