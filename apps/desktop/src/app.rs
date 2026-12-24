//! Top-level application shell composing openagent feature crates with the
//! standalone `openagent-runtime` (OS keychain secrets, local persistence, SSE streaming,
//! workspace tools, and interactive permission approvals).

use crate::dialogs::palette::{CommandPaletteView, PaletteCommand, PaletteItem};
use gpui_kit::assets::IconName;
use gpui_kit::base::InteractiveElementExt as _;
use gpui_kit::component::status_bar::StatusBar;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AppContext as _, Context, CursorStyle, Entity, FontWeight, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement as _, PathPromptOptions, Render,
    StatefulInteractiveElement as _, Styled as _, Window, actions, div, px,
};
use openagent_feature_chat::ChatWorkspaceView;
use openagent_feature_inspector::{InspectorViewPanel, SubagentEntry};
use openagent_feature_settings::SettingsView;
use openagent_feature_workspace::SidebarView;
use openagent_protocol::messages::ApiKind;
use openagent_protocol::policy::{
    EffectivePolicy, HostExecution, NetworkPolicy, PolicyGeneration, SandboxRequirement,
    WorkspaceRoot,
};
use openagent_protocol::{
    AgentExecutionState, AppSettings, AuthHeaderMode, AutomationId, AutomationKind, AutomationTask,
    ChatMessage, CheckpointId, ContextMetrics, CredentialSource, EffortLevel, ExecutionEnv,
    HarnessMode, HookConfig, HookExecutionRecord, HookId, HookTrigger, InspectorView,
    MAX_SESSION_SUBAGENTS, McpConnectionState, McpServerConfig, McpServerStatus, McpTransportKind,
    MessageId, MessageRole, ModelCapabilities, ModelConfig, MotionPreference,
    OpenAiMarketplaceEntry, PermissionDecision, PermissionMode, PermissionResponse, PlanStep,
    PluginCatalogEntry, PrerequisiteStatus, ProviderConnection, ProviderId, ProviderSaveRequest,
    Session, SessionCheckpoint, SessionId, SessionUsage, SettingsSection, SkillInfo,
    SubagentRecord, ThemeAppearance, ToolCallRecord, ToolStatus, Workspace, WorkspaceId,
};
use openagent_runtime::db::{
    BilledTotals, LeaseOwner, LeaseRequest, RecoveryTxnState, SqliteError, SqliteStore,
};
use openagent_runtime::policy::baseline_host_env_allowlist;
use openagent_runtime::process_service::{
    ProcessError, ProcessOutcome, ProcessRequest, ProcessService,
};
use openagent_runtime::shell_exec::{
    file_size_bytes, list_workspace_files, read_text_file_in, run_terminal_command,
    write_text_file_in,
};
use openagent_runtime::{
    AgentEvent, FREEHAND_SYSTEM_PROMPT, FreehandTurnConfig, HostShellExecutor, LocalStore,
    MAX_SKILLS_CATALOG_CHARS, McpConnectionPool, SecretStore, add_worktree, atomic_write_file,
    build_active_skills_prompt, build_extension_tool_definitions, build_skills_catalog_prompt,
    builtin_tools, commit_changes, compact_messages, compact_transcript,
    compute_freehand_context_metrics, discover_all_skills, enabled_plugin_skill_roots,
    head_short_sha, load_dev_env_file, new_id, now_ms, probe_mcp_server_with_secrets,
    read_git_inspector_snapshot, read_git_status_full, redact_secrets, redact_with_values,
    resolve_host_bash, run_freehand_turn, run_session_start_hooks, stage_all, validate_transcript,
};
use openagent_runtime::{instructions, telemetry};
use openagent_theme::{
    agent_state_pill, apply_appearance, card_shadow, format_tokens, is_dark, pulse_dot,
    set_motion_preference,
};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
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
const AUTOMATION_TIMEOUT_SECS: u64 = 600;
const AUTOMATION_OUTPUT_CAP_BYTES: usize = 256 * 1024;
const AUTOMATION_NOTICE_MAX_CHARS: usize = 140;
const AUTOMATION_SUMMARY_MAX_CHARS: usize = 2_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ActiveScreen {
    Workspace,
    Settings,
}

/// Root workspace view coordinating the title bar, sidebar, chat canvas,
/// right inspector hub, settings screen, and local agent runtime.
pub struct OpenAgentShell {
    pub(super) store: LocalStore,
    sqlite_store: Option<Arc<Mutex<SqliteStore>>>,
    boot_id: String,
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
    permission_tx: Option<Sender<PermissionResponse>>,
    live_policy_generation: Arc<AtomicU64>,
    pending_permission_generation: Option<PolicyGeneration>,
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
            let _ = tx.send(PermissionResponse::new(
                PermissionDecision::Deny,
                self.pending_permission_generation.take(),
            ));
        }
        self.mcp_pool.shutdown_all();
    }
}

impl OpenAgentShell {
    /// Constructs the desktop shell, loads local persistence, and wires all callbacks.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut store = LocalStore::open_default();
        // Development-only `.env` load from explicit app config path (never workspace).
        let _ = load_dev_env_file(store.data_dir());
        let mut startup_warnings = store.take_startup_warnings();
        startup_warnings.extend(store.reconcile_on_startup());
        let boot_id = new_id("boot");
        // Coexistence note: `store.json` remains the persistence backend for
        // settings, sessions, and transcripts while `openagent.sqlite` is the
        // authority for workspace write leases, append-only billed usage, and
        // recovery transactions. Full JSON->SQLite migration of settings and
        // sessions is tracked separately as a follow-up.
        let mut sqlite_integrity_failed = false;
        let sqlite_store = match SqliteStore::open(store.data_dir().join("openagent.sqlite")) {
            Ok(db) => {
                if inspect_sqlite_on_startup(&db, &mut startup_warnings) {
                    sqlite_integrity_failed = true;
                }
                Some(Arc::new(Mutex::new(db)))
            }
            Err(err) => {
                startup_warnings.push(format!(
                    "SQLite authority store unavailable (workspace write locks and billed ledger disabled): {err}"
                ));
                None
            }
        };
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

