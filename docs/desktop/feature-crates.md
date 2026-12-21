# Feature crates (`features/*`)

Reference for the four decoupled Tier 2 GPUI crates. None of them depend on `openagent-runtime` or sibling feature crates. All runtime calls route through `OpenAgentShell` callbacks (`Rc<dyn Fn(...)>`), with one verified exception in `inspector_view.rs` noted below.

For host wiring and event flow, see [`shell-and-wiring.md`](shell-and-wiring.md). For tokens and icons, see [`../protocol-and-theme.md`](../protocol-and-theme.md).

## `openagent-feature-workspace` (`features/workspace/`)

Exports `SidebarView`, `TitleBar`, and `TitleBarProps`. No unit tests.

### `TitleBar` (`src/title_bar.rs`, 564 lines)

Stateless `RenderOnce` bar (`56px` tall). Built with `TitleBarProps` and 8 `.on_*` callbacks (`on_toggle_sidebar`, `on_home`, `on_open_folder`, `on_open_palette`, `on_toggle_theme`, `on_open_settings`, `on_toggle_inspector`, `on_add_provider`).

- **Hit-testing rule.** Two `flex_1()` `drag_spacer` divs handle `window.start_window_move()` on mouse down and `window.zoom_window()` on double-click. Every interactive button calls `window.prevent_default()` and `cx.stop_propagation()` on mouse down and `cx.stop_propagation()` on click.
- **Contents.** Left group holds sidebar toggle, `openagent` mark/home button, folder picker, and optional git branch/change pill. Center pill opens the Command Palette (`Ctrl+K` / `⌘K`). Right group holds active `agent_state_pill`, theme toggle, settings button, inspector toggle, conditional `Add provider` CTA, and custom minimize/maximize/close controls.

### `SidebarView` (`src/sidebar.rs`, 644 lines)

Retained `Render` view (`268px` wide) owning one `InputState` (`search_input`). Exposes 4 `set_*` setters and 7 `set_on_*` callbacks.

- **Workspaces.** Collapsible list with add button (`+`) and empty-state folder button. Active workspace rows currently apply `sidebar_bg` (matching the container background).
- **Sessions.** Toggles between `Active` and `Archived`, filtering by `title` or `model` (does not filter workspaces). No delete or archive buttons exist in the sidebar.
- **Footer.** Shows provider connection pill (monochrome dot), `Settings` button, and keyboard shortcuts icon.

## `openagent-feature-chat` (`features/chat/`)

Exports `ChatWorkspaceView`. Note: `AttachedFile` is `pub` inside `chat_view.rs` but not re-exported from `lib.rs`. No unit tests.

### `ChatWorkspaceView` (`src/chat_view.rs`, 1,453 lines)

Retained `Render` view owning `composer_input: Entity<TextareaState>` (`.auto_grow(1, 8)`), `transcript_scroll: ScrollHandle`, `expanded_tools`, `expanded_reasoning`, `attached_files`, `model_picker_open`, `plan_collapsed`, and local `permission_mode`, `effort`, and `env` state. Exposes 12 setters, 3 getters (`permission_mode`, `effort`, `attached_files`), and 9 callbacks.

- **Wiring check.** Both `send_on_enter` and `auto_scroll` **are wired**: `set_send_on_enter` calls `composer_input.set_submit_on_enter(enabled, cx)` and gates `PressEnter` (`secondary || (send_on_enter && !shift)`); `set_messages` calls `transcript_scroll.scroll_to_bottom()` when `auto_scroll && messages_changed`.
- **Subtle composer behaviors.**
  - Pressing Enter calls `submit_draft` without checking `self.streaming` (the button switches to `SquareStop` while streaming).
  - Permission cycle pill rotates `Ask -> AcceptEdits -> Plan -> Auto -> Ask`. `Bypass` cannot be chosen in the composer.
  - Effort pill rotates `Low -> Medium -> High`.
  - `ExecutionEnv` pills (`Local`, `Worktree`, `Ssh`, `Cloud`) update local UI state only; there is no getter, setter, or callback.
  - Inline model picker popover caps at **40** models and has no click-outside or `Esc` dismissal.
- **Welcome view.** Shows headline `"What can I help with?"`, composer, 4 `QUICK_PROMPTS` (*Explain repository*, *Find and fix bugs*, *Plan a feature*, *Review git changes*), `ExecutionEnv` pills, and workspace folder button.
- **Transcript.** Right-aligned user bubbles; left-aligned assistant rows with `openagent_mark`, `TextView::markdown`, `COMPACTED CONTEXT` badge for `MessageRole::System`, collapsible reasoning (auto-expanded with `ShimmerText` while `Thinking`), tool cards, error banner, and collapsible plan timeline.
- **Approval bar.** Renders `Allow once`, `Allow session`, `Always allow`, and `Deny` when `pending_permission` is `Some`.
- **Context bar.** Displays workspace name, active skill count, progress bar (`info` `<65%`, `warning` `>=65%`, `danger` `>=85%`), token estimate, and `Compact` button.

### Tool cards and plan timeline (`src/tool_cards.rs`, 714 lines)

Internal module providing `render_tool_card()` and `render_plan_timeline()`:

