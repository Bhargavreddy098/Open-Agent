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
mod sessions;
mod settings_wiring;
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
use openagent_protocol::policy::PolicyGeneration;
use openagent_protocol::{
    AgentExecutionState, ChatMessage, ContextMetrics, HookExecutionRecord, McpServerStatus,
    OpenAiMarketplaceEntry, PermissionDecision, PermissionResponse, PlanStep, PluginCatalogEntry,
    PrerequisiteStatus, SessionId, SkillInfo, SubagentRecord, WorkspaceId,
};
use openagent_runtime::db::SqliteStore;
use openagent_runtime::{LocalStore, McpConnectionPool, SecretStore};
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ActiveScreen {
    Workspace,
    Settings,
}

/// Root workspace view coordinating the title bar, sidebar, chat canvas,
/// right inspector hub, settings screen, and local agent runtime.
pub struct OpenAgentShell {
    pub(crate) store: LocalStore,
    sqlite_store: Option<Arc<Mutex<SqliteStore>>>,
    boot_id: String,
    pub(crate) secrets: SecretStore,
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
    pub(crate) mcp_statuses: Vec<McpServerStatus>,
    pub(crate) mcp_pool: Arc<McpConnectionPool>,
    pub(crate) discovered_skills: Vec<SkillInfo>,
    pub(crate) catalog_entries: Vec<PluginCatalogEntry>,
    pub(crate) openai_marketplace_entries: Vec<OpenAiMarketplaceEntry>,
    pub(crate) plugin_prereqs: std::collections::BTreeMap<String, PrerequisiteStatus>,
    pub(crate) recent_hooks: Vec<HookExecutionRecord>,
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
    pub(crate) settings_view: Entity<SettingsView>,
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
