//! Gateway and top-level application settings.

use super::appearance::{
    DiffViewMode, EffortLevel, HarnessMode, MotionPreference, PermissionMode, ThemeAppearance,
};
use super::freehand::{FreehandConfig, GenerationParams, ModelRouteTarget};
use crate::ids::ProviderId;
use serde::{Deserialize, Serialize};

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

pub(super) const fn default_true() -> bool {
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
/// Top-level persisted application settings.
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

pub(super) const fn default_max_turns() -> u16 {
    20
}

pub(super) const fn default_max_consecutive_tool_failures() -> u32 {
    3
}

pub(super) const fn default_max_repeated_tool_calls() -> u32 {
    2
}

pub(super) const fn default_max_turn_tokens() -> u64 {
    200_000
}

#[allow(clippy::unnecessary_wraps)]
pub(super) const fn default_turn_timeout_secs() -> Option<u64> {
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