- Maps categories and paths to file icons, MCP pulsing server dot, `+add`/`-del`, `PASS`/`FAIL` or `exit N`, retry count, duration, and spinner/pulse status indicators.
- Expanded body wrapped in `fade_reveal`: pretty JSON parameters (800-char cap), diff preview (first **80** lines, no truncation notice), output / `VERIFICATION OUTPUT` (1,400-char cap), and error block (800-char cap) with optional **Retry action** button.
- `format_tool_subtitle` formats line ranges with an en dash (`"L{s}–{e}"`).
- `render_plan_timeline` displays `done/total` badge, horizontal progress bar, vertical rail, and live spinner on `InProgress` steps.

## `openagent-feature-inspector` (`features/inspector/`)

Exports `InspectorViewPanel` and `SubagentEntry`. Contains 2 unit tests (`detects_local_and_https_urls`, `splits_cwd_sentinel_from_stdout`).

### `InspectorViewPanel` (`src/inspector_view.rs`, 2,869 lines)

Retained `Render` view (`300px` wide) holding 9 input/textarea/diff entities (`search_input`, `side_question_input`, `terminal_input`, `browser_url_input`, `commit_msg_input`, `worktree_branch_input`, `checkpoint_label_input`, `editor_state`, `diff_state`). Exposes 14 setters and 13 callbacks.

| View | Implementation notes |
| --- | --- |
| `Overview` | Search/URL bar (URL detection jumps to `Preview`), overflow menu (`New session`, `PR & Branch Review`, `Hide panel`), filtered action rows, `Subagents` list, `Background Tasks` list (top 4 with `See all` toggle). |
| `Files` and `Editor` | Background iterative DFS capped at **250** files (`SKIP_DIRS` matches `tools.rs`). `Editor` reads/writes files directly via `std::fs` (not `resolve_contained_path`) with hardcoded `h(px(600.))` textarea. |
| `Changes` and `Review` | Routes all git operations through callbacks to `app.rs` (`openagent-runtime`). Toggle between `Unified` and `Split` diff mode (`Diff` hardcoded `h(px(360.))`), `Stage all`, commit input (click-only, no `PressEnter` sub), changed-files list, and recent commits on `Review`. |
| `Terminal` | Executes shell commands directly via `std::process::Command::new("powershell.exe")` (Windows) or `sh` (POSIX) on `cx.background_executor()`, persisting CWD using the `__OPENAGENT_CWD__` sentinel (`split_cwd_sentinel`). Supports `clear`/`cls`. |
| `Worktrees` | Creates `../wt-<slug>` branches via callback (click-only) and opens non-current worktrees. Does not render `local_git.error`. |
| `Checkpoints` | Label input (click-only, blank defaults to `"Manual snapshot"`), list with message/step counts, and `Restore` button. |
| `Automations` | Lists `CMD`/`PROMPT` tasks and dispatches `Run` via callback. |
| `Preview` | No embedded webview. Normalizes missing scheme to `http://` and calls `cx.open_url()`. |
| `SideQuestion` | Forwards question into the active chat session (`[Side question] ...`) and keeps only a local list of submitted prompts. |

> **Guardrail blind spot.** `scripts/guardrails/arch-check.mjs` scans `features/` only for `Command::new("git")`. It does not flag the direct `powershell.exe` / `sh` calls in `inspector_view.rs`.

## `openagent-feature-settings` (`features/settings/`)

Exports `SettingsView` (`src/settings_view.rs`, 2,297 lines). No unit tests. Left rail is `236px` wide; content column is `max_w(px(660.))`. Owns 14 retained input/textarea entities (4 subscribed), 13 setters, and 19 callbacks.

| Section | Key controls and limits |
| --- | --- |
| `General` | `Send on Enter`, `Auto-scroll transcript`, `Max agent steps per turn` (clamped `1..=60`, not re-synced on `set_data`), `Extra system prompt instructions` (not re-synced on `set_data`). |
| `Appearance` | `Light`, `Dark`, `System` (`System` resolves to `Light` in `openagent-theme`). |
| `Gateway` | Two presets: `Preset: OpenRouter (DeepSeek)` (`https://openrouter.ai/api/v1`) and `Preset: Bifrost Local` (`http://127.0.0.1:8080/v1`). Plain (unmasked) API key input. Saved providers show masked key and `usage.total_requests`. Searchable model list capped at **80** items. |
| `Permissions` | Default mode pills: `Ask`, `AcceptEdits`, `Plan`, `Auto` (`Bypass` omitted). Saved allow rules list with delete button. |
| `Environment` | Shell runtime, `rg` availability, path boundary note, `store.json` path, and categorized catalog of 12 built-in tools. |
| `Mcp` | Stdio server form (clears inputs immediately on submit), status dot, latency, `Handshake`, enable/disable, delete, error, discovered tools list. |
| `Skills` | Discovered count, `Rescan`, list capped at **60** skills with `Active`/`Activate` and `Enabled`/`Disabled` toggles. |
| `Hooks` | Name, command, optional matcher form (clears inputs immediately; silent return if blank; button hardcoded `"Add post-tool hook"`, no trigger selector). |
| `Memory` | `Global memory` and `Project AGENTS.md` textareas with `Save Memory`. (`workspace_agents_md` field is stored and never read.) |
| `Shortcuts` | Static table of 7 shortcuts (`SHORTCUTS`). |
| `About` | Version (`"2.0.0"`), `store.json` path, and DPAPI status (`cfg!(target_os = "windows")`, no setter). |

No Freehand or ACP controls exist in any feature crate.
