use super::SettingsView;
use super::widgets::set_input_value;
use gpui_kit::{App, Context, Window};
use openagent_protocol::{
    AppSettings, BuiltinToolInfo, FreehandConfig, HookConfig, McpServerConfig, McpServerStatus,
    ModelConfig, MotionPreference, ProviderConnection, ProviderSaveRequest, SettingsSection,
    SkillInfo, ThemeAppearance, UsageSummary,
};
use std::rc::Rc;

impl SettingsView {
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

    /// Updates the names (never values) of detected provider environment variables.
    pub fn set_detected_env_vars(&mut self, vars: Vec<String>, cx: &mut Context<Self>) {
        if self.detected_env_vars != vars {
            self.detected_env_vars = vars;
            cx.notify();
        }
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

    /// Updates the read-only managed gateway availability card.
    pub fn set_managed_status(
        &mut self,
        status: Option<String>,
        available: bool,
        cx: &mut Context<Self>,
    ) {
        self.managed_status = status;
        self.managed_available = available;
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
}
