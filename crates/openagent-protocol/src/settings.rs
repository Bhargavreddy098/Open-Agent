//! Settings and UI navigation enums shared across openagent crates.

use crate::ids::ProviderId;
use serde::{Deserialize, Serialize};

/// Visual theme preference matching the `OpenAI` monochromatic light/dark system.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum ThemeAppearance {
    /// Light "research lab notebook at noon" theme.
    #[default]
    Light,
    /// Inverted monochromatic dark theme.
    Dark,
    /// Follow operating system preference.
    System,
}

impl ThemeAppearance {
    /// Returns the toggled counterpart between light and dark.
    #[must_use]
    pub const fn toggled(self) -> Self {
        match self {
            Self::Dark => Self::Light,
            Self::Light | Self::System => Self::Dark,
        }
    }

    /// Returns a human-readable label for display.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Light => "Light",
            Self::Dark => "Dark",
            Self::System => "System",
        }
    }
}

/// Motion preference controlling native GPUI transitions and the bundled web motion stage.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum MotionPreference {
    /// Full motion: transitions, ambient loops, 3D stage, GSAP timelines, and Lenis smoothing.
    #[default]
    Full,
    /// Reduced motion: short opacity-only transitions, no ambient loops or camera motion.
    Reduced,
    /// Motion off: immediate state changes and a static fallback for animated surfaces.
    Off,
}

impl MotionPreference {
    /// Returns the user-facing label for the Appearance settings selector.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Full => "Full",
            Self::Reduced => "Reduced",
            Self::Off => "Off",
        }
    }

    /// Returns the persisted lowercase settings value used by the web stage IPC bridge.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::Reduced => "reduced",
            Self::Off => "off",
        }
    }

    /// Returns whether ambient loops (pulses, shimmer, beacon rings) may run.
    pub const fn allows_loops(self) -> bool {
        matches!(self, Self::Full)
    }
}

/// Tool execution approval strategy enforced by the backend.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum PermissionMode {
    /// Prompt before edits and shell commands.
    #[default]
    Ask,
    /// Auto-approve file edits and prompt before shell commands.
    AcceptEdits,
    /// Readonly planning and exploration mode.
    Plan,
    /// Auto-approve safe edits and test commands.
    Auto,
    /// Execute tools without prompting when explicitly enabled.
    Bypass,
}

impl PermissionMode {
    /// Returns the concise label shown in composer and settings controls.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Ask => "Ask before edits",
            Self::AcceptEdits => "Accept edits",
            Self::Plan => "Plan mode",
            Self::Auto => "Auto mode",
            Self::Bypass => "Bypass permissions",
        }
    }
}

/// Reasoning effort hint passed to the backend model runtime.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum EffortLevel {
    /// Minimal reasoning latency.
    Low,
    /// Balanced reasoning depth.
    #[default]
    Medium,
    /// Deep multi-step reasoning.
    High,
}

impl EffortLevel {
    /// Returns the human-readable label for display.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Low => "Low",
            Self::Medium => "Medium",
            Self::High => "High",
        }
    }
}

/// Active view inside the right-side inspector panel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum InspectorView {
    /// Rearranged hub overview matching the reference layout.
    #[default]
    Overview,
    /// Git diff inspector.
    Changes,
    /// Pull-request and branch review summary.
    Review,
    /// Git worktrees manager.
    Worktrees,
    /// Session checkpoints and rollback.
    Checkpoints,
    /// Saved workspace automations and quick commands.
    Automations,
    /// Workspace file explorer.
    Files,
    /// File editor.
    Editor,
    /// Integrated terminal.
    Terminal,
    /// Embedded browser preview.
    Preview,
    /// Inline quick side question panel.
    SideQuestion,
}

impl InspectorView {
    /// Returns the header title for sub-views.
    pub const fn title(self) -> &'static str {
        match self {
            Self::Overview => "Overview",
            Self::Changes | Self::Review => "Review",
            Self::Worktrees => "Worktrees",
            Self::Checkpoints => "Checkpoints",
            Self::Automations => "Automations",
            Self::Files | Self::Editor => "Open File",
            Self::Terminal => "Terminal",
            Self::Preview => "Browser",
            Self::SideQuestion => "Side Question",
        }
    }
}