        let saved_theme = store.data().settings.theme;
        let saved_motion = store.data().settings.motion;
        set_motion_preference(saved_motion);
        cx.set_reduce_motion(saved_motion == MotionPreference::Off);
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
            sqlite_store,
            boot_id,
            secrets,
            rg_available,
            shell_label,
            screen: ActiveScreen::Workspace,
            sidebar_open: true,
            inspector_open: false,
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
            live_policy_generation: Arc::new(AtomicU64::new(PolicyGeneration::initial().value())),
            pending_permission_generation: None,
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
        if let Some(warning) =
            check_session_transcript_on_startup(&this.store, this.active_session_id.as_ref())
        {
            startup_warnings.push(warning);
        }
        if !startup_warnings.is_empty() {
            for warning in &startup_warnings {
                eprintln!("[startup] {warning}");
            }
            this.store_notice = Some((startup_warnings.join(" · "), sqlite_integrity_failed));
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
        let gateway_cfg = this.store.data().settings.gateway.clone();
        this.settings_view.update(cx, |view, cx| {
            view.set_freehand_config(&freehand_cfg, window, cx);
            view.set_gateway_config(&gateway_cfg, window, cx);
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
                self.bump_policy_generation(cx);
                self.rescan_skills(cx);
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
        let data = self.store.data();
        let session_model = self
            .active_session_id
            .as_ref()
            .and_then(|sid| data.sessions.iter().find(|s| &s.id == sid))
            .map(|sess| sess.model.as_str())
            .unwrap_or_default();
        resolve_model_with_fallback(
            &data.models,
            session_model,
            &data.settings.gateway.default_model,
        )
    }

    fn resolve_context_window_limit(&self, provider_id: Option<&str>, model_id: &str) -> u64 {
        let fallback = self.store.data().settings.gateway.context_window_limit;
        openagent_runtime::gateway::router::resolve_context_limit(
            &self.store.data().models,
            provider_id.unwrap_or(""),
            model_id,
            fallback,
        )
    }

    fn read_session_transcript(&self, sid: &SessionId) -> Option<String> {
        let dir = self.store.freehand_session_dir(sid.as_str()).ok()?;
        std::fs::read_to_string(dir.join("transcript.json")).ok()
    }

    fn build_memory_context(&self, _ws_path: Option<&Path>) -> Option<String> {
        let mut sections = Vec::new();
        let settings = &self.store.data().settings;

        let global_mem = settings.global_memory.trim();
        if !global_mem.is_empty() {
            sections.push(format!("## Global Memory\n{global_mem}"));
        }

        // Workspace `AGENTS.md` is not part of the memory block: it is carried
        // by the trusted instruction bundle (`workspace_instructions`), which
        // labels it trusted or untrusted according to the workspace record.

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

    /// Raw workspace `AGENTS.md` text for the trusted instruction bundle.
    ///
    /// The bundle labels this text with the workspace trust level, so an
    /// untrusted workspace's guidance is wrapped as untrusted data instead of
    /// being injected as system authority.
    fn build_workspace_instructions(ws_path: Option<&Path>) -> Option<String> {
        let root = ws_path?;
        let raw = std::fs::read_to_string(root.join("AGENTS.md")).ok()?;
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        if trimmed.chars().count() > MAX_WORKSPACE_MEMORY_CHARS {
            Some(trimmed.chars().take(MAX_WORKSPACE_MEMORY_CHARS).collect())
        } else {
            Some(trimmed.to_owned())
        }
    }

    fn active_context_metrics(&self) -> ContextMetrics {
        let ws_path = self.active_workspace_dir();
        let mut memory = self
            .build_memory_context(ws_path.as_deref())
            .unwrap_or_default();
        if let Some(instructions) = Self::build_workspace_instructions(ws_path.as_deref()) {
            memory.push_str("\n\n");
            memory.push_str(&instructions);
        }
        let has_enabled_skills = self.discovered_skills.iter().any(|s| s.enabled);
        let (ext_tools, _) =
            build_extension_tool_definitions(&self.mcp_statuses, has_enabled_skills);
        let tool_schemas = serde_json::to_string(&ext_tools).unwrap_or_default();
        let sid = self.active_session_id.as_ref();
        let transcript_raw = sid.and_then(|id| self.read_session_transcript(id));
        let (active_provider_id, provider_last_ctx) = sid
            .and_then(|id| self.store.data().sessions.iter().find(|s| &s.id == id))
            .map_or((None, 0), |s| {
                (
                    s.provider_id.as_ref().map(ProviderId::as_str),
                    s.usage.last_context_tokens,
                )
            });
        let active_model = self.active_session_model();
        let limit = self.resolve_context_window_limit(active_provider_id, &active_model);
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

    /// Returns whether the active workspace is recorded as trusted.
    ///
    /// A missing workspace, missing trust record, or trust lookup error fails
    /// closed as untrusted, keeping workspace hooks, plugin scripts, and
    /// workspace skills inactive until the user grants trust.
    pub(super) fn active_workspace_trusted(&self) -> bool {
        let Some(root) = self.active_workspace_dir() else {
            return false;
        };
        matches!(
            openagent_runtime::trust::lookup(self.store.data(), &root),
            Ok(Some(record)) if record.is_trusted()
        )
    }

    fn masked_providers(&self) -> Vec<ProviderConnection> {
        self.store
            .data()
            .providers
            .iter()
            .cloned()
            .map(|mut p| {
                let preset = p.provider_preset.as_deref();
                p.credential_source = self.secrets.credential_source_for_target(
                    p.id.as_str(),
                    &p.base_url,
                    p.auth_header_mode,
                    preset,
                );
                p.has_api_key = p.credential_source != CredentialSource::None;
                p.masked_api_key = self.secrets.masked_key_for_target(
                    p.id.as_str(),
                    &p.base_url,
                    p.auth_header_mode,
                    preset,
                );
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
        let mut trusted_workspaces: Vec<String> =
            openagent_runtime::trust::records(self.store.data())
                .iter()
                .filter(|(_, record)| record.is_trusted())
                .map(|(path, _)| path.clone())
                .collect();
        trusted_workspaces.sort();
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
        let chat_subagents: Vec<(gpui_kit::SharedString, gpui_kit::SharedString, bool)> = self
            .active_subagents
            .iter()
            .map(|s| {
                (
                    s.role.clone().into(),
                    s.status.label().into(),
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
        let write_lease_owner = self.active_write_lease_owner();
        let active_effort = self
            .active_session_id
            .as_ref()
            .and_then(|sid| self.store.data().sessions.iter().find(|s| &s.id == sid))
            .map_or(settings.default_effort, |s| s.effort);
        let reasoning_supported = models
            .iter()
            .find(|m| m.id == model_label)
            .is_some_and(|m| m.capabilities.reasoning);
        self.chat.update(cx, |chat, cx| {
            chat.set_provider_configured(configured, cx);
            chat.set_workspace_untrusted(workspace_untrusted, cx);
            chat.set_write_lease_owner(write_lease_owner, cx);
            chat.set_workspace_label(ws_label, cx);
            chat.set_model_label(model_label, cx);
            chat.set_effort(active_effort, cx);
            chat.set_reasoning_supported(reasoning_supported, cx);
            chat.set_available_models(models.clone(), cx);
            chat.set_send_on_enter(send_on_enter, cx);
            chat.set_auto_scroll(auto_scroll, cx);
            chat.set_harness_mode(harness_mode, cx);
            chat.set_execution_state(self.execution_state, cx);
            chat.set_context_metrics(ctx_metrics, cx);
            chat.set_active_skills(active_skill_names, cx);
            chat.set_subagents(chat_subagents, cx);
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
            view.set_credential_storage(
                self.secrets.is_keychain_active(),
                self.secrets.storage_warning(),
                cx,
            );
            view.set_models(models, cx);
            view.set_allow_rules(allow_rules, cx);
            view.set_deny_rules(deny_rules, cx);
            view.set_trusted_workspaces(trusted_workspaces, cx);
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
            provider_id: None,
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

    fn active_write_lease_owner(&self) -> Option<String> {
        let store = self.sqlite_store.as_ref()?;
        let ws_root = self.active_workspace_dir()?;
        let workspace_id = normalize_workspace_lease_id(&ws_root);
        let db = store.lock().ok()?;
        let lease = db.active_lease(&workspace_id).ok()??;
        Some(format_lease_owner(
            &lease.owner_session_id,
            lease.owner_run_id.as_deref(),
        ))
    }

    fn release_leases_for_session(&self, sid: &SessionId) {
        let Some(store) = self.sqlite_store.as_ref() else {
            return;
        };
        let mut workspace_ids = BTreeSet::new();
        if let Some(ws_root) = self.active_workspace_dir() {
            workspace_ids.insert(normalize_workspace_lease_id(&ws_root));
        }
        if let Some(ws_path) = self
            .store
            .data()
            .sessions
            .iter()
            .find(|s| &s.id == sid)
            .and_then(|s| s.workspace_path.as_deref())
        {
            workspace_ids.insert(normalize_workspace_lease_id(Path::new(ws_path)));
        }
        let Ok(mut db) = store.lock() else {
            return;
        };
        for workspace_id in workspace_ids {
            match db.active_lease(&workspace_id) {
                Ok(Some(lease)) if lease.owner_session_id == sid.as_str() => {
                    let owner = LeaseOwner {
                        session_id: lease.owner_session_id,
                        run_id: lease.owner_run_id,
                        process_id: lease.owner_process_id,
                        boot_id: lease.boot_id,
                    };
                    if let Err(err) = db.release_lease(&lease.lease_id, &owner) {
                        eprintln!(
                            "[lease] Failed to release lease {} for deleted session {}: {err}",
                            lease.lease_id,
                            sid.as_str()
                        );
                    }
                }
                Ok(_) => {}
                Err(err) => {
                    eprintln!("[lease] Failed to inspect active lease for {workspace_id}: {err}");
                }
            }
        }
    }

    fn terminal_lease_workspace_id(&self, cwd: &Path) -> String {
        let norm_cwd = normalize_workspace_lease_id(cwd);
        if let Some(ws_root) = self.active_workspace_dir() {
            let norm_root = normalize_workspace_lease_id(&ws_root);
            let sep = std::path::MAIN_SEPARATOR;
            if norm_cwd == norm_root
                || norm_cwd
                    .strip_prefix(&norm_root)
                    .is_some_and(|rest| rest.starts_with(sep) || rest.starts_with('/'))
            {
                return norm_root;
            }
        }
        norm_cwd
    }

    fn delete_session(&mut self, sid: &SessionId, cx: &mut Context<Self>) {
        let was_active = self.active_session_id.as_ref() == Some(sid);
        if was_active {
            self.stop_streaming(cx);
        }
        self.release_leases_for_session(sid);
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
        if !self.active_workspace_trusted() {
            return;
        }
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
        self.bump_policy_generation(cx);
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
            provider_id: None,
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

        if self.store.data().providers.is_empty() {
            let notice = ChatMessage {
                id: MessageId::new(new_id("msg")),
                session_id: session_id.clone(),
                role: MessageRole::Assistant,
                content: "No LLM provider is configured yet. Open **Settings → Providers & Models**, click **Preset: OpenRouter (DeepSeek)**, enter your OpenRouter API key (stored in the operating system keychain), and click **Save & Fetch Models**.".to_owned(),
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
        }

        let (raw_session_model, session_provider_id) = self
            .active_session_id
            .as_ref()
            .and_then(|sid| self.store.data().sessions.iter().find(|s| &s.id == sid))
            .map(|sess| (sess.model.clone(), sess.provider_id.clone()))
            .unwrap_or_default();
        let model = self.active_session_model();
        if model.is_empty() {
            self.open_settings(SettingsSection::Gateway, cx);
            return;
        }

        let Some(resolved) = resolve_provider_for_model(
            &self.store.data().providers,
            &self.store.data().models,
            &model,
            session_provider_id.as_ref(),
        ) else {
            return;
        };
        let mut routing_notices = Vec::new();
        if !raw_session_model.is_empty() && raw_session_model != model {
            routing_notices.push(format!(
                "Session model '{raw_session_model}' is no longer in the catalog; using '{model}'."
            ));
        }
        if let Some(notice) = resolved.fallback_notice {
            routing_notices.push(notice);
        }
        if !routing_notices.is_empty() {
            self.report_notice(routing_notices.join(" · "), cx);
        }
        let provider = resolved.provider;

        let api_key = self
            .secrets
            .get_key_for_target(
                provider.id.as_str(),
                &provider.base_url,
                provider.auth_header_mode,
                provider.provider_preset.as_deref(),
            )
            .map(|(k, _)| k);
        let base_url = provider.base_url.clone();
        let auth_mode = provider.auth_header_mode;
        let workspace_path = self.active_workspace_dir();
        let gw_settings = self.store.data().settings.gateway.clone();
        let max_retries = gw_settings.max_retries;
        let active_model_cfg = self
            .store
            .data()
            .models
            .iter()
            .find(|m| m.provider_id == provider.id && m.id == model)
            .or_else(|| self.store.data().models.iter().find(|m| m.id == model))
            .cloned();
        let active_capabilities = active_model_cfg.as_ref().map_or_else(
            || ModelCapabilities::conservative_for(provider.api_kind, &model),
            |m| m.capabilities,
        );
        let active_pricing = active_model_cfg.as_ref().and_then(|m| m.pricing);
        let primary_route =
            openagent_protocol::ModelRouteTarget::new(provider.id.clone(), model.clone());
        let resolved_chain = openagent_runtime::gateway::router::resolve_route_chain(
            &primary_route,
            &gw_settings.fallback_chain,
            &self.store.data().providers,
        );
        let fallback_targets: Vec<openagent_runtime::gateway::transport::ProviderFallbackTarget> =
            resolved_chain
                .into_iter()
                .skip(1)
                .filter_map(|route| {
                    let fp = self
                        .store
                        .data()
                        .providers
                        .iter()
                        .find(|p| p.id == route.provider_id && p.enabled)?;
                    let fm = self
                        .store
                        .data()
                        .models
                        .iter()
                        .find(|m| m.provider_id == fp.id && m.id == route.model_id);
                    let f_key = self
                        .secrets
                        .get_key_for_target(
                            fp.id.as_str(),
                            &fp.base_url,
                            fp.auth_header_mode,
                            fp.provider_preset.as_deref(),
                        )
                        .map(|(k, _)| k);
                    Some(
                        openagent_runtime::gateway::transport::ProviderFallbackTarget {
                            target: openagent_runtime::gateway::ProviderTarget {
                                provider_id: fp.id.clone(),
                                api_kind: fp.api_kind,
                                base_url: fp.base_url.clone(),
                                auth_mode: fp.auth_header_mode,
                                provider_preset: fp.provider_preset.clone(),
                                model_id: route.model_id.clone(),
                                capabilities: fm.map_or_else(
                                    || {
                                        ModelCapabilities::conservative_for(
                                            fp.api_kind,
                                            &route.model_id,
                                        )
                                    },
                                    |m| m.capabilities,
                                ),
                            },
                            api_key: f_key,
                            pricing: fm.and_then(|m| m.pricing),
                        },
                    )
                })
                .collect();
        let active_effort = self
            .active_session_id
            .as_ref()
            .and_then(|sid| self.store.data().sessions.iter().find(|s| &s.id == sid))
            .map_or(self.store.data().settings.default_effort, |s| s.effort);
        let mut freehand_config = self.store.data().settings.freehand.clone();
        if active_capabilities.reasoning && gw_settings.stream_reasoning {
            freehand_config.reasoning_effort = Some(active_effort);
        } else {
            freehand_config.reasoning_effort = None;
        }
        let gateway_exec_cfg = openagent_runtime::gateway::transport::GatewayExecutionConfig {
            provider_id: provider.id.clone(),
            api_kind: provider.api_kind,
            provider_preset: provider.provider_preset.clone(),
            capabilities: active_capabilities,
            pricing: active_pricing,
            timeout_ms: gw_settings.timeout_ms,
            stream_stall_timeout_secs: freehand_config.stream_stall_timeout_secs.max(1),
            stream_reasoning: gw_settings.stream_reasoning,
            enable_parallel_tool_calls: gw_settings.enable_parallel_tool_calls,
            generation: gw_settings.generation_defaults.validated(),
            fallback_targets,
            continuation: None,
        };
        {
            // AppSettings owns the user-facing safety caps; FreehandConfig is the
            // runtime mirror consumed by run_freehand_turn. Copy so stored
            // settings always win over the mirror defaults.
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
        let workspace_instructions = Self::build_workspace_instructions(Some(&ws_root));
        let initial_session_usage = self
            .store
            .data()
            .sessions
            .iter()
            .find(|s| s.id == session_id)
            .map(|s| s.usage.clone())
            .unwrap_or_default();
        let context_window_limit =
            self.resolve_context_window_limit(Some(provider.id.as_str()), &model);
        let data_dir = self.store.data_dir().to_path_buf();

        let (event_tx, event_rx) = mpsc::channel();
        let (perm_tx, perm_rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_worker = Arc::clone(&cancel);

        self.streaming = true;
        self.execution_state = AgentExecutionState::Preparing;
        self.cancel_flag = Some(cancel);
        self.permission_tx = Some(perm_tx);
        self.pending_permission_generation = None;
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
            workspace_instructions,
            initial_session_usage,
            run_id: Some(new_id("run")),
            context_window_limit,
            data_dir: Some(data_dir),
            pinned_policy_generation: Some(PolicyGeneration::new(
                self.live_policy_generation.load(Ordering::Relaxed),
            )),
            live_policy_generation: Some(Arc::clone(&self.live_policy_generation)),
            extensions: Some(self.build_freehand_extensions()),
            sqlite_store: self.sqlite_store.clone(),
            boot_id: Some(self.boot_id.clone()),
            gateway: Some(gateway_exec_cfg),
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
                                this.pending_permission_generation = None;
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
                    self.pending_permission_generation = request.policy_generation;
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

                let mut added_rules = false;
                {
                    let data = self.store.data_mut();
                    for rule in new_permanent_rules {
                        if !data.allow_rules.contains(&rule) {
                            data.allow_rules.push(rule);
                            added_rules = true;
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
                    self.pending_permission_generation = None;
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
                if added_rules {
                    self.bump_policy_generation(cx);
                }
                true
            }
        }
    }

    /// Advances the live policy generation and cancels any active run at its
    /// next boundary.
    ///
    /// Called whenever workspace trust or a policy-affecting setting changes.
    /// An active run has its cancel flag set and any pending approval denied so
    /// work bound to the superseded policy cannot continue.
    pub(super) fn bump_policy_generation(&mut self, cx: &mut Context<Self>) {
        self.live_policy_generation.fetch_add(1, Ordering::Relaxed);
        if self.streaming {
            self.stop_streaming(cx);
            self.report_notice(
                "Workspace policy changed (trust or permissions); the active run was cancelled."
                    .to_owned(),
                cx,
            );
        }
        self.sync_views(cx);
    }

    fn stop_streaming(&mut self, cx: &mut Context<Self>) {
        if let Some(flag) = &self.cancel_flag {
            flag.store(true, Ordering::Relaxed);
        }
        let generation = self.pending_permission_generation.take();
        if let Some(tx) = self.permission_tx.take() {
            let _ = tx.send(PermissionResponse::new(
                PermissionDecision::Deny,
                generation,
            ));
        }
        self.streaming = false;
        self.chat.update(cx, |chat, cx| {
            chat.set_pending_permission(None, cx);
        });
        cx.notify();
    }

    fn resolve_permission(&mut self, decision: PermissionDecision, cx: &mut Context<Self>) {
        let generation = self.pending_permission_generation.take();
        if let Some(tx) = &self.permission_tx {
            let _ = tx.send(PermissionResponse::user_confirmed(decision, generation));
        }
        self.chat.update(cx, |chat, cx| {
            chat.set_pending_permission(None, cx);
        });
        cx.notify();
    }

    fn save_provider_and_fetch(
        &mut self,
        req: &ProviderSaveRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = req.name().trim();
        let base_url = req.base_url().trim();
        let api_key = req.api_key().unwrap_or("");
        let api_kind = req.api_kind();
        let auth_header_mode = req.auth_header_mode();
        let provider_preset = req.provider_preset().map(str::to_owned);
        let existing = self
            .store
            .data()
            .providers
            .iter()
            .find(|p| {
                p.base_url.trim_end_matches('/') == base_url.trim_end_matches('/')
                    && p.api_kind == api_kind
            })
            .map(|p| (p.id.clone(), p.name.clone()));
        let (pid, previous_name) = match existing {
            Some((id, prev_name)) => (id, Some(prev_name)),
            None => (ProviderId::new(new_id("prov")), None),
        };

        if !api_key.trim().is_empty()
            && let Err(err) = self.secrets.set_key(pid.as_str(), api_key)
        {
            self.settings_view.update(cx, |v, cx| {
                v.set_provider_status(Some(format!("Key encryption warning: {err}")), false, cx);
            });
        }

        if let Some(old_name) = previous_name
            && old_name != name
        {
            let other_shares_old_name = self
                .store
                .data()
                .providers
                .iter()
                .any(|p| p.id != pid && p.name == old_name);
            if !other_shares_old_name {
                for model in &mut self.store.data_mut().models {
                    if model.provider == old_name {
                        name.clone_into(&mut model.provider);
                    }
                }
            }
        }

        let credential_source = self.secrets.credential_source_for_target(
            pid.as_str(),
            base_url,
            auth_header_mode,
            provider_preset.as_deref(),
        );
        let conn = ProviderConnection {
            id: pid.clone(),
            name: name.to_owned(),
            base_url: base_url.to_owned(),
            api_kind,
            provider_preset: provider_preset.clone(),
            auth_header_mode,
            enabled: true,
            has_api_key: credential_source != CredentialSource::None,
            masked_api_key: self.secrets.masked_key_for_target(
                pid.as_str(),
                base_url,
                auth_header_mode,
                provider_preset.as_deref(),
            ),
            credential_source,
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
        let key = self
            .secrets
            .get_key_for_target(
                prov.id.as_str(),
                &prov.base_url,
                prov.auth_header_mode,
                prov.provider_preset.as_deref(),
            )
            .map(|(k, _)| k);
        let prov_id = prov.id.clone();
        let name = prov.name.clone();
        let url = prov.base_url.clone();
        let api_kind = prov.api_kind;
        let mode = prov.auth_header_mode;
        self.settings_view.update(cx, |v, cx| {
            v.set_provider_status(Some(format!("Fetching models from {name}...")), true, cx);
        });
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    openagent_runtime::gateway::discovery::discover_provider_models(
                        &name,
                        &prov_id,
                        &url,
                        api_kind,
                        key.as_deref(),
                        mode,
                    )
                })
                .await;
            let _ = weak.update(cx, |this, cx| {
                match result {
                    Ok(mut models) => {
                        let Some(live_prov) = this
                            .store
                            .data()
                            .providers
                            .iter()
                            .find(|p| p.id == prov.id)
                            .cloned()
                        else {
                            let ignored = models.len();
                            this.settings_view.update(cx, |v, cx| {
                                v.set_provider_status(
                                    Some(format!(
                                        "Ignored {ignored} models for removed provider {}.",
                                        prov.name
                                    )),
                                    false,
                                    cx,
                                );
                            });
                            this.sync_views(cx);
                            return;
                        };
                        if live_prov.name != prov.name {
                            for model in &mut models {
                                model.provider.clone_from(&live_prov.name);
                            }
                        }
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
                        let other_shares_name = this
                            .store
                            .data()
                            .providers
                            .iter()
                            .any(|p| p.id != live_prov.id && p.name == live_prov.name);
                        let count = merge_provider_models(
                            &mut this.store.data_mut().models,
                            &live_prov,
                            other_shares_name,
                            models,
                        );
                        let total = this.store.data().models.len();
                        this.save_store(cx);
                        this.settings_view.update(cx, |v, cx| {
                            v.set_provider_status(
                                Some(format!(
                                    "Loaded {count} models from {} ({total} total).",
                                    live_prov.name
                                )),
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
        let Some(deleted) = self
            .store
            .data()
            .providers
            .iter()
            .find(|p| p.id.as_str() == provider_id)
            .cloned()
        else {
            return;
        };
        let other_shares_name = self
            .store
            .data()
            .providers
            .iter()
            .any(|p| p.id.as_str() != provider_id && p.name == deleted.name);
        let summary = {
            let data = self.store.data_mut();
            data.providers.retain(|p| p.id.as_str() != provider_id);
            data.settings
                .gateway
                .fallback_chain
                .retain(|r| r.provider_id.as_str() != provider_id);
            if data
                .settings
                .gateway
                .default_provider_id
                .as_ref()
                .is_some_and(|id| id.as_str() == provider_id)
            {
                data.settings.gateway.default_provider_id = None;
            }
            let default_model = data.settings.gateway.default_model.clone();
            let summary = prune_models_for_deleted_provider(
                &mut data.models,
                &deleted,
                other_shares_name,
                &data.sessions,
                &default_model,
            );
            if summary.default_orphaned {
                data.settings.gateway.default_model = data
                    .models
                    .first()
                    .map(|m| m.id.clone())
                    .unwrap_or_default();
                data.settings.gateway.default_provider_id = data
                    .models
                    .first()
                    .filter(|m| !m.provider_id.is_empty())
                    .map(|m| m.provider_id.clone());
            }
            summary
        };
        let _ = self.secrets.remove_key(provider_id);
        self.save_store(cx);

        let fallback = self.store.data().settings.gateway.default_model.clone();
        let fallback_desc = if fallback.is_empty() {
            "no models remain in the catalog".to_owned()
        } else {
            format!("fallback model is '{fallback}'")
        };
        let status_msg = if summary.affected_sessions > 0 {
            let msg = format!(
                "Deleted provider '{}' ({} model(s) removed). {} session(s) referenced its model(s); {fallback_desc}.",
                deleted.name, summary.removed_models, summary.affected_sessions
            );
            self.report_notice(msg.clone(), cx);
            msg
        } else if summary.default_orphaned {
            let msg = format!(
                "Deleted provider '{}' ({} model(s) removed); default model updated, {fallback_desc}.",
                deleted.name, summary.removed_models
            );
            self.report_notice(msg.clone(), cx);
            msg
        } else {
            format!(
                "Deleted provider '{}' ({} model(s) removed).",
                deleted.name, summary.removed_models
            )
        };
        self.settings_view.update(cx, |v, cx| {
            v.set_provider_status(Some(status_msg), false, cx);
        });
        self.sync_views(cx);
    }

    fn select_default_model(&mut self, model_id: &str, cx: &mut Context<Self>) {
        let inferred_pid = self
            .store
            .data()
            .models
            .iter()
            .find(|m| m.id == model_id && !m.provider_id.is_empty())
            .map(|m| m.provider_id.as_str().to_owned())
            .unwrap_or_default();
        self.select_default_model_target(&inferred_pid, model_id, cx);
    }

    fn select_default_model_target(
        &mut self,
        provider_id: &str,
        model_id: &str,
        cx: &mut Context<Self>,
    ) {
        model_id.clone_into(&mut self.store.data_mut().settings.gateway.default_model);
        let pid_opt = (!provider_id.is_empty()).then(|| ProviderId::new(provider_id));
        self.store
            .data_mut()
            .settings
            .gateway
            .default_provider_id
            .clone_from(&pid_opt);
        if let Some(sid) = self.active_session_id.clone()
            && let Some(sess) = self
                .store
                .data_mut()
                .sessions
                .iter_mut()
                .find(|s| s.id == sid)
        {
            model_id.clone_into(&mut sess.model);
            sess.provider_id = pid_opt;
        }
        self.save_store(cx);
        self.sync_views(cx);
    }

    fn select_default_effort(&mut self, effort: EffortLevel, cx: &mut Context<Self>) {
        self.store.data_mut().settings.default_effort = effort;
        if let Some(sid) = self.active_session_id.clone()
            && let Some(sess) = self
                .store
                .data_mut()
                .sessions
                .iter_mut()
                .find(|s| s.id == sid)
        {
            sess.effort = effort;
        }
        self.save_store(cx);
        self.sync_views(cx);
    }

    fn update_settings(&mut self, settings: AppSettings, cx: &mut Context<Self>) {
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

    fn run_inspector_terminal(&mut self, command: String, cwd: PathBuf, cx: &mut Context<Self>) {
        let lease_guard = if let Some(store) = self.sqlite_store.clone() {
            let workspace_id = self.terminal_lease_workspace_id(&cwd);
            let owner_session_id = self
                .active_session_id
                .as_ref()
                .map_or_else(|| "terminal".to_owned(), |id| id.as_str().to_owned());
            let owner = LeaseOwner {
                session_id: owner_session_id,
                run_id: Some(new_id("term")),
                process_id: std::process::id(),
                boot_id: self.boot_id.clone(),
            };
            let request = LeaseRequest {
                lease_id: new_id("lease"),
                workspace_id,
                owner: owner.clone(),
            };
            let acquire_result = store.lock().map_or_else(
                |_| Err("SQLite lease store lock is poisoned.".to_owned()),
                |mut db| {
                    db.acquire_lease(&request, now_unix_secs())
                        .map_err(|err| match err {
                            SqliteError::LeaseConflict {
                                owner_session_id,
                                owner_run_id,
                                ..
                            } => {
                                let holder =
                                    format_lease_owner(&owner_session_id, owner_run_id.as_deref());
                                format!(
                                    "Workspace write lease is held by {holder}. Cancel the active \
                                     run or wait for it to finish before writing from the \
                                     terminal."
                                )
                            }
                            other => format!("Could not acquire workspace write lease: {other}"),
                        })
                },
            );
            match acquire_result {
                Ok(lease) => Some(TerminalLeaseGuard {
                    store,
                    lease_id: lease.lease_id,
                    owner,
                }),
                Err(msg) => {
                    self.inspector.update(cx, |panel, cx| {
                        panel.push_terminal_result("", &msg, Some(1), cx);
                    });
                    self.report_notice(msg, cx);
                    return;
                }
            }
        } else {
            None
        };
        if lease_guard.is_some() {
            self.sync_views(cx);
        }
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let output = run_terminal_command(&command, &cwd);
                    drop(lease_guard);
                    output
                })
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
                this.sync_views(cx);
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
        let mut discovered =
            discover_all_skills(root.as_deref(), &plugin_roots, &disabled, &active);
        if !self.active_workspace_trusted() {
            discovered.retain(|skill| skill.scope != "workspace");
        }
        self.discovered_skills = discovered;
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

        // Query authoritative append-only billed usage before mutating the session so
        // checkpoint restore never rewinds billed totals below the SQLite ledger.
        let ledger_totals = self.sqlite_store.as_ref().and_then(|store| {
            let db = store.lock().ok()?;
            match db.usage_totals_for_session(sid.as_str()) {
                Ok(totals) => Some(totals),
                Err(err) => {
                    eprintln!(
                        "[billing] Failed to read SQLite usage totals for session '{}': {err}",
                        sid.as_str()
                    );
                    None
                }
            }
        });

        if let Some(sess) = self
            .store
            .data_mut()
            .sessions
            .iter_mut()
            .find(|s| s.id == sid)
        {
            sess.usage = cp.session_usage.clone();
            if let Some(totals) = ledger_totals {
                clamp_session_usage_to_ledger(&mut sess.usage, totals);
            }
            sess.total_tokens = sess.usage.total_tokens;
            sess.total_cost_usd = sess.usage.total_cost_usd;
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
            AutomationKind::Command => self.run_command_automation(&task, cx),
            AutomationKind::Prompt => self.send_prompt(task.payload, cx),
            _ => self.report_notice(
                format!("Unsupported automation kind for `{}`.", task.name),
                cx,
            ),
        }
    }

    fn run_command_automation(&mut self, task: &AutomationTask, cx: &mut Context<Self>) {
        let Some(ws_root) = self.active_workspace_dir() else {
            self.report_notice(
                format!(
                    "Refused to run automation `{}`: no active workspace is open.",
                    task.name
                ),
                cx,
            );
            return;
        };
        if !self.active_workspace_trusted() {
            self.report_notice(
                format!(
                    "Refused to run automation `{}`: workspace {} is untrusted. Trust the \
                     workspace first.",
                    task.name,
                    ws_root.display()
                ),
                cx,
            );
            return;
        }
        let command = task.payload.trim().to_owned();
        if command.is_empty() {
            self.report_notice(
                format!(
                    "Refused to run automation `{}`: command is empty.",
                    task.name
                ),
                cx,
            );
            return;
        }
        let root = match WorkspaceRoot::new(&ws_root) {
            Ok(root) => root,
            Err(err) => {
                self.report_notice(
                    format!(
                        "Refused to run automation `{}`: invalid workspace root ({err}).",
                        task.name
                    ),
                    cx,
                );
                return;
            }
        };
        let lease_guard = if let Some(store) = self.sqlite_store.clone() {
            let workspace_id = self.terminal_lease_workspace_id(&ws_root);
            let owner_session_id = self
                .active_session_id
                .as_ref()
                .map_or_else(|| "automation".to_owned(), |id| id.as_str().to_owned());
            let owner = LeaseOwner {
                session_id: owner_session_id,
                run_id: Some(new_id("auto")),
                process_id: std::process::id(),
                boot_id: self.boot_id.clone(),
            };
            let request = LeaseRequest {
                lease_id: new_id("lease"),
                workspace_id,
                owner: owner.clone(),
            };
            let acquire_result = store.lock().map_or_else(
                |_| Err("SQLite lease store lock is poisoned.".to_owned()),
                |mut db| {
                    db.acquire_lease(&request, now_unix_secs())
                        .map_err(|err| match err {
                            SqliteError::LeaseConflict {
                                owner_session_id,
                                owner_run_id,
                                ..
                            } => {
                                let holder =
                                    format_lease_owner(&owner_session_id, owner_run_id.as_deref());
                                format!(
                                    "Refused to run automation `{}`: workspace write lease is held \
                                     by {holder}. Cancel the active run or wait for it to finish.",
                                    task.name
                                )
                            }
                            other => format!(
                                "Refused to run automation `{}`: could not acquire workspace write \
                                 lease ({other}).",
                                task.name
                            ),
                        })
                },
            );
            match acquire_result {
                Ok(lease) => Some(TerminalLeaseGuard {
                    store,
                    lease_id: lease.lease_id,
                    owner,
                }),
                Err(msg) => {
                    self.report_notice(msg, cx);
                    return;
                }
            }
        } else {
            None
        };

        let policy = EffectivePolicy {
            generation: PolicyGeneration::new(self.live_policy_generation.load(Ordering::Relaxed)),
            fs_read_roots: vec![root.clone()],
            fs_write_roots: vec![root.clone()],
            network: NetworkPolicy::Deny,
            env: baseline_host_env_allowlist(),
            host_execution: HostExecution::Allowed,
            sandbox_required: SandboxRequirement::NotRequired,
        };
        #[cfg(target_os = "windows")]
        let (program, args) = (
            "powershell.exe".to_owned(),
            vec![
                "-NoProfile".to_owned(),
                "-Command".to_owned(),
                command.clone(),
            ],
        );
        #[cfg(not(target_os = "windows"))]
        let (program, args) = ("sh".to_owned(), vec!["-c".to_owned(), command.clone()]);
        let request = ProcessRequest {
            program,
            args,
            cwd: root.as_path().to_path_buf(),
            timeout: Duration::from_secs(AUTOMATION_TIMEOUT_SECS),
            output_cap_bytes: AUTOMATION_OUTPUT_CAP_BYTES,
            extra_env: BTreeMap::new(),
        };
        let secret_snapshot = self.secrets.secret_snapshot();
        let origin_session_id = self.active_session_id.clone();
        let task_id = task.id.clone();
        let task_name = task.name.clone();

        self.report_notice(format!("Running automation `{task_name}`..."), cx);
        if lease_guard.is_some() {
            self.sync_views(cx);
        }

        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let summary = cx
                .background_executor()
                .spawn(async move {
                    let result = ProcessService::new().run(&request, &policy, None);
                    drop(lease_guard);
                    format_automation_outcome(&task_name, &command, result, &secret_snapshot)
                })
                .await;
            let _ = weak.update(cx, |this, cx| {
                if let Some(entry) = this
                    .store
                    .data_mut()
                    .automations
                    .iter_mut()
                    .find(|a| a.id == task_id)
                {
                    entry.last_run_at = Some(now_ms());
                    entry.last_status = Some(summary.status_label.clone());
                }
                this.save_store(cx);
                this.report_notice(summary.notice, cx);
                if let Some(sid) = origin_session_id
                    && this.active_session_id.as_ref() == Some(&sid)
                {
                    this.active_messages.push(ChatMessage {
                        id: MessageId::new(new_id("msg")),
                        session_id: sid.clone(),
                        role: MessageRole::Assistant,
                        content: summary.transcript_note,
                        reasoning: None,
                        tool_calls: Vec::new(),
                        plan: Vec::new(),
                        created_at: now_ms(),
                        model: None,
                        error: summary.error,
                        is_streaming: false,
                    });
                    this.persist_messages(&sid, this.active_messages.clone(), cx);
                }
                this.sync_views(cx);
            });
        })
        .detach();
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

struct TerminalLeaseGuard {
    store: Arc<Mutex<SqliteStore>>,
    lease_id: String,
    owner: LeaseOwner,
}

impl Drop for TerminalLeaseGuard {
    fn drop(&mut self) {
        if let Ok(mut db) = self.store.lock()
            && let Err(err) = db.release_lease(&self.lease_id, &self.owner)
        {
            eprintln!(
                "[lease] Failed to release terminal lease {}: {err}",
                self.lease_id
            );
        }
    }
}

/// Returns `true` when `model` belongs to `provider`.
///
/// `ModelConfig` currently carries only `provider: String` (documented as the
/// owning provider display name) and no `provider_id` field;
/// `fetch_provider_models` stores `provider.name` there. Matching
/// `provider.id` as well handles any entries keyed by ID.
fn model_belongs_to_provider(model: &ModelConfig, provider: &ProviderConnection) -> bool {
    model.provider == provider.id.as_str() || model.provider == provider.name
}

/// Merges newly fetched models for `provider` into `existing`, keeping entries
/// from every other provider intact.
fn merge_provider_models(
    existing: &mut Vec<ModelConfig>,
    provider: &ProviderConnection,
    other_shares_name: bool,
    fetched: Vec<ModelConfig>,
) -> usize {
    let count = fetched.len();
    if other_shares_name {
        let fetched_ids: BTreeSet<&str> = fetched.iter().map(|m| m.id.as_str()).collect();
        existing.retain(|m| {
            m.provider != provider.id.as_str()
                && !(m.provider == provider.name && fetched_ids.contains(m.id.as_str()))
        });
    } else {
        existing.retain(|m| !model_belongs_to_provider(m, provider));
    }
    existing.extend(fetched);
    count
}

struct ProviderPruneSummary {
    removed_models: usize,
    affected_sessions: usize,
    default_orphaned: bool,
}

/// Removes models owned by `deleted` from `models` (preserving name-matched
/// entries when another surviving provider shares `deleted.name`) and reports
/// how many models, sessions, and whether `default_model` were impacted.
fn prune_models_for_deleted_provider(
    models: &mut Vec<ModelConfig>,
    deleted: &ProviderConnection,
    other_shares_name: bool,
    sessions: &[Session],
    default_model: &str,
) -> ProviderPruneSummary {
    let mut removed_model_ids = BTreeSet::new();
    let before = models.len();
    models.retain(|m| {
        let matches_deleted = if other_shares_name {
            m.provider == deleted.id.as_str()
        } else {
            model_belongs_to_provider(m, deleted)
        };
        if matches_deleted {
            removed_model_ids.insert(m.id.clone());
            false
        } else {
            true
        }
    });
    let removed_models = before.saturating_sub(models.len());
    let surviving_ids: BTreeSet<&str> = models.iter().map(|m| m.id.as_str()).collect();
    let orphaned_ids: BTreeSet<String> = removed_model_ids
        .into_iter()
        .filter(|id| !surviving_ids.contains(id.as_str()))
        .collect();
    let default_orphaned = !default_model.is_empty() && orphaned_ids.contains(default_model);
    let affected_sessions = sessions
        .iter()
        .filter(|s| {
            if s.model.is_empty() {
                default_orphaned
            } else {
                orphaned_ids.contains(&s.model)
            }
        })
        .count();
    ProviderPruneSummary {
        removed_models,
        affected_sessions,
        default_orphaned,
    }
}

/// Resolves the active session model, falling back to `default_model` or the
/// first catalog model when the session's model is no longer in `models`.
fn resolve_model_with_fallback(
    models: &[ModelConfig],
    session_model: &str,
    default_model: &str,
) -> String {
    let in_catalog = |id: &str| models.is_empty() || models.iter().any(|m| m.id == id);
    if !session_model.is_empty() && in_catalog(session_model) {
        return session_model.to_owned();
    }
    if !default_model.is_empty() && in_catalog(default_model) {
        return default_model.to_owned();
    }
    if let Some(first) = models.first() {
        return first.id.clone();
    }
    if session_model.is_empty() {
        default_model.to_owned()
    } else {
        session_model.to_owned()
    }
}

struct ResolvedProvider {
    provider: ProviderConnection,
    fallback_notice: Option<String>,
}

/// Selects the enabled provider owning `model_id`, preferring an explicit
/// `preferred_provider_id` (session binding), then `model.provider_id`, then
/// legacy `model.provider` (id or display name), falling back to the first
/// enabled provider (or first provider) with a warning notice when missing.
fn resolve_provider_for_model(
    providers: &[ProviderConnection],
    models: &[ModelConfig],
    model_id: &str,
    preferred_provider_id: Option<&ProviderId>,
) -> Option<ResolvedProvider> {
    let fallback = providers
        .iter()
        .find(|p| p.enabled)
        .or_else(|| providers.first())?;
    let matching_models: Vec<&ModelConfig> = models.iter().filter(|m| m.id == model_id).collect();
    if let Some(pref_id) = preferred_provider_id
        && let Some(provider) = providers.iter().find(|p| p.enabled && &p.id == pref_id)
        && (matching_models.is_empty()
            || matching_models
                .iter()
                .any(|m| &m.provider_id == pref_id || m.provider == pref_id.as_str()))
    {
        return Some(ResolvedProvider {
            provider: provider.clone(),
            fallback_notice: None,
        });
    }
    for model in &matching_models {
        if !model.provider_id.is_empty()
            && let Some(provider) = providers
                .iter()
                .find(|p| p.enabled && p.id == model.provider_id)
        {
            return Some(ResolvedProvider {
                provider: provider.clone(),
                fallback_notice: None,
            });
        }
    }
    for model in &matching_models {
        if let Some(provider) = providers
            .iter()
            .find(|p| p.enabled && p.id.as_str() == model.provider)
            .or_else(|| {
                providers
                    .iter()
                    .find(|p| p.enabled && p.name == model.provider)
            })
        {
            return Some(ResolvedProvider {
                provider: provider.clone(),
                fallback_notice: None,
            });
        }
    }
    if let Some(model) = matching_models.first() {
        let notice = if model.provider.trim().is_empty() {
            format!(
                "Model '{model_id}' has no owning provider recorded; using '{}'.",
                fallback.name
            )
        } else {
            format!(
                "Provider '{}' for model '{model_id}' is missing; falling back to '{}'.",
                model.provider, fallback.name
            )
        };
        return Some(ResolvedProvider {
            provider: fallback.clone(),
            fallback_notice: Some(notice),
        });
    }
    Some(ResolvedProvider {
        provider: fallback.clone(),
        fallback_notice: None,
    })
}

fn inspect_sqlite_on_startup(db: &SqliteStore, startup_warnings: &mut Vec<String>) -> bool {
    let mut integrity_failed = false;
    if let Err(err) = db.integrity_check() {
        integrity_failed = true;
        startup_warnings.push(format!(
            "SQLite integrity check failed for openagent.sqlite: {err}"
        ));
    }

    match db.schema_version() {
        Ok(version) => telemetry::set_crash_schema_version(version),
        Err(err) => startup_warnings.push(format!("Failed to read SQLite schema version: {err}")),
    }

    // Incomplete recovery transactions are surfaced rather than rolled back blindly
    // because rows may belong to different workspace roots; running
    // `RecoveryEngine::recover_on_startup` against an arbitrary root would falsely
    // mark healthy transactions as `needs_manual`.
    match db.list_incomplete_recovery_transactions() {
        Ok(txns) => {
            let needs_manual = txns
                .iter()
                .filter(|txn| txn.state == RecoveryTxnState::NeedsManual)
                .count();
            let txn_ids: Vec<String> = txns.iter().map(|txn| txn.txn_id.clone()).collect();
            telemetry::set_active_recovery_transactions(txn_ids);
            if needs_manual > 0 {
                startup_warnings.push(format!(
                    "{needs_manual} recovery transaction(s) require manual review ({} incomplete total); files were preserved untouched.",
                    txns.len()
                ));
            } else if !txns.is_empty() {
                startup_warnings.push(format!(
                    "{} incomplete recovery transaction(s) found on startup; review before modifying affected workspace files.",
                    txns.len()
                ));
            }
        }
        Err(err) => {
            telemetry::set_active_recovery_transactions(Vec::new());
            startup_warnings.push(format!(
                "Failed to inspect recovery transactions in openagent.sqlite: {err}"
            ));
        }
    }

    integrity_failed
}

fn check_session_transcript_on_startup(
    store: &LocalStore,
    session_id: Option<&SessionId>,
) -> Option<String> {
    let sid = session_id?;
    let dir = match store.freehand_session_dir(sid.as_str()) {
        Ok(dir) => dir,
        Err(err) => {
            return Some(format!(
                "Active session '{}' has invalid transcript directory: {err}",
                sid.as_str()
            ));
        }
    };
    let transcript_path = dir.join("transcript.json");
    if !transcript_path.exists() {
        return None;
    }
    let raw = match std::fs::read_to_string(&transcript_path) {
        Ok(raw) => raw,
        Err(err) => {
            return Some(format!(
                "Failed to read transcript.json for session '{}': {err}",
                sid.as_str()
            ));
        }
    };
    let parsed: serde_json::Value = match serde_json::from_str(&raw) {
        Ok(val) => val,
        Err(err) => {
            return Some(format!(
                "Corrupt transcript.json for session '{}' (preserved untouched): {err}",
                sid.as_str()
            ));
        }
    };
    if instructions::is_v2_transcript(&parsed) {
        if let Err(err) = instructions::validate_v2_envelope(&parsed) {
            return Some(format!(
                "Invalid transcript.json v2 envelope for session '{}' (preserved untouched): {err}",
                sid.as_str()
            ));
        }
        if let Some(messages) = instructions::transcript_messages(&parsed)
            && let Err(err) = instructions::validate_conversation_messages(messages)
        {
            return Some(format!(
                "Invalid transcript.json v2 messages for session '{}' (preserved untouched): {err}",
                sid.as_str()
            ));
        }
        if let Some(bundle) = instructions::current_bundle(store.data(), sid.as_str())
            && let Some(recorded_id) = instructions::transcript_bundle_id(&parsed)
            && recorded_id != bundle.bundle_id()
        {
            return Some(format!(
                "transcript.json for session '{}' references bundle '{}' instead of current '{}' (preserved untouched).",
                sid.as_str(),
                recorded_id,
                bundle.bundle_id()
            ));
        }
        return None;
    }
    if parsed.is_array() {
        if let Err(err) = validate_transcript(&parsed, None) {
            return Some(format!(
                "Invalid legacy transcript.json for session '{}' (preserved untouched): {err}",
                sid.as_str()
            ));
        }
        return None;
    }
    Some(format!(
        "Unrecognized transcript.json format for session '{}' (preserved untouched).",
        sid.as_str()
    ))
}

fn clamp_session_usage_to_ledger(usage: &mut SessionUsage, totals: BilledTotals) {
    let ledger_input = u64::try_from(totals.prompt_tokens).unwrap_or(0);
    let ledger_output = u64::try_from(totals.completion_tokens).unwrap_or(0);
    let ledger_total = u64::try_from(totals.total_tokens)
        .unwrap_or_else(|_| ledger_input.saturating_add(ledger_output));
    let ledger_cost = micros_to_usd(totals.cost_usd_micros);

    usage.total_input_tokens = usage.total_input_tokens.max(ledger_input);
    usage.total_output_tokens = usage.total_output_tokens.max(ledger_output);
    usage.total_tokens = usage.total_tokens.max(ledger_total).max(
        usage
            .total_input_tokens
            .saturating_add(usage.total_output_tokens),
    );
    usage.total_cost_usd = usage.total_cost_usd.max(ledger_cost);
}

fn micros_to_usd(micros: i64) -> f64 {
    if micros <= 0 {
        return 0.0;
    }
    let whole = micros / 1_000_000;
    let frac = micros % 1_000_000;
    let whole_f = f64::from(i32::try_from(whole).unwrap_or(i32::MAX));
    let frac_f = f64::from(i32::try_from(frac).unwrap_or(0)) / 1_000_000.0;
    whole_f + frac_f
}

fn normalize_workspace_lease_id(path: &Path) -> String {
    let normalized = WorkspaceRoot::new(path).map_or_else(
        |_| path.to_string_lossy().into_owned(),
        |root| root.as_str().to_owned(),
    );
    if cfg!(windows) {
        normalized.to_lowercase()
    } else {
        normalized
    }
}

struct AutomationOutcomeSummary {
    status_label: String,
    notice: String,
    transcript_note: String,
    error: Option<String>,
}

fn truncate_chars(text: &str, max_chars: usize) -> (String, bool) {
    let mut iter = text.chars();
    let taken: String = iter.by_ref().take(max_chars).collect();
    (taken, iter.next().is_some())
}

fn format_automation_outcome(
    task_name: &str,
    command: &str,
    result: Result<ProcessOutcome, ProcessError>,
    secret_snapshot: &BTreeMap<String, String>,
) -> AutomationOutcomeSummary {
    let secret_values: Vec<&str> = secret_snapshot.values().map(String::as_str).collect();
    let (status_label, raw_output, truncated, error) = match result {
        Ok(outcome) => {
            let mut combined = outcome.stdout;
            if !outcome.stderr.is_empty() {
                if !combined.is_empty() && !combined.ends_with('\n') {
                    combined.push('\n');
                }
                combined.push_str(&outcome.stderr);
            }
            if outcome.timed_out {
                let label = format!("timed out after {AUTOMATION_TIMEOUT_SECS}s");
                (label.clone(), combined, outcome.truncated, Some(label))
            } else if outcome.cancelled {
                let label = "cancelled".to_owned();
                (label.clone(), combined, outcome.truncated, Some(label))
            } else {
                let label = outcome
                    .exit_code
                    .map_or_else(|| "exit unknown".to_owned(), |code| format!("exit {code}"));
                let err = (outcome.exit_code != Some(0)).then(|| label.clone());
                (label, combined, outcome.truncated, err)
            }
        }
        Err(err) => {
            let label = "error".to_owned();
            (label, err.to_string(), false, Some("error".to_owned()))
        }
    };

    let scrubbed_output = redact_with_values(raw_output.trim(), &secret_values);
    let scrubbed_command = redact_with_values(command, &secret_values);
    let notice = if scrubbed_output.is_empty() {
        format!("Automation `{task_name}` finished ({status_label}).")
    } else {
        let first_line = scrubbed_output
            .lines()
            .find(|line| !line.trim().is_empty())
            .unwrap_or(scrubbed_output.as_str())
            .trim();
        let (preview, cut) = truncate_chars(first_line, AUTOMATION_NOTICE_MAX_CHARS);
        let ellipsis = if cut { "..." } else { "" };
        format!("Automation `{task_name}` finished ({status_label}): {preview}{ellipsis}")
    };

    let (body, cut) = truncate_chars(&scrubbed_output, AUTOMATION_SUMMARY_MAX_CHARS);
    let transcript_note = if body.is_empty() {
        format!("Automation `{task_name}` (`{scrubbed_command}`) — **{status_label}** (no output).")
    } else {
        let suffix = if truncated || cut {
            "\n... (output truncated)"
        } else {
            ""
        };
        format!(
            "Automation `{task_name}` (`{scrubbed_command}`) — **{status_label}**\n\n\
             ```text\n{body}{suffix}\n```"
        )
    };

    AutomationOutcomeSummary {
        status_label,
        notice,
        transcript_note,
        error,
    }
}

fn format_lease_owner(session_id: &str, run_id: Option<&str>) -> String {
    match run_id {
        Some(run) if !run.is_empty() => format!("session {session_id} (run {run})"),
        _ => format!("session {session_id}"),
    }
}

fn now_unix_secs() -> i64 {
    i64::try_from(now_ms() / 1000).unwrap_or(i64::MAX)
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dark = is_dark(cx);
        let is_maximized = window.is_maximized();
        let has_messages = !self.active_messages.is_empty();
        let active_session_title = self
            .active_session_id
            .as_ref()
            .and_then(|id| self.store.data().sessions.iter().find(|s| &s.id == id))
            .map_or_else(|| "New chat".to_owned(), |s| s.title.clone());

        let weak = cx.entity().downgrade();
        let weak_sidebar_reopen = weak.clone();
        let weak_home = weak.clone();
        let weak_theme = weak.clone();
        let weak_settings = weak.clone();
        let weak_inspector_canvas = weak.clone();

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
        let active_bg = cx.theme().list_active;
        let border = cx.theme().border;
        let fg = cx.theme().foreground;
        let bg = cx.theme().background;
        let sidebar_bg = cx.theme().sidebar;
        let show_status = self.store.data().settings.show_status_bar
            && self.screen == ActiveScreen::Workspace
            && (has_messages || self.execution_state.is_active());
        let is_freehand = true;
        let inspector_open = self.inspector_open;
        let theme_icon = if dark { IconName::Sun } else { IconName::Moon };

        v_flex()
            .relative()
            .size_full()
            .bg(sidebar_bg)
            .text_color(fg)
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
                    .p_3()
                    .gap_3()
                    .when(self.sidebar_open, |row| row.child(self.sidebar.clone()))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .h_full()
                            .rounded(px(16.))
                            .border_1()
                            .border_color(border)
                            .bg(bg)
                            .shadow(card_shadow())
                            .overflow_hidden()
                            // Breadcrumb header (Conversation) or slim frameless header (Home)
                            .child(
                                h_flex()
                                    .w_full()
                                    .h(if has_messages { px(46.) } else { px(40.) })
                                    .px_4()
                                    .gap_2()
                                    .items_center()
                                    .flex_shrink_0()
                                    .when(has_messages, |bar| {
                                        bar.border_b_1().border_color(border)
                                    })
                                    .when(!self.sidebar_open, |bar| {
                                        bar.child(
                                            div()
                                                .id("canvas-reopen-sidebar")
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .size(px(28.))
                                                .rounded(px(8.))
                                                .cursor(CursorStyle::PointingHand)
                                                .text_color(status_fg)
                                                .hover(move |s| {
                                                    s.bg(status_hover).text_color(fg)
                                                })
                                                .child(
                                                    Icon::new(IconName::PanelLeft).size(px(15.)),
                                                )
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    |_, window, cx| {
                                                        window.prevent_default();
                                                        cx.stop_propagation();
                                                    },
                                                )
                                                .on_click(move |_, _, cx| {
                                                    cx.stop_propagation();
                                                    if let Some(shell) =
                                                        weak_sidebar_reopen.upgrade()
                                                    {
                                                        shell.update(cx, |this, cx| {
                                                            this.sidebar_open = true;
                                                            cx.notify();
                                                        });
                                                    }
                                                }),
                                        )
                                    })
                                    .when(has_messages, |bar| {
                                        bar.child(
                                            h_flex()
                                                .gap_2()
                                                .items_center()
                                                .min_w_0()
                                                .child(
                                                    Icon::new(IconName::Pencil)
                                                        .size(px(14.))
                                                        .text_color(status_fg)
                                                        .flex_shrink_0(),
                                                )
                                                .child(
                                                    div()
                                                        .id("canvas-breadcrumb-home")
                                                        .text_size(px(13.))
                                                        .text_color(status_fg)
                                                        .cursor(CursorStyle::PointingHand)
                                                        .hover(move |s| s.text_color(fg))
                                                        .child("Home")
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            |_, window, cx| {
                                                                window.prevent_default();
                                                                cx.stop_propagation();
                                                            },
                                                        )
                                                        .on_click(move |_, _, cx| {
                                                            cx.stop_propagation();
                                                            if let Some(shell) =
                                                                weak_home.upgrade()
                                                            {
                                                                shell.update(cx, |this, cx| {
                                                                    this.create_new_session(cx);
                                                                });
                                                            }
                                                        }),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(13.))
                                                        .text_color(status_fg)
                                                        .child("/"),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(13.))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(fg)
                                                        .max_w(px(320.))
                                                        .overflow_hidden()
                                                        .text_ellipsis()
                                                        .child(active_session_title),
                                                ),
                                        )
                                    })
                                    .child(
                                        div()
                                            .id("canvas-drag-spacer")
                                            .flex_1()
                                            .h_full()
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                |_, window, _| {
                                                    window.start_window_move();
                                                },
                                            )
                                            .on_double_click(|_, window, _| {
                                                window.zoom_window();
                                            }),
                                    )
                                    .child(
                                        div()
                                            .id("canvas-toggle-theme")
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .size(px(28.))
                                            .rounded(px(8.))
                                            .cursor(CursorStyle::PointingHand)
                                            .text_color(status_fg)
                                            .hover(move |s| s.bg(status_hover).text_color(fg))
                                            .child(Icon::new(theme_icon).size(px(14.5)))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                |_, window, cx| {
                                                    window.prevent_default();
                                                    cx.stop_propagation();
                                                },
                                            )
                                            .on_click(move |_, _, cx| {
                                                cx.stop_propagation();
                                                let next = if is_dark(cx) {
                                                    ThemeAppearance::Light
                                                } else {
                                                    ThemeAppearance::Dark
                                                };
                                                apply_appearance(next, cx);
                                                if let Some(shell) = weak_theme.upgrade() {
                                                    shell.update(cx, |this, cx| {
                                                        this.store.data_mut().settings.theme =
                                                            next;
                                                        this.save_store(cx);
                                                        cx.notify();
                                                    });
                                                }
                                            }),
                                    )
                                    .child(
                                        div()
                                            .id("canvas-open-settings")
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .size(px(28.))
                                            .rounded(px(8.))
                                            .cursor(CursorStyle::PointingHand)
                                            .text_color(status_fg)
                                            .hover(move |s| s.bg(status_hover).text_color(fg))
                                            .child(Icon::new(IconName::Settings).size(px(14.5)))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                |_, window, cx| {
                                                    window.prevent_default();
                                                    cx.stop_propagation();
                                                },
                                            )
                                            .on_click(move |_, _, cx| {
                                                cx.stop_propagation();
                                                if let Some(shell) = weak_settings.upgrade() {
                                                    shell.update(cx, |this, cx| {
                                                        this.screen = ActiveScreen::Settings;
                                                        cx.notify();
                                                    });
                                                }
                                            }),
                                    )
                                    .child(
                                        div()
                                            .id("canvas-toggle-inspector")
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .size(px(28.))
                                            .rounded(px(8.))
                                            .border_1()
                                            .border_color(border)
                                            .cursor(CursorStyle::PointingHand)
                                            .text_color(if inspector_open {
                                                fg
                                            } else {
                                                status_fg
                                            })
                                            .bg(if inspector_open {
                                                status_hover
                                            } else {
                                                bg
                                            })
                                            .hover(move |s| s.bg(active_bg).text_color(fg))
                                            .child(Icon::new(IconName::PanelRight).size(px(14.5)))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                |_, window, cx| {
                                                    window.prevent_default();
                                                    cx.stop_propagation();
                                                },
                                            )
                                            .on_click(move |_, _, cx| {
                                                cx.stop_propagation();
                                                if let Some(shell) =
                                                    weak_inspector_canvas.upgrade()
                                                {
                                                    shell.update(cx, |this, cx| {
                                                        this.inspector_open =
                                                            !this.inspector_open;
                                                        cx.notify();
                                                    });
                                                }
                                            }),
                                    )
                                    .child(
                                        h_flex()
                                            .ml_1()
                                            .pl_1p5()
                                            .gap_0p5()
                                            .items_center()
                                            .border_l_1()
                                            .border_color(border)
                                            .child(
                                                div()
                                                    .id("canvas-win-minimize")
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .size(px(24.))
                                                    .rounded(px(6.))
                                                    .cursor(CursorStyle::PointingHand)
                                                    .text_color(status_fg.opacity(0.65))
                                                    .hover(move |s| {
                                                        s.bg(status_hover).text_color(fg)
                                                    })
                                                    .child(
                                                        Icon::new(IconName::Minus).size(px(12.5)),
                                                    )
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        |_, window, cx| {
                                                            window.prevent_default();
                                                            cx.stop_propagation();
                                                        },
                                                    )
                                                    .on_click(|_, window, cx| {
                                                        cx.stop_propagation();
                                                        window.minimize_window();
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .id("canvas-win-maximize")
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .size(px(24.))
                                                    .rounded(px(6.))
                                                    .cursor(CursorStyle::PointingHand)
                                                    .text_color(status_fg.opacity(0.65))
                                                    .hover(move |s| {
                                                        s.bg(status_hover).text_color(fg)
                                                    })
                                                    .child(
                                                        Icon::new(if is_maximized {
                                                            IconName::Copy
                                                        } else {
                                                            IconName::Square
                                                        })
                                                        .size(px(11.)),
                                                    )
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        |_, window, cx| {
                                                            window.prevent_default();
                                                            cx.stop_propagation();
                                                        },
                                                    )
                                                    .on_click(|_, window, cx| {
                                                        cx.stop_propagation();
                                                        window.zoom_window();
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .id("canvas-win-close")
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .size(px(24.))
                                                    .rounded(px(6.))
                                                    .cursor(CursorStyle::PointingHand)
                                                    .text_color(status_fg.opacity(0.65))
                                                    .hover(move |s| {
                                                        s.bg(active_bg).text_color(fg)
                                                    })
                                                    .child(Icon::new(IconName::X).size(px(12.5)))
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        |_, window, cx| {
                                                            window.prevent_default();
                                                            cx.stop_propagation();
                                                        },
                                                    )
                                                    .on_click(|_, window, cx| {
                                                        cx.stop_propagation();
                                                        window.remove_window();
                                                    }),
                                            ),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .items_stretch()
                                    .flex_1()
                                    .min_h_0()
                                    .w_full()
                                    .child(self.chat.clone()),
                            ),
                    )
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

#[cfg(test)]
mod provider_catalog_tests {
    use super::*;
    use openagent_protocol::EffortLevel;

    fn test_provider(id: &str, name: &str, base_url: &str) -> ProviderConnection {
        ProviderConnection {
            id: ProviderId::new(id),
            name: name.to_owned(),
            base_url: base_url.to_owned(),
            api_kind: ApiKind::OpenAiChatCompletions,
            provider_preset: None,
            auth_header_mode: AuthHeaderMode::Bearer,
            enabled: true,
            has_api_key: false,
            masked_api_key: None,
            credential_source: CredentialSource::None,
        }
    }

    fn test_model(id: &str, provider: &str) -> ModelConfig {
        ModelConfig {
            id: id.to_owned(),
            name: id.to_owned(),
            provider: provider.to_owned(),
            provider_id: ProviderId::new(provider),
            context_length: Some(128_000),
            max_output_tokens: None,
            context_limit_override: None,
            capabilities: ModelCapabilities::default(),
            pricing: None,
            is_favorite: false,
        }
    }

    fn test_session(id: &str, model: &str) -> Session {
        Session {
            id: SessionId::new(id),
            title: id.to_owned(),
            workspace_id: None,
            workspace_path: None,
            branch: None,
            env: ExecutionEnv::Local,
            model: model.to_owned(),
            provider_id: None,
            permission_mode: PermissionMode::default(),
            effort: EffortLevel::default(),
            pinned: false,
            archived: false,
            updated_at: 0,
            total_tokens: 0,
            total_cost_usd: 0.0,
            plan: Vec::new(),
            last_state: AgentExecutionState::Idle,
            usage: SessionUsage::default(),
            runs: Vec::new(),
            applied_run_ids: Vec::new(),
            subagents: Vec::new(),
        }
    }

    #[test]
    fn merge_provider_models_preserves_other_providers() {
        let openrouter = test_provider("prov-or", "OpenRouter", "https://openrouter.ai/api/v1");
        let bifrost = test_provider("prov-bf", "Bifrost", "http://localhost:8080/v1");
        let mut catalog = vec![
            test_model("deepseek/r1", "OpenRouter"),
            test_model("old-model", "OpenRouter"),
            test_model("gpt-4o", "Bifrost"),
        ];

        let loaded = merge_provider_models(
            &mut catalog,
            &openrouter,
            false,
            vec![test_model("deepseek/v3", "OpenRouter")],
        );

        assert_eq!(loaded, 1);
        assert_eq!(catalog.len(), 2);
        assert!(
            catalog
                .iter()
                .any(|m| m.id == "gpt-4o" && m.provider == bifrost.name)
        );
        assert!(
            catalog
                .iter()
                .any(|m| m.id == "deepseek/v3" && m.provider == openrouter.name)
        );
        assert!(!catalog.iter().any(|m| m.id == "old-model"));
    }

    #[test]
    fn merge_provider_models_same_name_preserves_distinct_ids() {
        let p1 = test_provider("prov-1", "Gateway", "https://one.example/v1");
        let mut catalog = vec![
            test_model("model-a", "Gateway"),
            test_model("model-b", "Gateway"),
        ];

        merge_provider_models(
            &mut catalog,
            &p1,
            true,
            vec![test_model("model-a", "Gateway")],
        );

        assert_eq!(catalog.len(), 2);
        assert!(catalog.iter().any(|m| m.id == "model-a"));
        assert!(catalog.iter().any(|m| m.id == "model-b"));
    }

    #[test]
    fn prune_models_removes_deleted_provider_and_counts_affected_sessions() {
        let openrouter = test_provider("prov-or", "OpenRouter", "https://openrouter.ai/api/v1");
        let mut catalog = vec![
            test_model("deepseek/r1", "OpenRouter"),
            test_model("shared-model", "OpenRouter"),
            test_model("shared-model", "Bifrost"),
            test_model("gpt-4o", "Bifrost"),
        ];
        let sessions = vec![
            test_session("s1", "deepseek/r1"),
            test_session("s2", "shared-model"),
            test_session("s3", ""),
            test_session("s4", "gpt-4o"),
        ];

        let summary = prune_models_for_deleted_provider(
            &mut catalog,
            &openrouter,
            false,
            &sessions,
            "deepseek/r1",
        );

        assert_eq!(summary.removed_models, 2);
        assert!(summary.default_orphaned);
        assert_eq!(summary.affected_sessions, 2);
        assert_eq!(catalog.len(), 2);
        assert!(catalog.iter().all(|m| m.provider == "Bifrost"));
    }

    #[test]
    fn prune_models_keeps_same_name_provider_entries() {
        let p1 = test_provider("prov-1", "Gateway", "https://one.example/v1");
        let mut catalog = vec![
            test_model("id-keyed", "prov-1"),
            test_model("shared-name-model", "Gateway"),
        ];
        let sessions = vec![test_session("s1", "id-keyed")];

        let summary = prune_models_for_deleted_provider(
            &mut catalog,
            &p1,
            true,
            &sessions,
            "shared-name-model",
        );

        assert_eq!(summary.removed_models, 1);
        assert!(!summary.default_orphaned);
        assert_eq!(summary.affected_sessions, 1);
        assert_eq!(catalog.len(), 1);
        assert_eq!(catalog[0].id, "shared-name-model");
    }

    #[test]
    fn resolve_model_falls_back_when_removed_from_catalog() {
        let catalog = vec![test_model("gpt-4o", "Bifrost")];

        assert_eq!(
            resolve_model_with_fallback(&catalog, "deepseek/r1", "gpt-4o"),
            "gpt-4o"
        );
        assert_eq!(
            resolve_model_with_fallback(&catalog, "deepseek/r1", "removed-default"),
            "gpt-4o"
        );
        assert_eq!(
            resolve_model_with_fallback(&[], "manual-model", "default-model"),
            "manual-model"
        );
        assert_eq!(
            resolve_model_with_fallback(&catalog, "gpt-4o", "other"),
            "gpt-4o"
        );
    }

    #[test]
    fn resolve_provider_matches_model_owner_not_first_provider() {
        let providers = vec![
            test_provider("prov-bf", "Bifrost", "http://localhost:8080/v1"),
            test_provider("prov-or", "OpenRouter", "https://openrouter.ai/api/v1"),
        ];
        let catalog = vec![
            test_model("gpt-4o", "Bifrost"),
            test_model("deepseek/r1", "OpenRouter"),
        ];

        let resolved = resolve_provider_for_model(&providers, &catalog, "deepseek/r1", None);
        assert!(resolved.is_some());
        if let Some(resolved) = resolved {
            assert_eq!(resolved.provider.id.as_str(), "prov-or");
            assert!(resolved.fallback_notice.is_none());
        }
    }

    #[test]
    fn resolve_provider_prefers_session_binding_and_skips_disabled() {
        let mut disabled = test_provider("prov-dis", "Disabled", "http://127.0.0.1:9999/v1");
        disabled.enabled = false;
        let bf = test_provider("prov-bf", "Bifrost", "http://127.0.0.1:8080/v1");
        let or = test_provider("prov-or", "OpenRouter", "https://openrouter.ai/api/v1");
        let providers = vec![disabled, bf, or];
        let mut m_bf = test_model("shared", "Bifrost");
        m_bf.provider_id = ProviderId::new("prov-bf");
        let mut m_or = test_model("shared", "OpenRouter");
        m_or.provider_id = ProviderId::new("prov-or");
        let catalog = vec![m_bf, m_or];

        let pinned = resolve_provider_for_model(
            &providers,
            &catalog,
            "shared",
            Some(&ProviderId::new("prov-or")),
        );
        assert_eq!(
            pinned.as_ref().map(|r| r.provider.id.as_str()),
            Some("prov-or")
        );
        assert!(pinned.is_some_and(|r| r.fallback_notice.is_none()));

        let fallback = resolve_provider_for_model(
            &providers,
            &catalog,
            "unknown-model",
            Some(&ProviderId::new("prov-dis")),
        );
        assert_eq!(
            fallback.as_ref().map(|r| r.provider.id.as_str()),
            Some("prov-bf")
        );
    }

    #[test]
    fn resolve_provider_falls_back_with_notice_when_owner_missing() {
        let providers = vec![test_provider(
            "prov-bf",
            "Bifrost",
            "http://localhost:8080/v1",
        )];
        let catalog = vec![test_model("deepseek/r1", "OpenRouter")];

        let resolved = resolve_provider_for_model(&providers, &catalog, "deepseek/r1", None);
        assert!(resolved.is_some());
        if let Some(resolved) = resolved {
            assert_eq!(resolved.provider.id.as_str(), "prov-bf");
            assert!(resolved.fallback_notice.is_some());
            if let Some(notice) = resolved.fallback_notice {
                assert!(notice.contains("OpenRouter"));
                assert!(notice.contains("deepseek/r1"));
                assert!(notice.contains("Bifrost"));
            }
        }
    }

    #[test]
    fn resolve_provider_prefers_valid_entry_over_stale_duplicate() {
        let providers = vec![test_provider(
            "prov-bf",
            "Bifrost",
            "http://localhost:8080/v1",
        )];
        let catalog = vec![
            test_model("shared-model", "DeletedProvider"),
            test_model("shared-model", "Bifrost"),
        ];

        let resolved = resolve_provider_for_model(&providers, &catalog, "shared-model", None);
        assert!(resolved.is_some());
        if let Some(resolved) = resolved {
            assert_eq!(resolved.provider.id.as_str(), "prov-bf");
            assert!(resolved.fallback_notice.is_none());
        }
    }
}
