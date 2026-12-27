# Protocol and theme (`openagent-protocol`, `openagent-theme`)

Lookup reference for the two foundational non-runtime Tier 3 crates: `crates/openagent-protocol/` and `crates/openagent-theme/`. File, line, and test counts are intentionally omitted here; use the snippet in [`development/guardrails-and-testing.md`](../development/guardrails-and-testing.md) for current values.

## `openagent-protocol`

Leaf crate depending only on `serde`, `serde_json`, and `sha2`. Public structs use `#[serde(rename_all = "camelCase")]`, and most public enums use `#[non_exhaustive]`.

### Typed IDs (`src/ids.rs`)

All 10 `define_id!` string newtypes: `SessionId`, `WorkspaceId`, `ProviderId`, `MessageId`, `PermissionId`, `ToolCallId`, `CheckpointId`, `SubagentId`, `AutomationId`, `HookId`.

### Domain models (`src/models.rs`)

Includes `BearerToken`, `ProviderSaveRequest`, `AuthHeaderMode`, `ProviderConnection`, `ModelConfig`, `Workspace`, `Session`, `ExecutionEnv`, `MessageRole`, `ChatMessage`, `PlanStep`, `PlanStatus`, `ToolCallCategory` (11 variants), `ToolStatus` (6 variants), `ToolCallRecord`, `PermissionDecision`, `PermissionRequest`, `BuiltinToolInfo`, `McpTransportKind`, `McpConnectionState`, `McpToolInfo`, `McpServerConfig` (extended with `headers`, `secret_env_refs`, `plugin_id`, `default_policy`, `cached_tools`), `McpServerStatus` (extended with `protocol_version`, `plugin_id`), `SkillInfo` (extended with `mode`, `plugin_id`, `license`, `compatibility`, `metadata`, `allowed_tools`, `has_scripts`, `has_references`, `has_assets`), `HookTrigger`, `HookConfig` (extended with `plugin_id`), `HookExecutionRecord`, `SessionCheckpoint`, `SubagentMode`, `SubagentStatus`, `SubagentRecord`, `RunUsage`, `SessionUsage`, `AutomationKind`, `AutomationTask`, `ContextMetrics`, `UsageSummary`, git/file structs, and `AppBootstrap`.

All newly added extension fields carry `#[serde(default)]` so legacy `store.json` files deserialize without migration errors.

### Extension types (`src/extensions.rs`)

- `PluginSource`: `Local { path }`, `Git { url, git_ref }`, `Catalog { catalog_id }`, `OpenAiMarketplace { repo_url, plugin_name }`.
- `ToolApprovalDefault`: `Ask` (default), `Allow`, `Deny`.
- `PluginPermissionPolicy`: `default_mcp_policy`, `allowed_tools`, `denied_tools`, `allow_network`, `allow_shell_hooks` (default `false`).
- `CredentialSpec`: `env_var`, `label`, `description`, `required`, `secret`.
- `SkillMode`: `Auto` (default), `Pinned`, `Disabled`.
- `PluginMcpSpec`, `PluginManifest`, `InstalledPlugin`, `PluginCatalogEntry`, `OpenAiMarketplaceEntry`, `PrerequisiteStatus`.

### Settings and navigation (`src/settings.rs`)

- `SettingsSection` (`ALL` array of **12** variants): `General`, `Appearance`, `Gateway` (`"Providers & Models"`: managed models plus optional BYOK), `Permissions`, `Environment`, `Mcp` (`"Plugins & MCP"`), `OpenAiPlugins` (`"OpenAI Plugins"`), `Skills` (`"Skills"`), `Hooks`, `Memory` (`"Memory (AGENTS.md)"`), `Shortcuts`, `About`.
- Other enums: `ThemeAppearance`, `MotionPreference` (`Full` default, `Reduced`, `Off`; lowercase serde), `PermissionMode`, `EffortLevel`, `InspectorView` (11 variants), `DiffViewMode`, `HarnessMode`.
- Config structs: `ContextManagementConfig`, `FreehandConfig`, `GatewaySettings`, `AppSettings`. `AppSettings.motion` persists the appearance motion preference and defaults to `MotionPreference::Full` for legacy stores.

### Stream contract (`src/stream.rs`)

Defines `AgentExecutionState` (12 variants), `StreamEventKind` (21 variants), `StreamEvent`, and `parse_sse_line()`.

## `openagent-theme`

Sole owner of raw hex and RGBA color literals, brand assets, iconography, design tokens, and motion primitives (`src/lib.rs`, `src/icons.rs`, `src/motion.rs`, `src/motion_system.rs`, `src/reveal.rs`, `src/skeleton.rs`, `src/timer.rs`, `src/verbs.rs`).

- `OpenAgentAssets` serves `OPENAGENT_MARK_PATH` and delegates other icons to `gpui_kit::assets::AllAssets`.
- `apply_appearance(appearance, cx)` maps `Dark` to `ThemeMode::Dark`, while `Light` and `System` both map to `ThemeMode::Light`.
- `icons.rs` exports `FileIconTone`, `file_icon_for`, `tool_category_icon`, `tool_status_icon`, `tool_status_color`, `agent_state_icon`, and `agent_state_color`.
- `motion.rs` exports `MotionDiv`, `motion_div`, `motion_fade_up`, `motion_slide_x`, `motion_spring_in`, `pulse_dot`, `live_beacon`, `agent_state_pill`, `fade_reveal`, `fade_reveal_delayed`, `fade_reveal_staggered`, `format_duration_ms`, and `format_tokens`.
- `motion_system.rs` exports the central motion system: duration tiers (`MICRO_DURATION`, `COMPONENT_DURATION`, `PANEL_DURATION`, `PAGE_DURATION`, `CINEMATIC_DURATION`), stagger steps, `MotionDuration`, `EasingPreset`, spring presets, the process-wide `set_motion_preference` / `motion_preference` state, `motion_stagger`, `motion_duration`, `ambient_animation`, and the interruptible `MotionPresence` state machine. Native primitives resolve timing, slides, springs, and loop behavior through this module, so `Reduced` collapses durations to micro opacity-only fades and disables loops, while `Off` resolves durations to zero and renders static UI.
- `skeleton.rs` exports `Skeleton`, `SkeletonShape`, and `skeleton_line_width` wrapping `gpui_kit::component::skeleton::Skeleton`.
- `timer.rs` exports `ElapsedClock`, `ElapsedTimer`, and `format_elapsed` (automatically pausing while `AgentExecutionState::ToolPendingApproval`).
- `reveal.rs` exports `TextReveal`, `TextRevealState`, and `REVEAL_CHUNK_FADE` for append-only progressive reveal.
- `verbs.rs` exports `VerbCycler`, `VerbPack`, `VERB_CYCLE_INTERVAL`, `deterministic_verb_order`, and `select_verb`.