/// Navigation sections in the Settings screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum SettingsSection {
    /// General workflow defaults.
    #[default]
    General,
    /// Theme and typography scale.
    Appearance,
    /// Providers and models configuration.
    Gateway,
    /// Tool approval rules.
    Permissions,
    /// Shell executable and environment variables.
    Environment,
    /// Unified plugins and MCP servers hub.
    Mcp,
    /// Official `OpenAI` plugins marketplace (`openai/plugins`).
    OpenAiPlugins,
    /// Reusable Agent Skills (`SKILL.md`).
    Skills,
    /// Lifecycle hooks.
    Hooks,
    /// Persistent global and project memory (AGENTS.md).
    Memory,
    /// Keyboard shortcut reference.
    Shortcuts,
    /// Application version and storage paths.
    About,
}

impl SettingsSection {
    /// Ordered list of all settings sections rendered in the navigation sidebar.
    pub const ALL: &'static [Self] = &[
        Self::General,
        Self::Appearance,
        Self::Gateway,
        Self::Permissions,
        Self::Environment,
        Self::Mcp,
        Self::OpenAiPlugins,
        Self::Skills,
        Self::Hooks,
        Self::Memory,
        Self::Shortcuts,
        Self::About,
    ];

    /// Returns the sidebar label for this section.
    pub const fn label(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Appearance => "Appearance",
            Self::Gateway => "Providers & Models",
            Self::Permissions => "Permissions",
            Self::Environment => "Environment",
            Self::Mcp => "Plugins & MCP",
            Self::OpenAiPlugins => "OpenAI Plugins",
            Self::Skills => "Skills",
            Self::Hooks => "Hooks",
            Self::Memory => "Memory (AGENTS.md)",
            Self::Shortcuts => "Keyboard shortcuts",
            Self::About => "About",
        }
    }
}

/// Layout mode for rendering git diffs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum DiffViewMode {
    /// Single-column unified diff.
    #[default]
    Unified,
    /// Two-column side-by-side diff.
    Split,
}

/// Active harness execution mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum HarnessMode {
    /// Standard guarded agent loop.
    #[default]
    Standard,
    /// FREEHAND editable-memory loop.
    Freehand,
}

impl HarnessMode {
    /// Returns the concise display label for the mode.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Standard => "Standard",
            Self::Freehand => "FREEHAND",
        }
    }
}

/// Configuration for automatic context-window compaction guards.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextManagementConfig {
    /// Whether emergency automatic compaction triggers before overflowing the context window.
    #[serde(default = "default_true")]
    pub emergency_compact_enabled: bool,
    /// Context utilization fraction (`0.0..=1.0`) that triggers emergency compaction.
    #[serde(default = "default_emergency_compact_threshold")]
    pub emergency_compact_threshold: f32,
}

const fn default_emergency_compact_threshold() -> f32 {
    0.95
}

impl Default for ContextManagementConfig {
    fn default() -> Self {
        Self {
            emergency_compact_enabled: true,
            emergency_compact_threshold: default_emergency_compact_threshold(),
        }
    }
}

