# Feature crates (`features/*`)

Reference for the four decoupled Tier 2 GPUI crates. None depend on `openagent-runtime` or sibling feature crates. All runtime calls route through `OpenAgentShell` callbacks (`Rc<dyn Fn(...)>`), except direct shell and file calls in `inspector_view.rs`.

For host wiring and event flow, see [`shell-and-wiring.md`](shell-and-wiring.md). For tokens and icons, see [`../protocol-and-theme.md`](protocol-and-theme.md).

## `openagent-feature-workspace` (`features/workspace/`)

Exports `SidebarView`, `TitleBar`, and `TitleBarProps`. No unit tests.

- **`src/title_bar.rs`:** Stateless `56px` frameless title bar. Interactive buttons keep `window.prevent_default()` and `cx.stop_propagation()`; only `drag_spacer` divs call `window.start_window_move()`.
- **`src/sidebar.rs`:** `268px` retained sidebar with live session search, collapsible `WORKSPACES`, `Active`/`Archived` session toggle, and provider/settings footer. Session rows use `fade_reveal` stagger on entry and `pulse_dot` for live/active status, both resolving through the central motion preference.

## `openagent-feature-chat` (`features/chat/`)

Exports `ChatWorkspaceView`, `ModelPicker`, `ModelPickerState`, `ModelSelection`, `ChatComposer`, `Composer`, `Submission`, `AttachedFile`, `AttachmentKind`, `ApprovalCard`, `ApprovalCardState`, `ApprovalRequest`, `Decision`, `Risk`, `StreamingMarkdown`, `linkify_citations`, `ReasoningBlock`, and `ReasoningStatus`.

- **Welcome & transcript motion:** the welcome title, composer, quick-action rows, and user/assistant message blocks use `openagent-theme` `MotionDiv` helpers (`motion_fade_up`, `motion_div`, `motion_spring_in`), while streaming, reasoning, tool cards, skeleton, verb cycler, and timer indicators resolve through the shared `MotionPreference`.

- **`src/chat_view.rs`:** Welcome view, composer (`TextareaState`, file attachments, permission/effort cycle pills, searchable `ModelPicker` popover, inline `ApprovalCard`, `ReasoningBlock`, `StreamingMarkdown`, `VerbCycler` + `ElapsedTimer`, `Skeleton` loading lines, and context footer). The enabled skill readiness badge displays in Freehand mode.
- **`src/model_picker.rs`:** `ModelPicker`, `ModelPickerState`, and `ModelSelection` (`Auto` / `Model(id)`) with search filtering, highlight wrap-around, capability icons, context length badge, and pinned favorites.
- **`src/composer.rs`:** Standalone `Composer`, `ChatComposer`, `AttachedFile`, `AttachmentKind`, and `Submission` integrating `ModelPicker`, context usage bar, `VerbCycler`, `ElapsedTimer`, attachment triggers, and app toggle tray.
- **`src/approval_card.rs`:** `ApprovalCard`, `ApprovalCardState`, `ApprovalRequest`, `Risk`, and `Decision` with risk-tinted chrome, key-value detail rows, and hover-paused expiration countdown (`expires_in`).
- **`src/streaming_markdown.rs`:** `StreamingMarkdown` wrapping `TextView::markdown().stream_fade(...)` with TTFT/elapsed timing metadata and clickable inline `[n]` citations via `linkify_citations()`.
- **`src/reasoning_block.rs`:** Collapsible `ReasoningBlock` and `ReasoningStatus` (`Thinking`, `Completed`, `Stopped`, `Failed`) with shimmer header, duration seconds, and inline stop button.
- **`src/tool_cards.rs`:** `render_tool_card()` and `render_plan_timeline()` with category badges (`Mcp`, `Skill`, `Verification`, `Subagent`, `Planning`, etc.), MCP pulsing dot, diff preview, output preview, and retry button.

## `openagent-feature-inspector` (`features/inspector/`)

Exports `InspectorViewPanel` and `SubagentEntry` (`src/inspector_view.rs`; unit tests `detects_local_and_https_urls`, `splits_cwd_sentinel_from_stdout`).

Hosts 11 views (`Overview`, `Changes`, `Review`, `Worktrees`, `Checkpoints`, `Automations`, `Files`, `Editor`, `Terminal`, `Preview`, `SideQuestion`). Note: `Editor` still uses direct `std::fs` read/write and `Terminal` still spawns `powershell.exe` / `sh` directly rather than routing through `openagent-runtime`.

## `openagent-feature-settings` (`features/settings/`)

Exports `SettingsView` and `ExtensionsTab` across two cohesive modules (`src/settings_view.rs`, `src/extensions_view.rs`). No unit tests.

| Section | Variant | Primary module | Capabilities |
| --- | --- | --- | --- |
| General | `General` | `settings_view.rs` | `Send on Enter`, `Auto-scroll transcript`, `Max agent steps`, `Extra system prompt`, `FreehandConfig` timeouts/budgets/pricing |
| Appearance | `Appearance` | `settings_view.rs` | `Light`, `Dark`, `System` (`System` resolves to `Light`), `MotionPreference` selector (`Full`, `Reduced`, `Off`) with callback port for shell sync |
| Providers & Models | `Gateway` | `settings_view/gateway.rs` | Managed models status card, optional direct BYOK provider form, saved provider cards, model search (top 80) |
| Permissions | `Permissions` | `settings_view.rs` | Default mode pills (`Ask`, `AcceptEdits`, `Plan`, `Auto`) and allow rules list |
| Environment | `Environment` | `settings_view.rs` | Resolved host `bash`, `rg` availability, `store.json` path, 3 core built-in tools from `builtin_tools()` |
| Plugins & MCP | `Mcp` | `extensions_view.rs` | Unified hub with **Installed & Servers** tab (local/Git/catalog plugins with embedded MCP `Handshake`, policy pills, encrypted credential inputs, Update, Enable/Disable, Remove + standalone custom Stdio/Streamable HTTP servers) and **Catalog** tab (11 categories with prerequisite checks) |
| OpenAI Plugins | `OpenAiPlugins` | `extensions_view.rs` | Separate marketplace section synced from `https://github.com/openai/plugins.git`. Search, 10-category filter, Install, Update, On/Off, MCP `Handshake`, and Remove |
| Skills | `Skills` | `extensions_view.rs` | Dedicated Agent Skills browser (no 60-item cap), search, scope filter (`All`, `workspace`, `plugin`, `global`), `Auto`/`Pinned` and `Enabled`/`Disabled` toggles, expandable metadata details, `Rescan` |
| Hooks | `Hooks` | `settings_view.rs` + `extensions_view.rs` | Trigger selector across all 4 `HookTrigger` variants, hook form, toggle, delete, and recent `HookExecuted` history panel |
| Memory (`AGENTS.md`) | `Memory` | `settings_view.rs` | Global memory (`store.json`) and project `<workspace>/AGENTS.md` |
| Keyboard shortcuts | `Shortcuts` | `settings_view.rs` | Static table of 7 shortcuts |
| About | `About` | `settings_view.rs` | Version (`2.0.0`), `store.json` path, OS keychain status and credential warning (`set_credential_storage`) |
