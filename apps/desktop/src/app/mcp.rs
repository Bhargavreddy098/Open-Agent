//! MCP server configuration, background probing, skill rescanning, and memory files.

use super::OpenAgentShell;
use gpui_kit::Context;
use openagent_protocol::{McpConnectionState, McpServerConfig, McpServerStatus, McpTransportKind};
use openagent_runtime::{
    discover_all_skills, enabled_plugin_skill_roots, new_id, probe_mcp_server_with_secrets,
};
use std::collections::BTreeSet;

impl OpenAgentShell {
    pub(super) fn add_mcp_server(
        &mut self,
        name: String,
        command: String,
        args_raw: &str,
        cx: &mut Context<Self>,
    ) {
        let args: Vec<String> = args_raw.split_whitespace().map(str::to_owned).collect();
        let id = new_id("mcp");
        let cfg = McpServerConfig {
            id: id.clone(),
            name,
            transport: McpTransportKind::Stdio,
            command,
            args,
            env: std::collections::BTreeMap::new(),
            headers: std::collections::BTreeMap::new(),
            secret_env_refs: Vec::new(),
            url: String::new(),
            enabled: true,
            timeout_ms: 15_000,
            plugin_id: None,
            default_policy: openagent_protocol::ToolApprovalDefault::Ask,
            cached_tools: Vec::new(),
        };
        self.store.data_mut().mcp_servers.insert(0, cfg);
        self.save_store(cx);
        self.sync_views(cx);
        self.probe_mcp_by_id(&id, cx);
    }

    pub(crate) fn probe_mcp_by_id(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(cfg) = self
            .store
            .data()
            .mcp_servers
            .iter()
            .find(|s| s.id == id)
            .cloned()
        else {
            return;
        };
        self.mcp_pool.shutdown_server(&cfg.id);
        let connecting = McpServerStatus {
            id: cfg.id.clone(),
            name: cfg.name.clone(),
            status: "Handshaking...".to_owned(),
            state: McpConnectionState::Connecting,
            latency_ms: None,
            server_version: None,
            protocol_version: None,
            plugin_id: cfg.plugin_id.clone(),
            tools: Vec::new(),
            error: None,
        };
        self.mcp_statuses.retain(|s| s.id != cfg.id);
        self.mcp_statuses.push(connecting);
        self.settings_view.update(cx, |v, cx| {
            v.set_mcp_status_msg(Some(format!("Probing {}...", cfg.name)), cx);
        });
        self.sync_views(cx);

        let secret_snapshot = self.secrets.secret_snapshot();
        let trust = if self.active_workspace_trusted() {
            openagent_protocol::policy::WorkspaceTrust::trusted(0)
        } else {
            openagent_protocol::policy::WorkspaceTrust::Untrusted
        };
        let (cancel_bg, done_tx) = self.register_background_job();
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let status = cx
                .background_executor()
                .spawn(async move {
                    let _done_guard = super::automations::WorkerDoneGuard(done_tx);
                    probe_mcp_server_with_secrets(&cfg, &secret_snapshot, trust)
                })
                .await;
            if cancel_bg.is_cancelled() {
                return;
            }
            let _ = weak.update(cx, |this, cx| {
                let msg = format!("{}: {}", status.name, status.status);
                if let Some(srv) = this
                    .store
                    .data_mut()
                    .mcp_servers
                    .iter_mut()
                    .find(|s| s.id == status.id)
                {
                    srv.cached_tools.clone_from(&status.tools);
                }
                this.mcp_statuses.retain(|s| s.id != status.id);
                this.mcp_statuses.push(status);
                this.save_store(cx);
                this.settings_view.update(cx, |v, cx| {
                    v.set_mcp_status_msg(Some(msg), cx);
                });
                this.sync_views(cx);
            });
        })
        .detach();
    }

    pub(crate) fn refresh_discovered_skills(&mut self) {
        let root = self.active_workspace_dir();
        let plugin_roots = enabled_plugin_skill_roots(&self.store);
        let disabled: BTreeSet<String> =
            self.store.data().disabled_skills.iter().cloned().collect();
        let active: BTreeSet<String> = self.store.data().active_skills.iter().cloned().collect();
        let mut discovered =
            discover_all_skills(root.as_deref(), &plugin_roots, &disabled, &active);
        if !self.active_workspace_trusted() {
            discovered.retain(|skill| skill.scope != "workspace");
        }
        self.discovered_skills = discovered;
    }

    pub(crate) fn rescan_skills(&mut self, cx: &mut Context<Self>) {
        self.refresh_discovered_skills();
        self.sync_views(cx);
    }

    pub(super) fn save_memory_files(
        &mut self,
        global: String,
        project: String,
        cx: &mut Context<Self>,
    ) {
        self.store.data_mut().settings.global_memory = global;
        let saved_global = self.save_store(cx);
        if let Some(root) = self.active_workspace_dir() {
            invalidate_workspace_instructions_cache(&mut self.cached_workspace_instructions);
            let agents_path = root.join("AGENTS.md");
            let weak = cx.entity().downgrade();
            cx.spawn(async move |_, cx| {
                let write_res = cx
                    .background_executor()
                    .spawn(async move { std::fs::write(&agents_path, project) })
                    .await;
                let _ = weak.update(cx, |this, cx| {
                    invalidate_workspace_instructions_cache(
                        &mut this.cached_workspace_instructions,
                    );
                    let msg = match write_res {
                        Ok(()) if saved_global => {
                            "Saved global memory and workspace AGENTS.md.".to_owned()
                        }
                        Ok(()) => {
                            "Saved workspace AGENTS.md; failed to save global memory.".to_owned()
                        }
                        Err(e) => {
                            let err_msg = format!("AGENTS.md write failed: {e}");
                            this.report_store_error(err_msg.clone(), cx);
                            format!("Saved global memory; {err_msg}")
                        }
                    };
                    if this.active_workspace_dir().as_ref() == Some(&root) {
                        this.schedule_workspace_instructions_refresh(&root, cx);
                    }
                    this.settings_view.update(cx, |v, cx| {
                        v.set_memory_status_msg(Some(msg), cx);
                    });
                    cx.notify();
                });
            })
            .detach();
            return;
        }
        let msg = if !project.trim().is_empty() {
            let err_msg = "Open a project folder before saving workspace AGENTS.md.".to_owned();
            self.report_store_error(err_msg.clone(), cx);
            format!("Saved global memory; {err_msg}")
        } else if saved_global {
            "Saved global memory (no workspace open).".to_owned()
        } else {
            "Failed to save global memory.".to_owned()
        };
        self.settings_view.update(cx, |v, cx| {
            v.set_memory_status_msg(Some(msg), cx);
        });
        cx.notify();
    }
}

pub(super) fn invalidate_workspace_instructions_cache(
    cache: &mut Option<(std::path::PathBuf, Option<String>)>,
) {
    *cache = None;
}
