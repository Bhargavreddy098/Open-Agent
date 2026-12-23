//! Host shell wiring for the Plugin, MCP, Skill, and Hook ecosystem.

use crate::app::OpenAgentShell;
use gpui_kit::{Context, WeakEntity};
use openagent_feature_settings::SettingsView;
use openagent_protocol::{
    HookConfig, HookId, HookTrigger, McpServerConfig, McpTransportKind, SkillInfo,
    ToolApprovalDefault,
};
use openagent_runtime::{
    FreehandExtensions, check_plugin_prerequisites_cached, install_openai_plugin,
    install_plugin_from_catalog, install_plugin_from_git, install_plugin_from_local,
    load_bundled_catalog, load_openai_marketplace_entries, new_id, remove_plugin,
    set_plugin_enabled, sync_openai_marketplace_repo, update_plugin,
};
use std::collections::BTreeMap;
use std::path::Path;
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
    pub(super) fn refresh_extensions_cache(&mut self) {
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
    pub(super) fn sync_extensions_view(&self, cx: &mut Context<Self>) {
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
        let recent_hooks = self.recent_hooks.clone();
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
    pub(super) fn build_freehand_extensions(&self) -> FreehandExtensions {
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

    /// Attaches all Plugin, MCP HTTP, policy, secret, and Hooks callbacks onto `SettingsView`.
    pub(super) fn wire_extension_callbacks(view: &mut SettingsView, weak: WeakEntity<Self>) {
        let w = weak.clone();
        view.set_on_install_catalog(move |catalog_id, _, cx| {
            let cid = catalog_id.to_owned();
            if let Some(shell) = w.upgrade() {
                shell.update(cx, |this, cx| this.install_catalog_plugin(&cid, cx));
            }
        });

        let w = weak.clone();
        view.set_on_install_local_plugin(move |path, _, cx| {
            let p = path.to_owned();
            if let Some(shell) = w.upgrade() {
                shell.update(cx, |this, cx| this.install_local_plugin(&p, cx));
            }
        });

        let w = weak.clone();
        view.set_on_install_git_plugin(move |url, _, cx| {
            let u = url.to_owned();
            if let Some(shell) = w.upgrade() {
                shell.update(cx, |this, cx| this.install_git_plugin(&u, cx));
            }
        });

        let w = weak.clone();
        view.set_on_sync_openai(move |_, cx| {
            if let Some(shell) = w.upgrade() {
                shell.update(cx, super::app::OpenAgentShell::sync_openai_marketplace);
            }
        });

        let w = weak.clone();
        view.set_on_install_openai(move |name, _, cx| {
            let plugin_name = name.to_owned();
            if let Some(shell) = w.upgrade() {
                shell.update(cx, |this, cx| {
                    this.install_openai_plugin_by_name(&plugin_name, cx);
                });
            }
        });

        let w = weak.clone();
        view.set_on_toggle_plugin(move |pid, _, cx| {
            let id = pid.to_owned();
            if let Some(shell) = w.upgrade() {
                shell.update(cx, |this, cx| this.toggle_plugin(&id, cx));
            }
        });

        let w = weak.clone();
        view.set_on_update_plugin(move |pid, _, cx| {
            let id = pid.to_owned();
            if let Some(shell) = w.upgrade() {
                shell.update(cx, |this, cx| this.update_plugin_by_id(&id, cx));
            }
        });

        let w = weak.clone();
        view.set_on_remove_plugin(move |pid, _, cx| {
            let id = pid.to_owned();
            if let Some(shell) = w.upgrade() {
                shell.update(cx, |this, cx| this.remove_plugin_by_id(&id, cx));
            }
        });

        let w = weak.clone();
        view.set_on_set_plugin_policy(move |pid, policy, _, cx| {
            let id = pid.to_owned();
            if let Some(shell) = w.upgrade() {
                shell.update(cx, |this, cx| this.set_plugin_policy(&id, policy, cx));
            }
        });

        let w = weak.clone();
        view.set_on_save_plugin_secret(move |pid, env_var, value, _, cx| {
            let (id, env, val) = (pid.to_owned(), env_var.to_owned(), value.to_owned());
            if let Some(shell) = w.upgrade() {
                shell.update(cx, |this, cx| this.save_plugin_secret(&id, &env, &val, cx));
            }
        });

        let w = weak.clone();
        view.set_on_add_mcp_http(move |name, url, token, _, cx| {
            let (n, u) = (name.to_owned(), url.to_owned());
            if let Some(shell) = w.upgrade() {
                shell.update(cx, |this, cx| this.add_mcp_http_server(n, u, token, cx));
            }
        });

        let w = weak.clone();
        view.set_on_set_mcp_policy(move |sid, policy, _, cx| {
            let id = sid.to_owned();
            if let Some(shell) = w.upgrade() {
                shell.update(cx, |this, cx| this.set_mcp_server_policy(&id, policy, cx));
            }
        });

        let w = weak;
        view.set_on_add_hook_with_trigger(move |name, cmd, matcher, trigger, _, cx| {
            let (n, c, m) = (name.to_owned(), cmd.to_owned(), matcher.to_owned());
            if let Some(shell) = w.upgrade() {
                shell.update(cx, |this, cx| {
                    this.store.data_mut().hooks.push(HookConfig {
                        id: HookId::new(new_id("hook")),
                        name: n,
                        trigger: if matches!(
                            trigger,
                            HookTrigger::PreToolUse
                                | HookTrigger::PostToolUse
                                | HookTrigger::OnSessionStart
                                | HookTrigger::OnTurnEnd
                        ) {
                            trigger
                        } else {
                            HookTrigger::PostToolUse
                        },
                        matcher: m,
                        command: c,
                        enabled: true,
                        plugin_id: None,
                    });
                    this.save_store(cx);
                    this.sync_views(cx);
                });
            }
        });
    }

    fn set_ext_status(&self, msg: impl Into<String>, cx: &mut Context<Self>) {
        let text = msg.into();
        self.settings_view.update(cx, |v, cx| {
            v.set_extensions_status_msg(Some(text), cx);
        });
    }

    fn install_catalog_plugin(&mut self, catalog_id: &str, cx: &mut Context<Self>) {
        let Some(entry) = self
            .catalog_entries
            .iter()
            .find(|e| e.id == catalog_id)
            .cloned()
        else {
            self.set_ext_status(format!("Catalog entry `{catalog_id}` not found."), cx);
            return;
        };
        match install_plugin_from_catalog(&mut self.store, &entry) {
            Ok(installed) => {
                self.refresh_extensions_cache();
                self.rescan_skills(cx);
                self.set_ext_status(
                    format!(
                        "Installed {} v{}. Configure credentials or policy if needed.",
                        installed.name, installed.version
                    ),
                    cx,
                );
                for sid in &installed.mcp_server_ids {
                    self.probe_mcp_by_id(sid, cx);
                }
                self.sync_views(cx);
            }
            Err(err) => self.set_ext_status(format!("Install failed: {err}"), cx),
        }
    }

    fn install_local_plugin(&mut self, path: &str, cx: &mut Context<Self>) {
        match install_plugin_from_local(&mut self.store, Path::new(path)) {
            Ok(installed) => {
                self.refresh_extensions_cache();
                self.rescan_skills(cx);
                self.set_ext_status(
                    format!(
                        "Installed local plugin {} v{}.",
                        installed.name, installed.version
                    ),
                    cx,
                );
                for sid in &installed.mcp_server_ids {
                    self.probe_mcp_by_id(sid, cx);
                }
                self.sync_views(cx);
            }
            Err(err) => self.set_ext_status(format!("Local install failed: {err}"), cx),
        }
    }

    fn sync_openai_marketplace(&mut self, cx: &mut Context<Self>) {
        self.settings_view.update(cx, |v, cx| {
            v.set_openai_status_msg(
                Some("Syncing https://github.com/openai/plugins.git ...".to_owned()),
                cx,
            );
        });
        let data_dir = self.store.data_dir().to_path_buf();
        cx.spawn(async move |weak, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { sync_openai_marketplace_repo(&data_dir) })
                .await;
            let _ = weak.update(cx, |this, cx| match res {
                Ok(entries) => {
                    let count = entries.len();
                    this.openai_marketplace_entries = entries;
                    this.settings_view.update(cx, |v, cx| {
                        v.set_openai_status_msg(
                            Some(format!(
                                "Synced {count} official plugin(s) from openai/plugins."
                            )),
                            cx,
                        );
                    });
                    this.sync_views(cx);
                }
                Err(err) => {
                    this.settings_view.update(cx, |v, cx| {
                        v.set_openai_status_msg(Some(format!("Sync failed: {err}")), cx);
                    });
                }
            });
        })
        .detach();
    }

    fn install_openai_plugin_by_name(&mut self, plugin_name: &str, cx: &mut Context<Self>) {
        self.settings_view.update(cx, |v, cx| {
            v.set_openai_status_msg(
                Some(format!("Installing `{plugin_name}` from openai/plugins...")),
                cx,
            );
        });
        let data_dir = self.store.data_dir().to_path_buf();
        let name_owned = plugin_name.to_owned();
        cx.spawn(async move |weak, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let mut tmp_store = openagent_runtime::LocalStore::open(data_dir);
                    install_openai_plugin(&mut tmp_store, &name_owned)
                })
                .await;
            let _ = weak.update(cx, |this, cx| match res {
                Ok(installed) => {
                    this.store =
                        openagent_runtime::LocalStore::open(this.store.data_dir().to_path_buf());
                    this.openai_marketplace_entries =
                        load_openai_marketplace_entries(this.store.data_dir());
                    this.refresh_extensions_cache();
                    this.rescan_skills(cx);
                    this.settings_view.update(cx, |v, cx| {
                        v.set_openai_status_msg(
                            Some(format!(
                                "Installed {} v{} ({} MCP, {} skill(s)).",
                                installed.name,
                                installed.version,
                                installed.mcp_server_ids.len(),
                                installed.skill_ids.len()
                            )),
                            cx,
                        );
                    });
                    this.sync_views(cx);
                }
                Err(err) => {
                    this.settings_view.update(cx, |v, cx| {
                        v.set_openai_status_msg(Some(format!("Install failed: {err}")), cx);
                    });
                }
            });
        })
        .detach();
    }

    fn install_git_plugin(&mut self, url: &str, cx: &mut Context<Self>) {
        self.set_ext_status(format!("Cloning plugin from {url}..."), cx);
        let data_dir = self.store.data_dir().to_path_buf();
        let url_owned = url.to_owned();
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let mut tmp_store = openagent_runtime::LocalStore::open(data_dir);
                    install_plugin_from_git(&mut tmp_store, &url_owned, None)
                })
                .await;
            let _ = weak.update(cx, |this, cx| match res {
                Ok(installed) => {
                    this.store =
                        openagent_runtime::LocalStore::open(this.store.data_dir().to_path_buf());
                    this.refresh_extensions_cache();
                    this.rescan_skills(cx);
                    this.set_ext_status(
                        format!(
                            "Installed Git plugin {} v{}.",
                            installed.name, installed.version
                        ),
                        cx,
                    );
                    this.sync_views(cx);
                }
                Err(err) => this.set_ext_status(format!("Git install failed: {err}"), cx),
            });
        })
        .detach();
    }

    fn toggle_plugin(&mut self, plugin_id: &str, cx: &mut Context<Self>) {
        let next = self
            .store
            .data()
            .installed_plugins
            .iter()
            .find(|p| p.id == plugin_id)
            .is_none_or(|p| !p.enabled);
        match set_plugin_enabled(&mut self.store, &self.mcp_pool, plugin_id, next) {
            Ok(true) => {
                self.refresh_extensions_cache();
                self.rescan_skills(cx);
                self.set_ext_status(
                    format!(
                        "Plugin `{plugin_id}` {}.",
                        if next { "enabled" } else { "disabled" }
                    ),
                    cx,
                );
                self.sync_views(cx);
            }
            Ok(false) => self.set_ext_status(format!("Plugin `{plugin_id}` not found."), cx),
            Err(err) => self.set_ext_status(format!("Toggle failed: {err}"), cx),
        }
    }

    fn update_plugin_by_id(&mut self, plugin_id: &str, cx: &mut Context<Self>) {
        match update_plugin(&mut self.store, plugin_id, &self.catalog_entries) {
            Ok(updated) => {
                self.refresh_extensions_cache();
                self.rescan_skills(cx);
                self.set_ext_status(
                    format!("Updated {} to v{}.", updated.name, updated.version),
                    cx,
                );
                self.sync_views(cx);
            }
            Err(err) => self.set_ext_status(format!("Update failed: {err}"), cx),
        }
    }

    fn remove_plugin_by_id(&mut self, plugin_id: &str, cx: &mut Context<Self>) {
        match remove_plugin(&mut self.store, &self.mcp_pool, plugin_id) {
            Ok(_) => {
                self.mcp_statuses
                    .retain(|s| s.plugin_id.as_deref() != Some(plugin_id));
                let _ = self.secrets.remove_all_scoped_secrets("plugin", plugin_id);
                self.refresh_extensions_cache();
                self.rescan_skills(cx);
                self.set_ext_status(format!("Removed plugin `{plugin_id}`."), cx);
                self.sync_views(cx);
            }
            Err(err) => self.set_ext_status(format!("Remove failed: {err}"), cx),
        }
    }

    fn set_plugin_policy(
        &mut self,
        plugin_id: &str,
        policy: ToolApprovalDefault,
        cx: &mut Context<Self>,
    ) {
        self.store
            .data_mut()
            .plugin_permissions
            .entry(plugin_id.to_owned())
            .or_default()
            .default_mcp_policy = policy;
        for srv in &mut self.store.data_mut().mcp_servers {
            if srv.plugin_id.as_deref() == Some(plugin_id) {
                srv.default_policy = policy;
            }
        }
        self.save_store(cx);
        self.set_ext_status(
            format!("Set `{plugin_id}` default policy to {}.", policy.label()),
            cx,
        );
        self.bump_policy_generation(cx);
    }

    fn save_plugin_secret(
        &mut self,
        plugin_id: &str,
        env_var: &str,
        value: &str,
        cx: &mut Context<Self>,
    ) {
        match self
            .secrets
            .set_scoped_secret("plugin", plugin_id, env_var, value)
        {
            Ok(()) => {
                self.refresh_extensions_cache();
                self.set_ext_status(
                    format!("Saved encrypted credential `{env_var}` for `{plugin_id}`."),
                    cx,
                );
                self.sync_views(cx);
            }
            Err(err) => self.set_ext_status(format!("Credential save warning: {err}"), cx),
        }
    }

    fn add_mcp_http_server(
        &mut self,
        name: String,
        url: String,
        token: &str,
        cx: &mut Context<Self>,
    ) {
        let id = new_id("mcp");
        let mut headers = BTreeMap::new();
        let mut secret_env_refs = Vec::new();
        if !token.trim().is_empty() {
            let _ = self
                .secrets
                .set_scoped_secret("mcp", &id, "API_TOKEN", token.trim());
            headers.insert("Authorization".to_owned(), "Bearer ${API_TOKEN}".to_owned());
            secret_env_refs.push("API_TOKEN".to_owned());
        }
        let cfg = McpServerConfig {
            id: id.clone(),
            name,
            transport: McpTransportKind::Http,
            command: String::new(),
            args: Vec::new(),
            env: BTreeMap::new(),
            headers,
            secret_env_refs,
            url,
            enabled: true,
            timeout_ms: 25_000,
            plugin_id: None,
            default_policy: ToolApprovalDefault::Ask,
            cached_tools: Vec::new(),
        };
        self.store.data_mut().mcp_servers.insert(0, cfg);
        self.save_store(cx);
        self.sync_views(cx);
        self.probe_mcp_by_id(&id, cx);
    }

    fn set_mcp_server_policy(
        &mut self,
        server_id: &str,
        policy: ToolApprovalDefault,
        cx: &mut Context<Self>,
    ) {
        if let Some(srv) = self
            .store
            .data_mut()
            .mcp_servers
            .iter_mut()
            .find(|s| s.id == server_id)
        {
            srv.default_policy = policy;
        }
        self.save_store(cx);
        self.bump_policy_generation(cx);
    }

    /// Re-probes every enabled MCP server concurrently on background threads.
    pub(super) fn reconnect_all_mcp(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<String> = self
            .store
            .data()
            .mcp_servers
            .iter()
            .filter(|s| s.enabled)
            .map(|s| s.id.clone())
            .collect();
        for id in ids {
            self.probe_mcp_by_id(&id, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{hooks_for_workspace_trust, skills_for_workspace_trust};
    use openagent_protocol::{HookConfig, HookId, HookTrigger, SkillInfo, SkillMode};
    use std::collections::BTreeMap;

    fn skill(id: &str, scope: &str) -> SkillInfo {
        SkillInfo {
            id: id.to_owned(),
            name: id.to_owned(),
            description: String::new(),
            scope: scope.to_owned(),
            path: String::new(),
            enabled: true,
            active: false,
            mode: SkillMode::Auto,
            plugin_id: None,
            license: None,
            compatibility: None,
            metadata: BTreeMap::new(),
            allowed_tools: Vec::new(),
            has_scripts: false,
            has_references: false,
            has_assets: false,
        }
    }

    fn hook(id: &str) -> HookConfig {
        HookConfig {
            id: HookId::new(id.to_owned()),
            name: id.to_owned(),
            trigger: HookTrigger::PostToolUse,
            matcher: String::new(),
            command: "echo test".to_owned(),
            enabled: true,
            plugin_id: None,
        }
    }

    #[test]
    fn untrusted_workspace_drops_workspace_skills_and_keeps_global() {
        let input = vec![
            skill("ws", "workspace"),
            skill("global", "global"),
            skill("plugin", "plugin"),
        ];
        let kept = skills_for_workspace_trust(input, false);
        let ids: Vec<&str> = kept.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, vec!["global", "plugin"]);
    }

    #[test]
    fn untrusted_workspace_drops_all_hooks() {
        let input = vec![hook("hook-1"), hook("hook-2")];
        let kept = hooks_for_workspace_trust(input, false);
        assert_eq!(kept, Vec::<HookConfig>::new());
    }

    #[test]
    fn trusted_workspace_keeps_skills_and_hooks_unchanged() {
        let skills = vec![
            skill("ws", "workspace"),
            skill("global", "global"),
            skill("plugin", "plugin"),
        ];
        let kept_skills = skills_for_workspace_trust(skills.clone(), true);
        assert_eq!(kept_skills, skills);

        let hooks = vec![hook("hook-1"), hook("hook-2")];
        let kept_hooks = hooks_for_workspace_trust(hooks.clone(), true);
        assert_eq!(kept_hooks, hooks);
    }
}
