//! Multi-section settings screen matching Electron's `SettingsView.tsx` 1:1
//! with live provider saving, OpenRouter/DeepSeek preset, model discovery, and permissions.

mod about;
mod environment;
mod gateway;
mod general;
mod hooks;
mod init;
mod memory;
mod models;
mod permissions;
mod providers;
mod setters;
mod shell;
mod widgets;

use gpui_kit::component::input::{InputState, TextareaState};
use gpui_kit::component::v_flex;
use gpui_kit::{Context, Entity, IntoElement, ParentElement as _, Styled as _, Subscription};
use openagent_protocol::messages::ApiKind;
use openagent_protocol::{
    AppSettings, AuthHeaderMode, BuiltinToolInfo, HookConfig, McpServerConfig, McpServerStatus,
    ModelConfig, ProviderConnection, ProviderSourceKind, SettingsSection, SkillInfo, UsageSummary,
};
use widgets::{
    BackCallback, MemorySaveCallback, ModelTargetCallback, MotionCallback, SaveProviderCallback,
    SaveProviderRequestCallback, SettingsCallback, StrCallback, ThemeCallback,
};

pub(super) const SETTINGS_GROUPS: &[(&str, &[SettingsSection])] = &[
    (
        "Personal",
        &[
            SettingsSection::General,
            SettingsSection::Appearance,
            SettingsSection::Shortcuts,
        ],
    ),
    (
        "Workspace",
        &[
            SettingsSection::Gateway,
            SettingsSection::Permissions,
            SettingsSection::Environment,
            SettingsSection::Memory,
        ],
    ),
    (
        "Extensions",
        &[
            SettingsSection::Mcp,
            SettingsSection::OpenAiPlugins,
            SettingsSection::Skills,
            SettingsSection::Hooks,
        ],
    ),
    ("System", &[SettingsSection::About]),
];

pub(super) const SHORTCUTS: &[(&str, &str)] = &[
    ("Ctrl + K", "Open command palette & session switcher"),
    ("Ctrl + N", "Start a new session"),
    ("Ctrl + B", "Toggle left sidebar"),
    ("Ctrl + J", "Toggle right inspector panel"),
    ("Ctrl + ,", "Open Settings"),
    ("Enter", "Send message (Shift+Enter for newline)"),
    ("Esc", "Close modal, palette, or dropdown"),
];

