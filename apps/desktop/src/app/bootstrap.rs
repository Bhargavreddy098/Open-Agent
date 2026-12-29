//! Desktop shell startup initialization and local persistence helpers.

use super::run_state::RunCoordinator;
use super::shutdown::StoreWriter;
use super::startup::{
    check_session_transcript_on_startup, default_automations, open_sqlite_authority_with_writer,
};
use super::{ActiveScreen, OpenAgentShell};
use crate::dialogs::palette::CommandPaletteView;
use gpui_kit::{AppContext as _, Context, Window};
use openagent_feature_chat::ChatWorkspaceView;
use openagent_feature_inspector::InspectorViewPanel;
use openagent_feature_settings::SettingsView;
use openagent_feature_workspace::SidebarView;
use openagent_protocol::policy::PolicyGeneration;
use openagent_protocol::{
    AgentExecutionState, ChatMessage, ContextMetrics, MotionPreference, SessionId,
};
use openagent_runtime::{
    GatewayRuntimeConfig, GatewayRuntimeHandle, LocalStore, McpConnectionPool, SecretStore,
    load_dev_env_file, new_id, read_git_status_full, resolve_host_bash,
};
use openagent_theme::{apply_appearance, set_motion_preference};
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::{Arc, Mutex};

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
        let (sqlite_writer_raw, sqlite_store, sqlite_mutating_blocked, sqlite_integrity_failed) =
            open_sqlite_authority_with_writer(
                &store.data_dir().join("openagent.sqlite"),
                &mut startup_warnings,
            );
        let sqlite_writer = sqlite_writer_raw.map(|w| Arc::new(Mutex::new(Some(w))));
        let execution_mode = openagent_runtime::ExecutionMode::from_env();
        let gateway_handle = match GatewayRuntimeHandle::start(GatewayRuntimeConfig {
            execution_mode,
            ..GatewayRuntimeConfig::default()
        }) {
            Ok(handle) => Some(handle),
            Err(err) => {
                startup_warnings.push(format!("Gateway runtime failed to start: {err}"));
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

        Self::wire_palette_callbacks(&palette, &weak, cx);
        Self::wire_sidebar_callbacks(&sidebar, &weak, cx);
        Self::wire_chat_callbacks(&chat, &weak, cx);
        Self::wire_inspector_callbacks(&inspector, &weak, cx);
        Self::wire_settings_callbacks(&settings_view, &weak, cx);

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

        let initial_policy = PolicyGeneration::initial();
        let mut run_coord = RunCoordinator::new(
            openagent_runtime::gateway::handle::PolicyEpochHandle::new(initial_policy),
            Arc::new(AtomicU64::new(initial_policy.value())),
        );
        run_coord.execution_state = initial_state;

        let mut this = Self {
            store,
            sqlite_writer,
            sqlite_store,
            sqlite_mutating_blocked,
            gateway_handle,
            store_writer: StoreWriter::new(),
            shutting_down: AtomicBool::new(false),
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
            context_metrics: ContextMetrics::default(),
            store_notice: None,
            palette_open: false,
            run_coord,
            background_jobs: Vec::new(),
            cached_write_lease_owner: None,
            cached_write_lease_ws: None,
            lease_refresh_in_flight: false,
            cached_transcript_raw: None,
            transcript_refresh_in_flight: None,
            cached_workspace_instructions: None,
            instructions_refresh_in_flight: None,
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
        this.sync_managed_gateway_on_startup(cx);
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

    pub(super) fn report_store_error(&mut self, err: String, cx: &mut Context<Self>) {
        eprintln!("[store] {err}");
        self.store_notice = Some((err, true));
        cx.notify();
    }

    pub(super) fn report_notice(&mut self, msg: String, cx: &mut Context<Self>) {
        self.store_notice = Some((msg, false));
        cx.notify();
    }

    /// Records the active workspace as trusted in the persisted trust store.
    ///
    /// The trust ceiling in the policy resolver reads this record on the next
    /// run; the chat banner clears through `sync_views`.
    pub(super) fn trust_active_workspace(&mut self, cx: &mut Context<Self>) {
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

    pub(crate) fn save_store(&mut self, cx: &mut Context<Self>) -> bool {
        let store = &self.store;
        match self.store_writer.write_with(|| store.save()) {
            Ok(true) => true,
            Ok(false) => false,
            Err(err) => {
                self.report_store_error(format!("Failed to save local store: {err}"), cx);
                false
            }
        }
    }

    pub(super) fn persist_messages(
        &mut self,
        session_id: &SessionId,
        messages: Vec<ChatMessage>,
        cx: &mut Context<Self>,
    ) -> bool {
        let store = &mut self.store;
        match self
            .store_writer
            .write_with(|| store.set_messages(session_id.as_str(), messages))
        {
            Ok(true) => true,
            Ok(false) => false,
            Err(err) => {
                self.report_store_error(format!("Failed to save session messages: {err}"), cx);
                false
            }
        }
    }
}
