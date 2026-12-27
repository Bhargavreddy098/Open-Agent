//! Callback wiring for the main chat workspace view.

use super::OpenAgentShell;
use gpui_kit::WeakEntity;
use gpui_kit::{Context, Entity};
use openagent_feature_chat::ChatWorkspaceView;
use openagent_protocol::SettingsSection;
use openagent_runtime::shell_exec::file_size_bytes;

impl OpenAgentShell {
    pub(super) fn wire_chat_callbacks(
        chat: &Entity<ChatWorkspaceView>,
        weak: &WeakEntity<Self>,
        cx: &mut Context<Self>,
    ) {
        chat.update(cx, |view, _| {
            let w = weak.clone();
            view.set_on_send(move |text, _, cx| {
                let prompt = text.to_owned();
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |this, cx| {
                        this.send_prompt(prompt, cx);
                    });
                }
            });

            let w = weak.clone();
            view.set_on_stop(move |_, cx| {
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |this, cx| {
                        this.stop_streaming(cx);
                    });
                }
            });

            let w = weak.clone();
            view.set_on_resolve_permission(move |decision, _, cx| {
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |this, cx| {
                        this.resolve_permission(decision, cx);
                    });
                }
            });

            let w = weak.clone();
            view.set_on_select_model(move |model_id, _, cx| {
                let mid = model_id.to_owned();
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |this, cx| {
                        this.select_default_model(&mid, cx);
                    });
                }
            });

            let w = weak.clone();
            view.set_on_select_model_target(move |pid, model_id, _, cx| {
                let (p, m) = (pid.to_owned(), model_id.to_owned());
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |this, cx| {
                        this.select_default_model_target(&p, &m, cx);
                    });
                }
            });

            let w = weak.clone();
            view.set_on_effort_change(move |effort, _, cx| {
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |this, cx| {
                        this.select_default_effort(effort, cx);
                    });
                }
            });

            let w = weak.clone();
            view.set_on_open_providers(move |_, cx| {
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |this, cx| {
                        this.open_settings(SettingsSection::Gateway, cx);
                    });
                }
            });

            let w = weak.clone();
            view.set_on_open_integrations(move |_, cx| {
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |this, cx| {
                        this.open_settings(SettingsSection::Mcp, cx);
                    });
                }
            });

            let w = weak.clone();
            view.set_on_attach_files(move |_, cx| {
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |this, cx| {
                        this.pick_attachments(cx);
                    });
                }
            });
            view.set_on_file_size(file_size_bytes);

            let w = weak.clone();
            view.set_on_open_folder(move |_, cx| {
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |_, cx| {
                        Self::pick_workspace_folder(cx);
                    });
                }
            });

            let w = weak.clone();
            view.set_on_trust_workspace(move |_, cx| {
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |this, cx| {
                        this.trust_active_workspace(cx);
                    });
                }
            });

            let w = weak.clone();
            view.set_on_permission_mode_change(move |mode, _, cx| {
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |this, cx| {
                        this.chat
                            .update(cx, |chat, cx| chat.set_permission_mode(mode, cx));
                        this.bump_policy_generation(cx);
                    });
                }
            });

            let w = weak.clone();
            view.set_on_compact(move |_, cx| {
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |this, cx| {
                        this.compact_active_context(cx);
                    });
                }
            });

            let w = weak.clone();
            view.set_on_retry_tool(move |_, _, cx| {
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |this, cx| {
                        this.send_prompt(
                            "The previous tool execution failed. Please inspect the error and retry with a corrected approach."
                                .to_owned(),
                            cx,
                        );
                    });
                }
            });

        });
    }
}