/// Configuration for FREEHAND direct host execution, budgets, and pricing.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FreehandConfig {
    /// Default bash tool timeout in seconds.
    #[serde(default = "default_freehand_timeout")]
    pub default_timeout_secs: u64,
    /// Hard session token budget ceiling.
    #[serde(default = "default_max_session_tokens")]
    pub max_session_tokens: u64,
    /// Optional hard session cost ceiling in USD.
    #[serde(default)]
    pub max_cost_usd: Option<f64>,
    /// Input token price per million tokens in USD.
    #[serde(default)]
    pub input_usd_per_mtok: f64,
    /// Cached input token price per million tokens in USD.
    #[serde(default)]
    pub cached_input_usd_per_mtok: f64,
    /// Output token price per million tokens in USD.
    #[serde(default)]
    pub output_usd_per_mtok: f64,
    /// OOM-safety cap for captured bash output bytes.
    #[serde(default = "default_max_output_bytes")]
    pub max_output_bytes: usize,
    /// Context-window compaction threshold settings.
    #[serde(default)]
    pub context_management: ContextManagementConfig,
    /// Maximum characters of one bash or MCP tool result sent into the model
    /// transcript. Head and tail are kept around an explicit truncation marker.
    /// `0` disables the cap. The UI preview path is unaffected.
    #[serde(default = "default_max_tool_result_chars")]
    pub max_tool_result_chars: usize,
    /// Safety cap for autonomous agent loop iterations within one run,
    /// mirroring the `AppSettings::max_agent_turns` guard of the same name.
    /// `0` disables the guard.
    #[serde(default = "default_max_turns")]
    pub max_agent_turns: u16,
    /// Maximum consecutive failed tool calls tolerated in one run before the
    /// loop aborts, mirroring `AppSettings::max_consecutive_tool_failures`.
    /// `0` disables the guard.
    #[serde(default = "default_max_consecutive_tool_failures")]
    pub max_consecutive_tool_failures: u32,
    /// Maximum consecutive identical tool calls tolerated in one run before the
    /// loop aborts, mirroring `AppSettings::max_repeated_tool_calls`. The guard
    /// stops the loop when the count exceeds this value, so the configured
    /// number of identical calls in a row is still allowed. `0` disables it.
    #[serde(default = "default_max_repeated_tool_calls")]
    pub max_repeated_tool_calls: u32,
    /// Maximum cumulative prompt plus completion tokens for one agent turn,
    /// mirroring `AppSettings::max_turn_tokens`. `0` disables the guard.
    #[serde(default = "default_max_turn_tokens")]
    pub max_turn_tokens: u64,
    /// Optional wall-clock timebox for one agent turn in seconds, mirroring
    /// `AppSettings::turn_timeout_secs`. `None` disables the guard.
    #[serde(default = "default_turn_timeout_secs")]
    pub turn_timeout_secs: Option<u64>,
    /// Stream stall watchdog: abort a streaming provider response when no SSE
    /// data arrives for this many seconds. Replaces the removed total request
    /// timeout so long responses are not cut off mid-stream.
    #[serde(default = "default_stream_stall_timeout_secs")]
    pub stream_stall_timeout_secs: u64,
    /// Optional reasoning effort hint sent to the provider as `reasoning_effort`.
    /// When `None` the field is omitted entirely so providers that reject it
    /// keep working.
    #[serde(default)]
    pub reasoning_effort: Option<EffortLevel>,
}

const fn default_freehand_timeout() -> u64 {
    120
}

const fn default_max_session_tokens() -> u64 {
    1_000_000
}

const fn default_max_output_bytes() -> usize {
    512 * 1024
}

const fn default_max_tool_result_chars() -> usize {
    16_000
}

const fn default_stream_stall_timeout_secs() -> u64 {
    180
}

impl Default for FreehandConfig {
    fn default() -> Self {
        Self {
            default_timeout_secs: default_freehand_timeout(),
            max_session_tokens: default_max_session_tokens(),
            max_cost_usd: None,
            input_usd_per_mtok: 0.0,
            cached_input_usd_per_mtok: 0.0,
            output_usd_per_mtok: 0.0,
            max_output_bytes: default_max_output_bytes(),
            context_management: ContextManagementConfig::default(),
            max_tool_result_chars: default_max_tool_result_chars(),
            max_agent_turns: default_max_turns(),
            max_consecutive_tool_failures: default_max_consecutive_tool_failures(),
            max_repeated_tool_calls: default_max_repeated_tool_calls(),
            max_turn_tokens: default_max_turn_tokens(),
            turn_timeout_secs: default_turn_timeout_secs(),
            stream_stall_timeout_secs: default_stream_stall_timeout_secs(),
            reasoning_effort: None,
        }
    }
}

/// Explicit `(provider_id, model_id)` target used in fallback routing chains.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelRouteTarget {
    /// Owning provider identifier.
    pub provider_id: ProviderId,
    /// Model identifier served by that provider.
    pub model_id: String,
}

impl ModelRouteTarget {
    /// Creates a new route target.
    pub fn new(provider_id: ProviderId, model_id: impl Into<String>) -> Self {
        Self {
            provider_id,
            model_id: model_id.into(),
        }
    }
}

/// Reason a pre-delta request failed over to the next fallback route target.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum FallbackReason {
    /// Provider returned HTTP 429 rate-limit response.
    RateLimited,
    /// Provider returned HTTP 5xx server error.
    ServerError,
    /// TCP/DNS/TLS connection failure before any bytes were streamed.
    ConnectError,
    /// Missing credential or HTTP 401/403 authentication failure.
    AuthOrMissingKey,
    /// Model not found or unavailable (HTTP 404/410).
    ModelUnavailable,
    /// Request timed out before any content delta arrived.
    Timeout,
}

impl FallbackReason {
    /// Human-readable short label for UI notices.
    pub const fn label(self) -> &'static str {
        match self {
            Self::RateLimited => "rate limited",
            Self::ServerError => "server error",
            Self::ConnectError => "connection error",
            Self::AuthOrMissingKey => "missing or rejected credentials",
            Self::ModelUnavailable => "model unavailable",
            Self::Timeout => "request timed out",
        }
    }
}

