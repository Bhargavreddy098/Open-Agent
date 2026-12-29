//! Host shell wiring for the Plugin, MCP, Skill, and Hook ecosystem.

mod actions;
mod callbacks;
#[cfg(test)]
mod tests;

use crate::app::OpenAgentShell;
use gpui_kit::Context;
use openagent_protocol::{HookConfig, SkillInfo};
use openagent_runtime::{
    FreehandExtensions, check_plugin_prerequisites_cached, load_bundled_catalog,
    load_openai_marketplace_entries,
};
use std::collections::BTreeMap;
use std::sync::Arc;

/// Filters discovered skills for the active workspace trust state.
///
/// Workspace-scoped skills are dropped when `trusted` is `false`; global and
/// plugin-contributed skills remain available.
pub(super) fn skills_for_workspace_trust(skills: Vec<SkillInfo>, trusted: bool) -> Vec<SkillInfo> {
    if trusted {
        skills
    } else {
        skills
            .into_iter()
            .filter(|skill| skill.scope != "workspace")
            .collect()
    }
}

/// Returns hooks only when the active workspace is trusted.
///
/// Hooks execute shell commands in the workspace (including plugin-contributed
/// hooks), so they stay inactive until trust is granted.
pub(super) fn hooks_for_workspace_trust(hooks: Vec<HookConfig>, trusted: bool) -> Vec<HookConfig> {
    if trusted { hooks } else { Vec::new() }
}

impl OpenAgentShell {
    /// Reloads the bundled catalog and refreshes prerequisite status for catalog and installed plugins.
    pub(crate) fn refresh_extensions_cache(&mut self) {
        if self.catalog_entries.is_empty() {
            self.catalog_entries = load_bundled_catalog();
        }
        if self.openai_marketplace_entries.is_empty() {
            self.openai_marketplace_entries =
                load_openai_marketplace_entries(self.store.data_dir());
        }
        let mut bin_cache = BTreeMap::new();
        let mut prereqs = BTreeMap::new();
        for entry in &self.catalog_entries {
            let st = check_plugin_prerequisites_cached(entry, &self.secrets, &mut bin_cache);
            prereqs.insert(entry.id.clone(), st);
        }
        self.plugin_prereqs = prereqs;
    }

    /// Pushes current plugins, catalog, prerequisites, policies, secret key flags, and hook history into Settings.
    pub(crate) fn sync_extensions_view(&self, cx: &mut Context<Self>) {
        let plugins = self.store.data().installed_plugins.clone();
        let catalog = self.catalog_entries.clone();
        let prereqs = self.plugin_prereqs.clone();
        let permissions = self.store.data().plugin_permissions.clone();
        let mut configured_secrets = BTreeMap::new();
        for plugin in &plugins {
            let mut set_vars = self.secrets.list_scoped_keys("plugin", &plugin.id);
            for cred in &plugin.credentials {
                if !set_vars.contains(&cred.env_var)
                    && self
                        .secrets
                        .has_scoped_secret_or_env("plugin", &plugin.id, &cred.env_var)
                {
                    set_vars.push(cred.env_var.clone());
                }
            }
            configured_secrets.insert(plugin.id.clone(), set_vars);
        }
        let recent_hooks = self
            .run_coord
            .hooks_for_active(self.active_session_id.as_ref());
        let openai_entries = self.openai_marketplace_entries.clone();
        self.settings_view.update(cx, |v, cx| {
            v.set_extensions_data(
                plugins,
                catalog,
                prereqs,
                permissions,
                configured_secrets,
                recent_hooks,
                cx,
            );
            v.set_openai_marketplace_entries(openai_entries, cx);
        });
    }

    /// Builds an immutable extension snapshot passed into `run_freehand_turn()`.
    ///
    /// Untrusted workspaces receive no workspace-scoped skills and no hooks
    /// (including plugin-contributed hooks), so hooks and workspace skills stay
    /// inactive until trust is granted.
    pub(crate) fn build_freehand_extensions(&self) -> FreehandExtensions {
        let trusted = self.active_workspace_trusted();
        FreehandExtensions {
            mcp_servers: self.store.data().mcp_servers.clone(),
            mcp_statuses: self.mcp_statuses.clone(),
            mcp_pool: Some(Arc::clone(&self.mcp_pool)),
            secret_snapshot: self.secrets.secret_snapshot(),
            skills: skills_for_workspace_trust(self.discovered_skills.clone(), trusted),
            hooks: hooks_for_workspace_trust(self.store.data().hooks.clone(), trusted),
            plugin_permissions: self.store.data().plugin_permissions.clone(),
        }
    }
}
