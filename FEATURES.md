# FEATURES.md

Catalog of implemented features in `openagent` (`2.0.0`), grounded directly in the workspace source files. For architectural boundaries, see [`ARCHITECTURE.md`](ARCHITECTURE.md). For deep module specs, see [`docs/README.md`](docs/README.md).

## 1. Shell and navigation

Implemented in `apps/desktop/src/` and `features/workspace/src/`.

- **Frameless title bar** (`title_bar.rs`, `56px` tall). Sidebar toggle, `openagent` mark/home button, workspace folder picker, git branch pill with changed-file count (*note: `app.rs` does not currently refresh branch or change count from git snapshots*), Command Palette pill (`Ctrl+K` / `⌘K`), active agent state pill, theme toggle, settings button, inspector toggle, conditional `Add provider` CTA, and custom minimize/maximize/close controls with drag spacers.
- **Left sidebar** (`sidebar.rs`, `268px` wide). `New session` button, live session search (filters by title or model), collapsible `WORKSPACES` list with add button, `SESSIONS` list with `Active`/`Archived` toggle, and footer showing provider status, `Settings`, and keyboard shortcuts button.
- **Command Palette** (`palette.rs`, `Ctrl+K`). Searchable modal (`560px` wide, max 18 visible results) covering 15 static commands (New Session, Review, Files, Terminal, Worktrees, Checkpoints, Automations, Save Checkpoint, Compact Context, Toggle Theme, and Settings sections for Providers, MCP, Skills, Hooks, and Memory) plus up to 10 recent sessions. `Enter` runs the first filtered item (no arrow-key navigation yet).
- **Bottom Status Bar** (`app.rs`, toggled by `show_status_bar`). Shows `agent_state_pill`, `Terminal` button, `MCP <connected>` pulsing indicator, active subagent count, `ctx <used> / <limit>`, and active permission mode label.

## 2. Chat workspace and agent UI

Implemented in `features/chat/src/chat_view.rs` and `features/chat/src/tool_cards.rs`.

- **Onboarding banner.** Shown when no provider/model is configured, linking to **Settings -> Providers & Models**.
- **Welcome view.** Headline (`What can I help with?`), composer, 4 quick-prompt chips (*Explain repository*, *Find and fix bugs*, *Plan a feature*, *Review git changes*), `ExecutionEnv` selector pills (`Local`, `Worktree`, `SSH`, `Cloud`, UI-only state), and folder picker pill.
- **Prompt composer.**
  - Multi-file attachment picker (`<= 24 KiB` UTF-8 files appended inline by `app.rs`), removable chips with file sizes.
  - Permission mode cycle pill (`Ask` -> `Accept edits` -> `Plan mode` -> `Auto mode` -> `Ask`; `Bypass` is not offered).
  - Reasoning effort cycle pill (`Low` -> `Medium` -> `High`).
  - Inline model picker popover (up to 40 discovered models, DeepSeek sorted first).
  - Send / Stop button (`ArrowUp` / `SquareStop`). Both `send_on_enter` and `auto_scroll` are wired.
- **Context bar.** Workspace name, active skill count, utilization bar (`info` `<65%`, `warning` `>=65%`, `danger` `>=85%`), token estimate, and **Compact** button (saves `"Before compaction"` checkpoint and keeps latest 4 messages).
- **Transcript.** Right-aligned user bubbles, left-aligned assistant rows with `openagent_mark`, `TextView::markdown`, `COMPACTED CONTEXT` banner for `MessageRole::System`, collapsible reasoning (auto-expanded with shimmer while `Thinking`), and inline error banners.
- **Task plan timeline.** Collapsible rail with `completed / total` badge, progress bar, and live spinner on `InProgress` steps.
- **Expandable tool call cards.** Category badges (`Read`, `Edit`, `Search`, `Command`, `Git`, `MCP`, `Skill`, `Subagent`, `Verify`, `Plan`, `Tool`), file-type icons, MCP server dot, `+add`/`-del`, `PASS`/`FAIL` or `exit N`, retry count, duration, parameters (800-char cap), diff preview (80 lines), output / `VERIFICATION OUTPUT` (1,400-char cap), and error block (800-char cap) with **Retry action** button (sends a generic corrective prompt).
- **Inline permission approval card.** `Allow once`, `Allow session`, `Always allow` (persists `suggested_rule`), and `Deny`.

## 3. Right inspector hub

Implemented in `features/inspector/src/inspector_view.rs` (`300px` wide).

