# Protocol and theme (`openagent-protocol`, `openagent-theme`)

Lookup reference for the two foundational non-runtime Tier 3 crates: `crates/openagent-protocol/` (2,866 lines across 6 files) and `crates/openagent-theme/` (609 lines across 3 files).

## `openagent-protocol`

Leaf crate depending only on `serde` and `serde_json`. Public structs use `#[serde(rename_all = "camelCase")]`, and most public enums use `#[non_exhaustive]`.

### Typed IDs (`src/ids.rs`, 95 lines)

All 10 `define_id!` string newtypes: `SessionId`, `WorkspaceId`, `ProviderId`, `MessageId`, `PermissionId`, `ToolCallId`, `CheckpointId`, `SubagentId`, `AutomationId`, `HookId`.

### Domain models (`src/models.rs`, 1,614 lines, 4 unit tests)

Includes `BearerToken`, `ProviderSaveRequest`, `AuthHeaderMode`, `ProviderConnection`, `ModelConfig`, `Workspace`, `Session`, `ExecutionEnv`, `MessageRole`, `ChatMessage`, `PlanStep`, `PlanStatus`, `ToolCallCategory` (11 variants), `ToolStatus` (6 variants), `ToolCallRecord`, `PermissionDecision`, `PermissionRequest`, `BuiltinToolInfo`, `McpTransportKind`, `McpConnectionState`, `McpToolInfo`, `McpServerConfig` (extended with `headers`, `secret_env_refs`, `plugin_id`, `default_policy`, `cached_tools`), `McpServerStatus` (extended with `protocol_version`, `plugin_id`), `SkillInfo` (extended with `mode`, `plugin_id`, `license`, `compatibility`, `metadata`, `allowed_tools`, `has_scripts`, `has_references`, `has_assets`), `HookTrigger`, `HookConfig` (extended with `plugin_id`), `HookExecutionRecord`, `SessionCheckpoint`, `SubagentMode`, `SubagentStatus`, `SubagentRecord`, `RunUsage`, `SessionUsage`, `AutomationKind`, `AutomationTask`, `ContextMetrics`, `UsageSummary`, git/file structs, and `AppBootstrap`.

All newly added extension fields carry `#[serde(default)]` so legacy `store.json` files deserialize without migration errors.

### Extension types (`src/extensions.rs`, 373 lines)

- `PluginSource`: `Local { path }`, `Git { url, git_ref }`, `Catalog { catalog_id }`, `OpenAiMarketplace { repo_url, plugin_name }`.
- `ToolApprovalDefault`: `Ask` (default), `Allow`, `Deny`.
- `PluginPermissionPolicy`: `default_mcp_policy`, `allowed_tools`, `denied_tools`, `allow_network`, `allow_shell_hooks` (default `false`).
- `CredentialSpec`: `env_var`, `label`, `description`, `required`, `secret`.
- `SkillMode`: `Auto` (default), `Pinned`, `Disabled`.
- `PluginMcpSpec`, `PluginManifest`, `InstalledPlugin`, `PluginCatalogEntry`, `OpenAiMarketplaceEntry`, `PrerequisiteStatus`.

### Settings and navigation (`src/settings.rs`, 523 lines)

- `SettingsSection` (`ALL` array of **12** variants): `General`, `Appearance`, `Gateway` (`"Providers & Models"`), `Permissions`, `Environment`, `Mcp` (`"Plugins & MCP"`), `OpenAiPlugins` (`"OpenAI Plugins"`), `Skills` (`"Skills"`), `Hooks`, `Memory` (`"Memory (AGENTS.md)"`), `Shortcuts`, `About`.
- Other enums: `ThemeAppearance`, `PermissionMode`, `EffortLevel`, `InspectorView` (11 variants), `DiffViewMode`, `HarnessMode`.
- Config structs: `ContextManagementConfig`, `FreehandConfig`, `GatewaySettings`, `AppSettings`.

### Stream contract (`src/stream.rs`, 223 lines, 2 unit tests)

Defines `AgentExecutionState` (12 variants), `StreamEventKind` (21 variants), `StreamEvent`, and `parse_sse_line()`.

## `openagent-theme`

Sole owner of raw hex and RGBA color literals, brand assets, iconography, and motion primitives (`src/lib.rs`, 241 lines; `src/icons.rs`, 184 lines; `src/motion.rs`, 184 lines).

- `OpenAgentAssets` serves `OPENAGENT_MARK_PATH` and delegates other icons to `gpui_kit::assets::AllAssets`.
- `apply_appearance(appearance, cx)` maps `Dark` to `ThemeMode::Dark`, while `Light` and `System` both map to `ThemeMode::Light`.
- `icons.rs` exports `FileIconTone`, `file_icon_for`, `tool_category_icon`, `tool_status_icon`, `tool_status_color`, `agent_state_icon`, and `agent_state_color`.
- `motion.rs` exports `pulse_dot`, `live_beacon`, `agent_state_pill`, `fade_reveal`, `format_duration_ms`, and `format_tokens`.
- `skeleton.rs` exports `Skeleton`, `SkeletonShape`, and `skeleton_line_width` wrapping `gpui_kit::component::skeleton::Skeleton`.
- `timer.rs` exports `ElapsedClock`, `ElapsedTimer`, and `format_elapsed` (automatically pausing while `AgentExecutionState::ToolPendingApproval`).
- `reveal.rs` exports `TextReveal`, `TextRevealState`, and `REVEAL_CHUNK_FADE` for append-only progressive reveal.
- `verbs.rs` exports `VerbCycler`, `VerbPack`, `VERB_CYCLE_INTERVAL`, `deterministic_verb_order`, and `select_verb`.
