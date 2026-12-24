//! Multi-section settings screen matching Electron's `SettingsView.tsx` 1:1
//! with live provider saving, OpenRouter/DeepSeek preset, model discovery, and permissions.

use gpui_kit::assets::IconName;
use gpui_kit::base::InteractiveElementExt as _;
use gpui_kit::component::form::{Field, Form};
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, CursorStyle, ElementId, Entity, FontWeight,
    InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, px,
};
use openagent_protocol::messages::ApiKind;
use openagent_protocol::{
    AppSettings, AuthHeaderMode, BuiltinToolInfo, FreehandConfig, HookConfig, McpServerConfig,
    McpServerStatus, ModelConfig, ModelRouteTarget, MotionPreference, PermissionMode,
    ProviderConnection, ProviderId, ProviderSaveRequest, SettingsSection, SkillInfo,
    ThemeAppearance, UsageSummary,
};
use openagent_theme::{card_shadow, format_tokens, motion_fade_up};
use std::rc::Rc;

const SETTINGS_GROUPS: &[(&str, &[SettingsSection])] = &[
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

const SHORTCUTS: &[(&str, &str)] = &[
    ("Ctrl + K", "Open command palette & session switcher"),
    ("Ctrl + N", "Start a new session"),
    ("Ctrl + B", "Toggle left sidebar"),
    ("Ctrl + J", "Toggle right inspector panel"),
    ("Ctrl + ,", "Open Settings"),
    ("Enter", "Send message (Shift+Enter for newline)"),
    ("Esc", "Close modal, palette, or dropdown"),
];

type BackCallback = Rc<dyn Fn(&mut Window, &mut App)>;
type ThemeCallback = Rc<dyn Fn(ThemeAppearance, &mut Window, &mut App)>;
type MotionCallback = Rc<dyn Fn(MotionPreference, &mut Window, &mut App)>;
type SaveProviderCallback = Rc<dyn Fn(&str, &str, &str, &mut Window, &mut App)>;
type SaveProviderRequestCallback = Rc<dyn Fn(&ProviderSaveRequest, &mut Window, &mut App)>;
type ModelTargetCallback = Rc<dyn Fn(&str, &str, &mut Window, &mut App)>;
type StrCallback = Rc<dyn Fn(&str, &mut Window, &mut App)>;
type SettingsCallback = Rc<dyn Fn(AppSettings, &mut Window, &mut App)>;
type MemorySaveCallback = Rc<dyn Fn(&str, &str, &mut Window, &mut App)>;

fn section_icon(section: SettingsSection) -> IconName {
    match section {
        SettingsSection::General => IconName::SlidersVertical,
        SettingsSection::Appearance => IconName::Palette,
        SettingsSection::Gateway => IconName::Server,
        SettingsSection::Permissions => IconName::Shield,
        SettingsSection::Environment => IconName::Terminal,
        SettingsSection::Mcp => IconName::Plug,
        SettingsSection::OpenAiPlugins => IconName::Globe,
        SettingsSection::Skills => IconName::Sparkles,
        SettingsSection::Hooks => IconName::Webhook,
        SettingsSection::Memory => IconName::BookOpen,
        SettingsSection::Shortcuts => IconName::Keyboard,
        SettingsSection::About | _ => IconName::Info,
    }
}

fn toggle_switch(
    id: impl Into<ElementId>,
    checked: bool,
    cx: &Context<SettingsView>,
    on_toggle: impl Fn(&mut SettingsView, &mut Window, &mut Context<SettingsView>) + 'static,
) -> impl IntoElement {
    let primary = cx.theme().primary;
    let bg = cx.theme().background;
    let muted = cx.theme().muted;

    h_flex()
        .id(id.into())
        .w(px(36.))
        .h(px(20.))
        .p(px(2.))
        .flex_shrink_0()
        .items_center()
        .when(checked, gpui_kit::Styled::justify_end)
        .when(!checked, gpui_kit::Styled::justify_start)
        .rounded_full()
        .bg(if checked { primary } else { muted })
        .cursor(CursorStyle::PointingHand)
        .child(
            div()
                .size(px(16.))
                .rounded_full()
                .bg(bg)
                .shadow(card_shadow()),
        )
        .on_click(cx.listener(move |this, _, window, cx| {
            on_toggle(this, window, cx);
        }))
}

fn input_with_value(
    window: &mut Window,
    cx: &mut Context<SettingsView>,
    value: String,
    placeholder: &'static str,
) -> Entity<InputState> {
    cx.new(|cx| {
        let mut state = InputState::new(window, cx).placeholder(placeholder);
        state.set_value(value, window, cx);
        state
    })
}

fn set_input_value(
    input: &Entity<InputState>,
    value: String,
    window: &mut Window,
    cx: &mut Context<SettingsView>,
) {
    input.update(cx, |state, cx| {
        state.set_value(value, window, cx);
    });
}

/// Stateful Settings view owning provider form inputs, models, permissions, and active section state.
pub struct SettingsView {
    active_section: SettingsSection,
    search_input: Entity<InputState>,
    search_query: String,
    settings: AppSettings,
    providers: Vec<ProviderConnection>,
    models: Vec<ModelConfig>,
    allow_rules: Vec<String>,
    deny_rules: Vec<String>,
    trusted_workspaces: Vec<String>,
    tools: Vec<BuiltinToolInfo>,
    pub(crate) mcp_servers: Vec<McpServerConfig>,
    pub(crate) mcp_statuses: Vec<McpServerStatus>,
    pub(crate) skills: Vec<SkillInfo>,
    hooks: Vec<HookConfig>,
    pub(crate) extensions: crate::extensions_view::ExtensionsState,
    workspace_agents_md: String,
    project_memory_dirty: bool,
    rg_available: bool,
    shell_label: String,
    usage: UsageSummary,
    db_path: String,
    app_version: String,
    keychain_active: bool,
    credential_warning: Option<String>,
    provider_status: Option<String>,
    pub(crate) mcp_status_msg: Option<String>,
    memory_status_msg: Option<String>,
    fetching_models: bool,
    model_filter: String,
    provider_name: Entity<InputState>,
    provider_base_url: Entity<InputState>,
    provider_api_key: Entity<InputState>,
    provider_api_kind: ApiKind,
    provider_auth_mode: AuthHeaderMode,
    provider_preset: Option<String>,
    model_search_input: Entity<InputState>,
    gw_timeout_input: Entity<InputState>,
    gw_max_retries_input: Entity<InputState>,
    gw_context_limit_input: Entity<InputState>,
    pub(crate) mcp_name_input: Entity<InputState>,
    pub(crate) mcp_command_input: Entity<InputState>,
    pub(crate) mcp_args_input: Entity<InputState>,
    hook_name_input: Entity<InputState>,
    hook_command_input: Entity<InputState>,
    hook_matcher_input: Entity<InputState>,
    global_memory_input: Entity<TextareaState>,
    project_memory_input: Entity<TextareaState>,
    freehand_timeout_input: Entity<InputState>,
    freehand_max_tokens_input: Entity<InputState>,
    freehand_max_cost_input: Entity<InputState>,
    freehand_input_price_input: Entity<InputState>,
    freehand_cached_price_input: Entity<InputState>,
    freehand_output_price_input: Entity<InputState>,
    freehand_max_output_input: Entity<InputState>,
    on_back: Option<BackCallback>,
    on_theme_change: Option<ThemeCallback>,
    on_motion_change: Option<MotionCallback>,
    on_save_provider: Option<SaveProviderCallback>,
    on_save_provider_request: Option<SaveProviderRequestCallback>,
    on_delete_provider: Option<StrCallback>,
    on_fetch_models: Option<StrCallback>,
    on_select_model: Option<StrCallback>,
    on_select_model_target: Option<ModelTargetCallback>,
    on_settings_change: Option<SettingsCallback>,
    on_remove_allow_rule: Option<StrCallback>,
    on_remove_deny_rule: Option<StrCallback>,
    on_revoke_trust: Option<StrCallback>,
    pub(crate) on_add_mcp: Option<SaveProviderCallback>,
    pub(crate) on_probe_mcp: Option<StrCallback>,
    pub(crate) on_toggle_mcp: Option<StrCallback>,
    pub(crate) on_delete_mcp: Option<StrCallback>,
    pub(crate) on_toggle_skill: Option<StrCallback>,
    pub(crate) on_activate_skill: Option<StrCallback>,
    pub(crate) on_refresh_skills: Option<BackCallback>,
    on_add_hook: Option<SaveProviderCallback>,
    on_toggle_hook: Option<StrCallback>,
    on_delete_hook: Option<StrCallback>,
    on_save_memory: Option<MemorySaveCallback>,
    _subscriptions: Vec<Subscription>,
}

impl SettingsView {
    /// Creates a new settings screen bound to the given window.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search_input = cx.new(|cx| InputState::new(window, cx).placeholder("Search settings"));
        let provider_name = cx.new(|cx| {
            InputState::new(window, cx).placeholder("e.g. OpenRouter, DeepSeek, Bifrost")
        });
        let provider_base_url =
            cx.new(|cx| InputState::new(window, cx).placeholder("https://openrouter.ai/api/v1"));
        let provider_api_key = cx.new(|cx| InputState::new(window, cx).placeholder("sk-or-v1-..."));
        let model_search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Filter models (e.g. deepseek)"));
        let mcp_name_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("e.g. filesystem"));
        let mcp_command_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("e.g. npx or bunx"));
        let mcp_args_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("e.g. -y @modelcontextprotocol/server-filesystem .")
        });
        let hook_name_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("e.g. Format after edit"));
        let hook_command_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("e.g. cargo fmt --check"));
        let hook_matcher_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Tool matcher (optional, e.g. bash)")
        });
        let global_memory_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("Persistent preferences applied to all sessions...")
                .auto_grow(4, 10)
        });
        let project_memory_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("Project conventions written to workspace AGENTS.md...")
                .auto_grow(5, 14)
        });
        let freehand = FreehandConfig::default();
        let freehand_timeout_input =
            input_with_value(window, cx, freehand.default_timeout_secs.to_string(), "120");
        let freehand_max_tokens_input = input_with_value(
            window,
            cx,
            freehand.max_session_tokens.to_string(),
            "1000000",
        );
        let freehand_max_cost_input = input_with_value(
            window,
            cx,
            freehand
                .max_cost_usd
                .map(|value| value.to_string())
                .unwrap_or_default(),
            "Optional, e.g. 0.50",
        );
        let freehand_input_price_input =
            input_with_value(window, cx, freehand.input_usd_per_mtok.to_string(), "0.0");
        let freehand_cached_price_input = input_with_value(
            window,
            cx,
            freehand.cached_input_usd_per_mtok.to_string(),
            "0.0",
        );
        let freehand_output_price_input =
            input_with_value(window, cx, freehand.output_usd_per_mtok.to_string(), "0.0");
        let freehand_max_output_input =
            input_with_value(window, cx, freehand.max_output_bytes.to_string(), "524288");
        let default_gw = openagent_protocol::GatewaySettings::default();
        let gw_timeout_input =
            input_with_value(window, cx, default_gw.timeout_ms.to_string(), "120000");
        let gw_max_retries_input =
            input_with_value(window, cx, default_gw.max_retries.to_string(), "2");
        let gw_context_limit_input = input_with_value(
            window,
            cx,
            default_gw.context_window_limit.to_string(),
            "128000",
        );

        let search_sub = cx.subscribe_in(&search_input, window, |this, state, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.search_query = state.read(cx).value().to_string();
                cx.notify();
            }
        });
        let name_sub = cx.subscribe_in(&provider_name, window, |_, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        let model_search_sub =
            cx.subscribe_in(&model_search_input, window, |this, state, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    this.model_filter = state.read(cx).value().to_string();
                    cx.notify();
                }
            });
        let freehand_timeout_sub = cx.subscribe_in(
            &freehand_timeout_input,
            window,
            |this, state, event, window, cx| {
                if matches!(event, InputEvent::Change)
                    && let Ok(parsed) = state.read(cx).value().trim().parse::<u64>()
                {
                    this.settings.freehand.default_timeout_secs = parsed.clamp(1, 86_400);
                    this.emit_settings(window, cx);
                    cx.notify();
                }
            },
        );
        let freehand_max_tokens_sub = cx.subscribe_in(
            &freehand_max_tokens_input,
            window,
            |this, state, event, window, cx| {
                if matches!(event, InputEvent::Change)
                    && let Ok(parsed) = state.read(cx).value().trim().parse::<u64>()
                {
                    this.settings.freehand.max_session_tokens = parsed.max(1);
                    this.emit_settings(window, cx);
                    cx.notify();
                }
            },
        );
        let freehand_max_cost_sub = cx.subscribe_in(
            &freehand_max_cost_input,
            window,
            |this, state, event, window, cx| {
                if matches!(event, InputEvent::Change) {
                    let raw = state.read(cx).value().trim().to_owned();
                    let next = if raw.is_empty() {
                        Some(None)
                    } else {
                        raw.parse::<f64>()
                            .ok()
                            .filter(|value| *value >= 0.0)
                            .map(Some)
                    };
                    if let Some(next) = next {
                        this.settings.freehand.max_cost_usd = next;
                        this.emit_settings(window, cx);
                        cx.notify();
                    }
                }
            },
        );
        let freehand_input_price_sub = cx.subscribe_in(
            &freehand_input_price_input,
            window,
            |this, state, event, window, cx| {
                if matches!(event, InputEvent::Change)
                    && let Ok(parsed) = state.read(cx).value().trim().parse::<f64>()
                    && parsed >= 0.0
                {
                    this.settings.freehand.input_usd_per_mtok = parsed;
                    this.emit_settings(window, cx);
                    cx.notify();
                }
            },
        );
        let freehand_cached_price_sub = cx.subscribe_in(
            &freehand_cached_price_input,
            window,
            |this, state, event, window, cx| {
                if matches!(event, InputEvent::Change)
                    && let Ok(parsed) = state.read(cx).value().trim().parse::<f64>()
                    && parsed >= 0.0
                {
                    this.settings.freehand.cached_input_usd_per_mtok = parsed;
                    this.emit_settings(window, cx);
                    cx.notify();
                }
            },
        );
        let freehand_output_price_sub = cx.subscribe_in(
            &freehand_output_price_input,
            window,
            |this, state, event, window, cx| {
                if matches!(event, InputEvent::Change)
                    && let Ok(parsed) = state.read(cx).value().trim().parse::<f64>()
                    && parsed >= 0.0
                {
                    this.settings.freehand.output_usd_per_mtok = parsed;
                    this.emit_settings(window, cx);
                    cx.notify();
                }
            },
        );
        let freehand_max_output_sub = cx.subscribe_in(
            &freehand_max_output_input,
            window,
            |this, state, event, window, cx| {
                if matches!(event, InputEvent::Change)
                    && let Ok(parsed) = state.read(cx).value().trim().parse::<usize>()
                {
                    this.settings.freehand.max_output_bytes = parsed.max(1);
                    this.emit_settings(window, cx);
                    cx.notify();
                }
            },
        );
        let gw_timeout_sub = cx.subscribe_in(
            &gw_timeout_input,
            window,
            |this, state, event, window, cx| {
                if matches!(event, InputEvent::Change)
                    && let Ok(parsed) = state.read(cx).value().trim().parse::<u64>()
                {
                    this.settings.gateway.timeout_ms = parsed.clamp(5_000, 600_000);
                    this.emit_settings(window, cx);
                    cx.notify();
                }
            },
        );
        let gw_max_retries_sub = cx.subscribe_in(
            &gw_max_retries_input,
            window,
            |this, state, event, window, cx| {
                if matches!(event, InputEvent::Change)
                    && let Ok(parsed) = state.read(cx).value().trim().parse::<u32>()
                {
                    this.settings.gateway.max_retries = parsed.min(6);
                    this.emit_settings(window, cx);
                    cx.notify();
                }
            },
        );
        let gw_context_limit_sub = cx.subscribe_in(
            &gw_context_limit_input,
            window,
            |this, state, event, window, cx| {
                if matches!(event, InputEvent::Change)
                    && let Ok(parsed) = state.read(cx).value().trim().parse::<u32>()
                {
                    this.settings.gateway.context_window_limit = parsed.max(1_024);
                    this.emit_settings(window, cx);
                    cx.notify();
                }
            },
        );

        let (extensions, mut ext_subs) = crate::extensions_view::ExtensionsState::new(window, cx);
        let mut subscriptions = vec![
            search_sub,
            name_sub,
            model_search_sub,
            freehand_timeout_sub,
            freehand_max_tokens_sub,
            freehand_max_cost_sub,
            freehand_input_price_sub,
            freehand_cached_price_sub,
            freehand_output_price_sub,
            freehand_max_output_sub,
            gw_timeout_sub,
            gw_max_retries_sub,
            gw_context_limit_sub,
        ];
        subscriptions.append(&mut ext_subs);

        Self {
            active_section: SettingsSection::General,
            search_input,
            search_query: String::new(),
            settings: AppSettings::default(),
            providers: Vec::new(),
            models: Vec::new(),
            allow_rules: Vec::new(),
            deny_rules: Vec::new(),
            trusted_workspaces: Vec::new(),
            tools: Vec::new(),
            mcp_servers: Vec::new(),
            mcp_statuses: Vec::new(),
            skills: Vec::new(),
            hooks: Vec::new(),
            extensions,
            workspace_agents_md: String::new(),
            project_memory_dirty: false,
            rg_available: false,
            shell_label: "Bash".to_owned(),
            usage: UsageSummary::default(),
            db_path: String::new(),
            app_version: "2.0.0".to_owned(),
            keychain_active: false,
            credential_warning: None,
            provider_status: None,
            mcp_status_msg: None,
            memory_status_msg: None,
            fetching_models: false,
            model_filter: String::new(),
            provider_name,
            provider_base_url,
            provider_api_key,
            provider_api_kind: ApiKind::OpenAiChatCompletions,
            provider_auth_mode: AuthHeaderMode::Bearer,
            provider_preset: None,
            model_search_input,
            gw_timeout_input,
            gw_max_retries_input,
            gw_context_limit_input,
            mcp_name_input,
            mcp_command_input,
            mcp_args_input,
            hook_name_input,
            hook_command_input,
            hook_matcher_input,
            global_memory_input,
            project_memory_input,
            freehand_timeout_input,
            freehand_max_tokens_input,
            freehand_max_cost_input,
            freehand_input_price_input,
            freehand_cached_price_input,
            freehand_output_price_input,
            freehand_max_output_input,
            on_back: None,
            on_theme_change: None,
            on_motion_change: None,
            on_save_provider: None,
            on_save_provider_request: None,
            on_delete_provider: None,
            on_fetch_models: None,
            on_select_model: None,
            on_select_model_target: None,
            on_settings_change: None,
            on_remove_allow_rule: None,
            on_remove_deny_rule: None,
            on_revoke_trust: None,
            on_add_mcp: None,
            on_probe_mcp: None,
            on_toggle_mcp: None,
            on_delete_mcp: None,
            on_toggle_skill: None,
            on_activate_skill: None,
            on_refresh_skills: None,
            on_add_hook: None,
            on_toggle_hook: None,
            on_delete_hook: None,
            on_save_memory: None,
            _subscriptions: subscriptions,
        }
    }

    /// Selects a specific settings tab section.
    pub fn set_section(&mut self, section: SettingsSection, cx: &mut Context<Self>) {
        self.active_section = section;
        cx.notify();
    }

    /// Hydrates settings, providers, usage metrics, and metadata from persistence.
    pub fn set_data(
        &mut self,
        settings: AppSettings,
        providers: Vec<ProviderConnection>,
        usage: UsageSummary,
        app_version: String,
        db_path: String,
        cx: &mut Context<Self>,
    ) {
        self.settings = settings;
        self.providers = providers;
        self.usage = usage;
        self.app_version = app_version;
        self.db_path = db_path;
        cx.notify();
    }

    /// Sets the credential storage status shown in the Providers and About
    /// sections: whether the OS keychain is active and any user-visible
    /// warning (for example session-only memory when the keychain is locked).
    pub fn set_credential_storage(
        &mut self,
        keychain_active: bool,
        warning: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.keychain_active = keychain_active;
        self.credential_warning = warning;
        cx.notify();
    }

    /// Hydrates the gateway runtime inputs from persisted settings.
    pub fn set_gateway_config(
        &mut self,
        gw: &openagent_protocol::GatewaySettings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        set_input_value(
            &self.gw_timeout_input,
            gw.timeout_ms.to_string(),
            window,
            cx,
        );
        set_input_value(
            &self.gw_max_retries_input,
            gw.max_retries.to_string(),
            window,
            cx,
        );
        set_input_value(
            &self.gw_context_limit_input,
            gw.context_window_limit.to_string(),
            window,
            cx,
        );
        cx.notify();
    }

    /// Hydrates the FREEHAND configuration inputs from persisted settings.
    pub fn set_freehand_config(
        &mut self,
        config: &FreehandConfig,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        set_input_value(
            &self.freehand_timeout_input,
            config.default_timeout_secs.to_string(),
            window,
            cx,
        );
        set_input_value(
            &self.freehand_max_tokens_input,
            config.max_session_tokens.to_string(),
            window,
            cx,
        );
        set_input_value(
            &self.freehand_max_cost_input,
            config
                .max_cost_usd
                .map(|value| value.to_string())
                .unwrap_or_default(),
            window,
            cx,
        );
        set_input_value(
            &self.freehand_input_price_input,
            config.input_usd_per_mtok.to_string(),
            window,
            cx,
        );
        set_input_value(
            &self.freehand_cached_price_input,
            config.cached_input_usd_per_mtok.to_string(),
            window,
            cx,
        );
        set_input_value(
            &self.freehand_output_price_input,
            config.output_usd_per_mtok.to_string(),
            window,
            cx,
        );
        set_input_value(
            &self.freehand_max_output_input,
            config.max_output_bytes.to_string(),
            window,
            cx,
        );
        cx.notify();
    }

    /// Updates discovered models and selected default model display.
    pub fn set_models(&mut self, models: Vec<ModelConfig>, cx: &mut Context<Self>) {
        self.models = models;
        cx.notify();
    }

    /// Updates the persistent permission allow rules shown in Permissions.
    pub fn set_allow_rules(&mut self, rules: Vec<String>, cx: &mut Context<Self>) {
        self.allow_rules = rules;
        cx.notify();
    }

    /// Updates the persistent permission deny rules shown in Permissions.
    pub fn set_deny_rules(&mut self, rules: Vec<String>, cx: &mut Context<Self>) {
        self.deny_rules = rules;
        cx.notify();
    }

    /// Updates the trusted workspace paths shown in Permissions.
    pub fn set_trusted_workspaces(&mut self, workspaces: Vec<String>, cx: &mut Context<Self>) {
        self.trusted_workspaces = workspaces;
        cx.notify();
    }

    /// Updates built-in tool metadata and environment diagnostics shown in Environment.
    pub fn set_environment_tools(
        &mut self,
        tools: Vec<BuiltinToolInfo>,
        shell_label: String,
        rg_available: bool,
        cx: &mut Context<Self>,
    ) {
        self.tools = tools;
        self.shell_label = shell_label;
        self.rg_available = rg_available;
        cx.notify();
    }

    /// Updates provider save/fetch status banner.
    pub fn set_provider_status(
        &mut self,
        status: Option<String>,
        fetching: bool,
        cx: &mut Context<Self>,
    ) {
        self.provider_status = status;
        self.fetching_models = fetching;
        cx.notify();
    }

    /// Clears the provider API key input after a successful save.
    pub fn clear_api_key_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.provider_api_key.update(cx, |input, cx| {
            input.set_value("", window, cx);
        });
    }

    /// Registers callback invoked when clicking `Back to session`.
    pub fn set_on_back(&mut self, handler: impl Fn(&mut Window, &mut App) + 'static) {
        self.on_back = Some(Rc::new(handler));
    }

    /// Registers callback invoked when switching light/dark/system theme.
    pub fn set_on_theme_change(
        &mut self,
        handler: impl Fn(ThemeAppearance, &mut Window, &mut App) + 'static,
    ) {
        self.on_theme_change = Some(Rc::new(handler));
    }

    /// Registers callback invoked when switching Full/Reduced/Off motion.
    pub fn set_on_motion_change(
        &mut self,
        handler: impl Fn(MotionPreference, &mut Window, &mut App) + 'static,
    ) {
        self.on_motion_change = Some(Rc::new(handler));
    }

    /// Registers callback invoked when saving a provider and fetching its models.
    pub fn set_on_save_provider(
        &mut self,
        handler: impl Fn(&str, &str, &str, &mut Window, &mut App) + 'static,
    ) {
        self.on_save_provider = Some(Rc::new(handler));
    }

    /// Registers callback invoked when saving a provider with explicit API kind and auth header mode.
    pub fn set_on_save_provider_request(
        &mut self,
        handler: impl Fn(&ProviderSaveRequest, &mut Window, &mut App) + 'static,
    ) {
        self.on_save_provider_request = Some(Rc::new(handler));
    }

    /// Registers callback invoked when deleting a saved provider.
    pub fn set_on_delete_provider(
        &mut self,
        handler: impl Fn(&str, &mut Window, &mut App) + 'static,
    ) {
        self.on_delete_provider = Some(Rc::new(handler));
    }

    /// Registers callback invoked when re-fetching models for a saved provider.
    pub fn set_on_fetch_models(&mut self, handler: impl Fn(&str, &mut Window, &mut App) + 'static) {
        self.on_fetch_models = Some(Rc::new(handler));
    }

    /// Registers callback invoked when selecting a default model.
    pub fn set_on_select_model(&mut self, handler: impl Fn(&str, &mut Window, &mut App) + 'static) {
        self.on_select_model = Some(Rc::new(handler));
    }

    /// Registers callback invoked when selecting a `(provider_id, model_id)` default model.
    pub fn set_on_select_model_target(
        &mut self,
        handler: impl Fn(&str, &str, &mut Window, &mut App) + 'static,
    ) {
        self.on_select_model_target = Some(Rc::new(handler));
    }

    /// Registers callback invoked when persisting updated settings.
    pub fn set_on_settings_change(
        &mut self,
        handler: impl Fn(AppSettings, &mut Window, &mut App) + 'static,
    ) {
        self.on_settings_change = Some(Rc::new(handler));
    }

    /// Updates MCP servers and live handshake statuses.
    pub fn set_mcp_data(
        &mut self,
        servers: Vec<McpServerConfig>,
        statuses: Vec<McpServerStatus>,
        cx: &mut Context<Self>,
    ) {
        self.mcp_servers = servers;
        self.mcp_statuses = statuses;
        cx.notify();
    }

    /// Updates MCP runtime status message banner.
    pub fn set_mcp_status_msg(&mut self, msg: Option<String>, cx: &mut Context<Self>) {
        self.mcp_status_msg = msg;
        cx.notify();
    }

    /// Updates discovered skills list.
    pub fn set_skills(&mut self, skills: Vec<SkillInfo>, cx: &mut Context<Self>) {
        self.skills = skills;
        cx.notify();
    }

    /// Updates configured lifecycle hooks list.
    pub fn set_hooks(&mut self, hooks: Vec<HookConfig>, cx: &mut Context<Self>) {
        self.hooks = hooks;
        cx.notify();
    }

    /// Hydrates memory textareas with global and workspace `AGENTS.md` content.
    pub fn set_memory_text(
        &mut self,
        global: &str,
        project: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        project.clone_into(&mut self.workspace_agents_md);
        self.project_memory_dirty = false;
        self.global_memory_input.update(cx, |t, cx| {
            t.set_value(global, window, cx);
        });
        self.project_memory_input.update(cx, |t, cx| {
            t.set_value(project, window, cx);
        });
        cx.notify();
    }

    /// Updates cached workspace `AGENTS.md` content without requiring a `Window` handle.
    ///
    /// The updated text is flushed into the project memory textarea on the next render.
    pub fn set_workspace_memory(&mut self, project: &str, cx: &mut Context<Self>) {
        project.clone_into(&mut self.workspace_agents_md);
        self.project_memory_dirty = true;
        self.memory_status_msg = None;
        cx.notify();
    }

    /// Updates memory save confirmation banner.
    pub fn set_memory_status_msg(&mut self, msg: Option<String>, cx: &mut Context<Self>) {
        self.memory_status_msg = msg;
        cx.notify();
    }

    /// Registers MCP server callbacks.
    pub fn set_on_add_mcp(
        &mut self,
        handler: impl Fn(&str, &str, &str, &mut Window, &mut App) + 'static,
    ) {
        self.on_add_mcp = Some(Rc::new(handler));
    }

    /// Registers MCP handshake probe callback.
    pub fn set_on_probe_mcp(&mut self, handler: impl Fn(&str, &mut Window, &mut App) + 'static) {
        self.on_probe_mcp = Some(Rc::new(handler));
    }

    /// Registers MCP enable/disable callback.
    pub fn set_on_toggle_mcp(&mut self, handler: impl Fn(&str, &mut Window, &mut App) + 'static) {
        self.on_toggle_mcp = Some(Rc::new(handler));
    }

    /// Registers MCP delete callback.
    pub fn set_on_delete_mcp(&mut self, handler: impl Fn(&str, &mut Window, &mut App) + 'static) {
        self.on_delete_mcp = Some(Rc::new(handler));
    }

    /// Registers skill enable/disable callback.
    pub fn set_on_toggle_skill(&mut self, handler: impl Fn(&str, &mut Window, &mut App) + 'static) {
        self.on_toggle_skill = Some(Rc::new(handler));
    }

    /// Registers skill activation callback for the current session.
    pub fn set_on_activate_skill(
        &mut self,
        handler: impl Fn(&str, &mut Window, &mut App) + 'static,
    ) {
        self.on_activate_skill = Some(Rc::new(handler));
    }

    /// Registers skill rescan callback.
    pub fn set_on_refresh_skills(&mut self, handler: impl Fn(&mut Window, &mut App) + 'static) {
        self.on_refresh_skills = Some(Rc::new(handler));
    }

    /// Registers lifecycle hook add callback.
    pub fn set_on_add_hook(
        &mut self,
        handler: impl Fn(&str, &str, &str, &mut Window, &mut App) + 'static,
    ) {
        self.on_add_hook = Some(Rc::new(handler));
    }

    /// Registers lifecycle hook toggle callback.
    pub fn set_on_toggle_hook(&mut self, handler: impl Fn(&str, &mut Window, &mut App) + 'static) {
        self.on_toggle_hook = Some(Rc::new(handler));
    }

    /// Registers lifecycle hook delete callback.
    pub fn set_on_delete_hook(&mut self, handler: impl Fn(&str, &mut Window, &mut App) + 'static) {
        self.on_delete_hook = Some(Rc::new(handler));
    }

    /// Registers memory save callback (`global_memory`, `project_agents_md`).
    pub fn set_on_save_memory(
        &mut self,
        handler: impl Fn(&str, &str, &mut Window, &mut App) + 'static,
    ) {
        self.on_save_memory = Some(Rc::new(handler));
    }

    /// Registers callback invoked when removing a persistent permission allow rule.
    pub fn set_on_remove_allow_rule(
        &mut self,
        handler: impl Fn(&str, &mut Window, &mut App) + 'static,
    ) {
        self.on_remove_allow_rule = Some(Rc::new(handler));
    }

    /// Registers callback invoked when removing a persistent permission deny rule.
    pub fn set_on_remove_deny_rule(
        &mut self,
        handler: impl Fn(&str, &mut Window, &mut App) + 'static,
    ) {
        self.on_remove_deny_rule = Some(Rc::new(handler));
    }

    /// Registers callback invoked when revoking trust for a workspace path.
    pub fn set_on_revoke_trust(&mut self, handler: impl Fn(&str, &mut Window, &mut App) + 'static) {
        self.on_revoke_trust = Some(Rc::new(handler));
    }

    fn emit_settings(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(cb) = self.on_settings_change.clone() {
            let settings = self.settings.clone();
            window.defer(cx, move |window, cx| {
                cb(settings, window, cx);
            });
        }
    }

    pub(crate) fn section_header(
        title: impl Into<SharedString>,
        subtitle: Option<&'static str>,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted_fg = cx.theme().muted_foreground;

        v_flex()
            .gap_1()
            .child(
                div()
                    .text_size(px(28.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(fg)
                    .child(title.into()),
            )
            .when_some(subtitle, |col, sub| {
                col.child(div().text_size(px(12.)).text_color(muted_fg).child(sub))
            })
    }

    fn render_usage_overview(&self, cx: &Context<Self>) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted_fg = cx.theme().muted_foreground;
        let muted = cx.theme().muted;
        let border = cx.theme().border;
        let bg = cx.theme().background;
        let total_cost = self.usage.total_cost_usd;
        let metrics = [
            ("Total tokens", format_tokens(self.usage.total_tokens)),
            ("Total cost", format!("${total_cost:.4}")),
            (
                "Cached tokens",
                format_tokens(self.usage.total_cached_tokens),
            ),
            ("Sessions", self.usage.total_sessions.to_string()),
        ];

        v_flex()
            .p_4()
            .gap_3()
            .rounded(px(8.))
            .border_1()
            .border_color(border)
            .bg(bg)
            .child(
                v_flex()
                    .gap_0p5()
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(fg)
                            .child("Usage overview"),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(muted_fg)
                            .child("Cumulative token and cost totals persisted across sessions."),
                    ),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_2()
                    .children(metrics.into_iter().map(|(label, value)| {
                        v_flex()
                            .flex_1()
                            .min_w(px(120.))
                            .px_3()
                            .py_2p5()
                            .gap_0p5()
                            .rounded(px(6.))
                            .bg(muted)
                            .child(div().text_size(px(11.)).text_color(muted_fg).child(label))
                            .child(
                                div()
                                    .text_size(px(16.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(fg)
                                    .child(value),
                            )
                    })),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(muted_fg)
                    .child(format!(
                        "{} requests · {} input · {} output",
                        self.usage.total_requests,
                        format_tokens(self.usage.total_input_tokens),
                        format_tokens(self.usage.total_output_tokens)
                    )),
            )
    }

    fn render_section_content(&self, cx: &Context<Self>) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted_fg = cx.theme().muted_foreground;
        let muted = cx.theme().muted;
        let border = cx.theme().border;
        let bg = cx.theme().background;
        let hover_bg = cx.theme().list_hover;
        let active_bg = cx.theme().list_active;
        let primary = cx.theme().primary;
        let primary_fg = cx.theme().primary_foreground;

        match self.active_section {
            SettingsSection::General => v_flex()
                .gap_6()
                .child(Self::section_header(
                    "General",
                    Some("Core workflow defaults and host bash execution limits."),
                    cx,
                ))
                .child(
                    v_flex()
                        .gap_2()
                        .child(
                            div()
                                .text_size(px(12.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(muted_fg)
                                .child("Composer"),
                        )
                        .child(
                            v_flex()
                                .rounded(px(12.))
                                .border_1()
                                .border_color(border)
                                .bg(bg)
                                .overflow_hidden()
                                .child(
                                    h_flex()
                                        .px_4()
                                        .py_3()
                                        .justify_between()
                                        .items_center()
                                        .gap_4()
                                        .border_b_1()
                                        .border_color(border)
                                        .child(
                                            v_flex()
                                                .gap_0p5()
                                                .child(
                                                    div()
                                                        .text_size(px(13.))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(fg)
                                                        .child("Send on Enter"),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(12.))
                                                        .text_color(muted_fg)
                                                        .child("Use Shift+Enter for a newline"),
                                                ),
                                        )
                                        .child(toggle_switch(
                                            "setting-send-on-enter",
                                            self.settings.send_on_enter,
                                            cx,
                                            |this, window, cx| {
                                                this.settings.send_on_enter =
                                                    !this.settings.send_on_enter;
                                                this.emit_settings(window, cx);
                                                cx.notify();
                                            },
                                        )),
                                )
                                .child(
                                    h_flex()
                                        .px_4()
                                        .py_3()
                                        .justify_between()
                                        .items_center()
                                        .gap_4()
                                        .child(
                                            v_flex()
                                                .gap_0p5()
                                                .child(
                                                    div()
                                                        .text_size(px(13.))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(fg)
                                                        .child("Auto-scroll transcript"),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(12.))
                                                        .text_color(muted_fg)
                                                        .child("Keep latest streaming output in view"),
                                                ),
                                        )
                                        .child(toggle_switch(
                                            "setting-auto-scroll",
                                            self.settings.auto_scroll,
                                            cx,
                                            |this, window, cx| {
                                                this.settings.auto_scroll =
                                                    !this.settings.auto_scroll;
                                                this.emit_settings(window, cx);
                                                cx.notify();
                                            },
                                        )),
                                ),
                        ),
                )
                .child(
                    v_flex()
                        .gap_2()
                        .child(
                            div()
                                .text_size(px(12.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(muted_fg)
                                .child("Execution & budgets"),
                        )
                        .child(
                            v_flex()
                                .p_4()
                                .gap_3()
                                .rounded(px(12.))
                                .border_1()
                                .border_color(border)
                                .bg(bg)
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(muted_fg)
                                        .child("Direct host bash timeout, session budgets, output cap, and per-million-token pricing."),
                                )
                                .child(
                                    Form::new()
                                        .child(
                                            Field::new()
                                                .label("Default timeout (seconds, 1..=86400)")
                                                .child(Input::new(&self.freehand_timeout_input)),
                                        )
                                        .child(
                                            Field::new()
                                                .label("Max session tokens")
                                                .child(Input::new(&self.freehand_max_tokens_input)),
                                        )
                                        .child(
                                            Field::new()
                                                .label("Max session cost USD (optional)")
                                                .child(Input::new(&self.freehand_max_cost_input)),
                                        )
                                        .child(
                                            Field::new()
                                                .label("Input USD per Mtok")
                                                .child(Input::new(&self.freehand_input_price_input)),
                                        )
                                        .child(
                                            Field::new()
                                                .label("Cached input USD per Mtok")
                                                .child(Input::new(&self.freehand_cached_price_input)),
                                        )
                                        .child(
                                            Field::new()
                                                .label("Output USD per Mtok")
                                                .child(Input::new(&self.freehand_output_price_input)),
                                        )
                                        .child(
                                            Field::new()
                                                .label("Max output bytes")
                                                .child(Input::new(&self.freehand_max_output_input)),
                                        ),
                                ),
                        ),
                )
                .child(self.render_usage_overview(cx))
                .into_any_element(),
            SettingsSection::Appearance => {
                let on_theme = self.on_theme_change.clone();
                let on_motion = self.on_motion_change.clone();
                v_flex()
                    .gap_5()
                    .child(Self::section_header("Appearance", None, cx))
                    .child(
                        v_flex()
                            .p_4()
                            .gap_4()
                            .rounded(px(8.))
                            .border_1()
                            .border_color(border)
                            .bg(bg)
                            .child(
                                v_flex()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(fg)
                                            .child("Theme"),
                                    )
                                    .child(h_flex().gap_2().children(
                                        [
                                            ThemeAppearance::Light,
                                            ThemeAppearance::Dark,
                                            ThemeAppearance::System,
                                        ]
                                        .into_iter()
                                        .map(|mode| {
                                            let selected = self.settings.theme == mode;
                                            let cb = on_theme.clone();
                                            div()
                                                .id(ElementId::from(format!(
                                                    "theme-mode-{}",
                                                    mode.label()
                                                )))
                                                .flex_1()
                                                .py_2p5()
                                                .px_3()
                                                .text_center()
                                                .rounded(px(10.))
                                                .border_1()
                                                .text_size(px(13.))
                                                .font_weight(FontWeight::MEDIUM)
                                                .cursor(CursorStyle::PointingHand)
                                                .when(selected, |el| {
                                                    el.border_color(fg)
                                                        .bg(active_bg)
                                                        .text_color(fg)
                                                })
                                                .when(!selected, |el| {
                                                    el.border_color(border)
                                                        .text_color(muted_fg)
                                                        .hover(move |s| {
                                                            s.bg(hover_bg).text_color(fg)
                                                        })
                                                })
                                                .child(mode.label())
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.settings.theme = mode;
                                                    if let Some(handler) = cb.clone() {
                                                        window.defer(cx, move |window, cx| {
                                                            handler(mode, window, cx);
                                                        });
                                                    }
                                                    this.emit_settings(window, cx);
                                                    cx.notify();
                                                }))
                                        }),
                                    )),
                            )
                            .child(
                                v_flex()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(fg)
                                            .child("Motion"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(muted_fg)
                                            .child(
                                                "Full animates transitions, slides, springs, and ambient indicators. Reduced keeps short opacity fades. Off disables animation entirely.",
                                            ),
                                    )
                                    .child(h_flex().gap_2().children(
                                        [
                                            MotionPreference::Full,
                                            MotionPreference::Reduced,
                                            MotionPreference::Off,
                                        ]
                                        .into_iter()
                                        .map(|mode| {
                                            let selected = self.settings.motion == mode;
                                            let cb = on_motion.clone();
                                            div()
                                                .id(ElementId::from(format!(
                                                    "motion-mode-{}",
                                                    mode.as_str()
                                                )))
                                                .flex_1()
                                                .py_2p5()
                                                .px_3()
                                                .text_center()
                                                .rounded(px(10.))
                                                .border_1()
                                                .text_size(px(13.))
                                                .font_weight(FontWeight::MEDIUM)
                                                .cursor(CursorStyle::PointingHand)
                                                .when(selected, |el| {
                                                    el.border_color(fg)
                                                        .bg(active_bg)
                                                        .text_color(fg)
                                                })
                                                .when(!selected, |el| {
                                                    el.border_color(border)
                                                        .text_color(muted_fg)
                                                        .hover(move |s| {
                                                            s.bg(hover_bg).text_color(fg)
                                                        })
                                                })
                                                .child(mode.label())
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.settings.motion = mode;
                                                    if let Some(handler) = cb.clone() {
                                                        window.defer(cx, move |window, cx| {
                                                            handler(mode, window, cx);
                                                        });
                                                    }
                                                    this.emit_settings(window, cx);
                                                    cx.notify();
                                                }))
                                        }),
                                    )),
                            ),
                    )
                    .into_any_element()
            }
            SettingsSection::Gateway => {
                let on_save = self.on_save_provider.clone();
                let on_save_req = self.on_save_provider_request.clone();
                let on_delete = self.on_delete_provider.clone();
                let on_fetch = self.on_fetch_models.clone();
                let on_select = self.on_select_model.clone();
                let on_select_target = self.on_select_model_target.clone();
                let needle = self.model_filter.trim().to_lowercase();
                let filtered_models: Vec<&ModelConfig> = self
                    .models
                    .iter()
                    .filter(|m| {
                        needle.is_empty()
                            || m.id.to_lowercase().contains(&needle)
                            || m.name.to_lowercase().contains(&needle)
                            || m.provider.to_lowercase().contains(&needle)
                    })
                    .take(80)
                    .collect();

                type PresetSpec = (
                    &'static str,
                    &'static str,
                    &'static str,
                    ApiKind,
                    AuthHeaderMode,
                    Option<&'static str>,
                );
                let presets: &[PresetSpec] = &[
                    (
                        "preset-openai",
                        "OpenAI",
                        "https://api.openai.com/v1",
                        ApiKind::OpenAiResponses,
                        AuthHeaderMode::Bearer,
                        Some("OpenAI"),
                    ),
                    (
                        "preset-anthropic",
                        "Anthropic",
                        "https://api.anthropic.com",
                        ApiKind::AnthropicMessages,
                        AuthHeaderMode::ApiKeyHeader,
                        Some("Anthropic"),
                    ),
                    (
                        "preset-gemini",
                        "Gemini",
                        "https://generativelanguage.googleapis.com",
                        ApiKind::GeminiGenerateContent,
                        AuthHeaderMode::GoogleApiKeyHeader,
                        Some("Gemini"),
                    ),
                    (
                        "preset-openrouter",
                        "OpenRouter",
                        "https://openrouter.ai/api/v1",
                        ApiKind::OpenAiChatCompletions,
                        AuthHeaderMode::Bearer,
                        Some("OpenRouter"),
                    ),
                    (
                        "preset-bifrost",
                        "Bifrost Local",
                        "http://127.0.0.1:8080/v1",
                        ApiKind::OpenAiChatCompletions,
                        AuthHeaderMode::BifrostVirtualKey,
                        Some("Bifrost Local"),
                    ),
                    (
                        "preset-custom",
                        "Custom",
                        "",
                        ApiKind::OpenAiChatCompletions,
                        AuthHeaderMode::Bearer,
                        None,
                    ),
                ];

                let api_kinds: &[(ApiKind, &str)] = &[
                    (ApiKind::OpenAiChatCompletions, "Chat Completions"),
                    (ApiKind::OpenAiResponses, "Responses"),
                    (ApiKind::AnthropicMessages, "Anthropic Messages"),
                    (ApiKind::GeminiGenerateContent, "Gemini"),
                ];
                let auth_modes: &[(AuthHeaderMode, &str)] = &[
                    (AuthHeaderMode::Bearer, "Bearer"),
                    (AuthHeaderMode::BifrostVirtualKey, "x-bf-vk"),
                    (AuthHeaderMode::ApiKeyHeader, "x-api-key"),
                    (AuthHeaderMode::GoogleApiKeyHeader, "x-goog-api-key"),
                    (AuthHeaderMode::None, "None"),
                ];
                let fallback_chain = self.settings.gateway.fallback_chain.clone();
                let gw_stream_reasoning = self.settings.gateway.stream_reasoning;
                let gw_parallel_tools = self.settings.gateway.enable_parallel_tool_calls;

                v_flex()
                    .gap_6()
                    .child(Self::section_header(
                        "Providers & Models",
                        Some("Use Bifrost Local with BIFROST_VIRTUAL_KEY or add direct/custom providers stored in the OS keychain."),
                        cx,
                    ))
                    .child(
                        h_flex()
                            .flex_wrap()
                            .gap_1p5()
                            .children(presets.iter().map(
                                |(id, label, url, api_kind, auth_mode, preset)| {
                                    let active = self.provider_preset.as_deref() == *preset
                                        && preset.is_some();
                                    let lbl = (*label).to_owned();
                                    let u = (*url).to_owned();
                                    let ak = *api_kind;
                                    let am = *auth_mode;
                                    let pr = preset.map(str::to_owned);
                                    div()
                                        .id(ElementId::from(*id))
                                        .px_3()
                                        .py_1()
                                        .rounded_full()
                                        .border_1()
                                        .border_color(if active { fg } else { border })
                                        .bg(if active { active_bg } else { bg })
                                        .text_size(px(12.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(if active { fg } else { muted_fg })
                                        .cursor(CursorStyle::PointingHand)
                                        .hover(move |s| s.bg(hover_bg).text_color(fg))
                                        .child(*label)
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.provider_name.update(cx, |i, cx| {
                                                i.set_value(
                                                    if lbl == "Custom" { "" } else { &lbl },
                                                    window,
                                                    cx,
                                                );
                                            });
                                            this.provider_base_url.update(cx, |i, cx| {
                                                i.set_value(&u, window, cx);
                                            });
                                            this.provider_api_kind = ak;
                                            this.provider_auth_mode = am;
                                            this.provider_preset.clone_from(&pr);
                                            cx.notify();
                                        }))
                                },
                            )),
                    )
                    .child(
                        v_flex()
                            .p_4()
                            .gap_3()
                            .rounded(px(12.))
                            .border_1()
                            .border_color(border)
                            .bg(bg)
                            .child(
                                Form::new()
                                    .child(
                                        Field::new()
                                            .label("Name")
                                            .child(Input::new(&self.provider_name)),
                                    )
                                    .child(
                                        Field::new()
                                            .label("Base URL")
                                            .child(Input::new(&self.provider_base_url)),
                                    )
                                    .child(
                                        Field::new()
                                            .label("API Format")
                                            .child(
                                                h_flex().flex_wrap().gap_1p5().children(
                                                    api_kinds.iter().map(|(kind, label)| {
                                                        let selected =
                                                            self.provider_api_kind == *kind;
                                                        let k = *kind;
                                                        div()
                                                            .id(ElementId::from(format!(
                                                                "prov-api-kind-{}",
                                                                kind.as_str()
                                                            )))
                                                            .px_2p5()
                                                            .py_1()
                                                            .rounded(px(8.))
                                                            .border_1()
                                                            .border_color(if selected {
                                                                fg
                                                            } else {
                                                                border
                                                            })
                                                            .bg(if selected {
                                                                active_bg
                                                            } else {
                                                                bg
                                                            })
                                                            .text_size(px(11.5))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(if selected {
                                                                fg
                                                            } else {
                                                                muted_fg
                                                            })
                                                            .cursor(CursorStyle::PointingHand)
                                                            .child(*label)
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    this.provider_api_kind = k;
                                                                    cx.notify();
                                                                },
                                                            ))
                                                    }),
                                                ),
                                            ),
                                    )
                                    .child(
                                        Field::new()
                                            .label("Auth Header")
                                            .child(
                                                h_flex().flex_wrap().gap_1p5().children(
                                                    auth_modes.iter().map(|(mode, label)| {
                                                        let selected =
                                                            self.provider_auth_mode == *mode;
                                                        let m = *mode;
                                                        div()
                                                            .id(ElementId::from(format!(
                                                                "prov-auth-mode-{label}"
                                                            )))
                                                            .px_2p5()
                                                            .py_1()
                                                            .rounded(px(8.))
                                                            .border_1()
                                                            .border_color(if selected {
                                                                fg
                                                            } else {
                                                                border
                                                            })
                                                            .bg(if selected {
                                                                active_bg
                                                            } else {
                                                                bg
                                                            })
                                                            .text_size(px(11.5))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(if selected {
                                                                fg
                                                            } else {
                                                                muted_fg
                                                            })
                                                            .cursor(CursorStyle::PointingHand)
                                                            .child(*label)
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    this.provider_auth_mode = m;
                                                                    cx.notify();
                                                                },
                                                            ))
                                                    }),
                                                ),
                                            ),
                                    )
                                    .child(
                                        Field::new()
                                            .label("API Key (optional when using env e.g. BIFROST_VIRTUAL_KEY; otherwise stored in OS keychain)")
                                            .child(Input::new(&self.provider_api_key)),
                                    )
                                    .footer(
                                        div()
                                            .id("settings-save-fetch-models")
                                            .px_4()
                                            .py_1p5()
                                            .rounded_full()
                                            .bg(primary)
                                            .text_color(primary_fg)
                                            .text_size(px(13.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .cursor(CursorStyle::PointingHand)
                                            .child(if self.fetching_models {
                                                "Fetching models…"
                                            } else {
                                                "Save & Fetch Models"
                                            })
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                let name = this
                                                    .provider_name
                                                    .read(cx)
                                                    .value()
                                                    .trim()
                                                    .to_owned();
                                                let base_url = this
                                                    .provider_base_url
                                                    .read(cx)
                                                    .value()
                                                    .trim()
                                                    .to_owned();
                                                let api_key = this
                                                    .provider_api_key
                                                    .read(cx)
                                                    .value()
                                                    .trim()
                                                    .to_owned();
                                                if name.is_empty() || base_url.is_empty() {
                                                    this.provider_status = Some(
                                                        "Enter both Name and Base URL.".to_owned(),
                                                    );
                                                    cx.notify();
                                                    return;
                                                }
                                                let mut req = ProviderSaveRequest::new(
                                                    name.clone(),
                                                    base_url.clone(),
                                                    this.provider_api_kind,
                                                    this.provider_auth_mode,
                                                );
                                                if let Some(ref preset) = this.provider_preset {
                                                    req = req.with_provider_preset(preset.clone());
                                                }
                                                if !api_key.is_empty() {
                                                    req = req.with_api_key(api_key.clone());
                                                }
                                                if let Some(cb) = on_save_req.clone() {
                                                    window.defer(cx, move |window, cx| {
                                                        cb(&req, window, cx);
                                                    });
                                                } else if let Some(cb) = on_save.clone() {
                                                    window.defer(cx, move |window, cx| {
                                                        cb(&name, &base_url, &api_key, window, cx);
                                                    });
                                                }
                                            })),
                                    ),
                            )
                            .when_some(self.provider_status.clone(), |col, status| {
                                col.child(
                                    div()
                                        .p_2p5()
                                        .rounded(px(8.))
                                        .bg(muted)
                                        .text_size(px(12.))
                                        .text_color(fg)
                                        .child(status),
                                )
                            }),
                    )
                    .child(
                        v_flex()
                            .p_4()
                            .gap_2p5()
                            .rounded(px(12.))
                            .border_1()
                            .border_color(border)
                            .bg(bg)
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(fg)
                                    .child(format!(
                                        "Saved Providers ({}) · Recorded Requests ({})",
                                        self.providers.len(),
                                        self.usage.total_requests
                                    )),
                            )
                            .children(self.providers.iter().map(|prov| {
                                let pid_fetch = prov.id.as_str().to_owned();
                                let pid_del = prov.id.as_str().to_owned();
                                let cb_fetch = on_fetch.clone();
                                let cb_del = on_delete.clone();
                                let auth_badge = match prov.auth_header_mode {
                                    AuthHeaderMode::BifrostVirtualKey => "x-bf-vk",
                                    AuthHeaderMode::ApiKeyHeader => "x-api-key",
                                    AuthHeaderMode::GoogleApiKeyHeader => "x-goog-api-key",
                                    AuthHeaderMode::None => "No auth",
                                    _ => "Bearer",
                                };
                                let source_label = prov.credential_source.label();
                                h_flex()
                                    .p_2p5()
                                    .rounded(px(8.))
                                    .border_1()
                                    .border_color(border)
                                    .justify_between()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        v_flex()
                                            .min_w_0()
                                            .flex_1()
                                            .gap_1()
                                            .child(
                                                h_flex()
                                                    .flex_wrap()
                                                    .gap_1p5()
                                                    .items_center()
                                                    .child(
                                                        div()
                                                            .text_size(px(12.5))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(fg)
                                                            .child(prov.name.clone()),
                                                    )
                                                    .child(
                                                        div()
                                                            .px_1p5()
                                                            .py_0p5()
                                                            .rounded_full()
                                                            .bg(muted)
                                                            .text_size(px(10.))
                                                            .text_color(muted_fg)
                                                            .child(prov.api_kind.as_str()),
                                                    )
                                                    .child(
                                                        div()
                                                            .px_1p5()
                                                            .py_0p5()
                                                            .rounded_full()
                                                            .bg(muted)
                                                            .text_size(px(10.))
                                                            .text_color(muted_fg)
                                                            .child(auth_badge),
                                                    )
                                                    .child(
                                                        div()
                                                            .px_1p5()
                                                            .py_0p5()
                                                            .rounded_full()
                                                            .border_1()
                                                            .border_color(border)
                                                            .text_size(px(10.))
                                                            .text_color(fg)
                                                            .child(source_label),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(11.))
                                                    .text_color(muted_fg)
                                                    .child(prov.base_url.clone()),
                                            ),
                                    )
                                    .child(
                                        h_flex()
                                            .gap_1()
                                            .child(
                                                div()
                                                    .id(ElementId::from(format!(
                                                        "prov-fetch-{}",
                                                        prov.id.as_str()
                                                    )))
                                                    .px_2p5()
                                                    .py_1()
                                                    .rounded_full()
                                                    .border_1()
                                                    .border_color(border)
                                                    .text_size(px(11.))
                                                    .text_color(fg)
                                                    .cursor(CursorStyle::PointingHand)
                                                    .hover(move |s| s.bg(hover_bg))
                                                    .child("Fetch models")
                                                    .on_click(move |_, window, cx| {
                                                        if let Some(cb) = &cb_fetch {
                                                            cb(&pid_fetch, window, cx);
                                                        }
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .id(ElementId::from(format!(
                                                        "prov-del-{}",
                                                        prov.id.as_str()
                                                    )))
                                                    .p_1p5()
                                                    .rounded_full()
                                                    .cursor(CursorStyle::PointingHand)
                                                    .text_color(muted_fg)
                                                    .hover(move |s| s.bg(hover_bg).text_color(fg))
                                                    .child(Icon::new(IconName::Trash).size(px(13.)))
                                                    .on_click(move |_, window, cx| {
                                                        if let Some(cb) = &cb_del {
                                                            cb(&pid_del, window, cx);
                                                        }
                                                    }),
                                            ),
                                    )
                            })),
                    )
                    // Gateway Runtime & Fallback Card
                    .child(
                        v_flex()
                            .p_4()
                            .gap_3()
                            .rounded(px(12.))
                            .border_1()
                            .border_color(border)
                            .bg(bg)
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(fg)
                                    .child("Gateway Runtime & Fallback"),
                            )
                            .child(
                                h_flex()
                                    .justify_between()
                                    .items_center()
                                    .child(
                                        v_flex()
                                            .child(
                                                div()
                                                    .text_size(px(12.5))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(fg)
                                                    .child("Stream reasoning"),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(11.5))
                                                    .text_color(muted_fg)
                                                    .child("Request and display thinking traces when supported"),
                                            ),
                                    )
                                    .child(toggle_switch(
                                        "gw-stream-reasoning",
                                        gw_stream_reasoning,
                                        cx,
                                        |this, window, cx| {
                                            this.settings.gateway.stream_reasoning =
                                                !this.settings.gateway.stream_reasoning;
                                            this.emit_settings(window, cx);
                                            cx.notify();
                                        },
                                    )),
                            )
                            .child(
                                h_flex()
                                    .justify_between()
                                    .items_center()
                                    .child(
                                        v_flex()
                                            .child(
                                                div()
                                                    .text_size(px(12.5))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(fg)
                                                    .child("Parallel tool calls"),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(11.5))
                                                    .text_color(muted_fg)
                                                    .child("Allow supported models to invoke multiple tools per turn"),
                                            ),
                                    )
                                    .child(toggle_switch(
                                        "gw-parallel-tools",
                                        gw_parallel_tools,
                                        cx,
                                        |this, window, cx| {
                                            this.settings.gateway.enable_parallel_tool_calls =
                                                !this.settings.gateway.enable_parallel_tool_calls;
                                            this.emit_settings(window, cx);
                                            cx.notify();
                                        },
                                    )),
                            )
                            .child(
                                Form::new()
                                    .child(
                                        Field::new()
                                            .label("Request timeout (ms)")
                                            .child(Input::new(&self.gw_timeout_input)),
                                    )
                                    .child(
                                        Field::new()
                                            .label("Max retries before fallback")
                                            .child(Input::new(&self.gw_max_retries_input)),
                                    )
                                    .child(
                                        Field::new()
                                            .label("Fallback context window (tokens)")
                                            .child(Input::new(&self.gw_context_limit_input)),
                                    ),
                            )
                            .when(!fallback_chain.is_empty(), |col| {
                                col.child(
                                    v_flex()
                                        .gap_1p5()
                                        .child(
                                            div()
                                                .text_size(px(12.))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(muted_fg)
                                                .child(format!(
                                                    "Fallback chain ({})",
                                                    fallback_chain.len()
                                                )),
                                        )
                                        .children(fallback_chain.iter().enumerate().map(
                                            |(idx, target)| {
                                                let total = fallback_chain.len();
                                                let prov_name = self
                                                    .providers
                                                    .iter()
                                                    .find(|p| p.id == target.provider_id)
                                                    .map_or_else(
                                                        || target.provider_id.as_str().to_owned(),
                                                        |p| p.name.clone(),
                                                    );
                                                h_flex()
                                                    .px_2p5()
                                                    .py_1p5()
                                                    .rounded(px(8.))
                                                    .border_1()
                                                    .border_color(border)
                                                    .justify_between()
                                                    .items_center()
                                                    .gap_2()
                                                    .child(
                                                        div()
                                                            .text_size(px(12.))
                                                            .text_color(fg)
                                                            .child(format!(
                                                                "{}. {} / {}",
                                                                idx + 1,
                                                                prov_name,
                                                                target.model_id
                                                            )),
                                                    )
                                                    .child(
                                                        h_flex()
                                                            .gap_1()
                                                            .when(idx > 0, |r| {
                                                                r.child(
                                                                    div()
                                                                        .id(ElementId::from(format!(
                                                                            "fb-up-{idx}"
                                                                        )))
                                                                        .px_1p5()
                                                                        .py_0p5()
                                                                        .rounded(px(6.))
                                                                        .border_1()
                                                                        .border_color(border)
                                                                        .text_size(px(10.5))
                                                                        .cursor(CursorStyle::PointingHand)
                                                                        .child("Up")
                                                                        .on_click(cx.listener(
                                                                            move |this, _, window, cx| {
                                                                                let chain = &mut this.settings.gateway.fallback_chain;
                                                                                if idx > 0 && idx < chain.len() {
                                                                                    chain.swap(idx, idx - 1);
                                                                                    this.emit_settings(window, cx);
                                                                                    cx.notify();
                                                                                }
                                                                            },
                                                                        )),
                                                                )
                                                            })
                                                            .when(idx + 1 < total, |r| {
                                                                r.child(
                                                                    div()
                                                                        .id(ElementId::from(format!(
                                                                            "fb-down-{idx}"
                                                                        )))
                                                                        .px_1p5()
                                                                        .py_0p5()
                                                                        .rounded(px(6.))
                                                                        .border_1()
                                                                        .border_color(border)
                                                                        .text_size(px(10.5))
                                                                        .cursor(CursorStyle::PointingHand)
                                                                        .child("Down")
                                                                        .on_click(cx.listener(
                                                                            move |this, _, window, cx| {
                                                                                let chain = &mut this.settings.gateway.fallback_chain;
                                                                                if idx + 1 < chain.len() {
                                                                                    chain.swap(idx, idx + 1);
                                                                                    this.emit_settings(window, cx);
                                                                                    cx.notify();
                                                                                }
                                                                            },
                                                                        )),
                                                                )
                                                            })
                                                            .child(
                                                                div()
                                                                    .id(ElementId::from(format!(
                                                                        "fb-rm-{idx}"
                                                                    )))
                                                                    .p_1()
                                                                    .cursor(CursorStyle::PointingHand)
                                                                    .text_color(muted_fg)
                                                                    .child(Icon::new(IconName::X).size(px(12.)))
                                                                    .on_click(cx.listener(
                                                                        move |this, _, window, cx| {
                                                                            let chain = &mut this.settings.gateway.fallback_chain;
                                                                            if idx < chain.len() {
                                                                                chain.remove(idx);
                                                                                this.emit_settings(window, cx);
                                                                                cx.notify();
                                                                            }
                                                                        },
                                                                    )),
                                                            ),
                                                    )
                                            },
                                        )),
                                )
                            }),
                    )
                    .when(!self.models.is_empty(), |col| {
                        col.child(
                            v_flex()
                                .p_4()
                                .gap_2p5()
                                .rounded(px(12.))
                                .border_1()
                                .border_color(border)
                                .bg(bg)
                                .child(
                                    h_flex()
                                        .justify_between()
                                        .items_center()
                                        .child(
                                            div()
                                                .text_size(px(13.))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(fg)
                                                .child(format!(
                                                    "Available Models ({})",
                                                    self.models.len()
                                                )),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.))
                                                .text_color(muted_fg)
                                                .child(format!(
                                                    "Active: {}",
                                                    if self.settings.gateway.default_model.is_empty()
                                                    {
                                                        "none"
                                                    } else {
                                                        &self.settings.gateway.default_model
                                                    }
                                                )),
                                        ),
                                )
                                .child(
                                    div()
                                        .px_3()
                                        .py_1()
                                        .rounded(px(8.))
                                        .border_1()
                                        .border_color(border)
                                        .child(Input::new(&self.model_search_input).appearance(false)),
                                )
                                .child(
                                    v_flex()
                                        .gap_1()
                                        .children(filtered_models.into_iter().map(|model| {
                                            let selected =
                                                self.settings.gateway.default_model == model.id
                                                    && self
                                                        .settings
                                                        .gateway
                                                        .default_provider_id
                                                        .as_ref()
                                                        .is_none_or(|pid| *pid == model.provider_id);
                                            let mid = model.id.clone();
                                            let pid = model.provider_id.as_str().to_owned();
                                            let fb_pid = model.provider_id.clone();
                                            let fb_mid = model.id.clone();
                                            let cb = on_select.clone();
                                            let cb_target = on_select_target.clone();
                                            let ctx_label = format!(
                                                "{}k ctx",
                                                model.effective_context_limit(
                                                    self.settings.gateway.context_window_limit
                                                ) / 1000
                                            );
                                            let price_label = model.pricing.map_or_else(
                                                || "Unpriced".to_owned(),
                                                |p| {
                                                    format!(
                                                        "${:.2}/${:.2}",
                                                        p.input_usd_micros_per_million as f64
                                                            / 1_000_000.0,
                                                        p.output_usd_micros_per_million as f64
                                                            / 1_000_000.0
                                                    )
                                                },
                                            );
                                            h_flex()
                                                .id(ElementId::from(format!(
                                                    "pick-model-{}-{}",
                                                    model.provider_id.as_str(),
                                                    model.id
                                                )))
                                                .px_3()
                                                .py_2()
                                                .rounded(px(8.))
                                                .border_1()
                                                .justify_between()
                                                .items_center()
                                                .gap_2()
                                                .cursor(CursorStyle::PointingHand)
                                                .when(selected, |el| {
                                                    el.border_color(fg).bg(active_bg)
                                                })
                                                .when(!selected, |el| {
                                                    el.border_color(border)
                                                        .hover(move |s| s.bg(hover_bg))
                                                })
                                                .child(
                                                    v_flex()
                                                        .min_w_0()
                                                        .flex_1()
                                                        .gap_0p5()
                                                        .child(
                                                            h_flex()
                                                                .flex_wrap()
                                                                .gap_1p5()
                                                                .items_center()
                                                                .child(
                                                                    div()
                                                                        .text_size(px(12.))
                                                                        .font_weight(FontWeight::MEDIUM)
                                                                        .text_color(fg)
                                                                        .child(model.name.clone()),
                                                                )
                                                                .when(!model.provider.is_empty(), |r| {
                                                                    r.child(
                                                                        div()
                                                                            .px_1p5()
                                                                            .py_0p5()
                                                                            .rounded_full()
                                                                            .bg(muted)
                                                                            .text_size(px(10.))
                                                                            .text_color(muted_fg)
                                                                            .child(model.provider.clone()),
                                                                    )
                                                                })
                                                                .child(
                                                                    div()
                                                                        .text_size(px(10.))
                                                                        .text_color(muted_fg)
                                                                        .child(ctx_label),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .text_size(px(10.))
                                                                        .text_color(muted_fg)
                                                                        .child(price_label),
                                                                ),
                                                        )
                                                        .child(
                                                            h_flex()
                                                                .flex_wrap()
                                                                .gap_1()
                                                                .items_center()
                                                                .child(
                                                                    div()
                                                                        .text_size(px(11.))
                                                                        .text_color(muted_fg)
                                                                        .child(model.id.clone()),
                                                                )
                                                                .when(model.capabilities.tools, |r| {
                                                                    r.child(div().text_size(px(9.5)).text_color(muted_fg).child("· tools"))
                                                                })
                                                                .when(model.capabilities.reasoning, |r| {
                                                                    r.child(div().text_size(px(9.5)).text_color(muted_fg).child("· reasoning"))
                                                                })
                                                                .when(model.capabilities.vision_input, |r| {
                                                                    r.child(div().text_size(px(9.5)).text_color(muted_fg).child("· vision"))
                                                                })
                                                                .when(model.capabilities.prompt_caching, |r| {
                                                                    r.child(div().text_size(px(9.5)).text_color(muted_fg).child("· cache"))
                                                                }),
                                                        ),
                                                )
                                                .child(
                                                    h_flex()
                                                        .gap_1p5()
                                                        .items_center()
                                                        .child(
                                                            div()
                                                                .id(ElementId::from(format!(
                                                                    "fb-add-{}-{}",
                                                                    model.provider_id.as_str(),
                                                                    model.id
                                                                )))
                                                                .px_2()
                                                                .py_0p5()
                                                                .rounded_full()
                                                                .border_1()
                                                                .border_color(border)
                                                                .text_size(px(10.))
                                                                .text_color(muted_fg)
                                                                .cursor(CursorStyle::PointingHand)
                                                                .hover(move |s| {
                                                                    s.bg(hover_bg).text_color(fg)
                                                                })
                                                                .child("+ Fallback")
                                                                .on_click(cx.listener(
                                                                    move |this, _, window, cx| {
                                                                        cx.stop_propagation();
                                                                        let target = ModelRouteTarget::new(
                                                                            if fb_pid.is_empty() {
                                                                                ProviderId::new("")
                                                                            } else {
                                                                                fb_pid.clone()
                                                                            },
                                                                            fb_mid.clone(),
                                                                        );
                                                                        if !this
                                                                            .settings
                                                                            .gateway
                                                                            .fallback_chain
                                                                            .contains(&target)
                                                                        {
                                                                            this.settings
                                                                                .gateway
                                                                                .fallback_chain
                                                                                .push(target);
                                                                            this.emit_settings(
                                                                                window, cx,
                                                                            );
                                                                            cx.notify();
                                                                        }
                                                                    },
                                                                )),
                                                        )
                                                        .when(selected, |el| {
                                                            el.child(
                                                                Icon::new(IconName::Check)
                                                                    .size(px(14.))
                                                                    .text_color(fg),
                                                            )
                                                        }),
                                                )
                                                .on_click(move |_, window, cx| {
                                                    if let Some(handler) = &cb_target {
                                                        handler(&pid, &mid, window, cx);
                                                    } else if let Some(handler) = &cb {
                                                        handler(&mid, window, cx);
                                                    }
                                                })
                                        })),
                                ),
                        )
                    })
                    .into_any_element()
            }
            SettingsSection::Permissions => {
                let on_remove = self.on_remove_allow_rule.clone();
                let on_remove_deny = self.on_remove_deny_rule.clone();
                let on_revoke_trust = self.on_revoke_trust.clone();
                v_flex()
                    .gap_5()
                    .child(Self::section_header(
                        "Permissions",
                        Some("Control how tools and shell commands request approval before running."),
                        cx,
                    ))
                    .child(
                        v_flex()
                            .p_4()
                            .gap_3()
                            .rounded(px(8.))
                            .border_1()
                            .border_color(border)
                            .bg(bg)
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(fg)
                                    .child("Default approval mode"),
                            )
                            .child(h_flex().flex_wrap().gap_2().children(
                                [
                                    PermissionMode::Ask,
                                    PermissionMode::AcceptEdits,
                                    PermissionMode::Plan,
                                    PermissionMode::Auto,
                                    PermissionMode::Bypass,
                                ]
                                .into_iter()
                                .map(|mode| {
                                    let selected = self.settings.default_permission_mode == mode;
                                    div()
                                        .id(ElementId::from(format!(
                                            "perm-default-{}",
                                            mode.label()
                                        )))
                                        .px_3()
                                        .py_1p5()
                                        .rounded_full()
                                        .border_1()
                                        .text_size(px(12.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .cursor(CursorStyle::PointingHand)
                                        .when(selected, |el| {
                                            el.border_color(fg).bg(active_bg).text_color(fg)
                                        })
                                        .when(!selected, |el| {
                                            el.border_color(border)
                                                .text_color(muted_fg)
                                                .hover(move |s| s.bg(hover_bg).text_color(fg))
                                        })
                                        .child(mode.label())
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.settings.default_permission_mode = mode;
                                            this.settings.bypass_enabled =
                                                matches!(mode, PermissionMode::Bypass);
                                            this.emit_settings(window, cx);
                                            cx.notify();
                                        }))
                                }),
                            )),
                    )
                    .child(
                        v_flex()
                            .p_4()
                            .gap_2()
                            .rounded(px(8.))
                            .border_1()
                            .border_color(border)
                            .bg(bg)
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(fg)
                                    .child(format!("Saved Allow Rules ({})", self.allow_rules.len())),
                            )
                            .when(self.allow_rules.is_empty(), |col| {
                                col.child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(muted_fg)
                                        .child("No permanent allow rules yet."),
                                )
                            })
                            .children(self.allow_rules.iter().map(|rule| {
                                let pat = rule.clone();
                                let cb = on_remove.clone();
                                h_flex()
                                    .justify_between()
                                    .items_center()
                                    .px_2p5()
                                    .py_1p5()
                                    .rounded(px(6.))
                                    .bg(muted)
                                    .child(div().text_size(px(12.)).text_color(fg).child(rule.clone()))
                                    .child(
                                        div()
                                            .id(ElementId::from(format!("rm-rule-{rule}")))
                                            .cursor(CursorStyle::PointingHand)
                                            .text_color(muted_fg)
                                            .hover(move |s| s.text_color(fg))
                                            .child(Icon::new(IconName::X).size(px(12.)))
                                            .on_click(move |_, window, cx| {
                                                if let Some(handler) = &cb {
                                                    handler(&pat, window, cx);
                                                }
                                            }),
                                    )
                            })),
                    )
                    .child(
                        v_flex()
                            .p_4()
                            .gap_2()
                            .rounded(px(8.))
                            .border_1()
                            .border_color(border)
                            .bg(bg)
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(fg)
                                    .child(format!("Saved Deny Rules ({})", self.deny_rules.len())),
                            )
                            .when(self.deny_rules.is_empty(), |col| {
                                col.child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(muted_fg)
                                        .child("No permanent deny rules yet."),
                                )
                            })
                            .children(self.deny_rules.iter().map(|rule| {
                                let pat = rule.clone();
                                let cb = on_remove_deny.clone();
                                h_flex()
                                    .justify_between()
                                    .items_center()
                                    .px_2p5()
                                    .py_1p5()
                                    .rounded(px(6.))
                                    .bg(muted)
                                    .child(div().text_size(px(12.)).text_color(fg).child(rule.clone()))
                                    .child(
                                        div()
                                            .id(ElementId::from(format!("rm-deny-rule-{rule}")))
                                            .cursor(CursorStyle::PointingHand)
                                            .text_color(muted_fg)
                                            .hover(move |s| s.text_color(fg))
                                            .child(Icon::new(IconName::X).size(px(12.)))
                                            .on_click(move |_, window, cx| {
                                                if let Some(handler) = &cb {
                                                    handler(&pat, window, cx);
                                                }
                                            }),
                                    )
                            })),
                    )
                    .child(
                        v_flex()
                            .p_4()
                            .gap_2()
                            .rounded(px(8.))
                            .border_1()
                            .border_color(border)
                            .bg(bg)
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(fg)
                                    .child(format!(
                                        "Trusted Workspaces ({})",
                                        self.trusted_workspaces.len()
                                    )),
                            )
                            .when(self.trusted_workspaces.is_empty(), |col| {
                                col.child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(muted_fg)
                                        .child("No trusted workspaces."),
                                )
                            })
                            .children(self.trusted_workspaces.iter().map(|workspace| {
                                let path = workspace.clone();
                                let cb = on_revoke_trust.clone();
                                h_flex()
                                    .justify_between()
                                    .items_center()
                                    .gap_3()
                                    .px_2p5()
                                    .py_1p5()
                                    .rounded(px(6.))
                                    .bg(muted)
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .text_color(fg)
                                            .child(workspace.clone()),
                                    )
                                    .child(
                                        div()
                                            .id(ElementId::from(format!("revoke-trust-{workspace}")))
                                            .px_2()
                                            .py_0p5()
                                            .rounded(px(4.))
                                            .border_1()
                                            .border_color(border)
                                            .cursor(CursorStyle::PointingHand)
                                            .text_size(px(11.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(muted_fg)
                                            .hover(move |s| s.text_color(fg))
                                            .child("Revoke")
                                            .on_click(move |_, window, cx| {
                                                if let Some(handler) = &cb {
                                                    handler(&path, window, cx);
                                                }
                                            }),
                                    )
                            })),
                    )
                    .into_any_element()
            }
            SettingsSection::Environment => {
                let shell_label = self.shell_label.clone();
                let rg_label = if self.rg_available {
                    "Installed (fast regex search enabled)"
                } else {
                    "Not detected on PATH"
                };
                let mut categories: Vec<&str> = Vec::new();
                for tool in &self.tools {
                    if !categories.contains(&tool.category.as_str()) {
                        categories.push(tool.category.as_str());
                    }
                }

                v_flex()
                    .gap_5()
                    .child(Self::section_header(
                        "Environment",
                        Some("Shell runtime, workspace isolation, and built-in tools available in this session."),
                        cx,
                    ))
                    .child(
                        v_flex()
                            .p_4()
                            .gap_2p5()
                            .rounded(px(8.))
                            .border_1()
                            .border_color(border)
                            .bg(bg)
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(fg)
                                    .child("Shell & Runtime"),
                            )
                            .child(
                                h_flex()
                                    .justify_between()
                                    .items_center()
                                    .gap_4()
                                    .child(div().text_size(px(12.)).text_color(muted_fg).child("Command shell"))
                                    .child(div().text_size(px(12.)).font_weight(FontWeight::MEDIUM).text_color(fg).child(shell_label)),
                            )
                            .child(
                                h_flex()
                                    .justify_between()
                                    .items_center()
                                    .gap_4()
                                    .child(div().text_size(px(12.)).text_color(muted_fg).child("ripgrep (rg)"))
                                    .child(div().text_size(px(12.)).font_weight(FontWeight::MEDIUM).text_color(fg).child(rg_label)),
                            )
                            .child(
                                h_flex()
                                    .justify_between()
                                    .items_center()
                                    .gap_4()
                                    .child(div().text_size(px(12.)).text_color(muted_fg).child("Path boundary"))
                                    .child(div().text_size(px(12.)).font_weight(FontWeight::MEDIUM).text_color(fg).child("Contained to active workspace root")),
                            )
                            .child(
                                h_flex()
                                    .justify_between()
                                    .items_center()
                                    .gap_4()
                                    .child(div().text_size(px(12.)).text_color(muted_fg).child("Local store"))
                                    .child(div().text_size(px(11.)).text_color(muted_fg).child(self.db_path.clone())),
                            ),
                    )
                    .child(
                        v_flex()
                            .p_4()
                            .gap_4()
                            .rounded(px(8.))
                            .border_1()
                            .border_color(border)
                            .bg(bg)
                            .child(
                                h_flex()
                                    .justify_between()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_size(px(13.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(fg)
                                            .child(format!("Built-in Tools ({})", self.tools.len())),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(muted_fg)
                                            .child("Source: openagent-runtime"),
                                    ),
                            )
                            .when(self.tools.is_empty(), |col| {
                                col.child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(muted_fg)
                                        .child("No built-in tools registered."),
                                )
                            })
                            .children(categories.into_iter().map(|category| {
                                let group: Vec<&BuiltinToolInfo> = self
                                    .tools
                                    .iter()
                                    .filter(|t| t.category == category)
                                    .collect();
                                v_flex()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(muted_fg)
                                            .child(category.to_owned()),
                                    )
                                    .children(group.into_iter().map(|tool| {
                                        let badge = if tool.read_only {
                                            "Read-only"
                                        } else {
                                            "Approval"
                                        };
                                        h_flex()
                                            .px_3()
                                            .py_2()
                                            .gap_3()
                                            .rounded(px(6.))
                                            .bg(muted)
                                            .justify_between()
                                            .items_center()
                                            .child(
                                                v_flex()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .gap_0p5()
                                                    .child(
                                                        div()
                                                            .text_size(px(12.))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(fg)
                                                            .child(tool.name.clone()),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(11.))
                                                            .text_color(muted_fg)
                                                            .child(tool.description.clone()),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .flex_shrink_0()
                                                    .px_2()
                                                    .py_0p5()
                                                    .rounded_full()
                                                    .border_1()
                                                    .border_color(border)
                                                    .bg(bg)
                                                    .text_size(px(10.))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(if tool.read_only {
                                                        muted_fg
                                                    } else {
                                                        fg
                                                    })
                                                    .child(badge),
                                            )
                                    }))
                            })),
                    )
                    .into_any_element()
            }
            SettingsSection::Shortcuts => v_flex()
                .gap_5()
                .child(Self::section_header("Keyboard shortcuts", None, cx))
                .child(
                    v_flex()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(border)
                        .bg(bg)
                        .children(SHORTCUTS.iter().map(|(keys, desc)| {
                            h_flex()
                                .px_4()
                                .py_2p5()
                                .justify_between()
                                .items_center()
                                .border_b_1()
                                .border_color(border)
                                .child(div().text_size(px(12.)).text_color(muted_fg).child(*desc))
                                .child(
                                    div()
                                        .px_2p5()
                                        .py_0p5()
                                        .rounded_full()
                                        .bg(muted)
                                        .text_size(px(11.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(fg)
                                        .child(*keys),
                                )
                        })),
                )
                .into_any_element(),
            SettingsSection::About => v_flex()
                .gap_5()
                .child(Self::section_header("About", None, cx))
                .child(
                    v_flex()
                        .p_4()
                        .gap_2()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(border)
                        .bg(bg)
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(fg)
                                .child(format!("App Version: {}", self.app_version)),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(muted_fg)
                                .child(format!("Local Conversation Store: {}", self.db_path)),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(muted_fg)
                                .child(if self.keychain_active {
                                    "API Key Storage: OS keychain"
                                } else {
                                    "API Key Storage: In-memory only (OS keychain unavailable)"
                                }),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(muted_fg)
                                .child(self.credential_warning.clone().unwrap_or_default()),
                        ),
                )
                .into_any_element(),
            SettingsSection::Mcp => self.render_extensions_hub(cx).into_any_element(),
            SettingsSection::OpenAiPlugins => self.render_openai_plugins_section(cx).into_any_element(),
            SettingsSection::Skills => self.render_skills_section(cx).into_any_element(),
            SettingsSection::Hooks => {
                let on_add = self.on_add_hook.clone();
                let on_add_trig = self.extensions.on_add_hook_with_trigger.clone();
                let on_toggle = self.on_toggle_hook.clone();
                let on_del = self.on_delete_hook.clone();
                v_flex()
                    .gap_5()
                    .child(Self::section_header(
                        "Hooks",
                        Some("Shell commands executed automatically before/after tool calls, on session start, or at turn end."),
                        cx,
                    ))
                    .child(
                        v_flex()
                            .p_4()
                            .gap_3()
                            .rounded(px(8.))
                            .border_1()
                            .border_color(border)
                            .bg(bg)
                            .child(self.render_hook_trigger_row(cx))
                            .child(
                                Form::new()
                                    .child(Field::new().label("Hook name").child(Input::new(&self.hook_name_input)))
                                    .child(Field::new().label("Shell command").child(Input::new(&self.hook_command_input)))
                                    .child(Field::new().label("Tool matcher").child(Input::new(&self.hook_matcher_input)))
                                    .footer(
                                        div()
                                            .id("settings-add-hook")
                                            .px_4()
                                            .py_1p5()
                                            .rounded_full()
                                            .bg(primary)
                                            .text_color(primary_fg)
                                            .text_size(px(12.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .cursor(CursorStyle::PointingHand)
                                            .child(format!("Add {} hook", self.extensions.hook_trigger.label().to_lowercase()))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                let name = this.hook_name_input.read(cx).value().trim().to_owned();
                                                let cmd = this.hook_command_input.read(cx).value().trim().to_owned();
                                                let matcher = this.hook_matcher_input.read(cx).value().trim().to_owned();
                                                let trig = this.extensions.hook_trigger;
                                                if name.is_empty() || cmd.is_empty() {
                                                    return;
                                                }
                                                this.hook_name_input.update(cx, |i, cx| i.set_value("", window, cx));
                                                this.hook_command_input.update(cx, |i, cx| i.set_value("", window, cx));
                                                this.hook_matcher_input.update(cx, |i, cx| i.set_value("", window, cx));
                                                if let Some(cb) = on_add_trig.clone() {
                                                    window.defer(cx, move |window, cx| {
                                                        cb(&name, &cmd, &matcher, trig, window, cx);
                                                    });
                                                } else if let Some(cb) = on_add.clone() {
                                                    window.defer(cx, move |window, cx| {
                                                        cb(&name, &cmd, &matcher, window, cx);
                                                    });
                                                }
                                            })),
                                    ),
                            ),
                    )
                    .child(self.render_recent_hooks_panel(cx))
                    .child(
                        v_flex()
                            .p_4()
                            .gap_2()
                            .rounded(px(8.))
                            .border_1()
                            .border_color(border)
                            .bg(bg)
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(fg)
                                    .child(format!("Configured Hooks ({})", self.hooks.len())),
                            )
                            .when(self.hooks.is_empty(), |col| {
                                col.child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(muted_fg)
                                        .child("No lifecycle hooks configured yet."),
                                )
                            })
                            .children(self.hooks.iter().map(|hook| {
                                let hid_t = hook.id.as_str().to_owned();
                                let hid_d = hook.id.as_str().to_owned();
                                let cb_t = on_toggle.clone();
                                let cb_d = on_del.clone();
                                h_flex()
                                    .p_2p5()
                                    .gap_2()
                                    .rounded(px(6.))
                                    .bg(muted.opacity(0.45))
                                    .justify_between()
                                    .items_center()
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .child(
                                                div()
                                                    .text_size(px(12.))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(fg)
                                                    .child(format!("{} · {}", hook.name, hook.trigger.label())),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(11.))
                                                    .text_color(muted_fg)
                                                    .child(hook.command.clone()),
                                            ),
                                    )
                                    .child(
                                        h_flex()
                                            .gap_1()
                                            .child(
                                                div()
                                                    .id(ElementId::from(format!("hook-tog-{}", hook.id.as_str())))
                                                    .px_2()
                                                    .py_0p5()
                                                    .rounded(px(5.))
                                                    .border_1()
                                                    .border_color(border)
                                                    .text_size(px(10.5))
                                                    .text_color(fg)
                                                    .cursor(CursorStyle::PointingHand)
                                                    .child(if hook.enabled { "On" } else { "Off" })
                                                    .on_click(move |_, window, cx| {
                                                        if let Some(cb) = &cb_t {
                                                            cb(&hid_t, window, cx);
                                                        }
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .id(ElementId::from(format!("hook-del-{}", hook.id.as_str())))
                                                    .p_1()
                                                    .cursor(CursorStyle::PointingHand)
                                                    .text_color(muted_fg)
                                                    .child(Icon::new(IconName::Trash).size(px(12.)))
                                                    .on_click(move |_, window, cx| {
                                                        if let Some(cb) = &cb_d {
                                                            cb(&hid_d, window, cx);
                                                        }
                                                    }),
                                            ),
                                    )
                            })),
                    )
                    .into_any_element()
            }
            SettingsSection::Memory => {
                let on_save = self.on_save_memory.clone();
                v_flex()
                    .gap_5()
                    .child(Self::section_header(
                        "Memory (AGENTS.md)",
                        Some("Persistent instructions injected into every agent turn: global preferences plus project-specific AGENTS.md."),
                        cx,
                    ))
                    .child(
                        v_flex()
                            .p_4()
                            .gap_3()
                            .rounded(px(8.))
                            .border_1()
                            .border_color(border)
                            .bg(bg)
                            .child(
                                v_flex()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(fg)
                                            .child("Global memory"),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .min_h(px(90.))
                                            .px_3()
                                            .py_2()
                                            .rounded(px(6.))
                                            .border_1()
                                            .border_color(border)
                                            .child(Textarea::new(&self.global_memory_input).appearance(false)),
                                    ),
                            )
                            .child(
                                v_flex()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(fg)
                                            .child("Project AGENTS.md"),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .min_h(px(120.))
                                            .px_3()
                                            .py_2()
                                            .rounded(px(6.))
                                            .border_1()
                                            .border_color(border)
                                            .child(Textarea::new(&self.project_memory_input).appearance(false)),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .justify_between()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(muted_fg)
                                            .child(
                                                self.memory_status_msg
                                                    .clone()
                                                    .unwrap_or_default(),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id("settings-save-memory")
                                            .px_4()
                                            .py_1p5()
                                            .rounded_full()
                                            .bg(primary)
                                            .text_color(primary_fg)
                                            .text_size(px(12.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .cursor(CursorStyle::PointingHand)
                                            .child("Save Memory")
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                let g = this.global_memory_input.read(cx).value().to_string();
                                                let p = this.project_memory_input.read(cx).value().to_string();
                                                if let Some(cb) = on_save.clone() {
                                                    window.defer(cx, move |window, cx| {
                                                        cb(&g, &p, window, cx);
                                                    });
                                                }
                                            })),
                                    ),
                            ),
                    )
                    .into_any_element()
            }
            _ => v_flex()
                .gap_5()
                .child(Self::section_header("Settings", None, cx))
                .into_any_element(),
        }
    }
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.project_memory_dirty {
            self.project_memory_dirty = false;
            let project = self.workspace_agents_md.clone();
            if &*self.project_memory_input.read(cx).value() != project.as_str() {
                self.project_memory_input.update(cx, |t, cx| {
                    t.set_value(&project, window, cx);
                });
            }
        }
        let on_back = self.on_back.clone();
        let on_back_crumb = self.on_back.clone();
        let fg = cx.theme().foreground;
        let muted_fg = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let bg = cx.theme().background;
        let sidebar_bg = cx.theme().sidebar;
        let hover_bg = cx.theme().list_hover;
        let active_bg = cx.theme().list_active;
        let is_maximized = window.is_maximized();
        let needle = self.search_query.trim().to_lowercase();

        h_flex()
            .items_stretch()
            .size_full()
            .p_3()
            .gap_3()
            .bg(sidebar_bg)
            // Left Settings Navigation Sidebar (matches Stitch Screen 3)
            .child(
                v_flex()
                    .w(px(240.))
                    .h_full()
                    .flex_shrink_0()
                    .py_1()
                    .px_1()
                    .justify_between()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_h_0()
                            .gap_3()
                            .child(
                                h_flex()
                                    .id("settings-back")
                                    .px_1()
                                    .py_1()
                                    .gap_1()
                                    .items_center()
                                    .rounded(px(8.))
                                    .cursor(CursorStyle::PointingHand)
                                    .text_color(muted_fg)
                                    .hover(move |s| s.text_color(fg))
                                    .child(Icon::new(IconName::ChevronLeft).size(px(14.)))
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .font_weight(FontWeight::MEDIUM)
                                            .child("Back to app"),
                                    )
                                    .on_click(move |_, window, cx| {
                                        if let Some(cb) = &on_back {
                                            cb(window, cx);
                                        }
                                    }),
                            )
                            .child(
                                div()
                                    .px_1()
                                    .text_size(px(15.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(fg)
                                    .child("Settings"),
                            )
                            .child(
                                h_flex()
                                    .h(px(32.))
                                    .px_2()
                                    .gap_2()
                                    .items_center()
                                    .rounded(px(8.))
                                    .bg(bg)
                                    .border_1()
                                    .border_color(border)
                                    .child(
                                        Icon::new(IconName::Search)
                                            .size(px(14.))
                                            .text_color(muted_fg),
                                    )
                                    .child(
                                        div().flex_1().min_w_0().child(
                                            Input::new(&self.search_input).appearance(false),
                                        ),
                                    ),
                            )
                            .child(
                                v_flex()
                                    .id("settings-nav-scroll")
                                    .flex_1()
                                    .min_h_0()
                                    .overflow_y_scroll()
                                    .gap_3()
                                    .children(SETTINGS_GROUPS.iter().filter_map(
                                        |(group_label, sections)| {
                                            let visible: Vec<SettingsSection> = sections
                                                .iter()
                                                .copied()
                                                .filter(|s| {
                                                    needle.is_empty()
                                                        || s.label().to_lowercase().contains(&needle)
                                                })
                                                .collect();
                                            if visible.is_empty() {
                                                return None;
                                            }
                                            Some(
                                                v_flex()
                                                    .gap_0p5()
                                                    .child(
                                                        div()
                                                            .px_2()
                                                            .pb_0p5()
                                                            .text_size(px(11.5))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(muted_fg)
                                                            .child(*group_label),
                                                    )
                                                    .children(visible.into_iter().map(|section| {
                                                        let active = section == self.active_section;
                                                        h_flex()
                                                            .id(ElementId::from(format!(
                                                                "settings-nav-{}",
                                                                section.label()
                                                            )))
                                                            .w_full()
                                                            .px_2()
                                                            .py_1p5()
                                                            .gap_2()
                                                            .items_center()
                                                            .rounded(px(8.))
                                                            .cursor(CursorStyle::PointingHand)
                                                            .when(active, |el| {
                                                                el.bg(active_bg).text_color(fg)
                                                            })
                                                            .when(!active, |el| {
                                                                el.text_color(fg).hover(move |s| {
                                                                    s.bg(active_bg)
                                                                })
                                                            })
                                                            .child(
                                                                Icon::new(section_icon(section))
                                                                    .size(px(14.5))
                                                                    .text_color(if active {
                                                                        fg
                                                                    } else {
                                                                        muted_fg
                                                                    }),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(px(13.))
                                                                    .font_weight(if active {
                                                                        FontWeight::MEDIUM
                                                                    } else {
                                                                        FontWeight::NORMAL
                                                                    })
                                                                    .child(section.label()),
                                                            )
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    this.active_section = section;
                                                                    cx.notify();
                                                                },
                                                            ))
                                                    })),
                                            )
                                        },
                                    )),
                            ),
                    )
                    // Bottom identity row matching Stitch Screen 3
                    .child(
                        h_flex()
                            .pt_3()
                            .px_1()
                            .gap_2()
                            .items_center()
                            .border_t_1()
                            .border_color(border)
                            .child(
                                div()
                                    .size(px(28.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .flex_shrink_0()
                                    .rounded_full()
                                    .bg(active_bg)
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(fg)
                                    .child("OA"),
                            )
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(fg)
                                    .child("openagent"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(muted_fg)
                                    .child(format!("v{}", self.app_version)),
                            ),
                    ),
            )
            // Floating Main Settings Content Panel (matches Stitch Screen 3)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .h_full()
                    .rounded(px(16.))
                    .border_1()
                    .border_color(border)
                    .bg(bg)
                    .shadow(card_shadow())
                    .overflow_hidden()
                    // Breadcrumb header + frameless drag spacer + window controls
                    .child(
                        h_flex()
                            .w_full()
                            .h(px(46.))
                            .px_4()
                            .gap_2()
                            .items_center()
                            .flex_shrink_0()
                            .border_b_1()
                            .border_color(border)
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .items_center()
                                    .child(
                                        div()
                                            .id("settings-crumb-root")
                                            .text_size(px(13.))
                                            .text_color(muted_fg)
                                            .cursor(CursorStyle::PointingHand)
                                            .hover(move |s| s.text_color(fg))
                                            .child("Settings")
                                            .on_click(move |_, window, cx| {
                                                if let Some(cb) = &on_back_crumb {
                                                    cb(window, cx);
                                                }
                                            }),
                                    )
                                    .child(div().text_size(px(13.)).text_color(muted_fg).child("/"))
                                    .child(
                                        div()
                                            .text_size(px(13.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(fg)
                                            .child(self.active_section.label()),
                                    ),
                            )
                            .child(
                                div()
                                    .id("settings-drag-spacer")
                                    .flex_1()
                                    .h_full()
                                    .on_mouse_down(MouseButton::Left, |_, window, _| {
                                        window.start_window_move();
                                    })
                                    .on_double_click(|_, window, _| {
                                        window.zoom_window();
                                    }),
                            )
                            .child(
                                h_flex()
                                    .gap_0p5()
                                    .items_center()
                                    .child(
                                        div()
                                            .id("settings-win-minimize")
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .size(px(26.))
                                            .rounded(px(6.))
                                            .cursor(CursorStyle::PointingHand)
                                            .text_color(muted_fg)
                                            .hover(move |s| s.bg(hover_bg).text_color(fg))
                                            .child(Icon::new(IconName::Minus).size(px(13.)))
                                            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                                                window.prevent_default();
                                                cx.stop_propagation();
                                            })
                                            .on_click(|_, window, cx| {
                                                cx.stop_propagation();
                                                window.minimize_window();
                                            }),
                                    )
                                    .child(
                                        div()
                                            .id("settings-win-maximize")
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .size(px(26.))
                                            .rounded(px(6.))
                                            .cursor(CursorStyle::PointingHand)
                                            .text_color(muted_fg)
                                            .hover(move |s| s.bg(hover_bg).text_color(fg))
                                            .child(
                                                Icon::new(if is_maximized {
                                                    IconName::Copy
                                                } else {
                                                    IconName::Square
                                                })
                                                .size(px(11.)),
                                            )
                                            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                                                window.prevent_default();
                                                cx.stop_propagation();
                                            })
                                            .on_click(|_, window, cx| {
                                                cx.stop_propagation();
                                                window.zoom_window();
                                            }),
                                    )
                                    .child(
                                        div()
                                            .id("settings-win-close")
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .size(px(26.))
                                            .rounded(px(6.))
                                            .cursor(CursorStyle::PointingHand)
                                            .text_color(muted_fg)
                                            .hover(move |s| s.bg(active_bg).text_color(fg))
                                            .child(Icon::new(IconName::X).size(px(13.)))
                                            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                                                window.prevent_default();
                                                cx.stop_propagation();
                                            })
                                            .on_click(|_, window, cx| {
                                                cx.stop_propagation();
                                                window.remove_window();
                                            }),
                                    ),
                            ),
                    )
                    // Centered scrollable settings form body
                    .child(
                        v_flex()
                            .id("settings-content-scroll")
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .overflow_y_scroll()
                            .items_center()
                            .px_6()
                            .py_8()
                            .child(
                                div()
                                    .w_full()
                                    .max_w(px(600.))
                                    .child(motion_fade_up(
                                        format!("settings-section-{:?}", self.active_section),
                                        0,
                                        self.render_section_content(cx),
                                    )),
                            ),
                    ),
            )
    }
}