- **Overview.** Search/URL bar (jumps to `Preview` on URL input), overflow menu (`New session`, `PR & Branch Review`, `Hide panel`), action rows, **Subagents** list, and **Background Tasks** list (top 4 with `See all` toggle).
- **Review and Git Diff** (`Changes`, `Review`). `Diff`/`Summary` toggle, branch and short HEAD badge, `Unified`/`Split` diff toggle (`gpui_kit::component::diff::Diff`), `Stage all`, inline commit input/button, clickable changed-files list, and recent 12 commits.
- **Files and Editor** (`Files`, `Editor`). Background DFS (skips build/vendor dirs, max 250 files), file icons, and `TextareaState` editor with `Save` button.
- **Integrated Terminal** (`Terminal`). Runs commands via `powershell.exe` (Windows) or `sh` (POSIX), persists CWD with `__OPENAGENT_CWD__`, supports `clear`/`cls`, shows exit codes, and refreshes git state after commands.
- **Worktrees** (`Worktrees`). Lists worktrees, creates `../wt-<slug>` branches, and switches to non-current worktrees.
- **Checkpoints** (`Checkpoints`). Saves named snapshots of messages, plan, git HEAD SHA, and dirty count (max 25 per session) and restores them.
- **Automations** (`Automations`). Ships 3 defaults (`Run workspace tests`, `Lint with Clippy`, `Review uncommitted diff`). Clicking **Run** dispatches the task to the agent via `send_prompt`.
- **Browser** (`Preview`). Normalizes missing scheme to `http://` and opens in the OS default browser via `cx.open_url()`.
- **Side Question** (`SideQuestion`). Forwards `[Side question] <text>` to the active chat session and lists submitted questions locally.
- **Plugins shortcut.** Opens **Settings -> Skills & Plugins**.

## 4. Settings screen (11 sections)

Implemented in `features/settings/src/settings_view.rs`.

| Section | Variant | Capabilities |
| --- | --- | --- |
| General | `General` | `Send on Enter`, `Auto-scroll transcript`, `Max agent steps per turn` (`1..=60`), `Extra system prompt instructions`. |
| Appearance | `Appearance` | `Light`, `Dark`, `System` (`System` resolves to `Light`). |
| Providers & Models | `Gateway` | Presets (`Preset: OpenRouter (DeepSeek)`, `Preset: Bifrost Local`), provider form (DPAPI-encrypted on Windows, plain input field), `Save & Fetch Models`, saved provider cards with masked key, request counter, searchable model list (top 80). |
| Permissions | `Permissions` | Default mode pills (`Ask`, `Accept edits`, `Plan`, `Auto`; `Bypass` omitted) and saved allow rules list. |
| Environment | `Environment` | Shell runtime, `rg` check, path boundary info, `store.json` path, categorized catalog of 12 built-in tools. |
| MCP Runtime | `Mcp` | Add stdio MCP server + handshake, status dot, latency, re-run `Handshake`, enable/disable, delete, error display, discovered tools list. |
| Skills & Plugins | `Skills` | Auto-discovers `SKILL.md` in workspace and global `.agents/skills` and `.claude/skills`, `Rescan`, `Activate`/`Enabled` toggles (first 60). |
| Hooks | `Hooks` | Add shell hook (hardcoded `PostToolUse`, optional matcher), toggle, delete. |
| Memory (`AGENTS.md`) | `Memory` | Edit and save `Global memory` (`store.json`) and `Project AGENTS.md` (`<workspace>/AGENTS.md`). |
| Keyboard shortcuts | `Shortcuts` | Static reference table of 7 shortcuts. |
| About | `About` | Version (`2.0.0`), `store.json` path, DPAPI status. |

## 5. Runtime capabilities not yet exposed in UI

- **Freehand direct host harness** (`crates/openagent-runtime/src/freehand.rs`). Implemented, tested, and wired into `apps/desktop` and `SettingsView` with `HostShellExecutor` (runs `bash -lc` directly in the selected project folder with user OS permissions and no approval prompts), editable `transcript.json`, auto-revert, and cost/token budgets.
- **HTTP MCP transport** (`McpTransportKind::Http`). Stubbed in `mcp.rs`.
- **Hook triggers other than `PostToolUse` in UI.** `PreToolUse`, `OnSessionStart`, and `OnTurnEnd` execute in runtime, while Settings creates `PostToolUse` hooks only.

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

The workspace contains **37 `#[test]` functions** across 7 files. See [`docs/development/guardrails-and-testing.md`](docs/development/guardrails-and-testing.md) for the complete list and reproduction command.
