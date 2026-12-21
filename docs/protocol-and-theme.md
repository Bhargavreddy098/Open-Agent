# Protocol and theme (`openagent-protocol`, `openagent-theme`)

Lookup reference for the two foundational non-runtime Tier 3 crates: `crates/openagent-protocol/` (1,884 lines) and `crates/openagent-theme/` (609 lines).

## `openagent-protocol`

Leaf crate depending only on `serde` and `serde_json`. It has zero UI or HTTP dependencies. Public structs use `#[serde(rename_all = "camelCase")]`, and most public enums use `#[non_exhaustive]`.

### Typed IDs (`src/ids.rs`, 95 lines)

`define_id!` generates `#[serde(transparent)]` `String` newtypes deriving `Clone`, `Debug`, `Default`, `PartialEq`, `Eq`, `PartialOrd`, `Ord`, `Hash`, `Serialize`, and `Deserialize`, plus `new`, `as_str`, `is_empty`, `AsRef<str>`, `Display`, `From<&str>`, and `From<String>`.

All 10 IDs: `SessionId`, `WorkspaceId`, `ProviderId`, `MessageId`, `PermissionId`, `ToolCallId`, `CheckpointId`, `SubagentId`, `AutomationId`, `HookId`.

### Domain models (`src/models.rs`, 1,038 lines)

| Category | Types | Key notes |
| --- | --- | --- |
| Secrets | `BearerToken`, `ProviderSaveRequest` | `BearerToken` has no serde derives and prints `"BearerToken(***)"` in `Debug`. `ProviderSaveRequest` has private fields (`name`, `base_url` getters only) and redacts `api_key` in `Debug`. |
| Providers and models | `AuthHeaderMode` (`bearer`, `x-bf-vk`, `x-api-key`, `none`), `ProviderConnection`, `ModelConfig` | `ProviderConnection` stores masked keys only. |
| Sessions and transcript | `Workspace`, `Session`, `ExecutionEnv` (`local`, `worktree`, `ssh`, `cloud`), `MessageRole` (`user`, `assistant`, `system`), `ChatMessage`, `PlanStep`, `PlanStatus` (`pending`, `in_progress`, `completed`, `failed`) | `ExecutionEnv::label()` returns `"Local"`, `"Worktree"`, `"SSH"`, `"Cloud"`. |
| Tools and permissions | `ToolCallCategory` (11 variants), `ToolStatus` (6 variants), `ToolCallRecord`, `PermissionDecision` (`allow_once`, `allow_session`, `allow_always`, `deny`), `PermissionRequest`, `BuiltinToolInfo` | `ToolCallCategory`: `FileRead`, `FileEdit`, `FileSearch`, `Terminal`, `Git`, `Mcp`, `Skill`, `Subagent`, `Verification`, `Planning`, `Other`. `ToolStatus`: `PendingApproval`, `Running`, `Completed`, `Denied`, `Error`, `Cancelled`. |
| Extensions | `McpTransportKind` (`stdio`, `http`), `McpConnectionState` (`disconnected`, `connecting`, `connected`, `error`), `McpToolInfo`, `McpServerConfig`, `McpServerStatus`, `SkillInfo`, `HookTrigger` (`pre_tool_use`, `post_tool_use`, `on_session_start`, `on_turn_end`), `HookConfig`, `HookExecutionRecord` | `McpServerConfig` has no `impl Default`; serde default for `timeout_ms` is `15_000`. |
| Workflows and metrics | `SessionCheckpoint`, `SubagentStatus` (`starting`, `running`, `completed`, `cancelled`, `failed`), `SubagentRecord`, `AutomationKind` (`command`, `prompt`), `AutomationTask`, `ContextMetrics`, `UsageSummary` | `ContextMetrics::default()` yields `limit_tokens: 0`, while serde default is `128_000`. `utilization()` divides by `limit_tokens.max(1)` and clamps `0.0..=1.0`. |
| Git and files | `GitWorktreeInfo`, `GitCommitInfo`, `GitFileStatus`, `GitStatusInfo`, `GitInspectorSnapshot`, `FileNode` | `FileNode.kind` renames to JSON key `"type"`. |
| Bootstrap | `AppBootstrap` | Mirrors a server-style `GET /v1/bootstrap` payload (not used over HTTP in the desktop app). |

