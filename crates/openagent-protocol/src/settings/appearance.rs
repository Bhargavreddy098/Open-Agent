//! Theme, motion, permission, effort, and navigation enums.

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