/// Capability-gated generation parameter defaults applied to provider requests.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GenerationParams {
    /// Optional sampling temperature (`0.0..=2.0`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f32>,
    /// Optional nucleus sampling mass (`0.0..=1.0`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_p: Option<f32>,
    /// Optional maximum generated output tokens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<u64>,
    /// Optional reasoning effort hint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<EffortLevel>,
    /// Optional custom stop sequences (max 16 non-empty entries).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stop_sequences: Vec<String>,
}

impl GenerationParams {
    /// Returns a copy with non-finite values dropped and bounded ranges clamped.
    #[must_use]
    pub fn validated(&self) -> Self {
        let temperature = self
            .temperature
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 2.0));
        let top_p = self
            .top_p
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 1.0));
        let max_output_tokens = self.max_output_tokens.filter(|v| *v > 0);
        let stop_sequences = self
            .stop_sequences
            .iter()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .take(16)
            .map(str::to_owned)
            .collect();
        Self {
            temperature,
            top_p,
            max_output_tokens,
            reasoning_effort: self.reasoning_effort,
            stop_sequences,
        }
    }
}

/// Gateway runtime settings mirrored from the backend SQLite store.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct GatewaySettings {
    /// Configured gateway base URL.
    pub url: String,
    /// Default model identifier.
    #[serde(default)]
    pub default_model: String,
    /// Stable default provider identifier, when one is recorded.
    #[serde(default)]
    pub default_provider_id: Option<ProviderId>,
    /// Request timeout in milliseconds.
    #[serde(default = "default_timeout_ms")]
    pub timeout_ms: u64,
    /// Maximum retry attempts on transient transport errors.
    #[serde(default = "default_max_retries")]
    pub max_retries: u32,
    /// Maximum context window size in tokens.
    #[serde(default = "default_context_limit")]
    pub context_window_limit: u32,
    /// Whether to stream reasoning blocks.
    #[serde(default = "default_true")]
    pub stream_reasoning: bool,
    /// Whether to enable parallel readonly tool execution.
    #[serde(default = "default_true")]
    pub enable_parallel_tool_calls: bool,
    /// Ordered fallback targets tried only on pre-delta failure.
    #[serde(default)]
    pub fallback_chain: Vec<ModelRouteTarget>,
    /// Default generation parameters gated by model capabilities.
    #[serde(default)]
    pub generation_defaults: GenerationParams,
}

const fn default_timeout_ms() -> u64 {
    120_000
}

const fn default_max_retries() -> u32 {
    2
}

const fn default_context_limit() -> u32 {
    128_000
}

const fn default_true() -> bool {
    true
}

impl Default for GatewaySettings {
    fn default() -> Self {
        Self {
            url: "http://127.0.0.1:8080/v1".to_owned(),
            default_model: String::new(),
            default_provider_id: None,
            timeout_ms: default_timeout_ms(),
            max_retries: default_max_retries(),
            context_window_limit: default_context_limit(),
            stream_reasoning: true,
            enable_parallel_tool_calls: true,
            fallback_chain: Vec::new(),
            generation_defaults: GenerationParams::default(),
        }
    }
}