/// Stateful Settings view owning provider form inputs, models, permissions, and active section state.
pub struct SettingsView {
    pub(super) active_section: SettingsSection,
    pub(super) search_input: Entity<InputState>,
    pub(super) search_query: String,
    pub(super) settings: AppSettings,
    pub(super) providers: Vec<ProviderConnection>,
    pub(super) detected_env_vars: Vec<String>,
    pub(super) models: Vec<ModelConfig>,
    pub(super) allow_rules: Vec<String>,
    pub(super) deny_rules: Vec<String>,
    pub(super) trusted_workspaces: Vec<String>,
    pub(super) tools: Vec<BuiltinToolInfo>,
    pub(crate) mcp_servers: Vec<McpServerConfig>,
    pub(crate) mcp_statuses: Vec<McpServerStatus>,
    pub(crate) skills: Vec<SkillInfo>,
    pub(super) hooks: Vec<HookConfig>,
    pub(crate) extensions: crate::extensions_view::ExtensionsState,
    pub(super) workspace_agents_md: String,
    pub(super) project_memory_dirty: bool,
    pub(super) rg_available: bool,
    pub(super) shell_label: String,
    pub(super) usage: UsageSummary,
    pub(super) db_path: String,
    pub(super) app_version: String,
    pub(super) keychain_active: bool,
    pub(super) credential_warning: Option<String>,
    pub(super) provider_status: Option<String>,
    pub(super) managed_status: Option<String>,
    pub(super) managed_available: bool,
    pub(crate) mcp_status_msg: Option<String>,
    pub(super) memory_status_msg: Option<String>,
    pub(super) fetching_models: bool,
    pub(super) model_filter: String,
    pub(super) provider_name: Entity<InputState>,
    pub(super) provider_base_url: Entity<InputState>,
    pub(super) provider_api_key: Entity<InputState>,
    pub(super) provider_api_kind: ApiKind,
    pub(super) provider_source_kind: ProviderSourceKind,
    pub(super) provider_auth_mode: AuthHeaderMode,
    pub(super) provider_preset: Option<String>,
    pub(super) model_search_input: Entity<InputState>,
    pub(super) gw_timeout_input: Entity<InputState>,
    pub(super) gw_max_retries_input: Entity<InputState>,
    pub(super) gw_context_limit_input: Entity<InputState>,
    pub(crate) mcp_name_input: Entity<InputState>,
    pub(crate) mcp_command_input: Entity<InputState>,
    pub(crate) mcp_args_input: Entity<InputState>,
    pub(super) hook_name_input: Entity<InputState>,
    pub(super) hook_command_input: Entity<InputState>,
    pub(super) hook_matcher_input: Entity<InputState>,
    pub(super) global_memory_input: Entity<TextareaState>,
    pub(super) project_memory_input: Entity<TextareaState>,
    pub(super) freehand_timeout_input: Entity<InputState>,
    pub(super) freehand_max_tokens_input: Entity<InputState>,
    pub(super) freehand_max_cost_input: Entity<InputState>,
    pub(super) freehand_input_price_input: Entity<InputState>,
    pub(super) freehand_cached_price_input: Entity<InputState>,
    pub(super) freehand_output_price_input: Entity<InputState>,
    pub(super) freehand_max_output_input: Entity<InputState>,
    pub(super) on_back: Option<BackCallback>,
    pub(super) on_theme_change: Option<ThemeCallback>,
    pub(super) on_motion_change: Option<MotionCallback>,
    pub(super) on_save_provider: Option<SaveProviderCallback>,
    pub(super) on_save_provider_request: Option<SaveProviderRequestCallback>,
    pub(super) on_delete_provider: Option<StrCallback>,
    pub(super) on_fetch_models: Option<StrCallback>,
    pub(super) on_select_model: Option<StrCallback>,
    pub(super) on_select_model_target: Option<ModelTargetCallback>,
    pub(super) on_settings_change: Option<SettingsCallback>,
    pub(super) on_remove_allow_rule: Option<StrCallback>,
    pub(super) on_remove_deny_rule: Option<StrCallback>,
    pub(super) on_revoke_trust: Option<StrCallback>,
    pub(crate) on_add_mcp: Option<SaveProviderCallback>,
    pub(crate) on_probe_mcp: Option<StrCallback>,
    pub(crate) on_toggle_mcp: Option<StrCallback>,
    pub(crate) on_delete_mcp: Option<StrCallback>,
    pub(crate) on_toggle_skill: Option<StrCallback>,
    pub(crate) on_activate_skill: Option<StrCallback>,
    pub(crate) on_refresh_skills: Option<BackCallback>,
    pub(super) on_add_hook: Option<SaveProviderCallback>,
    pub(super) on_toggle_hook: Option<StrCallback>,
    pub(super) on_delete_hook: Option<StrCallback>,
    pub(super) on_save_memory: Option<MemorySaveCallback>,
    pub(super) _subscriptions: Vec<Subscription>,
}

impl SettingsView {
    pub(super) fn render_section_content(&self, cx: &Context<Self>) -> impl IntoElement {
        match self.active_section {
            SettingsSection::General => self.render_general_section(cx).into_any_element(),
            SettingsSection::Appearance => self.render_appearance_section(cx).into_any_element(),
            SettingsSection::Gateway => self.render_gateway_section(cx).into_any_element(),
            SettingsSection::Permissions => self.render_permissions_section(cx).into_any_element(),
            SettingsSection::Environment => self.render_environment_section(cx).into_any_element(),
            SettingsSection::Shortcuts => Self::render_shortcuts_section(cx).into_any_element(),
            SettingsSection::About => self.render_about_section(cx).into_any_element(),
            SettingsSection::Mcp => self.render_extensions_hub(cx).into_any_element(),
            SettingsSection::OpenAiPlugins => {
                self.render_openai_plugins_section(cx).into_any_element()
            }
            SettingsSection::Skills => self.render_skills_section(cx).into_any_element(),
            SettingsSection::Hooks => self.render_hooks_section(cx).into_any_element(),
            SettingsSection::Memory => self.render_memory_section(cx).into_any_element(),
            _ => v_flex()
                .gap_5()
                .child(Self::section_header("Settings", None, cx))
                .into_any_element(),
        }
    }
}
