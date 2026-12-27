//! Public extension setters on `SettingsView`.

use super::ExtensionsTab;
use crate::settings_view::SettingsView;
use gpui_kit::{App, Context, Window};
use openagent_protocol::{
    HookExecutionRecord, HookTrigger, InstalledPlugin, OpenAiMarketplaceEntry, PluginCatalogEntry,
    PluginPermissionPolicy, PrerequisiteStatus, ToolApprovalDefault,
};
use std::collections::BTreeMap;
use std::rc::Rc;

impl SettingsView {
    /// Updates installed plugins, catalog entries, prerequisites, policies, secret flags, and hook history.
    #[allow(clippy::too_many_arguments)]
    pub fn set_extensions_data(
        &mut self,
        plugins: Vec<InstalledPlugin>,
        catalog: Vec<PluginCatalogEntry>,
        prereqs: BTreeMap<String, PrerequisiteStatus>,
        plugin_permissions: BTreeMap<String, PluginPermissionPolicy>,
        configured_secrets: BTreeMap<String, Vec<String>>,
        recent_hooks: Vec<HookExecutionRecord>,
        cx: &mut Context<Self>,
    ) {
        self.extensions.plugins = plugins;
        self.extensions.catalog = catalog;
        self.extensions.prereqs = prereqs;
        self.extensions.plugin_permissions = plugin_permissions;
        self.extensions.configured_secrets = configured_secrets;
        self.extensions.recent_hooks = recent_hooks;
        cx.notify();
    }

    /// Updates status feedback banner shown in the Extensions hub.
    pub fn set_extensions_status_msg(&mut self, msg: Option<String>, cx: &mut Context<Self>) {
        self.extensions.status_msg = msg;
        cx.notify();
    }

    /// Switches the active sub-tab inside Plugins & MCP.
    pub fn set_extensions_tab(&mut self, tab: ExtensionsTab, cx: &mut Context<Self>) {
        self.extensions.tab = tab;
        cx.notify();
    }

    /// Updates cached entries synced from `https://github.com/openai/plugins.git`.
    pub fn set_openai_marketplace_entries(
        &mut self,
        entries: Vec<OpenAiMarketplaceEntry>,
        cx: &mut Context<Self>,
    ) {
        self.extensions.openai_entries = entries;
        cx.notify();
    }

    /// Updates status feedback banner shown in the `OpenAI` Plugins section.
    pub fn set_openai_status_msg(&mut self, msg: Option<String>, cx: &mut Context<Self>) {
        self.extensions.openai_status_msg = msg;
        cx.notify();
    }

    /// Registers callback that syncs `https://github.com/openai/plugins.git`.
    pub fn set_on_sync_openai(&mut self, cb: impl Fn(&mut Window, &mut App) + 'static) {
        self.extensions.on_sync_openai = Some(Rc::new(cb));
    }

    /// Registers callback that installs one plugin by name from `openai/plugins`.
    pub fn set_on_install_openai(&mut self, cb: impl Fn(&str, &mut Window, &mut App) + 'static) {
        self.extensions.on_install_openai = Some(Rc::new(cb));
    }

    /// Registers catalog install callback (`catalog_id`).
    pub fn set_on_install_catalog(&mut self, cb: impl Fn(&str, &mut Window, &mut App) + 'static) {
        self.extensions.on_install_catalog = Some(Rc::new(cb));
    }

    /// Registers local directory plugin install callback (`path`).
    pub fn set_on_install_local_plugin(
        &mut self,
        cb: impl Fn(&str, &mut Window, &mut App) + 'static,
    ) {
        self.extensions.on_install_local = Some(Rc::new(cb));
    }

    /// Registers Git repository plugin install callback (`url`).
    pub fn set_on_install_git_plugin(
        &mut self,
        cb: impl Fn(&str, &mut Window, &mut App) + 'static,
    ) {
        self.extensions.on_install_git = Some(Rc::new(cb));
    }

    /// Registers plugin enable/disable callback (`plugin_id`).
    pub fn set_on_toggle_plugin(&mut self, cb: impl Fn(&str, &mut Window, &mut App) + 'static) {
        self.extensions.on_toggle_plugin = Some(Rc::new(cb));
    }

    /// Registers plugin update callback (`plugin_id`).
    pub fn set_on_update_plugin(&mut self, cb: impl Fn(&str, &mut Window, &mut App) + 'static) {
        self.extensions.on_update_plugin = Some(Rc::new(cb));
    }

    /// Registers plugin remove callback (`plugin_id`).
    pub fn set_on_remove_plugin(&mut self, cb: impl Fn(&str, &mut Window, &mut App) + 'static) {
        self.extensions.on_remove_plugin = Some(Rc::new(cb));
    }

    /// Registers plugin default MCP permission policy callback.
    pub fn set_on_set_plugin_policy(
        &mut self,
        cb: impl Fn(&str, ToolApprovalDefault, &mut Window, &mut App) + 'static,
    ) {
        self.extensions.on_set_plugin_policy = Some(Rc::new(cb));
    }

    /// Registers scoped plugin credential save callback (`plugin_id`, `env_var`, `value`).
    pub fn set_on_save_plugin_secret(
        &mut self,
        cb: impl Fn(&str, &str, &str, &mut Window, &mut App) + 'static,
    ) {
        self.extensions.on_save_plugin_secret = Some(Rc::new(cb));
    }

    /// Registers Streamable HTTP MCP server add callback (`name`, `url`, `optional_token`).
    pub fn set_on_add_mcp_http(
        &mut self,
        cb: impl Fn(&str, &str, &str, &mut Window, &mut App) + 'static,
    ) {
        self.extensions.on_add_mcp_http = Some(Rc::new(cb));
    }

    /// Registers MCP server default permission policy callback.
    pub fn set_on_set_mcp_policy(
        &mut self,
        cb: impl Fn(&str, ToolApprovalDefault, &mut Window, &mut App) + 'static,
    ) {
        self.extensions.on_set_mcp_policy = Some(Rc::new(cb));
    }

    /// Registers lifecycle hook add callback with explicit trigger selection.
    pub fn set_on_add_hook_with_trigger(
        &mut self,
        cb: impl Fn(&str, &str, &str, HookTrigger, &mut Window, &mut App) + 'static,
    ) {
        self.extensions.on_add_hook_with_trigger = Some(Rc::new(cb));
    }
}
