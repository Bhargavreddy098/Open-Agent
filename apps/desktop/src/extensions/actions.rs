//! Plugin installation, lifecycle, credential, and MCP HTTP actions on `OpenAgentShell`.

use crate::app::OpenAgentShell;
use gpui_kit::Context;
use openagent_protocol::{McpServerConfig, McpTransportKind, ToolApprovalDefault};
use openagent_runtime::{
    install_openai_plugin, install_plugin_from_catalog, install_plugin_from_git,
    install_plugin_from_local, load_openai_marketplace_entries, new_id, remove_plugin,
    set_plugin_enabled, sync_openai_marketplace_repo, update_plugin,
};
use std::collections::BTreeMap;
use std::path::Path;

impl OpenAgentShell {
    fn set_ext_status(&self, msg: impl Into<String>, cx: &mut Context<Self>) {
        let text = msg.into();
        self.settings_view.update(cx, |v, cx| {
            v.set_extensions_status_msg(Some(text), cx);
        });
    }

    pub(super) fn install_catalog_plugin(&mut self, catalog_id: &str, cx: &mut Context<Self>) {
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

    pub(super) fn install_local_plugin(&mut self, path: &str, cx: &mut Context<Self>) {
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

    pub(super) fn sync_openai_marketplace(&mut self, cx: &mut Context<Self>) {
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

    pub(super) fn install_openai_plugin_by_name(
        &mut self,
        plugin_name: &str,
        cx: &mut Context<Self>,
    ) {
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

    pub(super) fn install_git_plugin(&mut self, url: &str, cx: &mut Context<Self>) {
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

    pub(super) fn toggle_plugin(&mut self, plugin_id: &str, cx: &mut Context<Self>) {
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

    pub(super) fn update_plugin_by_id(&mut self, plugin_id: &str, cx: &mut Context<Self>) {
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

    pub(super) fn remove_plugin_by_id(&mut self, plugin_id: &str, cx: &mut Context<Self>) {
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

    pub(super) fn set_plugin_policy(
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

    pub(super) fn save_plugin_secret(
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

    pub(super) fn add_mcp_http_server(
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

    pub(super) fn set_mcp_server_policy(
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
    pub(crate) fn reconnect_all_mcp(&mut self, cx: &mut Context<Self>) {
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
