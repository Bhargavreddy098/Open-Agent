use openagent_protocol::policy::WorkspaceTrust;
use openagent_protocol::{
    AppSettings, AutomationTask, ChatMessage, HookConfig, InstalledPlugin, McpServerConfig,
    ModelConfig, PluginPermissionPolicy, ProviderConnection, Session, SessionCheckpoint,
    UsageSummary, Workspace,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Complete persisted application snapshot (never contains raw API keys).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersistedData {
    /// Global application settings.
    #[serde(default)]
    pub settings: AppSettings,
    /// Saved project workspaces.
    #[serde(default)]
    pub workspaces: Vec<Workspace>,
    /// Saved conversation sessions.
    #[serde(default)]
    pub sessions: Vec<Session>,
    /// Transcript messages keyed by session ID string.
    #[serde(default)]
    pub messages: BTreeMap<String, Vec<ChatMessage>>,
    /// Provider connection metadata (keys live exclusively in [`crate::SecretStore`]).
    #[serde(default)]
    pub providers: Vec<ProviderConnection>,
    /// Cached model definitions discovered from providers.
    #[serde(default)]
    pub models: Vec<ModelConfig>,
    /// Persistent permission allow patterns (e.g. `bash:cargo*`).
    #[serde(default)]
    pub allow_rules: Vec<String>,
    /// Persistent permission deny patterns (e.g. `bash:rm*`).
    ///
    /// Explicit deny rules always win over allow rules, session grants, and
    /// Bypass mode in the policy resolver.
    #[serde(default)]
    pub deny_rules: Vec<String>,
    /// Aggregate usage counters.
    #[serde(default)]
    pub usage: UsageSummary,
    /// Configured MCP server connections.
    #[serde(default)]
    pub mcp_servers: Vec<McpServerConfig>,
    /// Skill IDs explicitly disabled by the user.
    #[serde(default)]
    pub disabled_skills: Vec<String>,
    /// Skill IDs actively injected into agent prompts.
    #[serde(default)]
    pub active_skills: Vec<String>,
    /// Configured lifecycle shell hooks.
    #[serde(default)]
    pub hooks: Vec<HookConfig>,
    /// Installed plugin records managed under `<data_dir>/plugins/`.
    #[serde(default)]
    pub installed_plugins: Vec<InstalledPlugin>,
    /// Per-plugin permission policies keyed by plugin ID.
    #[serde(default)]
    pub plugin_permissions: BTreeMap<String, PluginPermissionPolicy>,
    /// Saved session checkpoints for rollback and recovery.
    #[serde(default)]
    pub checkpoints: Vec<SessionCheckpoint>,
    /// Saved workspace automation tasks.
    #[serde(default)]
    pub automations: Vec<AutomationTask>,
    /// Workspace trust records keyed by normalized absolute workspace path.
    ///
    /// Managed through [`crate::trust`]; a missing key means untrusted (fail
    /// closed). Records carry only level, grant time, and an optional note —
    /// never secrets.
    #[serde(default)]
    pub workspace_trust: BTreeMap<String, WorkspaceTrust>,
    /// Trusted instruction bundles keyed by session ID string, current bundle
    /// plus bounded version history.
    ///
    /// Managed through [`crate::instructions`]. A stored bundle is hash
    /// verified on deserialization, so a tampered entry fails the store load
    /// closed with a startup warning instead of being used.
    #[serde(default)]
    pub instruction_bundles: BTreeMap<String, crate::instructions::SessionBundles>,
}