### Settings and navigation (`src/settings.rs`, 500 lines)

Enums (all `#[non_exhaustive]`, `Default`):

- `ThemeAppearance` (`lowercase`): `Light` (default), `Dark`, `System`. `toggled()` maps `Dark` to `Light`, and `Light | System` to `Dark`.
- `PermissionMode` (`camelCase`): `Ask` (default), `AcceptEdits`, `Plan`, `Auto`, `Bypass`.
- `EffortLevel` (`lowercase`): `Low`, `Medium` (default), `High`.
- `InspectorView` (`kebab-case`): `Overview` (default), `Changes`, `Review`, `Worktrees`, `Checkpoints`, `Automations`, `Files`, `Editor`, `Terminal`, `Preview`, `SideQuestion`.
- `SettingsSection` (`lowercase`, `ALL` array of 11): `General`, `Appearance`, `Gateway` (`"Providers & Models"`), `Permissions`, `Environment`, `Mcp`, `Skills`, `Hooks`, `Memory`, `Shortcuts`, `About`.
- `DiffViewMode` (`lowercase`): `Unified` (default), `Split`.
- `HarnessMode` (`lowercase`): `Standard` (default), `Freehand`.

Config structs (`#[serde(rename_all = "camelCase")]`):

- **`FreehandConfig`** defaults: `default_timeout_secs = 120`, `max_session_tokens = 1_000_000`, `max_cost_usd = None`, `input_usd_per_mtok = 0.0`, `cached_input_usd_per_mtok = 0.0`, `output_usd_per_mtok = 0.0`, `max_output_bytes = 524_288`.
- **`GatewaySettings`** defaults: `url = "http://127.0.0.1:8080/v1"` (`Default` only; field lacks `#[serde(default)]`), `default_model = ""`, `timeout_ms = 120_000`, `max_retries = 2`, `context_window_limit = 128_000`, `stream_reasoning = true`, `enable_parallel_tool_calls = true`.
- **`AppSettings`** defaults: `theme = Light`, `font_size = 14`, `code_font_size = 13`, `sidebar_collapsed = false`, `inspector_open = true`, `default_permission_mode = Ask`, `default_effort = Medium`, `bypass_enabled = false`, `harness_mode = Standard`, `max_agent_turns = 20`, `max_consecutive_tool_failures = 3`, `max_repeated_tool_calls = 2`, `max_turn_tokens = 200_000`, `turn_timeout_secs = Some(300)`, `send_on_enter = true`, `auto_scroll = true`, `diff_view_mode = Unified`, `show_status_bar = true`, `compact_density = false`.

### Stream contract (`src/stream.rs`, 220 lines)

- `AgentExecutionState` (`snake_case`, 12 variants):
  - Inactive: `Idle` (default, `"Ready"`), `Completed`, `Cancelled`, `Error`.
  - Active (`is_active() == true`): `Preparing`, `Thinking`, `Streaming`, `ToolPendingApproval` (`"Awaiting approval"`), `ToolExecuting` (`"Running tool"`), `Verifying`, `Compacting`, `Recovering` (`"Retrying"`).
- `StreamEventKind` (`snake_case`, 21 variants): `StateChange`, `MessageStart`, `Token`, `Reasoning`, `ToolCallStart`, `ToolCallUpdate`, `ToolCallEnd`, `PlanUpdate`, `PermissionRequest`, `Checkpoint`, `MessageEnd`, `Error`, `Status`, `GitChanged`, `FsChanged`, `McpStatus`, `SkillActivated`, `SubagentUpdate`, `HookExecuted`, `ContextUpdate`, `RetryAttempt`.
- `StreamEvent` renames `kind` to JSON key `"type"`.
- `parse_sse_line(line)` trims input, ignores blank lines, `:` comments, non-`data:` lines, and empty payloads, and deserializes `StreamEvent`.

Unit tests in `stream.rs`: `parses_sse_token_event`, `ignores_sse_comments_and_blank_lines`.

## `openagent-theme`

Sole owner of raw hex and RGBA color literals, brand assets, file/tool iconography, and motion primitives.

### Assets and brand mark (`src/lib.rs`, 241 lines)

