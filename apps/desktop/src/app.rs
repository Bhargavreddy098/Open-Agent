//! Top-level application shell composing openagent feature crates with the
//! standalone `openagent-runtime` (DPAPI secrets, local persistence, SSE streaming,
//! workspace tools, and interactive permission approvals).

use crate::dialogs::palette::{CommandPaletteView, PaletteCommand, PaletteItem};
use gpui_kit::assets::IconName;
use gpui_kit::component::status_bar::StatusBar;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AppContext as _, Context, CursorStyle, Entity, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, PathPromptOptions, Render, StatefulInteractiveElement as _,
    Styled as _, Window, actions, div, px,
};
use openagent_feature_chat::ChatWorkspaceView;
use openagent_feature_inspector::{InspectorViewPanel, SubagentEntry};
use openagent_feature_settings::SettingsView;
use openagent_feature_workspace::{SidebarView, TitleBar, TitleBarProps};
use openagent_protocol::{
    AgentExecutionState, AppSettings, AuthHeaderMode, AutomationId, AutomationKind, AutomationTask,
    ChatMessage, CheckpointId, ContextMetrics, ExecutionEnv, HarnessMode, HookConfig,
    HookExecutionRecord, HookId, HookTrigger, InspectorView, MAX_SESSION_SUBAGENTS,
    McpConnectionState, McpServerConfig, McpServerStatus, McpTransportKind, MessageId, MessageRole,
    OpenAiMarketplaceEntry, PermissionDecision, PermissionMode, PlanStep, PluginCatalogEntry,
    PrerequisiteStatus, ProviderConnection, ProviderId, Session, SessionCheckpoint, SessionId,
    SessionUsage, SettingsSection, SkillInfo, SubagentRecord, ThemeAppearance, ToolCallRecord,
    ToolStatus, Workspace, WorkspaceId,
};
use openagent_runtime::shell_exec::{
    list_workspace_files, read_text_file_in, run_terminal_command, write_text_file_in,
};
use openagent_runtime::{
    AgentEvent, FREEHAND_SYSTEM_PROMPT, FreehandTurnConfig, HostShellExecutor, LocalStore,
    MAX_SKILLS_CATALOG_CHARS, McpConnectionPool, SecretStore, add_worktree, atomic_write_file,
    build_active_skills_prompt, build_extension_tool_definitions, build_skills_catalog_prompt,
    builtin_tools, commit_changes, compact_messages, compact_transcript,
    compute_freehand_context_metrics, discover_all_skills, enabled_plugin_skill_roots,
    fetch_provider_models, head_short_sha, new_id, now_ms, probe_mcp_server_with_secrets,
    read_git_inspector_snapshot, read_git_status_full, redact_secrets, resolve_host_bash,
    run_freehand_turn, run_session_start_hooks, stage_all, validate_transcript,
};
use openagent_theme::{agent_state_pill, apply_appearance, format_tokens, is_dark, pulse_dot};
use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::time::Duration;

actions!(
    openagent,
    [
        ToggleSidebar,
        ToggleInspector,
        ToggleSettings,
        NewSession,
        TogglePalette,
        CloseOverlay
    ]
);

const MAX_ATTACH_BYTES: u64 = 24 * 1024;
const MAX_WORKSPACE_MEMORY_CHARS: usize = 4_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ActiveScreen {
    Workspace,
    Settings,
}

/// Root workspace view coordinating the title bar, sidebar, chat canvas,
/// right inspector hub, settings screen, and local agent runtime.
pub struct OpenAgentShell {
    pub(super) store: LocalStore,
    pub(super) secrets: SecretStore,
    rg_available: bool,
    shell_label: String,
    screen: ActiveScreen,
    sidebar_open: bool,
    inspector_open: bool,
    active_workspace_id: Option<WorkspaceId>,
    active_session_id: Option<SessionId>,
    active_workspace_name: String,
    active_branch: Option<String>,
    changed_files: usize,
    active_messages: Vec<ChatMessage>,
    active_plan: Vec<PlanStep>,
    active_subagents: Vec<SubagentRecord>,
    pub(super) mcp_statuses: Vec<McpServerStatus>,
    pub(super) mcp_pool: Arc<McpConnectionPool>,
    pub(super) discovered_skills: Vec<SkillInfo>,
    pub(super) catalog_entries: Vec<PluginCatalogEntry>,
    pub(super) openai_marketplace_entries: Vec<OpenAiMarketplaceEntry>,
    pub(super) plugin_prereqs: std::collections::BTreeMap<String, PrerequisiteStatus>,
    pub(super) recent_hooks: Vec<HookExecutionRecord>,
    execution_state: AgentExecutionState,
    context_metrics: ContextMetrics,
    store_notice: Option<(String, bool)>,
    palette_open: bool,
    session_allowed_tools: BTreeSet<String>,
    streaming: bool,
    cancel_flag: Option<Arc<AtomicBool>>,
    permission_tx: Option<Sender<PermissionDecision>>,
    sidebar: Entity<SidebarView>,
    chat: Entity<ChatWorkspaceView>,
    inspector: Entity<InspectorViewPanel>,
    pub(super) settings_view: Entity<SettingsView>,
    palette: Entity<CommandPaletteView>,
}

impl Drop for OpenAgentShell {
    fn drop(&mut self) {
        if let Some(flag) = &self.cancel_flag {
            flag.store(true, Ordering::Relaxed);
        }
        if let Some(tx) = self.permission_tx.take() {
            let _ = tx.send(PermissionDecision::Deny);
        }
        self.mcp_pool.shutdown_all();
    }
}

impl OpenAgentShell {
    /// Constructs the desktop shell, loads local persistence, and wires all callbacks.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut store = LocalStore::open_default();
        let mut startup_warnings = store.take_startup_warnings();
        startup_warnings.extend(store.reconcile_on_startup());
        let mcp_pool = Arc::new(McpConnectionPool::new());
        let secrets = SecretStore::open(store.data_dir());
        let rg_available = std::process::Command::new("rg")
            .arg("--version")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        let shell_label = match resolve_host_bash() {
            Ok(path) => format!("Bash ({})", path.display()),
            Err(_) => "Bash (not found on host)".to_owned(),
        };

        let sidebar = cx.new(|cx| SidebarView::new(window, cx));
        let chat = cx.new(|cx| ChatWorkspaceView::new(window, cx));
        let inspector = cx.new(|cx| InspectorViewPanel::new(window, cx));
        let settings_view = cx.new(|cx| SettingsView::new(window, cx));
        let palette = cx.new(|cx| CommandPaletteView::new(window, cx));

        let weak = cx.entity().downgrade();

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

