//! Top-level application shell composing openagent feature crates with the
//! standalone `openagent-runtime` (OS keychain secrets, local persistence, SSE streaming,
//! workspace tools, and interactive permission approvals).

mod automations;
mod bootstrap;
mod catalog;
mod chat_wiring;
mod checkpoints;
mod events;
mod header;
mod inspector_wiring;
mod mcp;
mod palette;
mod providers;
mod render;
mod run_state;
mod sessions;
mod settings_wiring;
mod shutdown;
mod startup;
mod status_bar;
mod sync;
#[cfg(test)]
mod tests;
mod turn;
mod wiring;
mod workspace;

use crate::dialogs::palette::CommandPaletteView;
use gpui_kit::{Entity, actions};
use openagent_feature_chat::ChatWorkspaceView;
use openagent_feature_inspector::InspectorViewPanel;
use openagent_feature_settings::SettingsView;
use openagent_feature_workspace::SidebarView;
use openagent_protocol::{
    ChatMessage, ContextMetrics, McpServerStatus, OpenAiMarketplaceEntry, PlanStep,
    PluginCatalogEntry, PrerequisiteStatus, SessionId, SkillInfo, SubagentRecord, WorkspaceId,
};
use openagent_runtime::db::{SqliteWriter, SqliteWriterHandle};
use openagent_runtime::{
    CancelHandle, GatewayRuntimeHandle, LocalStore, McpConnectionPool, SecretStore,
};
use run_state::RunCoordinator;
use shutdown::{
    ShutdownConfig, ShutdownResources, StoreWriter, execute_ordered_shutdown,
    retain_sqlite_writer_on_timeout,
};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{self, Receiver, Sender};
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
const AUTOMATION_TIMEOUT_SECS: u64 = 600;
const AUTOMATION_OUTPUT_CAP_BYTES: usize = 256 * 1024;
const AUTOMATION_NOTICE_MAX_CHARS: usize = 140;
const AUTOMATION_SUMMARY_MAX_CHARS: usize = 2_000;
const WORKER_DONE_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ActiveScreen {
    Workspace,
    Settings,
}

struct BackgroundJob {
    cancel: CancelHandle,
    done: Receiver<()>,
}

/// Root workspace view coordinating the title bar, sidebar, chat canvas,
/// right inspector hub, settings screen, and local agent runtime.
pub struct OpenAgentShell {
    pub(crate) store: LocalStore,
    sqlite_writer: Option<Arc<Mutex<Option<SqliteWriter>>>>,
    sqlite_store: Option<SqliteWriterHandle>,
    sqlite_mutating_blocked: Option<String>,
    gateway_handle: Option<GatewayRuntimeHandle>,
    store_writer: StoreWriter,
    pub(crate) shutting_down: AtomicBool,
    boot_id: String,
    pub(crate) secrets: SecretStore,
    rg_available: bool,
    shell_label: String,
    screen: ActiveScreen,
    sidebar_open: bool,
    inspector_open: bool,
    active_workspace_id: Option<WorkspaceId>,
    pub(crate) active_session_id: Option<SessionId>,
    active_workspace_name: String,
    active_branch: Option<String>,
    changed_files: usize,
    active_messages: Vec<ChatMessage>,
    active_plan: Vec<PlanStep>,
    active_subagents: Vec<SubagentRecord>,
    pub(crate) mcp_statuses: Vec<McpServerStatus>,
    pub(crate) mcp_pool: Arc<McpConnectionPool>,
    pub(crate) discovered_skills: Vec<SkillInfo>,
    pub(crate) catalog_entries: Vec<PluginCatalogEntry>,
    pub(crate) openai_marketplace_entries: Vec<OpenAiMarketplaceEntry>,
    pub(crate) plugin_prereqs: std::collections::BTreeMap<String, PrerequisiteStatus>,
    context_metrics: ContextMetrics,
    store_notice: Option<(String, bool)>,
    palette_open: bool,
    pub(crate) run_coord: RunCoordinator,
    background_jobs: Vec<BackgroundJob>,
    cached_write_lease_owner: Option<String>,
    cached_write_lease_ws: Option<String>,
    lease_refresh_in_flight: bool,
    cached_transcript_raw: Option<(SessionId, Option<String>)>,
    transcript_refresh_in_flight: Option<SessionId>,
    cached_workspace_instructions: Option<(PathBuf, Option<String>)>,
    instructions_refresh_in_flight: Option<PathBuf>,
    sidebar: Entity<SidebarView>,
    chat: Entity<ChatWorkspaceView>,
    inspector: Entity<InspectorViewPanel>,
    pub(crate) settings_view: Entity<SettingsView>,
    palette: Entity<CommandPaletteView>,
}

impl OpenAgentShell {
    pub(super) fn register_background_job(&mut self) -> (CancelHandle, Sender<()>) {
        self.background_jobs
            .retain(|job| matches!(job.done.try_recv(), Err(mpsc::TryRecvError::Empty)));
        let cancel = CancelHandle::new();
        let (done_tx, done_rx) = mpsc::channel();
        self.background_jobs.push(BackgroundJob {
            cancel: cancel.clone(),
            done: done_rx,
        });
        (cancel, done_tx)
    }

    pub(crate) fn ordered_shutdown(&mut self) {
        let session_workers = self.run_coord.drain_all_workers();
        let in_flight_waits = self.run_coord.drain_in_flight_waits();
        let background_jobs = std::mem::take(&mut self.background_jobs);
        let report = execute_ordered_shutdown(
            ShutdownResources {
                shutting_down: &self.shutting_down,
                active_run: self.run_coord.active_run.as_mut(),
                pending_permission_request: &mut self.run_coord.pending_permission_request,
                active_bridge: self.run_coord.active_bridge.as_ref(),
                session_workers,
                in_flight_waits,
                background_jobs,
                mcp_pool: &self.mcp_pool,
                store_writer: &self.store_writer,
                sqlite_writer: self.sqlite_writer.as_ref(),
                gateway_handle: self.gateway_handle.as_ref(),
            },
            ShutdownConfig::default(),
        );
        if let Some(retained) = report.retained_sqlite {
            retain_sqlite_writer_on_timeout(retained);
        }
    }
}

impl Drop for OpenAgentShell {
    fn drop(&mut self) {
        self.ordered_shutdown();
    }
}
