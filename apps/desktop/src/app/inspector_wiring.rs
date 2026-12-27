//! Callback wiring for the right inspector panel.

use super::{ActiveScreen, OpenAgentShell};
use gpui_kit::WeakEntity;
use gpui_kit::{Context, Entity};
use openagent_feature_inspector::InspectorViewPanel;
use openagent_protocol::SettingsSection;
use openagent_runtime::shell_exec::{read_text_file_in, write_text_file_in};
use std::path::PathBuf;

impl OpenAgentShell {
    pub(super) fn wire_inspector_callbacks(
        inspector: &Entity<InspectorViewPanel>,
        weak: &WeakEntity<Self>,
        cx: &mut Context<Self>,
    ) {
        inspector.update(cx, |panel, _| {
            let w = weak.clone();
            panel.set_on_open_plugins(move |_, cx| {
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |this, cx| {
                        this.open_settings(SettingsSection::Skills, cx);
                    });
                }
            });

            let w = weak.clone();
            panel.set_on_hide_panel(move |_, cx| {
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |this, cx| {
                        this.inspector_open = false;
                        cx.notify();
                    });
                }
            });

            let w = weak.clone();
            panel.set_on_side_question(move |question, _, cx| {
                let text = format!("[Side question] {question}");
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |this, cx| {
                        this.screen = ActiveScreen::Workspace;
                        this.send_prompt(text, cx);
                    });
                }
            });

            let w = weak.clone();
            panel.set_on_new_session(move |_, cx| {
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |this, cx| {
                        this.create_new_session(cx);
                    });
                }
            });

            let w = weak.clone();
            panel.set_on_open_folder(move |_, cx| {
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |_, cx| {
                        Self::pick_workspace_folder(cx);
                    });
                }
            });

            let w = weak.clone();
            panel.set_on_create_checkpoint(move |label, _, cx| {
                let lbl = label.to_owned();
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |this, cx| {
                        this.create_checkpoint(lbl, cx);
                    });
                }
            });

            let w = weak.clone();
            panel.set_on_restore_checkpoint(move |cp_id, _, cx| {
                let id = cp_id.to_owned();
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |this, cx| {
                        this.restore_checkpoint(&id, cx);
                    });
                }
            });

            let w = weak.clone();
            panel.set_on_run_automation(move |auto_id, _, cx| {
                let id = auto_id.to_owned();
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |this, cx| {
                        this.run_automation(&id, cx);
                    });
                }
            });

            let w = weak.clone();
            panel.set_on_switch_worktree(move |wt_path, _, cx| {
                let p = PathBuf::from(wt_path);
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |this, cx| {
                        this.open_workspace_path(p, cx);
                    });
                }
            });

            let w = weak.clone();
            panel.set_on_git_refresh(move |root, cx| {
                let p = PathBuf::from(root);
                let w = w.clone();
                cx.defer(move |cx| {
                    if let Some(shell) = w.upgrade() {
                        shell.update(cx, |_, cx| {
                            Self::refresh_inspector_git(p, cx);
                        });
                    }
                });
            });

            let w = weak.clone();
            panel.set_on_git_stage_all(move |root, cx| {
                let p = PathBuf::from(root);
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |_, cx| {
                        Self::stage_all_inspector_git(p, cx);
                    });
                }
            });

            let w = weak.clone();
            panel.set_on_git_commit(move |root, message, window, cx| {
                let p = PathBuf::from(root);
                let msg = message.to_owned();
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |_, cx| {
                        Self::commit_inspector_git(p, msg, window, cx);
                    });
                }
            });

            let w = weak.clone();
            panel.set_on_git_add_worktree(move |root, branch, target, window, cx| {
                let p = PathBuf::from(root);
                let branch = branch.to_owned();
                let target = target.to_owned();
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |_, cx| {
                        Self::add_inspector_worktree(p, branch, target, window, cx);
                    });
                }
            });

            panel.set_on_read_file(read_text_file_in);
            panel.set_on_write_file(write_text_file_in);

            let w = weak.clone();
            panel.set_on_list_files(move |root, limit, cx| {
                let p = root.to_path_buf();
                let w = w.clone();
                cx.defer(move |cx| {
                    if let Some(shell) = w.upgrade() {
                        shell.update(cx, |_, cx| {
                            Self::refresh_inspector_files(p, limit, cx);
                        });
                    }
                });
            });

            let w = weak.clone();
            panel.set_on_terminal_run(move |command, cwd, cx| {
                let w = w.clone();
                cx.defer(move |cx| {
                    if let Some(shell) = w.upgrade() {
                        shell.update(cx, |this, cx| {
                            this.run_inspector_terminal(command, cwd, cx);
                        });
                    }
                });
            });
        });
    }
}