        sidebar.update(cx, |view, _| {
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
            view.set_on_open_providers(move |_, cx| {
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |this, cx| {
                        this.open_settings(SettingsSection::Gateway, cx);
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
                        shell.update(cx, |_, cx| {
                            Self::run_inspector_terminal(command, cwd, cx);
                        });
                    }
                });
            });
        });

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
            view.set_on_save_provider(move |name, base_url, api_key, window, cx| {
                if let Some(shell) = w.upgrade() {
                    shell.update(cx, |this, cx| {
                        this.save_provider_and_fetch(name, base_url, api_key, window, cx);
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
                        this.sync_views(cx);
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

        let saved_theme = store.data().settings.theme;
        apply_appearance(saved_theme, cx);

        let active_workspace_id = store.data().workspaces.first().map(|w| w.id.clone());
        let active_workspace_name = store
            .data()
            .workspaces
            .first()
            .map_or_else(|| "Open folder".to_owned(), |w| w.name.clone());
        let active_branch = store
            .data()
            .workspaces
            .first()
            .and_then(|w| w.default_branch.clone());
        let initial_session = store
            .data()
            .sessions
            .iter()
            .find(|s| !s.archived)
            .or_else(|| store.data().sessions.first())
            .cloned();
        let active_session_id = initial_session.as_ref().map(|s| s.id.clone());
        let active_messages = active_session_id
            .as_ref()
            .map(|id| store.messages_for(id.as_str()))
            .unwrap_or_default();
        let active_plan = initial_session
            .as_ref()
            .map(|s| s.plan.clone())
            .unwrap_or_default();
        let active_subagents = initial_session
            .as_ref()
            .map(|s| s.subagents.clone())
            .unwrap_or_default();
        let initial_state = initial_session
            .as_ref()
            .map_or(AgentExecutionState::Idle, |s| s.last_state);
        let initial_perm = initial_session
            .as_ref()
            .map_or(store.data().settings.default_permission_mode, |s| {
                s.permission_mode
            });

        let mut this = Self {
            store,
            secrets,
            rg_available,
            shell_label,
            screen: ActiveScreen::Workspace,
            sidebar_open: true,
            inspector_open: true,
            active_workspace_id,
            active_session_id,
            active_workspace_name,
            active_branch,
            changed_files: 0,
            active_messages,
            active_plan,
            active_subagents,
            mcp_statuses: Vec::new(),
            mcp_pool,
            discovered_skills: Vec::new(),
            catalog_entries: Vec::new(),
            openai_marketplace_entries: Vec::new(),
            plugin_prereqs: std::collections::BTreeMap::new(),
            recent_hooks: Vec::new(),
            execution_state: initial_state,
            context_metrics: ContextMetrics::default(),
            store_notice: None,
            palette_open: false,
            session_allowed_tools: BTreeSet::new(),
            streaming: false,
            cancel_flag: None,
            permission_tx: None,
            sidebar,
            chat,
            inspector,
            settings_view,
            palette,
        };
        if this.store.data().automations.is_empty() {
            this.store.data_mut().automations = default_automations();
            if let Err(err) = this.store.save() {
                startup_warnings.push(format!("Failed to save default automations: {err}"));
            }
        }
        if !startup_warnings.is_empty() {
            for warning in &startup_warnings {
                eprintln!("[startup] {warning}");
            }
            this.store_notice = Some((startup_warnings.join(" · "), false));
        }
        if let Some(ws_path) = this.active_workspace_dir() {
            let git_status = read_git_status_full(&ws_path);
            if git_status.is_repo && !git_status.branch.is_empty() {
                this.active_branch = Some(git_status.branch);
            }
            this.changed_files = git_status.files.len();
            this.inspector.update(cx, |panel, cx| {
                panel.set_workspace_path(Some(ws_path), cx);
            });
        }
        let global_mem = this.store.data().settings.global_memory.clone();
        let project_mem = this
            .active_workspace_dir()
            .and_then(|root| std::fs::read_to_string(root.join("AGENTS.md")).ok())
            .unwrap_or_default();
        this.settings_view.update(cx, |v, cx| {
            v.set_memory_text(&global_mem, &project_mem, window, cx);
        });
        let w_ext = cx.entity().downgrade();
        this.settings_view.update(cx, |view, _| {
            Self::wire_extension_callbacks(view, w_ext);
        });
        this.refresh_extensions_cache();
        this.rescan_skills(cx);
        this.sync_views(cx);
        let freehand_cfg = this.store.data().settings.freehand.clone();
        this.chat.update(cx, |view, cx| {
            view.set_permission_mode(initial_perm, cx);
        });
        this.settings_view.update(cx, |view, cx| {
            view.set_freehand_config(&freehand_cfg, window, cx);
        });
        this
    }

    fn report_store_error(&mut self, err: String, cx: &mut Context<Self>) {
        eprintln!("[store] {err}");
        self.store_notice = Some((err, true));
        cx.notify();
    }

    fn report_notice(&mut self, msg: String, cx: &mut Context<Self>) {
        self.store_notice = Some((msg, false));
        cx.notify();
    }

    /// Records the active workspace as trusted in the persisted trust store.
    ///
    /// The trust ceiling in the policy resolver reads this record on the next
    /// run; the chat banner clears through `sync_views`.
    fn trust_active_workspace(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.active_workspace_dir() else {
            return;
        };
        match openagent_runtime::trust::set_trusted(self.store.data_mut(), &root, None) {
            Ok(_) => {
                if self.save_store(cx) {
                    self.report_notice(format!("Trusted workspace {}", root.display()), cx);
                }
            }
            Err(err) => self.report_notice(format!("Could not trust workspace: {err}"), cx),
        }
        self.sync_views(cx);
    }

    pub(super) fn save_store(&mut self, cx: &mut Context<Self>) -> bool {
        if let Err(err) = self.store.save() {
            self.report_store_error(format!("Failed to save local store: {err}"), cx);
            return false;
        }
        true
    }

    fn persist_messages(
        &mut self,
        session_id: &SessionId,
        messages: Vec<ChatMessage>,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Err(err) = self.store.set_messages(session_id.as_str(), messages) {
            self.report_store_error(format!("Failed to save session messages: {err}"), cx);
            return false;
        }
        true
    }

    fn active_session_model(&self) -> String {
        if let Some(sid) = &self.active_session_id
            && let Some(sess) = self.store.data().sessions.iter().find(|s| &s.id == sid)
            && !sess.model.is_empty()
        {
            return sess.model.clone();
        }
        self.store.data().settings.gateway.default_model.clone()
    }

    fn resolve_context_window_limit(&self, model_id: &str) -> u64 {
        self.store
            .data()
            .models
            .iter()
            .find(|m| m.id == model_id)
            .and_then(|m| m.context_length)
            .filter(|&n| n > 0)
            .unwrap_or_else(|| u64::from(self.store.data().settings.gateway.context_window_limit))
    }

    fn read_session_transcript(&self, sid: &SessionId) -> Option<String> {
        let dir = self.store.freehand_session_dir(sid.as_str()).ok()?;
        std::fs::read_to_string(dir.join("transcript.json")).ok()
    }

    fn build_memory_context(&self, ws_path: Option<&Path>) -> Option<String> {
        let mut sections = Vec::new();
        let settings = &self.store.data().settings;

        let global_mem = settings.global_memory.trim();
        if !global_mem.is_empty() {
            sections.push(format!("## Global Memory\n{global_mem}"));
        }

        if let Some(root) = ws_path
            && let Ok(raw) = std::fs::read_to_string(root.join("AGENTS.md"))
        {
            let trimmed = raw.trim();
            if !trimmed.is_empty() {
                let bounded: String = if trimmed.chars().count() > MAX_WORKSPACE_MEMORY_CHARS {
                    trimmed.chars().take(MAX_WORKSPACE_MEMORY_CHARS).collect()
                } else {
                    trimmed.to_owned()
                };
                sections.push(format!("## Workspace AGENTS.md\n{bounded}"));
            }
        }

        let extra = settings.system_prompt_extra.trim();
        if !extra.is_empty() {
            sections.push(format!("## Additional Instructions\n{extra}"));
        }

        let skills_prompt = build_active_skills_prompt(&self.discovered_skills);
        let skills_trimmed = skills_prompt.trim();
        if !skills_trimmed.is_empty() {
            sections.push(skills_trimmed.to_owned());
        }

        let catalog_prompt =
            build_skills_catalog_prompt(&self.discovered_skills, MAX_SKILLS_CATALOG_CHARS);
        let catalog_trimmed = catalog_prompt.trim();
        if !catalog_trimmed.is_empty() {
            sections.push(catalog_trimmed.to_owned());
        }

        (!sections.is_empty()).then(|| sections.join("\n\n"))
    }

    fn active_context_metrics(&self) -> ContextMetrics {
        let ws_path = self.active_workspace_dir();
        let memory = self
            .build_memory_context(ws_path.as_deref())
            .unwrap_or_default();
        let has_enabled_skills = self.discovered_skills.iter().any(|s| s.enabled);
        let (ext_tools, _) =
            build_extension_tool_definitions(&self.mcp_statuses, has_enabled_skills);
        let tool_schemas = serde_json::to_string(&ext_tools).unwrap_or_default();
        let sid = self.active_session_id.as_ref();
        let transcript_raw = sid.and_then(|id| self.read_session_transcript(id));
        let provider_last_ctx = sid
            .and_then(|id| self.store.data().sessions.iter().find(|s| &s.id == id))
            .map_or(0, |s| s.usage.last_context_tokens);
        let active_model = self.active_session_model();
        let limit = self.resolve_context_window_limit(&active_model);
        compute_freehand_context_metrics(
            FREEHAND_SYSTEM_PROMPT,
            &memory,
            &tool_schemas,
            transcript_raw.as_deref(),
            &self.active_messages,
            provider_last_ctx,
            limit,
        )
    }

    fn provider_configured(&self) -> bool {
        let has_provider = !self.store.data().providers.is_empty();
        let has_model = !self.active_session_model().is_empty();
        has_provider && has_model
    }

    fn active_workspace_dir(&self) -> Option<PathBuf> {
        if let Some(id) = &self.active_workspace_id
            && let Some(ws) = self.store.data().workspaces.iter().find(|w| &w.id == id)
        {
            return Some(PathBuf::from(&ws.path));
        }
        None
    }

    fn masked_providers(&self) -> Vec<ProviderConnection> {
        self.store
            .data()
            .providers
            .iter()
            .cloned()
            .map(|mut p| {
                p.has_api_key = self.secrets.has_key(p.id.as_str(), &p.base_url);
                p.masked_api_key = self.secrets.masked_key(p.id.as_str(), &p.base_url);
                p
            })
            .collect()
    }

    pub(super) fn sync_views(&mut self, cx: &mut Context<Self>) {
        let configured = self.provider_configured();
        let active_model = self.active_session_model();
        let model_label = if active_model.is_empty() {
            "Select model".to_owned()
        } else {
            active_model
        };
        let ws_label = self.active_workspace_name.clone();
        let workspaces = self.store.data().workspaces.clone();
        let sessions = self.store.data().sessions.clone();
        let models = self.store.data().models.clone();
        let allow_rules = self.store.data().allow_rules.clone();
        let deny_rules = self.store.data().deny_rules.clone();
        let settings = self.store.data().settings.clone();
        let send_on_enter = settings.send_on_enter;
        let auto_scroll = settings.auto_scroll;
        let harness_mode = HarnessMode::Freehand;
        let usage = self.store.data().usage.clone();
        let db_path = self.store.db_path().display().to_string();
        let providers = self.masked_providers();

        let task_records: Vec<ToolCallRecord> = self
            .active_messages
            .iter()
            .rev()
            .flat_map(|m| m.tool_calls.iter().rev().cloned())
            .collect();
        let active_skill_names: Vec<String> = self
            .discovered_skills
            .iter()
            .filter(|s| s.enabled && s.active)
            .map(|s| s.name.clone())
            .collect();
        let ctx_metrics = self.active_context_metrics();
        self.context_metrics = ctx_metrics.clone();
        let checkpoints = self
            .active_session_id
            .as_ref()
            .map(|id| self.store.checkpoints_for(id.as_str()))
            .unwrap_or_default();
        let automations = self.store.data().automations.clone();
        let mcp_servers = self.store.data().mcp_servers.clone();
        let mcp_statuses = self.mcp_statuses.clone();
        let skills = self.discovered_skills.clone();
        let hooks = self.store.data().hooks.clone();
        let subagents: Vec<SubagentEntry> = self
            .active_subagents
            .iter()
            .map(|s| {
                SubagentEntry::new(
                    s.id.as_str().to_owned(),
                    format!("{} · {}", s.role, s.status.label()),
                    s.status.is_active(),
                )
            })
            .collect();

        self.sidebar.update(cx, |sb, cx| {
            sb.set_workspaces(workspaces, self.active_workspace_id.clone(), cx);
            sb.set_sessions(sessions, self.active_session_id.clone(), cx);
            sb.set_provider_connected(configured, cx);
            sb.set_provider_label(
                if configured {
                    model_label.clone()
                } else {
                    "Add LLM provider".to_owned()
                },
                cx,
            );
        });
        let workspace_untrusted = self.active_workspace_dir().is_some_and(|root| {
            !matches!(
                openagent_runtime::trust::trust_level(self.store.data(), &root).unwrap_or_default(),
                openagent_protocol::policy::TrustLevel::Trusted
            )
        });
        self.chat.update(cx, |chat, cx| {
            chat.set_provider_configured(configured, cx);
            chat.set_workspace_untrusted(workspace_untrusted, cx);
            chat.set_workspace_label(ws_label, cx);
            chat.set_model_label(model_label, cx);
            chat.set_available_models(models.clone(), cx);
            chat.set_send_on_enter(send_on_enter, cx);
            chat.set_auto_scroll(auto_scroll, cx);
            chat.set_harness_mode(harness_mode, cx);
            chat.set_execution_state(self.execution_state, cx);
            chat.set_context_metrics(ctx_metrics, cx);
            chat.set_active_skills(active_skill_names, cx);
            chat.set_messages(
                self.active_messages.clone(),
                self.active_plan.clone(),
                self.streaming,
                cx,
            );
        });
        self.inspector.update(cx, |panel, cx| {
            panel.set_subagents(subagents, cx);
            panel.set_background_tasks(task_records, cx);
            panel.set_checkpoints(checkpoints, cx);
            panel.set_automations(automations, cx);
            panel.set_plugins_count(skills.iter().filter(|s| s.active).count(), cx);
        });
        self.settings_view.update(cx, |view, cx| {
            view.set_data(settings, providers, usage, "2.0.0".to_owned(), db_path, cx);
            view.set_models(models, cx);
            view.set_allow_rules(allow_rules, cx);
            view.set_deny_rules(deny_rules, cx);
            view.set_environment_tools(
                builtin_tools(),
                self.shell_label.clone(),
                self.rg_available,
                cx,
            );
            view.set_mcp_data(mcp_servers, mcp_statuses, cx);
            view.set_skills(skills, cx);
            view.set_hooks(hooks, cx);
        });
        self.sync_extensions_view(cx);
        cx.notify();
    }

    fn create_new_session(&mut self, cx: &mut Context<Self>) {
        self.stop_streaming(cx);
        let sid = SessionId::new(new_id("sess"));
        let session = Session {
            id: sid.clone(),
            title: "New session".to_owned(),
            workspace_id: self.active_workspace_id.clone(),
            workspace_path: self.active_workspace_dir().map(|p| p.display().to_string()),
            branch: self.active_branch.clone(),
            env: ExecutionEnv::Local,
            model: self.store.data().settings.gateway.default_model.clone(),
            permission_mode: self.chat.read(cx).permission_mode(),
            effort: self.chat.read(cx).effort(),
            pinned: false,
            archived: false,
            updated_at: now_ms(),
            total_tokens: 0,
            total_cost_usd: 0.0,
            plan: Vec::new(),
            last_state: AgentExecutionState::Idle,
            usage: SessionUsage::default(),
            runs: Vec::new(),
            applied_run_ids: Vec::new(),
            subagents: Vec::new(),
        };
        self.store.data_mut().sessions.insert(0, session);
        self.save_store(cx);
        self.active_session_id = Some(sid.clone());
        self.active_messages.clear();
        self.active_plan.clear();
        self.active_subagents.clear();
        self.execution_state = AgentExecutionState::Idle;
        self.session_allowed_tools.clear();
        self.screen = ActiveScreen::Workspace;
        self.fire_session_start_hooks(&sid);
        self.sync_views(cx);
    }

    fn clear_active_session_state(&mut self, cx: &mut Context<Self>) {
        self.active_session_id = None;
        self.active_messages.clear();
        self.active_plan.clear();
        self.active_subagents.clear();
        self.session_allowed_tools.clear();
        self.execution_state = AgentExecutionState::Idle;
        let default_perm = self.store.data().settings.default_permission_mode;
        self.chat.update(cx, |chat, cx| {
            chat.set_permission_mode(default_perm, cx);
            chat.set_pending_permission(None, cx);
        });
    }

    fn rename_session(&mut self, sid: &SessionId, title: &str, cx: &mut Context<Self>) {
        match self.store.rename_session(sid.as_str(), title) {
            Ok(true) => self.sync_views(cx),
            Ok(false) => {}
            Err(err) => self.report_store_error(format!("Failed to rename session: {err}"), cx),
        }
    }

    fn toggle_pin_session(&mut self, sid: &SessionId, cx: &mut Context<Self>) {
        match self.store.toggle_pin_session(sid.as_str()) {
            Ok(true) => self.sync_views(cx),
            Ok(false) => {}
            Err(err) => {
                self.report_store_error(format!("Failed to update session pin state: {err}"), cx);
            }
        }
    }

    fn toggle_archive_session(&mut self, sid: &SessionId, cx: &mut Context<Self>) {
        match self.store.toggle_archive_session(sid.as_str()) {
            Ok(true) => {
                let archived_active = self.active_session_id.as_ref() == Some(sid)
                    && self
                        .store
                        .data()
                        .sessions
                        .iter()
                        .find(|s| &s.id == sid)
                        .is_some_and(|s| s.archived);
                if archived_active {
                    let next_id = self
                        .store
                        .data()
                        .sessions
                        .iter()
                        .find(|s| !s.archived && &s.id != sid)
                        .map(|s| s.id.clone());
                    if let Some(next) = next_id {
                        self.select_session(&next, cx);
                        return;
                    }
                    self.stop_streaming(cx);
                    self.clear_active_session_state(cx);
                }
                self.sync_views(cx);
            }
            Ok(false) => {}
            Err(err) => {
                self.report_store_error(format!("Failed to archive session: {err}"), cx);
            }
        }
    }

    fn delete_session(&mut self, sid: &SessionId, cx: &mut Context<Self>) {
        let was_active = self.active_session_id.as_ref() == Some(sid);
        if was_active {
            self.stop_streaming(cx);
        }
        match self.store.delete_session_with_files(sid.as_str()) {
            Ok(_) => {
                if was_active {
                    let next_id = self
                        .store
                        .data()
                        .sessions
                        .iter()
                        .find(|s| !s.archived)
                        .or_else(|| self.store.data().sessions.first())
                        .map(|s| s.id.clone());
                    if let Some(next) = next_id {
                        self.select_session(&next, cx);
                        return;
                    }
                    self.clear_active_session_state(cx);
                }
                self.sync_views(cx);
            }
            Err(err) => self.report_store_error(format!("Failed to delete session: {err}"), cx),
        }
    }

    fn push_transcript_error(
        &mut self,
        session_id: &SessionId,
        message: String,
        cx: &mut Context<Self>,
    ) {
        self.active_messages.push(ChatMessage {
            id: MessageId::new(new_id("msg")),
            session_id: session_id.clone(),
            role: MessageRole::Assistant,
            content: String::new(),
            reasoning: None,
            tool_calls: Vec::new(),
            plan: Vec::new(),
            created_at: now_ms(),
            model: None,
            error: Some(message),
            is_streaming: false,
        });
        self.persist_messages(session_id, self.active_messages.clone(), cx);
        self.sync_views(cx);
    }

    fn fire_session_start_hooks(&self, session_id: &SessionId) {
        let Some(workspace_root) = self.active_workspace_dir() else {
            return;
        };
        let hooks: Vec<HookConfig> = self
            .store
            .data()
            .hooks
            .iter()
            .filter(|hook| hook.enabled && hook.trigger == HookTrigger::OnSessionStart)
            .cloned()
            .collect();
        if hooks.is_empty() {
            return;
        }
        let session_label = session_id.as_str().to_owned();
        std::thread::spawn(move || {
            for record in run_session_start_hooks(&hooks, &workspace_root) {
                if !record.ok {
                    let output = redact_secrets(&record.output);
                    eprintln!(
                        "OnSessionStart hook `{}` failed for session {session_label}: {output}",
                        record.name
                    );
                }
            }
        });
    }

    fn select_session(&mut self, sid: &SessionId, cx: &mut Context<Self>) {
        self.stop_streaming(cx);
        self.session_allowed_tools.clear();
        self.active_session_id = Some(sid.clone());
        self.active_messages = self.store.messages_for(sid.as_str());
        let session = self
            .store
            .data()
            .sessions
            .iter()
            .find(|s| &s.id == sid)
            .cloned();
        if let Some(sess) = session {
            self.active_plan = sess.plan;
            self.active_subagents = sess.subagents;
            self.execution_state = sess.last_state;
            let perm = sess.permission_mode;
            self.chat.update(cx, |chat, cx| {
                chat.set_permission_mode(perm, cx);
                // Note: ChatWorkspaceView does not expose set_effort yet; session.effort is
                // retained on the Session record.
            });
        } else {
            self.active_plan.clear();
            self.active_subagents.clear();
            self.execution_state = AgentExecutionState::Idle;
        }
        self.screen = ActiveScreen::Workspace;
        self.sync_views(cx);
    }

    fn apply_workspace_change(
        &mut self,
        ws_id: WorkspaceId,
        ws_name: String,
        ws_path: PathBuf,
        fallback_branch: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let git_status = read_git_status_full(&ws_path);
        self.active_workspace_id = Some(ws_id);
        self.active_workspace_name = ws_name;
        self.active_branch = if git_status.is_repo && !git_status.branch.is_empty() {
            Some(git_status.branch)
        } else {
            fallback_branch
        };
        self.changed_files = git_status.files.len();
        let project_mem = std::fs::read_to_string(ws_path.join("AGENTS.md")).unwrap_or_default();
        self.settings_view.update(cx, |v, cx| {
            v.set_workspace_memory(&project_mem, cx);
        });
        self.inspector.update(cx, |panel, cx| {
            panel.set_workspace_path(Some(ws_path), cx);
        });
        self.rescan_skills(cx);
    }

    fn select_workspace(&mut self, wid: &WorkspaceId, cx: &mut Context<Self>) {
        if let Some(ws) = self
            .store
            .data()
            .workspaces
            .iter()
            .find(|w| &w.id == wid)
            .cloned()
        {
            self.apply_workspace_change(
                ws.id,
                ws.name,
                PathBuf::from(ws.path),
                ws.default_branch,
                cx,
            );
        }
    }

    fn ensure_active_session(&mut self, title_hint: &str, cx: &mut Context<Self>) -> SessionId {
        if let Some(id) = self.active_session_id.clone() {
            let mut renamed = false;
            if let Some(sess) = self
                .store
                .data_mut()
                .sessions
                .iter_mut()
                .find(|s| s.id == id)
                && sess.title == "New session"
            {
                sess.title = short_title(title_hint);
                sess.updated_at = now_ms();
                renamed = true;
            }
            if renamed {
                self.save_store(cx);
            }
            return id;
        }
        let sid = SessionId::new(new_id("sess"));
        let session = Session {
            id: sid.clone(),
            title: short_title(title_hint),
            workspace_id: self.active_workspace_id.clone(),
            workspace_path: self.active_workspace_dir().map(|p| p.display().to_string()),
            branch: self.active_branch.clone(),
            env: ExecutionEnv::Local,
            model: self.store.data().settings.gateway.default_model.clone(),
            permission_mode: self.chat.read(cx).permission_mode(),
            effort: self.chat.read(cx).effort(),
            pinned: false,
            archived: false,
            updated_at: now_ms(),
            total_tokens: 0,
            total_cost_usd: 0.0,
            plan: Vec::new(),
            last_state: AgentExecutionState::Idle,
            usage: SessionUsage::default(),
            runs: Vec::new(),
            applied_run_ids: Vec::new(),
            subagents: Vec::new(),
        };
        self.store.data_mut().sessions.insert(0, session);
        self.save_store(cx);
        self.active_session_id = Some(sid.clone());
        self.fire_session_start_hooks(&sid);
        sid
    }

    fn send_prompt(&mut self, raw_prompt: String, cx: &mut Context<Self>) {
        if self.streaming {
            return;
        }
        let session_id = self.ensure_active_session(&raw_prompt, cx);

        // Expand attached text file contents and surface skipped attachments explicitly.
        let mut enriched_prompt = raw_prompt.clone();
        let mut skipped_notes = Vec::new();
        let attached_paths: Vec<PathBuf> = self
            .chat
            .read(cx)
            .attached_files()
            .iter()
            .map(|f| f.path().clone())
            .collect();
        for path in attached_paths {
            match std::fs::metadata(&path) {
                Ok(meta) if meta.len() > MAX_ATTACH_BYTES => {
                    skipped_notes.push(format!(
                        "Skipped attachment `{}` ({} bytes exceeds {} byte limit).",
                        path.display(),
                        meta.len(),
                        MAX_ATTACH_BYTES
                    ));
                }
                Ok(_) => match std::fs::read_to_string(&path) {
                    Ok(text) => {
                        let _ = write!(
                            enriched_prompt,
                            "\n\n--- File: {} ---\n{}\n--- End File ---",
                            path.display(),
                            text
                        );
                    }
                    Err(_) => {
                        skipped_notes.push(format!(
                            "Skipped attachment `{}` (binary or non-UTF-8 file).",
                            path.display()
                        ));
                    }
                },
                Err(err) => {
                    skipped_notes.push(format!("Skipped attachment `{}` ({err}).", path.display()));
                }
            }
        }

        let user_msg = ChatMessage {
            id: MessageId::new(new_id("msg")),
            session_id: session_id.clone(),
            role: MessageRole::User,
            content: raw_prompt,
            reasoning: None,
            tool_calls: Vec::new(),
            plan: Vec::new(),
            created_at: now_ms(),
            model: None,
            error: None,
            is_streaming: false,
        };
        self.active_messages.push(user_msg);
        if !skipped_notes.is_empty() {
            self.active_messages.push(ChatMessage {
                id: MessageId::new(new_id("msg")),
                session_id: session_id.clone(),
                role: MessageRole::Assistant,
                content: format!("[harness] {}", skipped_notes.join("\n")),
                reasoning: None,
                tool_calls: Vec::new(),
                plan: Vec::new(),
                created_at: now_ms(),
                model: None,
                error: None,
                is_streaming: false,
            });
        }
        self.persist_messages(&session_id, self.active_messages.clone(), cx);

        let Some(provider) = self.store.data().providers.first().cloned() else {
            let notice = ChatMessage {
                id: MessageId::new(new_id("msg")),
                session_id: session_id.clone(),
                role: MessageRole::Assistant,
                content: "No LLM provider is configured yet. Open **Settings → Providers & Models**, click **Preset: OpenRouter (DeepSeek)**, enter your OpenRouter API key (stored encrypted via Windows DPAPI), and click **Save & Fetch Models**.".to_owned(),
                reasoning: None,
                tool_calls: Vec::new(),
                plan: Vec::new(),
                created_at: now_ms(),
                model: None,
                error: Some("Provider not configured".to_owned()),
                is_streaming: false,
            };
            self.active_messages.push(notice);
            self.persist_messages(&session_id, self.active_messages.clone(), cx);
            self.sync_views(cx);
            return;
        };

        let model = self.active_session_model();
        if model.is_empty() {
            self.open_settings(SettingsSection::Gateway, cx);
            return;
        }

        let api_key = self
            .secrets
            .get_key(provider.id.as_str(), &provider.base_url);
        let base_url = provider.base_url;
        let auth_mode = provider.auth_header_mode;
        let workspace_path = self.active_workspace_dir();
        let max_retries = self.store.data().settings.gateway.max_retries;
        let mut freehand_config = self.store.data().settings.freehand.clone();
        {
            // AppSettings owns the user-facing safety caps; FreehandConfig is the
            // runtime mirror consumed by run_freehand_turn. Copy so stored
            // settings always win over the mirror defaults. `reasoning_effort`
            // is deliberately not mapped: no UI writer exists yet (the effort
            // pill is inert), so the request omits the field.
            let settings = &self.store.data().settings;
            freehand_config.max_agent_turns = settings.max_agent_turns;
            freehand_config.max_consecutive_tool_failures = settings.max_consecutive_tool_failures;
            freehand_config.max_repeated_tool_calls = settings.max_repeated_tool_calls;
            freehand_config.max_turn_tokens = settings.max_turn_tokens;
            freehand_config.turn_timeout_secs = settings.turn_timeout_secs;
        }
        let Some(ws_root) = workspace_path else {
            self.push_transcript_error(
                &session_id,
                "FREEHAND requires an open project folder. Click Open folder to select a workspace.".to_owned(),
                cx,
            );
            return;
        };
        let session_dir = match self.store.freehand_session_dir(session_id.as_str()) {
            Ok(dir) => dir,
            Err(err) => {
                self.push_transcript_error(
                    &session_id,
                    format!("Invalid FREEHAND session directory: {err}"),
                    cx,
                );
                return;
            }
        };
        if let Err(err) = std::fs::create_dir_all(&session_dir) {
            self.push_transcript_error(
                &session_id,
                format!("Failed to create FREEHAND session directory: {err}"),
                cx,
            );
            return;
        }
        let permission_mode = self.chat.read(cx).permission_mode();
        let bypass_enabled = self.store.data().settings.bypass_enabled
            || matches!(permission_mode, PermissionMode::Bypass);
        let memory_context = self.build_memory_context(Some(&ws_root));
        let initial_session_usage = self
            .store
            .data()
            .sessions
            .iter()
            .find(|s| s.id == session_id)
            .map(|s| s.usage.clone())
            .unwrap_or_default();
        let context_window_limit = self.resolve_context_window_limit(&model);
        let data_dir = self.store.data_dir().to_path_buf();

        let (event_tx, event_rx) = mpsc::channel();
        let (perm_tx, perm_rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_worker = Arc::clone(&cancel);

        self.streaming = true;
        self.execution_state = AgentExecutionState::Preparing;
        self.cancel_flag = Some(cancel);
        self.permission_tx = Some(perm_tx);
        self.sync_views(cx);

        let executor = HostShellExecutor::new(
            freehand_config.clone(),
            ws_root.clone(),
            session_dir.clone(),
        );
        // Fail closed: an unrecorded workspace resolves to `Untrusted`, which
        // the policy resolver treats as no host execution until the user grants
        // trust from the chat banner.
        let workspace_trust = openagent_runtime::trust::lookup(self.store.data(), &ws_root)
            .ok()
            .flatten()
            .cloned()
            .unwrap_or_default();
        let config = FreehandTurnConfig {
            session_id: session_id.clone(),
            workspace_root: ws_root,
            base_url,
            api_key,
            auth_mode,
            model,
            max_retries,
            permission_mode,
            bypass_enabled,
            persistent_rules: self.store.data().allow_rules.clone(),
            deny_rules: self.store.data().deny_rules.clone(),
            session_allowed: self.session_allowed_tools.clone(),
            workspace_trust,
            freehand: freehand_config,
            session_dir: Some(session_dir),
            user_prompt: enriched_prompt,
            initial_transcript: None,
            memory_context,
            initial_session_usage,
            run_id: Some(new_id("run")),
            context_window_limit,
            data_dir: Some(data_dir),
            extensions: Some(self.build_freehand_extensions()),
        };
        std::thread::spawn(move || {
            run_freehand_turn(&config, &executor, &event_tx, &perm_rx, &cancel_worker);
        });

        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                let mut drained = Vec::new();
                let mut disconnected = false;
                loop {
                    match event_rx.try_recv() {
                        Ok(ev) => drained.push(ev),
                        Err(mpsc::TryRecvError::Empty) => break,
                        Err(mpsc::TryRecvError::Disconnected) => {
                            disconnected = true;
                            break;
                        }
                    }
                }
                let mut done = false;
                if !drained.is_empty() || disconnected {
                    let updated = weak.update(cx, |this, cx| {
                        for ev in drained {
                            if this.apply_agent_event(&session_id, ev, cx) {
                                done = true;
                            }
                        }
                        if disconnected && !done {
                            if this.active_session_id.as_ref() == Some(&session_id) {
                                this.streaming = false;
                                this.cancel_flag = None;
                                this.permission_tx = None;
                                this.chat
                                    .update(cx, |c, cx| c.set_pending_permission(None, cx));
                            }
                            done = true;
                        }
                        this.sync_views(cx);
                    });
                    if updated.is_err() {
                        break;
                    }
                }
                if done {
                    break;
                }
            }
        })
        .detach();
    }

    fn apply_agent_event(
        &mut self,
        session_id: &SessionId,
        event: AgentEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        let is_active = self.active_session_id.as_ref() == Some(session_id);
        match event {
            AgentEvent::StateChange(state) => {
                if let Some(sess) = self
                    .store
                    .data_mut()
                    .sessions
                    .iter_mut()
                    .find(|s| &s.id == session_id)
                {
                    sess.last_state = state;
                }
                if is_active {
                    self.execution_state = state;
                }
                false
            }
            AgentEvent::SubagentUpdate(sub) => {
                let target_sid = sub.session_id.clone();
                if let Some(sess) = self
                    .store
                    .data_mut()
                    .sessions
                    .iter_mut()
                    .find(|s| s.id == target_sid)
                {
                    upsert_subagent_capped(&mut sess.subagents, sub.clone());
                }
                if self.active_session_id.as_ref() == Some(&target_sid) {
                    upsert_subagent_capped(&mut self.active_subagents, sub);
                }
                false
            }
            AgentEvent::HookExecuted(rec) => {
                self.recent_hooks.insert(0, rec);
                self.recent_hooks.truncate(30);
                false
            }
            AgentEvent::MessageStart(msg) => {
                if is_active {
                    self.active_messages.push(msg);
                } else if self
                    .store
                    .data()
                    .sessions
                    .iter()
                    .any(|s| &s.id == session_id)
                {
                    self.store
                        .data_mut()
                        .messages
                        .entry(session_id.as_str().to_owned())
                        .or_default()
                        .push(msg);
                }
                false
            }
            AgentEvent::Token { message_id, delta } => {
                let target = if is_active {
                    Some(self.active_messages.as_mut_slice())
                } else {
                    self.store
                        .data_mut()
                        .messages
                        .get_mut(session_id.as_str())
                        .map(Vec::as_mut_slice)
                };
                if let Some(msgs) = target
                    && let Some(msg) = msgs.iter_mut().find(|m| m.id == message_id)
                {
                    msg.content.push_str(&delta);
                }
                false
            }
            AgentEvent::Reasoning { message_id, delta } => {
                let target = if is_active {
                    Some(self.active_messages.as_mut_slice())
                } else {
                    self.store
                        .data_mut()
                        .messages
                        .get_mut(session_id.as_str())
                        .map(Vec::as_mut_slice)
                };
                if let Some(msgs) = target
                    && let Some(msg) = msgs.iter_mut().find(|m| m.id == message_id)
                {
                    msg.reasoning
                        .get_or_insert_with(String::new)
                        .push_str(&delta);
                }
                false
            }
            AgentEvent::ToolUpdate { message_id, record } => {
                let target = if is_active {
                    Some(self.active_messages.as_mut_slice())
                } else {
                    self.store
                        .data_mut()
                        .messages
                        .get_mut(session_id.as_str())
                        .map(Vec::as_mut_slice)
                };
                if let Some(msgs) = target
                    && let Some(msg) = msgs.iter_mut().find(|m| m.id == message_id)
                {
                    if let Some(existing) = msg.tool_calls.iter_mut().find(|tc| tc.id == record.id)
                    {
                        *existing = record;
                    } else {
                        msg.tool_calls.push(record);
                    }
                }
                false
            }
            AgentEvent::PlanUpdate(plan) => {
                if is_active {
                    self.active_plan.clone_from(&plan);
                }
                let mut found = false;
                if let Some(sess) = self
                    .store
                    .data_mut()
                    .sessions
                    .iter_mut()
                    .find(|s| &s.id == session_id)
                {
                    sess.plan = plan;
                    found = true;
                }
                if found {
                    self.save_store(cx);
                }
                false
            }
            AgentEvent::PermissionNeeded { request } => {
                if is_active {
                    self.chat.update(cx, |chat, cx| {
                        chat.set_pending_permission(Some(request), cx);
                    });
                }
                false
            }
            AgentEvent::WorkspaceMutated => {
                if is_active && let Some(ws_path) = self.active_workspace_dir() {
                    let git_status = read_git_status_full(&ws_path);
                    if git_status.is_repo && !git_status.branch.is_empty() {
                        self.active_branch = Some(git_status.branch);
                    }
                    self.changed_files = git_status.files.len();
                    self.inspector.update(cx, |panel, cx| {
                        panel.set_workspace_path(Some(ws_path), cx);
                    });
                }
                false
            }
            AgentEvent::MessageEnd { message_id, error } => {
                if is_active {
                    if let Some(msg) = self.active_messages.iter_mut().find(|m| m.id == message_id)
                    {
                        msg.is_streaming = false;
                        if error.is_some() {
                            msg.error = error;
                        }
                    }
                    self.persist_messages(session_id, self.active_messages.clone(), cx);
                } else if self
                    .store
                    .data()
                    .sessions
                    .iter()
                    .any(|s| &s.id == session_id)
                {
                    let mut updated = false;
                    if let Some(msgs) = self.store.data_mut().messages.get_mut(session_id.as_str())
                        && let Some(msg) = msgs.iter_mut().find(|m| m.id == message_id)
                    {
                        msg.is_streaming = false;
                        if error.is_some() {
                            msg.error = error;
                        }
                        updated = true;
                    }
                    if updated {
                        self.save_store(cx);
                    }
                }
                false
            }
            AgentEvent::Finished {
                ok,
                error,
                session_allowed,
                new_permanent_rules,
                run_usage,
            } => {
                let final_state = if ok {
                    AgentExecutionState::Completed
                } else if error.as_deref() == Some("Generation stopped by user.") {
                    AgentExecutionState::Interrupted
                } else if error.is_some() {
                    AgentExecutionState::Error
                } else {
                    AgentExecutionState::Idle
                };

                {
                    let data = self.store.data_mut();
                    for rule in new_permanent_rules {
                        if !data.allow_rules.contains(&rule) {
                            data.allow_rules.push(rule);
                        }
                    }
                    if let Some(sess) = data.sessions.iter_mut().find(|s| &s.id == session_id) {
                        sess.apply_run_usage(run_usage, &mut data.usage);
                        sess.updated_at = now_ms();
                        sess.last_state = final_state;
                        if is_active {
                            let mut synced = self.active_subagents.clone();
                            synced.truncate(MAX_SESSION_SUBAGENTS);
                            sess.subagents = synced;
                        }
                    }
                }

                if is_active {
                    if !ok
                        && let Some(err) = error.as_deref()
                        && err != "Generation stopped by user."
                        && self
                            .active_messages
                            .last()
                            .is_none_or(|m| m.error.as_deref() != Some(err))
                    {
                        self.active_messages.push(ChatMessage {
                            id: MessageId::new(new_id("msg")),
                            session_id: session_id.clone(),
                            role: MessageRole::Assistant,
                            content: String::new(),
                            reasoning: None,
                            tool_calls: Vec::new(),
                            plan: Vec::new(),
                            created_at: now_ms(),
                            model: None,
                            error: Some(err.to_owned()),
                            is_streaming: false,
                        });
                    }
                    finalize_lingering_tools(&mut self.active_messages, ok, error.as_deref());
                    self.streaming = false;
                    self.execution_state = final_state;
                    self.cancel_flag = None;
                    self.permission_tx = None;
                    self.session_allowed_tools = session_allowed;
                    self.persist_messages(session_id, self.active_messages.clone(), cx);
                    self.chat.update(cx, |chat, cx| {
                        chat.set_pending_permission(None, cx);
                    });
                } else {
                    let exists = self
                        .store
                        .data()
                        .sessions
                        .iter()
                        .any(|s| &s.id == session_id);
                    if exists {
                        if let Some(msgs) =
                            self.store.data_mut().messages.get_mut(session_id.as_str())
                        {
                            finalize_lingering_tools(msgs, ok, error.as_deref());
                        }
                        self.save_store(cx);
                    }
                }
                true
            }
        }
    }

    fn stop_streaming(&mut self, cx: &mut Context<Self>) {
        if let Some(flag) = &self.cancel_flag {
            flag.store(true, Ordering::Relaxed);
        }
        if let Some(tx) = self.permission_tx.take() {
            let _ = tx.send(PermissionDecision::Deny);
        }
        self.streaming = false;
        self.chat.update(cx, |chat, cx| {
            chat.set_pending_permission(None, cx);
        });
        cx.notify();
    }

    fn resolve_permission(&mut self, decision: PermissionDecision, cx: &mut Context<Self>) {
        if let Some(tx) = &self.permission_tx {
            let _ = tx.send(decision);
        }
        self.chat.update(cx, |chat, cx| {
            chat.set_pending_permission(None, cx);
        });
        cx.notify();
    }

    fn save_provider_and_fetch(
        &mut self,
        name: &str,
        base_url: &str,
        api_key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let existing_id = self
            .store
            .data()
            .providers
            .iter()
            .find(|p| p.base_url.trim_end_matches('/') == base_url.trim_end_matches('/'))
            .map(|p| p.id.clone());
        let pid = existing_id.unwrap_or_else(|| ProviderId::new(new_id("prov")));
        let auth_mode = if base_url.to_lowercase().contains("bifrost") {
            AuthHeaderMode::BifrostVirtualKey
        } else {
            AuthHeaderMode::Bearer
        };

        if !api_key.trim().is_empty()
            && let Err(err) = self.secrets.set_key(pid.as_str(), api_key)
        {
            self.settings_view.update(cx, |v, cx| {
                v.set_provider_status(Some(format!("Key encryption warning: {err}")), false, cx);
            });
        }

        let conn = ProviderConnection {
            id: pid.clone(),
            name: name.to_owned(),
            base_url: base_url.to_owned(),
            auth_header_mode: auth_mode,
            enabled: true,
            has_api_key: self.secrets.has_key(pid.as_str(), base_url),
            masked_api_key: self.secrets.masked_key(pid.as_str(), base_url),
        };
        self.store.data_mut().providers.retain(|p| p.id != pid);
        self.store.data_mut().providers.insert(0, conn);
        self.save_store(cx);
        self.settings_view.update(cx, |v, cx| {
            v.clear_api_key_input(window, cx);
            v.set_provider_status(
                Some("Saved provider. Fetching models...".to_owned()),
                true,
                cx,
            );
        });
        self.sync_views(cx);
        self.fetch_models_for_provider(pid.as_str(), cx);
    }

    fn fetch_models_for_provider(&mut self, provider_id: &str, cx: &mut Context<Self>) {
        let Some(prov) = self
            .store
            .data()
            .providers
            .iter()
            .find(|p| p.id.as_str() == provider_id)
            .cloned()
        else {
            return;
        };
        let key = self.secrets.get_key(prov.id.as_str(), &prov.base_url);
        let name = prov.name.clone();
        let url = prov.base_url.clone();
        let mode = prov.auth_header_mode;
        self.settings_view.update(cx, |v, cx| {
            v.set_provider_status(Some(format!("Fetching models from {name}...")), true, cx);
        });
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { fetch_provider_models(&name, &url, key.as_deref(), mode) })
                .await;
            let _ = weak.update(cx, |this, cx| {
                match result {
                    Ok(models) => {
                        let count = models.len();
                        if this.store.data().settings.gateway.default_model.is_empty()
                            && let Some(first) = models.first()
                        {
                            this.store
                                .data_mut()
                                .settings
                                .gateway
                                .default_model
                                .clone_from(&first.id);
                        }
                        this.store.data_mut().models = models;
                        this.save_store(cx);
                        this.settings_view.update(cx, |v, cx| {
                            v.set_provider_status(
                                Some(format!("Loaded {count} models from {}.", prov.name)),
                                false,
                                cx,
                            );
                        });
                    }
                    Err(err) => {
                        this.settings_view.update(cx, |v, cx| {
                            v.set_provider_status(
                                Some(format!("Failed to fetch models: {err}")),
                                false,
                                cx,
                            );
                        });
                    }
                }
                this.sync_views(cx);
            });
        })
        .detach();
    }

    fn delete_provider(&mut self, provider_id: &str, cx: &mut Context<Self>) {
        self.store
            .data_mut()
            .providers
            .retain(|p| p.id.as_str() != provider_id);
        let _ = self.secrets.remove_key(provider_id);
        self.save_store(cx);
        self.sync_views(cx);
    }

    fn select_default_model(&mut self, model_id: &str, cx: &mut Context<Self>) {
        model_id.clone_into(&mut self.store.data_mut().settings.gateway.default_model);
        if let Some(sid) = self.active_session_id.clone()
            && let Some(sess) = self
                .store
                .data_mut()
                .sessions
                .iter_mut()
                .find(|s| s.id == sid)
        {
            model_id.clone_into(&mut sess.model);
        }
        self.save_store(cx);
        self.sync_views(cx);
    }

    fn update_settings(&mut self, settings: AppSettings, cx: &mut Context<Self>) {
        let perm_mode = settings.default_permission_mode;
        let prev_mode = self.store.data().settings.default_permission_mode;
        self.store.data_mut().settings = settings;
        self.save_store(cx);
        if perm_mode != prev_mode {
            self.chat.update(cx, |chat, cx| {
                chat.set_permission_mode(perm_mode, cx);
            });
        }
        self.sync_views(cx);
    }

    fn pick_attachments(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Attach files".into()),
        });
        let chat = self.chat.clone();
        cx.spawn(async move |_, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let () = chat.update(cx, |view, cx| {
                view.add_attached_files(paths, cx);
            });
        })
        .detach();
    }

    fn pick_workspace_folder(cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Select project folder".into()),
        });
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let name = path.file_name().map_or_else(
                || path.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            );
            let path_str = path.display().to_string();
            let _ = weak.update(cx, |this, cx| {
                let ws_id = this
                    .store
                    .data()
                    .workspaces
                    .iter()
                    .find(|w| w.path == path_str)
                    .map_or_else(|| WorkspaceId::new(new_id("ws")), |w| w.id.clone());
                let exists = this.store.data().workspaces.iter().any(|w| w.id == ws_id);
                if !exists {
                    this.store.data_mut().workspaces.insert(
                        0,
                        Workspace {
                            id: ws_id.clone(),
                            name: name.clone(),
                            path: path_str,
                            default_branch: None,
                            last_opened_at: now_ms(),
                        },
                    );
                    this.save_store(cx);
                }
                this.apply_workspace_change(ws_id, name, path, None, cx);
            });
        })
        .detach();
    }

    fn open_settings(&mut self, section: SettingsSection, cx: &mut Context<Self>) {
        self.screen = ActiveScreen::Settings;
        self.settings_view.update(cx, |view, cx| {
            view.set_section(section, cx);
        });
        cx.notify();
    }

    fn open_workspace_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let name = path.file_name().map_or_else(
            || path.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        let path_str = path.display().to_string();
        let ws_id = self
            .store
            .data()
            .workspaces
            .iter()
            .find(|w| w.path == path_str)
            .map_or_else(|| WorkspaceId::new(new_id("ws")), |w| w.id.clone());
        let exists = self.store.data().workspaces.iter().any(|w| w.id == ws_id);
        if !exists {
            self.store.data_mut().workspaces.insert(
                0,
                Workspace {
                    id: ws_id.clone(),
                    name: name.clone(),
                    path: path_str,
                    default_branch: None,
                    last_opened_at: now_ms(),
                },
            );
            self.save_store(cx);
        }
        self.apply_workspace_change(ws_id, name, path, None, cx);
    }

    fn refresh_inspector_git(root: PathBuf, cx: &mut Context<Self>) {
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let snapshot = cx
                .background_executor()
                .spawn(async move { read_git_inspector_snapshot(&root) })
                .await;
            let _ = weak.update(cx, |this, cx| {
                this.inspector.update(cx, |panel, cx| {
                    panel.set_git_snapshot(snapshot, cx);
                });
                this.sync_views(cx);
            });
        })
        .detach();
    }

    fn stage_all_inspector_git(root: PathBuf, cx: &mut Context<Self>) {
        let weak = cx.entity().downgrade();
        let refresh_root = root.clone();
        cx.spawn(async move |_, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { stage_all(&root) })
                .await;
            let _ = weak.update(cx, |this, cx| {
                this.inspector.update(cx, |panel, cx| {
                    panel.set_git_stage_all_result(result, cx);
                });
                Self::refresh_inspector_git(refresh_root, cx);
                this.sync_views(cx);
            });
        })
        .detach();
    }

    fn commit_inspector_git(
        root: PathBuf,
        message: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let refresh_root = root.clone();
        cx.spawn_in(window, async move |weak, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { commit_changes(&root, &message) })
                .await;
            let _ = weak.update_in(cx, |this, window, cx| {
                this.inspector.update(cx, |panel, cx| {
                    panel.set_git_commit_result(result, window, cx);
                });
                Self::refresh_inspector_git(refresh_root, cx);
                this.sync_views(cx);
            });
        })
        .detach();
    }

    fn add_inspector_worktree(
        root: PathBuf,
        branch: String,
        target: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let refresh_root = root.clone();
        cx.spawn_in(window, async move |weak, cx| {
            let target_path = PathBuf::from(&target);
            let result = cx
                .background_executor()
                .spawn(async move { add_worktree(&root, &branch, &target_path) })
                .await;
            let _ = weak.update_in(cx, |this, window, cx| {
                this.inspector.update(cx, |panel, cx| {
                    panel.set_git_worktree_result(&target, result, window, cx);
                });
                Self::refresh_inspector_git(refresh_root, cx);
                this.sync_views(cx);
            });
        })
        .detach();
    }

    fn refresh_inspector_files(root: PathBuf, limit: usize, cx: &mut Context<Self>) {
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let files = cx
                .background_executor()
                .spawn(async move { list_workspace_files(&root, limit) })
                .await;
            let _ = weak.update(cx, |this, cx| {
                this.inspector.update(cx, |panel, cx| {
                    panel.set_workspace_files(files, cx);
                });
            });
        })
        .detach();
    }

    fn run_inspector_terminal(command: String, cwd: PathBuf, cx: &mut Context<Self>) {
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { run_terminal_command(&command, &cwd) })
                .await;
            let _ = weak.update(cx, |this, cx| {
                this.inspector.update(cx, |panel, cx| {
                    panel.push_terminal_result(
                        &result.stdout,
                        &result.stderr,
                        result.exit_code,
                        cx,
                    );
                });
            });
        })
        .detach();
    }

    fn add_mcp_server(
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

    pub(super) fn probe_mcp_by_id(&mut self, id: &str, cx: &mut Context<Self>) {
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
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let status = cx
                .background_executor()
                .spawn(async move { probe_mcp_server_with_secrets(&cfg, &secret_snapshot) })
                .await;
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

    pub(super) fn rescan_skills(&mut self, cx: &mut Context<Self>) {
        let root = self.active_workspace_dir();
        let plugin_roots = enabled_plugin_skill_roots(&self.store);
        let disabled: BTreeSet<String> =
            self.store.data().disabled_skills.iter().cloned().collect();
        let active: BTreeSet<String> = self.store.data().active_skills.iter().cloned().collect();
        self.discovered_skills =
            discover_all_skills(root.as_deref(), &plugin_roots, &disabled, &active);
        self.sync_views(cx);
    }

    fn save_memory_files(&mut self, global: String, project: String, cx: &mut Context<Self>) {
        self.store.data_mut().settings.global_memory = global;
        let saved_global = self.save_store(cx);
        let msg = if let Some(root) = self.active_workspace_dir() {
            match std::fs::write(root.join("AGENTS.md"), project) {
                Ok(()) if saved_global => "Saved global memory and workspace AGENTS.md.".to_owned(),
                Ok(()) => "Saved workspace AGENTS.md; failed to save global memory.".to_owned(),
                Err(e) => {
                    let err_msg = format!("AGENTS.md write failed: {e}");
                    self.report_store_error(err_msg.clone(), cx);
                    format!("Saved global memory; {err_msg}")
                }
            }
        } else if !project.trim().is_empty() {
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

    fn create_checkpoint_for_session(
        &mut self,
        sid: &SessionId,
        label: String,
        cx: &mut Context<Self>,
    ) -> bool {
        let head = self.active_workspace_dir().and_then(|p| head_short_sha(&p));
        let transcript_snapshot = self.read_session_transcript(sid);
        let session_usage = self
            .store
            .data()
            .sessions
            .iter()
            .find(|s| &s.id == sid)
            .map(|s| s.usage.clone())
            .unwrap_or_default();
        let cp = SessionCheckpoint {
            id: CheckpointId::new(new_id("cp")),
            session_id: sid.clone(),
            label,
            created_at: now_ms(),
            git_head: head,
            dirty_files: self.changed_files,
            messages: self.active_messages.clone(),
            plan: self.active_plan.clone(),
            transcript_snapshot: None,
            session_usage: SessionUsage::default(),
        };
        if let Err(err) =
            self.store
                .add_checkpoint_with_snapshot(cp, transcript_snapshot, session_usage)
        {
            self.report_store_error(format!("Failed to save checkpoint: {err}"), cx);
            return false;
        }
        true
    }

    fn create_checkpoint(&mut self, label: String, cx: &mut Context<Self>) {
        let sid = self.ensure_active_session(&label, cx);
        self.create_checkpoint_for_session(&sid, label, cx);
        self.sync_views(cx);
    }

    fn restore_checkpoint(&mut self, cp_id: &str, cx: &mut Context<Self>) {
        let Some(cp) = self
            .store
            .data()
            .checkpoints
            .iter()
            .find(|c| c.id.as_str() == cp_id)
            .cloned()
        else {
            return;
        };
        let sid = cp.session_id.clone();

        // Validate and atomically restore transcript.json BEFORE mutating in-memory state.
        let prepared_transcript = if let Some(raw) = cp.transcript_snapshot.as_ref() {
            let val: serde_json::Value = match serde_json::from_str(raw) {
                Ok(v) => v,
                Err(err) => {
                    self.report_store_error(
                        format!(
                            "Cannot restore checkpoint: invalid transcript snapshot JSON: {err}"
                        ),
                        cx,
                    );
                    return;
                }
            };
            if let Err(err) = validate_transcript(&val, None) {
                self.report_store_error(
                    format!("Cannot restore checkpoint: invalid transcript snapshot: {err}"),
                    cx,
                );
                return;
            }
            let dir = match self.store.freehand_session_dir(sid.as_str()) {
                Ok(d) => d,
                Err(err) => {
                    self.report_store_error(
                        format!("Cannot restore checkpoint: invalid session directory: {err}"),
                        cx,
                    );
                    return;
                }
            };
            Some((dir.join("transcript.json"), raw.as_bytes().to_vec()))
        } else {
            None
        };

        self.stop_streaming(cx);

        let prev_transcript_bytes = prepared_transcript
            .as_ref()
            .and_then(|(path, _)| std::fs::read(path).ok().map(|b| (path.clone(), b)));
        if let Some((path, bytes)) = prepared_transcript
            && let Err(err) = atomic_write_file(&path, &bytes)
        {
            self.report_store_error(
                format!("Cannot restore checkpoint: failed to write transcript.json: {err}"),
                cx,
            );
            return;
        }

        let prev_active_session = self.active_session_id.clone();
        let prev_messages = self.active_messages.clone();
        let prev_plan = self.active_plan.clone();
        let prev_session_state = self
            .store
            .data()
            .sessions
            .iter()
            .find(|s| s.id == sid)
            .map(|s| {
                (
                    s.usage.clone(),
                    s.total_tokens,
                    s.total_cost_usd,
                    s.plan.clone(),
                )
            });

        if let Some(sess) = self
            .store
            .data_mut()
            .sessions
            .iter_mut()
            .find(|s| s.id == sid)
        {
            sess.usage = cp.session_usage.clone();
            sess.total_tokens = cp.session_usage.total_tokens;
            sess.total_cost_usd = cp.session_usage.total_cost_usd;
            sess.plan.clone_from(&cp.plan);
        }
        if !self.persist_messages(&sid, cp.messages.clone(), cx) {
            if let Some((path, bytes)) = prev_transcript_bytes {
                let _ = atomic_write_file(&path, &bytes);
            }
            if let Some((usage, tokens, cost, plan)) = prev_session_state
                && let Some(sess) = self
                    .store
                    .data_mut()
                    .sessions
                    .iter_mut()
                    .find(|s| s.id == sid)
            {
                sess.usage = usage;
                sess.total_tokens = tokens;
                sess.total_cost_usd = cost;
                sess.plan = plan;
            }
            self.active_session_id = prev_active_session;
            self.active_messages = prev_messages;
            self.active_plan = prev_plan;
            return;
        }

        self.active_session_id = Some(sid);
        self.active_messages = cp.messages;
        self.active_plan = cp.plan;
        self.sync_views(cx);
    }

    fn compact_active_context(&mut self, cx: &mut Context<Self>) {
        if self.streaming {
            self.report_notice(
                "Stop the active run before compacting context.".to_owned(),
                cx,
            );
            return;
        }
        if self.active_messages.len() <= 3 {
            self.report_notice("Conversation is already compact.".to_owned(), cx);
            return;
        }
        let sid = self.ensure_active_session("Compacted session", cx);
        if !self.create_checkpoint_for_session(&sid, "Before compaction".to_owned(), cx) {
            return;
        }

        let dir = match self.store.freehand_session_dir(sid.as_str()) {
            Ok(d) => d,
            Err(err) => {
                self.report_store_error(
                    format!("Compaction aborted: invalid session directory: {err}"),
                    cx,
                );
                return;
            }
        };
        let transcript_path = dir.join("transcript.json");
        if transcript_path.exists() {
            let raw = match std::fs::read_to_string(&transcript_path) {
                Ok(r) => r,
                Err(err) => {
                    self.report_store_error(
                        format!("Compaction aborted: failed to read transcript.json: {err}"),
                        cx,
                    );
                    return;
                }
            };
            let parsed: serde_json::Value = match serde_json::from_str(&raw) {
                Ok(v) => v,
                Err(err) => {
                    self.report_store_error(
                        format!("Compaction aborted: invalid transcript.json: {err}"),
                        cx,
                    );
                    return;
                }
            };
            let Some(msgs) = parsed.as_array() else {
                self.report_store_error(
                    "Compaction aborted: transcript.json must be a JSON array.".to_owned(),
                    cx,
                );
                return;
            };
            let (compacted_msgs, _removed) = match compact_transcript(msgs, 4) {
                Ok(res) => res,
                Err(err) => {
                    self.report_store_error(format!("Compaction aborted: {err}"), cx);
                    return;
                }
            };
            let compacted_val = serde_json::Value::Array(compacted_msgs);
            if let Err(err) = validate_transcript(&compacted_val, None) {
                self.report_store_error(
                    format!("Compaction aborted: compacted transcript invalid: {err}"),
                    cx,
                );
                return;
            }
            let serialized = match serde_json::to_string_pretty(&compacted_val) {
                Ok(s) => s,
                Err(err) => {
                    self.report_store_error(
                        format!("Compaction aborted: failed to serialize transcript: {err}"),
                        cx,
                    );
                    return;
                }
            };
            if let Err(err) = atomic_write_file(&transcript_path, serialized.as_bytes()) {
                self.report_store_error(
                    format!("Compaction aborted: failed to write transcript.json: {err}"),
                    cx,
                );
                return;
            }
        }

        let (compacted, removed) = compact_messages(&sid, &self.active_messages, 4);
        if removed > 0 {
            self.active_messages = compacted;
            self.persist_messages(&sid, self.active_messages.clone(), cx);
        }
        self.sync_views(cx);
    }

    fn run_automation(&mut self, auto_id: &str, cx: &mut Context<Self>) {
        let Some(task) = self
            .store
            .data()
            .automations
            .iter()
            .find(|a| a.id.as_str() == auto_id)
            .cloned()
        else {
            return;
        };
        self.screen = ActiveScreen::Workspace;
        match task.kind {
            AutomationKind::Prompt | AutomationKind::Command | _ => {
                let prompt = if matches!(task.kind, AutomationKind::Command) {
                    format!(
                        "Run `{}` and summarize the result accurately.",
                        task.payload
                    )
                } else {
                    task.payload
                };
                self.send_prompt(prompt, cx);
            }
        }
    }

    fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut items = vec![
            PaletteItem {
                id: "new-session".into(),
                label: "New session".into(),
                group: "Action".into(),
                icon: IconName::Plus,
                command: PaletteCommand::NewSession,
            },
            PaletteItem {
                id: "view-review".into(),
                label: "Open Review & Diff".into(),
                group: "View".into(),
                icon: IconName::FileDiff,
                command: PaletteCommand::OpenReview,
            },
            PaletteItem {
                id: "view-files".into(),
                label: "Open Files".into(),
                group: "View".into(),
                icon: IconName::FolderOpen,
                command: PaletteCommand::OpenFiles,
            },
            PaletteItem {
                id: "view-terminal".into(),
                label: "Open Terminal".into(),
                group: "View".into(),
                icon: IconName::SquareTerminal,
                command: PaletteCommand::OpenTerminal,
            },
            PaletteItem {
                id: "view-worktrees".into(),
                label: "Open Git Worktrees".into(),
                group: "View".into(),
                icon: IconName::FolderGit2,
                command: PaletteCommand::OpenWorktrees,
            },
            PaletteItem {
                id: "view-checkpoints".into(),
                label: "Open Checkpoints".into(),
                group: "View".into(),
                icon: IconName::Clock,
                command: PaletteCommand::OpenCheckpoints,
            },
            PaletteItem {
                id: "view-automations".into(),
                label: "Open Automations".into(),
                group: "View".into(),
                icon: IconName::Zap,
                command: PaletteCommand::OpenAutomations,
            },
            PaletteItem {
                id: "save-cp".into(),
                label: "Save session checkpoint".into(),
                group: "Action".into(),
                icon: IconName::Save,
                command: PaletteCommand::SaveCheckpoint,
            },
            PaletteItem {
                id: "compact-ctx".into(),
                label: "Compact conversation context".into(),
                group: "Action".into(),
                icon: IconName::Layers,
                command: PaletteCommand::CompactContext,
            },
            PaletteItem {
                id: "toggle-theme".into(),
                label: "Toggle light / dark theme".into(),
                group: "Appearance".into(),
                icon: IconName::Sun,
                command: PaletteCommand::ToggleTheme,
            },
            PaletteItem {
                id: "cfg-providers".into(),
                label: "Settings: Providers & Models".into(),
                group: "Settings".into(),
                icon: IconName::Server,
                command: PaletteCommand::OpenProviders,
            },
            PaletteItem {
                id: "cfg-mcp".into(),
                label: "Settings: Plugins & MCP".into(),
                group: "Settings".into(),
                icon: IconName::Plug,
                command: PaletteCommand::OpenMcp,
            },
            PaletteItem {
                id: "cfg-openai-plugins".into(),
                label: "Settings: OpenAI Plugins".into(),
                group: "Settings".into(),
                icon: IconName::Globe,
                command: PaletteCommand::OpenOpenAiPlugins,
            },
            PaletteItem {
                id: "cfg-skills".into(),
                label: "Settings: Skills".into(),
                group: "Settings".into(),
                icon: IconName::Sparkles,
                command: PaletteCommand::OpenSkills,
            },
            PaletteItem {
                id: "ext-catalog".into(),
                label: "Extensions: Browse Plugin Catalog".into(),
                group: "Extensions".into(),
                icon: IconName::Plug,
                command: PaletteCommand::OpenPluginCatalog,
            },
            PaletteItem {
                id: "ext-rescan-skills".into(),
                label: "Extensions: Rescan Skills".into(),
                group: "Extensions".into(),
                icon: IconName::RefreshCw,
                command: PaletteCommand::RescanSkills,
            },
            PaletteItem {
                id: "ext-reconnect-mcp".into(),
                label: "Extensions: Reconnect MCP Servers".into(),
                group: "Extensions".into(),
                icon: IconName::Plug,
                command: PaletteCommand::ReconnectMcp,
            },
            PaletteItem {
                id: "cfg-hooks".into(),
                label: "Settings: Hooks".into(),
                group: "Settings".into(),
                icon: IconName::Webhook,
                command: PaletteCommand::OpenHooks,
            },
            PaletteItem {
                id: "cfg-memory".into(),
                label: "Settings: Memory (AGENTS.md)".into(),
                group: "Settings".into(),
                icon: IconName::BookOpen,
                command: PaletteCommand::OpenMemory,
            },
        ];
        for sess in self.store.data().sessions.iter().take(10) {
            items.push(PaletteItem {
                id: format!("sess-{}", sess.id.as_str()).into(),
                label: sess.title.clone().into(),
                group: "Session".into(),
                icon: IconName::MessageSquare,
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

    fn execute_palette_command(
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

    fn open_inspector_view(&mut self, view: InspectorView, cx: &mut Context<Self>) {
        self.screen = ActiveScreen::Workspace;
        self.inspector_open = true;
        self.inspector.update(cx, |panel, cx| {
            panel.set_view(view, cx);
        });
        cx.notify();
    }
}

fn default_automations() -> Vec<AutomationTask> {
    vec![
        AutomationTask {
            id: AutomationId::new("auto_verify_tests"),
            name: "Run workspace tests".to_owned(),
            description: "Execute tests and summarize any failures.".to_owned(),
            kind: AutomationKind::Command,
            payload: "cargo test --workspace".to_owned(),
            last_run_at: None,
            last_status: None,
        },
        AutomationTask {
            id: AutomationId::new("auto_clippy"),
            name: "Lint with Clippy".to_owned(),
            description: "Check code quality and strict lint rules.".to_owned(),
            kind: AutomationKind::Command,
            payload: "cargo clippy --workspace --all-targets".to_owned(),
            last_run_at: None,
            last_status: None,
        },
        AutomationTask {
            id: AutomationId::new("auto_review_diff"),
            name: "Review uncommitted diff".to_owned(),
            description: "Audit current git changes for bugs and regressions.".to_owned(),
            kind: AutomationKind::Prompt,
            payload: "Use bash to run `git status` and `git diff`, then review all uncommitted changes for correctness, edge cases, and style issues.".to_owned(),
            last_run_at: None,
            last_status: None,
        },
    ]
}

fn upsert_subagent_capped(list: &mut Vec<SubagentRecord>, sub: SubagentRecord) {
    if let Some(existing) = list.iter_mut().find(|s| s.id == sub.id) {
        *existing = sub;
    } else {
        list.insert(0, sub);
        list.truncate(MAX_SESSION_SUBAGENTS);
    }
}

fn finalize_lingering_tools(messages: &mut [ChatMessage], ok: bool, error: Option<&str>) {
    let stopped_by_user = error == Some("Generation stopped by user.") || error.is_none();
    for msg in messages {
        msg.is_streaming = false;
        if !ok {
            for tc in &mut msg.tool_calls {
                if matches!(tc.status, ToolStatus::Running | ToolStatus::PendingApproval) {
                    tc.status = if stopped_by_user {
                        ToolStatus::Cancelled
                    } else {
                        ToolStatus::Error
                    };
                }
            }
        }
    }
}

fn short_title(prompt: &str) -> String {
    let first_line = prompt.lines().next().unwrap_or(prompt).trim();
    if first_line.chars().count() <= 44 {
        first_line.to_owned()
    } else {
        let head: String = first_line.chars().take(42).collect();
        format!("{head}…")
    }
}

impl Render for OpenAgentShell {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dark = is_dark(cx);
        let mut props = TitleBarProps::new(
            self.active_workspace_name.clone(),
            if self.screen == ActiveScreen::Settings {
                "Settings"
            } else {
                "Search sessions & commands"
            },
        )
        .dark_mode(dark)
        .provider_configured(self.provider_configured())
        .inspector_open(self.inspector_open)
        .settings_open(self.screen == ActiveScreen::Settings)
        .agent_state(self.execution_state);

        if let Some(branch) = &self.active_branch {
            props = props.with_git(branch.clone(), self.changed_files);
        }

        let weak = cx.entity().downgrade();
        let weak_home = weak.clone();
        let weak_folder = weak.clone();
        let weak_theme = weak.clone();
        let weak_settings = weak.clone();
        let weak_inspector = weak.clone();
        let weak_add_prov = weak.clone();
        let weak_palette = weak.clone();

        let weak_term = weak.clone();
        let weak_mcp = weak.clone();
        let mcp_connected = self
            .mcp_statuses
            .iter()
            .filter(|s| s.state == McpConnectionState::Connected)
            .count();
        let active_subs = self
            .active_subagents
            .iter()
            .filter(|s| s.status.is_active())
            .count();
        let ctx_total = self.context_metrics.clone();
        let notice_banner = self.store_notice.clone();
        let weak_dismiss_notice = weak.clone();
        let status_fg = cx.theme().muted_foreground;
        let status_hover = cx.theme().list_hover;
        let show_status = self.store.data().settings.show_status_bar;
        let is_freehand = true;

        v_flex()
            .relative()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .on_action(cx.listener(|this, _: &TogglePalette, window, cx| {
                if this.palette_open {
                    this.palette_open = false;
                    cx.notify();
                } else {
                    this.open_palette(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &CloseOverlay, _, cx| {
                if this.palette_open {
                    this.palette_open = false;
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| {
                this.sidebar_open = !this.sidebar_open;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToggleInspector, _, cx| {
                this.inspector_open = !this.inspector_open;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToggleSettings, _, cx| {
                this.screen = match this.screen {
                    ActiveScreen::Workspace => ActiveScreen::Settings,
                    ActiveScreen::Settings => ActiveScreen::Workspace,
                };
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &NewSession, _, cx| {
                this.create_new_session(cx);
            }))
            .child(
                TitleBar::new("openagent-titlebar", props)
                    .on_toggle_sidebar(move |_, cx| {
                        if let Some(shell) = weak.upgrade() {
                            shell.update(cx, |this, cx| {
                                this.sidebar_open = !this.sidebar_open;
                                cx.notify();
                            });
                        }
                    })
                    .on_home(move |_, cx| {
                        if let Some(shell) = weak_home.upgrade() {
                            shell.update(cx, |this, cx| {
                                this.screen = ActiveScreen::Workspace;
                                cx.notify();
                            });
                        }
                    })
                    .on_open_folder(move |_, cx| {
                        if let Some(shell) = weak_folder.upgrade() {
                            shell.update(cx, |_, cx| {
                                Self::pick_workspace_folder(cx);
                            });
                        }
                    })
                    .on_open_palette(move |window, cx| {
                        if let Some(shell) = weak_palette.upgrade() {
                            shell.update(cx, |this, cx| {
                                this.open_palette(window, cx);
                            });
                        }
                    })
                    .on_toggle_theme(move |_, cx| {
                        let next = if is_dark(cx) {
                            ThemeAppearance::Light
                        } else {
                            ThemeAppearance::Dark
                        };
                        apply_appearance(next, cx);
                        if let Some(shell) = weak_theme.upgrade() {
                            shell.update(cx, |this, cx| {
                                this.store.data_mut().settings.theme = next;
                                this.save_store(cx);
                                cx.notify();
                            });
                        }
                    })
                    .on_open_settings(move |_, cx| {
                        if let Some(shell) = weak_settings.upgrade() {
                            shell.update(cx, |this, cx| {
                                this.screen = match this.screen {
                                    ActiveScreen::Workspace => ActiveScreen::Settings,
                                    ActiveScreen::Settings => ActiveScreen::Workspace,
                                };
                                cx.notify();
                            });
                        }
                    })
                    .on_toggle_inspector(move |_, cx| {
                        if let Some(shell) = weak_inspector.upgrade() {
                            shell.update(cx, |this, cx| {
                                this.inspector_open = !this.inspector_open;
                                cx.notify();
                            });
                        }
                    })
                    .on_add_provider(move |_, cx| {
                        if let Some(shell) = weak_add_prov.upgrade() {
                            shell.update(cx, |this, cx| {
                                this.open_settings(SettingsSection::Gateway, cx);
                            });
                        }
                    }),
            )
            .when_some(notice_banner, |col, (text, is_error)| {
                let accent = if is_error {
                    cx.theme().colors.danger
                } else {
                    cx.theme().colors.warning
                };
                let bg = accent.opacity(0.12);
                let border = accent.opacity(0.45);
                let fg = cx.theme().foreground;
                let hover = cx.theme().list_hover;
                col.child(
                    h_flex()
                        .id("store-notice-banner")
                        .w_full()
                        .px_3()
                        .py_1p5()
                        .gap_2()
                        .items_center()
                        .bg(bg)
                        .border_b_1()
                        .border_color(border)
                        .text_size(px(12.))
                        .text_color(fg)
                        .child(
                            Icon::new(if is_error {
                                IconName::CircleX
                            } else {
                                IconName::ShieldAlert
                            })
                            .size(px(13.))
                            .text_color(accent),
                        )
                        .child(div().flex_1().min_w_0().child(text))
                        .child(
                            h_flex()
                                .id("store-notice-dismiss")
                                .px_1()
                                .py_0p5()
                                .rounded(px(4.))
                                .cursor(CursorStyle::PointingHand)
                                .hover(move |s| s.bg(hover))
                                .child(Icon::new(IconName::X).size(px(12.)))
                                .on_click(move |_, _, cx| {
                                    if let Some(shell) = weak_dismiss_notice.upgrade() {
                                        shell.update(cx, |this, cx| {
                                            this.store_notice = None;
                                            cx.notify();
                                        });
                                    }
                                }),
                        ),
                )
            })
            .child(match self.screen {
                ActiveScreen::Settings => self.settings_view.clone().into_any_element(),
                ActiveScreen::Workspace => h_flex()
                    .items_stretch()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .when(self.sidebar_open, |row| row.child(self.sidebar.clone()))
                    .child(self.chat.clone())
                    .when(self.inspector_open, |row| row.child(self.inspector.clone()))
                    .into_any_element(),
            })
            .when(show_status, |col| {
                col.child(
                    StatusBar::new()
                        .left(
                            h_flex()
                                .gap_3()
                                .items_center()
                                .text_size(px(11.))
                                .text_color(status_fg)
                                .child(agent_state_pill(
                                    "status-agent-state",
                                    self.execution_state,
                                    cx,
                                ))
                                .child(
                                    h_flex()
                                        .id("status-terminal-btn")
                                        .gap_1()
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded(px(4.))
                                        .items_center()
                                        .cursor(CursorStyle::PointingHand)
                                        .hover(move |s| s.bg(status_hover))
                                        .child(Icon::new(IconName::SquareTerminal).size(px(11.)))
                                        .child("Terminal")
                                        .on_click(move |_, _, cx| {
                                            if let Some(shell) = weak_term.upgrade() {
                                                shell.update(cx, |this, cx| {
                                                    this.open_inspector_view(
                                                        InspectorView::Terminal,
                                                        cx,
                                                    );
                                                });
                                            }
                                        }),
                                )
                                .when(!is_freehand, |row| {
                                    row.child(
                                        h_flex()
                                            .id("status-mcp-btn")
                                            .gap_1p5()
                                            .px_1p5()
                                            .py_0p5()
                                            .rounded(px(4.))
                                            .items_center()
                                            .cursor(CursorStyle::PointingHand)
                                            .hover(move |s| s.bg(status_hover))
                                            .child(pulse_dot(
                                                "status-mcp-dot",
                                                if mcp_connected > 0 {
                                                    cx.theme().colors.success
                                                } else {
                                                    status_fg
                                                },
                                                6.,
                                                mcp_connected > 0,
                                            ))
                                            .child(format!("MCP {mcp_connected}"))
                                            .on_click(move |_, _, cx| {
                                                if let Some(shell) = weak_mcp.upgrade() {
                                                    shell.update(cx, |this, cx| {
                                                        this.open_settings(
                                                            SettingsSection::Mcp,
                                                            cx,
                                                        );
                                                    });
                                                }
                                            }),
                                    )
                                })
                                .when(active_subs > 0, |r| {
                                    r.child(
                                        h_flex()
                                            .gap_1()
                                            .items_center()
                                            .text_color(cx.theme().colors.info)
                                            .child(Icon::new(IconName::Bot).size(px(11.)))
                                            .child(format!("{active_subs} subagent(s)")),
                                    )
                                }),
                        )
                        .right(
                            h_flex()
                                .gap_3()
                                .items_center()
                                .text_size(px(11.))
                                .text_color(status_fg)
                                .child(format!(
                                    "ctx {} / {}",
                                    format_tokens(ctx_total.total_tokens()),
                                    format_tokens(ctx_total.limit_tokens)
                                ))
                                .child(
                                    div()
                                        .font_weight(FontWeight::MEDIUM)
                                        .child(self.chat.read(cx).permission_mode().label()),
                                ),
                        ),
                )
            })
            .when(self.palette_open, |col| col.child(self.palette.clone()))
    }
}
