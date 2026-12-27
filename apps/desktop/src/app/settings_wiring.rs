//! Callback wiring for the Settings screen.

use super::{ActiveScreen, OpenAgentShell};
use gpui_kit::WeakEntity;
use gpui_kit::{Context, Entity};
use openagent_feature_settings::SettingsView;
use openagent_protocol::messages::ApiKind;
use openagent_protocol::{
    AppSettings, AuthHeaderMode, HookConfig, HookId, HookTrigger, MotionPreference,
    ProviderSaveRequest,
};
use openagent_runtime::new_id;
use openagent_theme::{apply_appearance, set_motion_preference};

impl OpenAgentShell {
    pub(super) fn wire_settings_callbacks(
        settings_view: &Entity<SettingsView>,
        weak: &WeakEntity<Self>,
        cx: &mut Context<Self>,
    ) {
        settings_view.update(cx, |view, _| {
            let w = weak.clone();
            view.set_on_back(move |_, cx| {
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |this, cx| {
                        this.screen = ActiveScreen::Workspace;
                        cx.notify();
                    });
                }
            });

            let w = weak.clone();
            view.set_on_theme_change(move |mode, _, cx| {
                apply_appearance(mode, cx);
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |this, cx| {
                        this.store.data_mut().settings.theme = mode;
                        this.save_store(cx);
                        cx.notify();
                    });
                }
            });

            let w = weak.clone();
            view.set_on_motion_change(move |mode, _, cx| {
                set_motion_preference(mode);
                cx.set_reduce_motion(mode == MotionPreference::Off);
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |this, cx| {
                        this.store.data_mut().settings.motion = mode;
                        this.save_store(cx);
                        this.chat.update(cx, |_, cx| cx.notify());
                        this.sidebar.update(cx, |_, cx| cx.notify());
                        this.inspector.update(cx, |_, cx| cx.notify());
                        cx.notify();
                    });
                }
            });

            let w = weak.clone();
            view.set_on_save_provider(move |name, base_url, api_key, window, cx| {
                let mut req = ProviderSaveRequest::new(
                    name,
                    base_url,
                    ApiKind::OpenAiChatCompletions,
                    AuthHeaderMode::Bearer,
                );
                if !api_key.trim().is_empty() {
                    req = req.with_api_key(api_key);
                }
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |this, cx| {
                        this.save_provider_and_fetch(&req, window, cx);
                    });
                }
            });

            let w = weak.clone();
            view.set_on_save_provider_request(move |req, window, cx| {
                let cloned = req.clone();
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |this, cx| {
                        this.save_provider_and_fetch(&cloned, window, cx);
                    });
                }
            });

            let w = weak.clone();
            view.set_on_delete_provider(move |pid, _, cx| {
                let id = pid.to_owned();
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |this, cx| {
                        this.delete_provider(&id, cx);
                    });
                }
            });

            let w = weak.clone();
            view.set_on_fetch_models(move |pid, _, cx| {
                let id = pid.to_owned();
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |this, cx| {
                        this.fetch_models_for_provider(&id, cx);
                    });
                }
            });

            let w = weak.clone();
            view.set_on_select_model(move |mid, _, cx| {
                let id = mid.to_owned();
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |this, cx| {
                        this.select_default_model(&id, cx);
                    });
                }
            });

            let w = weak.clone();
            view.set_on_select_model_target(move |pid, mid, _, cx| {
                let (p, m) = (pid.to_owned(), mid.to_owned());
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |this, cx| {
                        this.select_default_model_target(&p, &m, cx);
                    });
                }
            });

            let w = weak.clone();
            view.set_on_settings_change(move |settings, _, cx| {
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |this, cx| {
                        this.update_settings(settings, cx);
                    });
                }
            });

            let w = weak.clone();
            view.set_on_remove_allow_rule(move |rule, _, cx| {
                let r = rule.to_owned();
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |this, cx| {
                        this.store.data_mut().allow_rules.retain(|item| item != &r);
                        this.save_store(cx);
                        this.bump_policy_generation(cx);
                    });
                }
            });

            let w = weak.clone();
            view.set_on_remove_deny_rule(move |rule, _, cx| {
                let r = rule.to_owned();
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |this, cx| {
                        this.store.data_mut().deny_rules.retain(|item| item != &r);
                        this.save_store(cx);
                        this.bump_policy_generation(cx);
                    });
                }
            });

            let w = weak.clone();
            view.set_on_revoke_trust(move |path, _, cx| {
                let p = path.to_owned();
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |this, cx| {
                        match openagent_runtime::trust::set_untrusted(
                            this.store.data_mut(),
                            std::path::Path::new(&p),
                        ) {
                            Ok(_) => {
                                if this.save_store(cx) {
                                    this.report_notice(format!("Revoked trust for {p}"), cx);
                                }
                                this.bump_policy_generation(cx);
                                this.rescan_skills(cx);
                            }
                            Err(err) => {
                                this.report_notice(
                                    format!("Could not revoke trust for {p}: {err}"),
                                    cx,
                                );
                            }
                        }
                        this.sync_views(cx);
                    });
                }
            });

            let w = weak.clone();
            view.set_on_add_mcp(move |name, cmd, args, _, cx| {
                let (n, c) = (name.to_owned(), cmd.to_owned());
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |this, cx| {
                        this.add_mcp_server(n, c, args, cx);
                    });
                }
            });

            let w = weak.clone();
            view.set_on_probe_mcp(move |id, _, cx| {
                let sid = id.to_owned();
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |this, cx| {
                        this.probe_mcp_by_id(&sid, cx);
                    });
                }
            });

            let w = weak.clone();
            view.set_on_toggle_mcp(move |id, _, cx| {
                let sid = id.to_owned();
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |this, cx| {
                        if let Some(srv) = this
                            .store
                            .data_mut()
                            .mcp_servers
                            .iter_mut()
                            .find(|s| s.id == sid)
                        {
                            srv.enabled = !srv.enabled;
                            this.save_store(cx);
                        }
                        this.mcp_pool.shutdown_server(&sid);
                        this.sync_views(cx);
                    });
                }
            });

            let w = weak.clone();
            view.set_on_delete_mcp(move |id, _, cx| {
                let sid = id.to_owned();
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |this, cx| {
                        this.store.data_mut().mcp_servers.retain(|s| s.id != sid);
                        this.mcp_statuses.retain(|s| s.id != sid);
                        this.mcp_pool.shutdown_server(&sid);
                        this.save_store(cx);
                        this.sync_views(cx);
                    });
                }
            });

            let w = weak.clone();
            view.set_on_toggle_skill(move |skill_id, _, cx| {
                let sid = skill_id.to_owned();
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |this, cx| {
                        let list = &mut this.store.data_mut().disabled_skills;
                        if let Some(pos) = list.iter().position(|x| x == &sid) {
                            list.remove(pos);
                        } else {
                            list.push(sid);
                        }
                        this.save_store(cx);
                        this.rescan_skills(cx);
                    });
                }
            });

            let w = weak.clone();
            view.set_on_activate_skill(move |skill_id, _, cx| {
                let sid = skill_id.to_owned();
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |this, cx| {
                        let list = &mut this.store.data_mut().active_skills;
                        if let Some(pos) = list.iter().position(|x| x == &sid) {
                            list.remove(pos);
                        } else {
                            list.push(sid);
                        }
                        this.save_store(cx);
                        this.rescan_skills(cx);
                    });
                }
            });

            let w = weak.clone();
            view.set_on_refresh_skills(move |_, cx| {
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |this, cx| {
                        this.rescan_skills(cx);
                    });
                }
            });

            let w = weak.clone();
            view.set_on_add_hook(move |name, cmd, matcher, _, cx| {
                let (n, c, m) = (name.to_owned(), cmd.to_owned(), matcher.to_owned());
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |this, cx| {
                        this.store.data_mut().hooks.push(HookConfig {
                            id: HookId::new(new_id("hook")),
                            name: n,
                            trigger: HookTrigger::PostToolUse,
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

            let w = weak.clone();
            view.set_on_toggle_hook(move |hook_id, _, cx| {
                let hid = hook_id.to_owned();
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |this, cx| {
                        if let Some(hook) = this
                            .store
                            .data_mut()
                            .hooks
                            .iter_mut()
                            .find(|h| h.id.as_str() == hid)
                        {
                            hook.enabled = !hook.enabled;
                            this.save_store(cx);
                        }
                        this.sync_views(cx);
                    });
                }
            });

            let w = weak.clone();
            view.set_on_delete_hook(move |hook_id, _, cx| {
                let hid = hook_id.to_owned();
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |this, cx| {
                        this.store.data_mut().hooks.retain(|h| h.id.as_str() != hid);
                        this.save_store(cx);
                        this.sync_views(cx);
                    });
                }
            });

            let w = weak.clone();
            view.set_on_save_memory(move |global, project, _, cx| {
                let (g, p) = (global.to_owned(), project.to_owned());
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |this, cx| {
                        this.save_memory_files(g, p, cx);
                    });
                }
            });
        });
    }

    pub(super) fn update_settings(&mut self, settings: AppSettings, cx: &mut Context<Self>) {
        let perm_mode = settings.default_permission_mode;
        let motion_mode = settings.motion;
        let prev_mode = self.store.data().settings.default_permission_mode;
        self.store.data_mut().settings = settings;
        self.save_store(cx);
        if perm_mode != prev_mode {
            self.chat.update(cx, |chat, cx| {
                chat.set_permission_mode(perm_mode, cx);
            });
        }
        set_motion_preference(motion_mode);
        cx.set_reduce_motion(motion_mode == MotionPreference::Off);
        self.bump_policy_generation(cx);
    }
}