/// Application settings persisted by the backend.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct AppSettings {
    /// Active light/dark/system theme preference.
    #[serde(default)]
    pub theme: ThemeAppearance,
    /// Motion and animation preference for native and web surfaces.
    #[serde(default)]
    pub motion: MotionPreference,
    /// Base UI font size in points.
    #[serde(default = "default_font_size")]
    pub font_size: u16,
    /// Code and terminal font size in points.
    #[serde(default = "default_code_font_size")]
    pub code_font_size: u16,
    /// Whether the left sidebar is collapsed.
    #[serde(default)]
    pub sidebar_collapsed: bool,
    /// Whether the right inspector panel is open.
    #[serde(default = "default_true")]
    pub inspector_open: bool,
    /// Default model identifier.
    #[serde(default)]
    pub default_model: String,
    /// Default permission approval mode.
    #[serde(default)]
    pub default_permission_mode: PermissionMode,
    /// Default reasoning effort level.
    #[serde(default)]
    pub default_effort: EffortLevel,
    /// Explicit opt-in flag for bypass permission mode.
    #[serde(default)]
    pub bypass_enabled: bool,
    /// Gateway configuration.
    #[serde(default)]
    pub gateway: GatewaySettings,
    /// Active harness execution mode.
    #[serde(default)]
    pub harness_mode: HarnessMode,
    /// FREEHAND direct execution, budget, and pricing configuration.
    #[serde(default)]
    pub freehand: FreehandConfig,
    /// Safety cap for autonomous agent turns.
    #[serde(default = "default_max_turns")]
    pub max_agent_turns: u16,
    /// Maximum consecutive tool failures before aborting the turn.
    #[serde(default = "default_max_consecutive_tool_failures")]
    pub max_consecutive_tool_failures: u32,
    /// Maximum consecutive identical tool calls before aborting the turn.
    #[serde(default = "default_max_repeated_tool_calls")]
    pub max_repeated_tool_calls: u32,
    /// Maximum cumulative prompt plus completion tokens across one turn.
    #[serde(default = "default_max_turn_tokens")]
    pub max_turn_tokens: u64,
    /// Optional wall-clock timebox for one turn in seconds.
    #[serde(default = "default_turn_timeout_secs")]
    pub turn_timeout_secs: Option<u64>,
    /// Whether Enter submits messages directly.
    #[serde(default = "default_true")]
    pub send_on_enter: bool,
    /// Whether transcripts auto-scroll while streaming.
    #[serde(default = "default_true")]
    pub auto_scroll: bool,
    /// Extra instructions appended to the system prompt.
    #[serde(default)]
    pub system_prompt_extra: String,
    /// Default shell executable path.
    #[serde(default)]
    pub default_shell: String,
    /// Persistent global memory text.
    #[serde(default)]
    pub global_memory: String,
    /// Diff rendering mode.
    #[serde(default)]
    pub diff_view_mode: DiffViewMode,
    /// Whether to display the compact bottom status bar.
    #[serde(default = "default_true")]
    pub show_status_bar: bool,
    /// Whether to use compact developer-tool density.
    #[serde(default)]
    pub compact_density: bool,
}

const fn default_font_size() -> u16 {
    14
}

const fn default_code_font_size() -> u16 {
    13
}

const fn default_max_turns() -> u16 {
    20
}

const fn default_max_consecutive_tool_failures() -> u32 {
    3
}

const fn default_max_repeated_tool_calls() -> u32 {
    2
}

const fn default_max_turn_tokens() -> u64 {
    200_000
}

#[allow(clippy::unnecessary_wraps)]
const fn default_turn_timeout_secs() -> Option<u64> {
    Some(300)
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme: ThemeAppearance::Light,
            motion: MotionPreference::Full,
            font_size: default_font_size(),
            code_font_size: default_code_font_size(),
            sidebar_collapsed: false,
            inspector_open: true,
            default_model: String::new(),
            default_permission_mode: PermissionMode::Ask,
            default_effort: EffortLevel::Medium,
            bypass_enabled: false,
            gateway: GatewaySettings::default(),
            harness_mode: HarnessMode::Standard,
            freehand: FreehandConfig::default(),
            max_agent_turns: default_max_turns(),
            max_consecutive_tool_failures: default_max_consecutive_tool_failures(),
            max_repeated_tool_calls: default_max_repeated_tool_calls(),
            max_turn_tokens: default_max_turn_tokens(),
            turn_timeout_secs: default_turn_timeout_secs(),
            send_on_enter: true,
            auto_scroll: true,
            system_prompt_extra: String::new(),
            default_shell: String::new(),
            global_memory: String::new(),
            diff_view_mode: DiffViewMode::Unified,
            show_status_bar: true,
            compact_density: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn motion_preference_round_trips_and_defaults_to_full() -> Result<(), String> {
        let settings = AppSettings::default();
        assert_eq!(settings.motion, MotionPreference::Full);
        assert_eq!(settings.motion.label(), "Full");
        assert!(settings.motion.allows_loops());

        let mut reduced = settings.clone();
        reduced.motion = MotionPreference::Reduced;
        let json = serde_json::to_string(&reduced).map_err(|err| err.to_string())?;
        assert!(json.contains("\"motion\":\"reduced\""));
        let parsed: AppSettings = serde_json::from_str(&json).map_err(|err| err.to_string())?;
        assert_eq!(parsed.motion, MotionPreference::Reduced);
        assert_eq!(MotionPreference::Off.as_str(), "off");

        let legacy: AppSettings = serde_json::from_str("{}").map_err(|err| err.to_string())?;
        assert_eq!(legacy.motion, MotionPreference::Full);
        Ok(())
    }
}