- `OpenAgentAssets` serves `OPENAGENT_MARK_PATH` (`"openagent/mark.svg"`) and delegates all other asset loads to `gpui_kit::assets::AllAssets` (Lucide icons).
- `openagent_mark(size, color)` renders the double-circle mark using nested circular `div()` borders (`border(px(1.5))` outer, `size * 0.36` inner with `border(px(1.25))`), not `OPENAGENT_MARK_SVG`.

### Color tokens (`OpenAgentTokens`)

| Token | Light | Dark | Mapped `theme.colors.*` fields |
| --- | --- | --- | --- |
| `obsidian` | `#141414` | `#ececee` | `foreground`, `primary`, `secondary_foreground`, `accent_foreground`, `sidebar_foreground`, `sidebar_accent_foreground`, `popover_foreground`, `table_head_foreground` |
| `graphite` | `#5c5c63` | `#9a9aa3` | `muted_foreground` |
| `smoke` | `#8c8c96` | `#6e6e77` | Unmapped in `apply_appearance` |
| `paper` | `#ffffff` | `#0f0f11` | `background`, `primary_foreground`, `popover`, `success_foreground`, `warning_foreground`, `danger_foreground`, `info_foreground` |
| `sidebar` | `#f7f7f8` | `#141417` | `sidebar`, `title_bar` |
| `ash` | `#efeff1` | `#1c1c20` | `muted`, `secondary`, `secondary_active`, `list_active`, `sidebar_accent`, `table_head` |
| `hairline` | `rgba(0x14141414)` | `rgba(0xffffff14)` | `border`, `input`, `sidebar_border`, `table_row_border`, `title_bar_border` |
| `hairline_strong` | `rgba(0x14141433)` | `rgba(0xffffff2e)` | `list_active_border`, `ring` |
| `whisper` | `rgba(0x14141408)` | `rgba(0xffffff0b)` | `secondary_hover`, `accent`, `list_hover`, `table_hover` |
| `primary_hover` | `#27272a` | `#d4d4d8` | `primary_hover`, `primary_active` |
| `success` | `#15803d` | `#4ade80` | `success` |
| `warning` | `#b45309` | `#fbbf24` | `warning` |
| `danger` | `#b91c1c` | `#f87171` | `danger` |
| `info` | `#1d4ed8` | `#60a5fa` | `info` |

`apply_appearance(appearance, cx)` maps `Dark` to `ThemeMode::Dark`; `Light` and `System` both map to `ThemeMode::Light` (no OS dark-mode detection). It sets `font_size = 13.5px`, `radius = 6px`, `radius_lg = 10px`, and `shadow = true`.

Other helpers: `is_dark(cx)`, `subtle_shadow()` (two shadows: `0 4px 12px rgba(0,0,0,0x08)` and `0 1px 2px rgba(0,0,0,0x0c)`), and `transparent_color()`.

### Iconography (`src/icons.rs`, 184 lines)

- `FileIconTone` has 8 variants (`Neutral`, `Systems`, `Script`, `Config`, `Docs`, `Shell`, `Test`, `Git`) resolved against `cx.theme()`.
- `file_icon_for(path)` lowercases the basename and matches in order: test files (`.test.`, `.spec.`, `_test.rs`, `_test.go`), `.git*` / `codeowners`, manifests (`cargo.toml`, `cargo.lock`, `package.json`, `tsconfig.json`, `bun.lock`, `bun.lockb`, `clippy.toml`, `.rustfmt.toml`), `.env*` / `.key` / `.pem`, docs (`agents.md`, `claude.md`, `skill.md`), extension groups, and fallback `IconName::File`.
- Also exports `tool_category_icon`, `tool_status_icon`, `tool_status_color`, `agent_state_icon`, and `agent_state_color`.

### Motion and formatters (`src/motion.rs`, 184 lines)

- Constants: `REVEAL_DURATION = 180 ms`, `PULSE_DURATION = 1400 ms`.
- Elements: `pulse_dot` (opacity `0.32..1.0`), `live_beacon` (12px halo, 6px dot, 1600 ms ease-in-out), `agent_state_pill` (22px tall; `Spinner` + 1800 ms `ShimmerText` when active, `pulse_dot` when inactive), and `fade_reveal` (180 ms `ease_out_quint`, opacity `0.2..1.0`).
- Formatters: `format_duration_ms` (`42ms`, `1.8s`, `2m 04s`) and `format_tokens` (`840`, `12.4k`, `12k`, `1.2M`).
