//! Callback wiring for the command palette and left workspace sidebar.

use super::OpenAgentShell;
use crate::dialogs::palette::CommandPaletteView;
use gpui_kit::WeakEntity;
use gpui_kit::{Context, Entity};
use openagent_feature_workspace::SidebarView;
use openagent_protocol::SettingsSection;

impl OpenAgentShell {
    pub(super) fn wire_palette_callbacks(
        palette: &Entity<CommandPaletteView>,
        weak: &WeakEntity<Self>,
        cx: &mut Context<Self>,
    ) {
        palette.update(cx, |pal, _| {
            let w = weak.clone();
            pal.set_on_close(move |_, cx| {
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |this, cx| {
                        this.palette_open = false;
                        cx.notify();
                    });
                }
            });

            let w = weak.clone();
            pal.set_on_select(move |cmd, window, cx| {
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |this, cx| {
                        this.palette_open = false;
                        this.execute_palette_command(cmd, window, cx);
                    });
                }
            });
        });
    }

    pub(super) fn wire_sidebar_callbacks(
        sidebar: &Entity<SidebarView>,
        weak: &WeakEntity<Self>,
        cx: &mut Context<Self>,
    ) {
        sidebar.update(cx, |view, _| {
            let w = weak.clone();
            view.set_on_toggle_sidebar(move |_, cx| {
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |this, cx| {
                        this.sidebar_open = !this.sidebar_open;
                        cx.notify();
                    });
                }
            });

            let w = weak.clone();
            view.set_on_open_palette(move |window, cx| {
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |this, cx| {
                        this.open_palette(window, cx);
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
            view.set_on_new_session(move |_, cx| {
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |this, cx| {
                        this.create_new_session(cx);
                    });
                }
            });

            let w = weak.clone();
            view.set_on_select_session(move |sid, _, cx| {
                let id = sid.clone();
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |this, cx| {
                        this.select_session(&id, cx);
                    });
                }
            });

            let w = weak.clone();
            view.set_on_rename_session(move |sid, title, _, cx| {
                let id = sid.clone();
                let next_title = title.to_owned();
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |this, cx| {
                        this.rename_session(&id, &next_title, cx);
                    });
                }
            });

            let w = weak.clone();
            view.set_on_toggle_pin_session(move |sid, _, cx| {
                let id = sid.clone();
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |this, cx| {
                        this.toggle_pin_session(&id, cx);
                    });
                }
            });

            let w = weak.clone();
            view.set_on_toggle_archive_session(move |sid, _, cx| {
                let id = sid.clone();
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |this, cx| {
                        this.toggle_archive_session(&id, cx);
                    });
                }
            });

            let w = weak.clone();
            view.set_on_delete_session(move |sid, _, cx| {
                let id = sid.clone();
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |this, cx| {
                        this.delete_session(&id, cx);
                    });
                }
            });

            let w = weak.clone();
            view.set_on_select_workspace(move |wid, _, cx| {
                let id = wid.clone();
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |this, cx| {
                        this.select_workspace(&id, cx);
                    });
                }
            });

            let w = weak.clone();
            view.set_on_open_settings(move |_, cx| {
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |this, cx| {
                        this.open_settings(SettingsSection::General, cx);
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
            view.set_on_open_shortcuts(move |_, cx| {
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |this, cx| {
                        this.open_settings(SettingsSection::Shortcuts, cx);
                    });
                }
            });

            let w = weak.clone();
            view.set_on_open_folder(move |_, cx| {
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |_, cx| {
                        Self::pick_workspace_folder(cx);
                    });
                }
            });
        });
    }
}
