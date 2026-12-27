//! Command palette population, command execution, and inspector shortcuts.

use super::{ActiveScreen, OpenAgentShell};
use crate::dialogs::palette::{PaletteCommand, PaletteItem, PaletteSection};
use gpui_kit::assets::IconName;
use gpui_kit::{Context, Window};
use openagent_protocol::{InspectorView, SessionId, SettingsSection, ThemeAppearance};
use openagent_theme::{apply_appearance, is_dark};

impl OpenAgentShell {
    pub(super) fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut items = vec![
            PaletteItem {
                id: "new-session".into(),
                label: "New session".into(),
                description: "Start a fresh conversation".into(),
                group: "Action".into(),
                section: PaletteSection::Action,
                icon: IconName::Plus,
                shortcut: Some("Ctrl+N".into()),
                command: PaletteCommand::NewSession,
            },
            PaletteItem {
                id: "view-review".into(),
                label: "Open Review & Diff".into(),
                description: "Inspect pending changes and diffs".into(),
                group: "View".into(),
                section: PaletteSection::View,
                icon: IconName::FileDiff,
                shortcut: None,
                command: PaletteCommand::OpenReview,
            },
            PaletteItem {
                id: "view-files".into(),
                label: "Open Files".into(),
                description: "Browse workspace files".into(),
                group: "View".into(),
                section: PaletteSection::View,
                icon: IconName::FolderOpen,
                shortcut: None,
                command: PaletteCommand::OpenFiles,
            },
            PaletteItem {
                id: "view-terminal".into(),
                label: "Open Terminal".into(),
                description: "Open the integrated terminal".into(),
                group: "View".into(),
                section: PaletteSection::View,
                icon: IconName::SquareTerminal,
                shortcut: None,
                command: PaletteCommand::OpenTerminal,
            },
            PaletteItem {
                id: "view-worktrees".into(),
                label: "Open Git Worktrees".into(),
                description: "Manage Git worktrees".into(),
                group: "View".into(),
                section: PaletteSection::View,
                icon: IconName::FolderGit2,
                shortcut: None,
                command: PaletteCommand::OpenWorktrees,
            },
            PaletteItem {
                id: "view-checkpoints".into(),
                label: "Open Checkpoints".into(),
                description: "Browse session checkpoints".into(),
                group: "View".into(),
                section: PaletteSection::View,
                icon: IconName::Clock,
                shortcut: None,
                command: PaletteCommand::OpenCheckpoints,
            },
            PaletteItem {
                id: "view-automations".into(),
                label: "Open Automations".into(),
                description: "View and run automations".into(),
                group: "View".into(),
                section: PaletteSection::View,
                icon: IconName::Zap,
                shortcut: None,
                command: PaletteCommand::OpenAutomations,
            },
            PaletteItem {
                id: "save-cp".into(),
                label: "Save session checkpoint".into(),
                description: "Quick snapshot of the current session".into(),
                group: "Action".into(),
                section: PaletteSection::Action,
                icon: IconName::Save,
                shortcut: None,
                command: PaletteCommand::SaveCheckpoint,
            },
            PaletteItem {
                id: "compact-ctx".into(),
                label: "Compact conversation context".into(),
                description: "Summarize older messages to save context".into(),
                group: "Action".into(),
                section: PaletteSection::Action,
                icon: IconName::Layers,
                shortcut: None,
                command: PaletteCommand::CompactContext,
            },
            PaletteItem {
                id: "toggle-theme".into(),
                label: "Toggle light / dark theme".into(),
                description: "Switch between light and dark appearance".into(),
                group: "Appearance".into(),
                section: PaletteSection::Appearance,
                icon: IconName::Sun,
                shortcut: None,
                command: PaletteCommand::ToggleTheme,
            },
            PaletteItem {
                id: "cfg-providers".into(),
                label: "Settings: Providers & Models".into(),
                description: "Configure AI providers and models".into(),
                group: "Settings".into(),
                section: PaletteSection::Settings,
                icon: IconName::Server,
                shortcut: None,
                command: PaletteCommand::OpenProviders,
            },
            PaletteItem {
                id: "cfg-mcp".into(),
                label: "Settings: Plugins & MCP".into(),
                description: "Manage plugins and MCP servers".into(),
                group: "Settings".into(),
                section: PaletteSection::Settings,
                icon: IconName::Plug,
                shortcut: None,
                command: PaletteCommand::OpenMcp,
            },
            PaletteItem {
                id: "cfg-openai-plugins".into(),
                label: "Settings: OpenAI Plugins".into(),
                description: "Manage OpenAI-compatible plugins".into(),
                group: "Settings".into(),
                section: PaletteSection::Settings,
                icon: IconName::Globe,
                shortcut: None,
                command: PaletteCommand::OpenOpenAiPlugins,
            },
            PaletteItem {
                id: "cfg-skills".into(),
                label: "Settings: Skills".into(),
                description: "Manage agent skills".into(),
                group: "Settings".into(),
                section: PaletteSection::Settings,
                icon: IconName::Sparkles,
                shortcut: None,
                command: PaletteCommand::OpenSkills,
            },
            PaletteItem {
                id: "ext-catalog".into(),
                label: "Extensions: Browse Plugin Catalog".into(),
                description: "Browse and install plugins".into(),
                group: "Extensions".into(),
                section: PaletteSection::Extensions,
                icon: IconName::Plug,
                shortcut: None,
                command: PaletteCommand::OpenPluginCatalog,
            },
            PaletteItem {
                id: "ext-rescan-skills".into(),
                label: "Extensions: Rescan Skills".into(),
                description: "Re-scan local and plugin skills".into(),
                group: "Extensions".into(),
                section: PaletteSection::Extensions,
                icon: IconName::RefreshCw,
                shortcut: None,
                command: PaletteCommand::RescanSkills,
            },
            PaletteItem {
                id: "ext-reconnect-mcp".into(),
                label: "Extensions: Reconnect MCP Servers".into(),
                description: "Re-probe all enabled MCP servers".into(),
                group: "Extensions".into(),
                section: PaletteSection::Extensions,
                icon: IconName::Plug,
                shortcut: None,
                command: PaletteCommand::ReconnectMcp,
            },
            PaletteItem {
                id: "cfg-hooks".into(),
                label: "Settings: Hooks".into(),
                description: "Configure automation hooks".into(),
                group: "Settings".into(),
                section: PaletteSection::Settings,
                icon: IconName::Webhook,
                shortcut: None,
                command: PaletteCommand::OpenHooks,
            },
            PaletteItem {
                id: "cfg-memory".into(),
                label: "Settings: Memory (AGENTS.md)".into(),
                description: "View project memory and AGENTS.md".into(),
                group: "Settings".into(),
                section: PaletteSection::Settings,
                icon: IconName::BookOpen,
                shortcut: None,
                command: PaletteCommand::OpenMemory,
            },
        ];
        for sess in self.store.data().sessions.iter().take(10) {
            items.push(PaletteItem {
                id: format!("sess-{}", sess.id.as_str()).into(),
                label: sess.title.clone().into(),
                description: "Switch to this session".into(),
                group: "Session".into(),
                section: PaletteSection::Session,
                icon: IconName::MessageSquare,
                shortcut: None,
                command: PaletteCommand::SelectSession(sess.id.as_str().to_owned()),
            });
        }
        self.palette.update(cx, |pal, cx| {
            pal.set_items(items, cx);
            pal.prepare_open(window, cx);
        });
        self.palette_open = true;
        cx.notify();
    }

    pub(super) fn execute_palette_command(
        &mut self,
        command: PaletteCommand,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match command {
            PaletteCommand::NewSession => self.create_new_session(cx),
            PaletteCommand::OpenReview => self.open_inspector_view(InspectorView::Changes, cx),
            PaletteCommand::OpenFiles => self.open_inspector_view(InspectorView::Files, cx),
            PaletteCommand::OpenTerminal => self.open_inspector_view(InspectorView::Terminal, cx),
            PaletteCommand::OpenWorktrees => self.open_inspector_view(InspectorView::Worktrees, cx),
            PaletteCommand::OpenCheckpoints => {
                self.open_inspector_view(InspectorView::Checkpoints, cx);
            }
            PaletteCommand::OpenAutomations => {
                self.open_inspector_view(InspectorView::Automations, cx);
            }
            PaletteCommand::SaveCheckpoint => {
                self.create_checkpoint("Quick snapshot".to_owned(), cx);
            }
            PaletteCommand::CompactContext => self.compact_active_context(cx),
            PaletteCommand::ToggleTheme => {
                let next = if is_dark(cx) {
                    ThemeAppearance::Light
                } else {
                    ThemeAppearance::Dark
                };
                apply_appearance(next, cx);
                self.store.data_mut().settings.theme = next;
                self.save_store(cx);
                cx.notify();
            }
            PaletteCommand::OpenProviders => self.open_settings(SettingsSection::Gateway, cx),
            PaletteCommand::OpenMcp => self.open_settings(SettingsSection::Mcp, cx),
            PaletteCommand::OpenOpenAiPlugins => {
                self.open_settings(SettingsSection::OpenAiPlugins, cx);
            }
            PaletteCommand::OpenSkills => self.open_settings(SettingsSection::Skills, cx),
            PaletteCommand::OpenPluginCatalog => {
                self.settings_view.update(cx, |v, cx| {
                    v.set_extensions_tab(openagent_feature_settings::ExtensionsTab::Catalog, cx);
                });
                self.open_settings(SettingsSection::Mcp, cx);
            }
            PaletteCommand::RescanSkills => self.rescan_skills(cx),
            PaletteCommand::ReconnectMcp => self.reconnect_all_mcp(cx),
            PaletteCommand::OpenHooks => self.open_settings(SettingsSection::Hooks, cx),
            PaletteCommand::OpenMemory => self.open_settings(SettingsSection::Memory, cx),
            PaletteCommand::SelectSession(id) => {
                let sid = SessionId::new(id);
                self.select_session(&sid, cx);
            }
        }
    }

    pub(super) fn open_inspector_view(&mut self, view: InspectorView, cx: &mut Context<Self>) {
        self.screen = ActiveScreen::Workspace;
        self.inspector_open = true;
        self.inspector.update(cx, |panel, cx| {
            panel.set_view(view, cx);
        });
        cx.notify();
    }
}
