//! `SettingsView` callback wiring for Plugin, MCP, and Hook actions.

use crate::app::OpenAgentShell;
use gpui_kit::WeakEntity;
use openagent_feature_settings::SettingsView;
use openagent_protocol::{HookConfig, HookId, HookTrigger};
use openagent_runtime::new_id;

impl OpenAgentShell {
    /// Attaches all Plugin, MCP HTTP, policy, secret, and Hooks callbacks onto `SettingsView`.
    pub(crate) fn wire_extension_callbacks(view: &mut SettingsView, weak: WeakEntity<Self>) {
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
                shell.update(cx, Self::sync_openai_marketplace);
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
}
