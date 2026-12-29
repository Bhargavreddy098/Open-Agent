//! Turn configuration, extension snapshots, and streamed tool call accumulator.

use super::DEFAULT_CONTEXT_WINDOW_LIMIT;
use crate::db::SqliteWriterHandle;
use crate::mcp::McpConnectionPool;
use crate::store::default_data_dir;
use openagent_protocol::policy::{PolicyGeneration, WorkspaceTrust};
use openagent_protocol::{
    AuthHeaderMode, FreehandConfig, HookConfig, McpServerConfig, McpServerStatus, PermissionMode,
    PluginPermissionPolicy, SessionId, SessionUsage, SkillInfo,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

/// Collision-safe identity key for a single tool execution inside a run.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ToolExecutionKey {
    /// Owning run identifier.
    pub run_id: String,
    /// Execution scope: `"main"` for the root agent or the exact subagent identifier.
    pub agent_scope: String,
    /// Monotonic 1-based logical turn counter per `(run_id, agent_scope)`.
    pub logical_turn_id: u64,
    /// Provider-supplied or synthesized tool call identifier within the turn.
    pub tool_call_id: String,
}

/// Configuration for one FREEHAND turn.
#[derive(Clone)]
pub struct FreehandTurnConfig {
    /// Owning session identifier.
    pub session_id: SessionId,
    /// Host project working directory.
    pub workspace_root: PathBuf,
    /// Provider base URL.
    pub base_url: String,
    /// Optional provider API key.
    pub api_key: Option<String>,
    /// Auth header mode.
    pub auth_mode: AuthHeaderMode,
    /// Model identifier.
    pub model: String,
    /// Maximum retry attempts for transient errors.
    pub max_retries: u32,
    /// Active permission approval mode.
    pub permission_mode: PermissionMode,
    /// Whether Full Access (bypass) permission mode is enabled.
    pub bypass_enabled: bool,
    /// Persistent allow rules loaded from local store.
    pub persistent_rules: Vec<String>,
    /// Persistent deny rules loaded from local store. Explicit deny rules win
    /// over allow rules, session grants, and Bypass mode.
    pub deny_rules: Vec<String>,
    /// Session-scoped allowed tool names.
    pub session_allowed: BTreeSet<String>,
    /// Workspace trust ceiling resolved from the persisted trust store
    /// (`openagent_runtime::trust`). A missing record resolves to `Untrusted`,
    /// so the resolver denies host execution for unrecorded workspaces.
    pub workspace_trust: WorkspaceTrust,
    /// Policy generation pinned for this run by the shell; `None` means the run
    /// pins the generation it resolves at run start.
    pub pinned_policy_generation: Option<PolicyGeneration>,
    /// Shared live policy generation the shell bumps whenever workspace trust or
    /// policy settings change. When its value differs from the pinned
    /// generation, the run is revoked at the next boundary or approval.
    pub live_policy_generation: Option<Arc<AtomicU64>>,
    /// FREEHAND budget, pricing, and execution configuration.
    pub freehand: FreehandConfig,
    /// Optional override for the session directory.
    pub session_dir: Option<PathBuf>,
    /// Initial user prompt used when creating a fresh transcript.
    pub user_prompt: String,
    /// Optional initial provider-native transcript override.
    pub initial_transcript: Option<Vec<Value>>,
    /// Optional pre-built memory and skills context injected as a separate system message.
    pub memory_context: Option<String>,
    /// Raw workspace instruction text (for example `AGENTS.md` content), kept
    /// separate from `memory_context` so the trusted instruction bundle can
    /// label it with the workspace trust level.
    pub workspace_instructions: Option<String>,
    /// Cumulative session usage from prior runs in this session.
    pub initial_session_usage: SessionUsage,
    /// Optional unique run identifier; generated via `new_id("run")` when `None`.
    pub run_id: Option<String>,
    /// Active model context window size in tokens (`0` defaults to `128_000`).
    pub context_window_limit: u64,
    /// Optional root data directory used to place isolated subagent git worktrees.
    pub data_dir: Option<PathBuf>,
    /// Optional active extension snapshot (MCP servers/pool, skills, hooks, plugin permissions).
    pub extensions: Option<FreehandExtensions>,
    /// Optional shared `SQLite` writer actor handle for workspace write leases and
    /// durable tool/MCP attempt records.
    pub sqlite_store: Option<SqliteWriterHandle>,
    /// Boot identifier used when acquiring workspace write leases; defaults to
    /// `"default-boot"` when `None`.
    pub boot_id: Option<String>,
    /// Optional unified Model Provider Gateway configuration (`ApiKind`,
    /// stable `ProviderId`, capabilities, per-model pricing, `GatewaySettings`,
    /// fallback chain, and continuation state). When `None`, defaults to legacy
    /// `OpenAI` Chat Completions behavior.
    pub gateway: Option<crate::gateway::transport::GatewayExecutionConfig>,
    /// Optional managed async gateway runtime handle (default `None` in legacy mode).
    pub gateway_handle: Option<crate::gateway::handle::GatewayRuntimeHandle>,
    /// Optional shared policy-epoch gate coordinating generation bumps with cancellation.
    pub policy_epoch: Option<crate::gateway::handle::PolicyEpochHandle>,
    /// Execution stack mode snapshotted once per run (defaults to unified).
    pub execution_mode: crate::gateway::handle::ExecutionMode,
}

impl std::fmt::Debug for FreehandTurnConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut dbg = f.debug_struct("FreehandTurnConfig");
        dbg.field("session_id", &self.session_id)
            .field("workspace_root", &self.workspace_root)
            .field("base_url", &self.base_url)
            .field("api_key", &self.api_key.as_ref().map(|_| "[REDACTED]"))
            .field("auth_mode", &self.auth_mode)
            .field("model", &self.model)
            .field("max_retries", &self.max_retries)
            .field("permission_mode", &self.permission_mode)
            .field("bypass_enabled", &self.bypass_enabled)
            .field("persistent_rules", &self.persistent_rules)
            .field("deny_rules", &self.deny_rules)
            .field("session_allowed", &self.session_allowed)
            .field("workspace_trust", &self.workspace_trust)
            .field("pinned_policy_generation", &self.pinned_policy_generation)
            .field(
                "live_policy_generation",
                &self.live_policy_generation.is_some(),
            )
            .field("freehand", &self.freehand)
            .field("session_dir", &self.session_dir)
            .field("user_prompt", &self.user_prompt)
            .field("initial_transcript", &self.initial_transcript.is_some())
            .field("memory_context", &self.memory_context.is_some())
            .field(
                "workspace_instructions",
                &self.workspace_instructions.is_some(),
            )
            .field("initial_session_usage", &self.initial_session_usage)
            .field("run_id", &self.run_id)
            .field("context_window_limit", &self.context_window_limit)
            .field("data_dir", &self.data_dir)
            .field("extensions", &self.extensions)
            .field("sqlite_store", &self.sqlite_store.is_some())
            .field("boot_id", &self.boot_id)
            .field(
                "gateway",
                &self.gateway.as_ref().map(|g| g.api_kind.as_str()),
            )
            .field("gateway_handle", &self.gateway_handle.is_some())
            .field("policy_epoch", &self.policy_epoch.is_some())
            .field("execution_mode", &self.execution_mode)
            .finish()
    }
}

/// Snapshot of plugins, MCP servers, skills, hooks, and secrets passed into one Freehand turn.
#[derive(Clone, Default)]
pub struct FreehandExtensions {
    /// Configured MCP servers (enabled ones are callable).
    pub mcp_servers: Vec<McpServerConfig>,
    /// Live MCP server status snapshots containing discovered tool schemas.
    pub mcp_statuses: Vec<McpServerStatus>,
    /// Shared persistent connection pool for stdio and Streamable HTTP MCP calls.
    pub mcp_pool: Option<Arc<McpConnectionPool>>,
    /// Immutable secret snapshot used for credential injection and error redaction.
    pub secret_snapshot: BTreeMap<String, String>,
    /// Discovered Agent Skills available for on-demand `load_skill` loading.
    pub skills: Vec<SkillInfo>,
    /// Configured lifecycle shell hooks (`PreToolUse`, `PostToolUse`, `OnTurnEnd`).
    pub hooks: Vec<HookConfig>,
    /// Per-plugin permission policies keyed by plugin ID.
    pub plugin_permissions: BTreeMap<String, PluginPermissionPolicy>,
}

impl std::fmt::Debug for FreehandExtensions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FreehandExtensions")
            .field("mcp_servers", &self.mcp_servers.len())
            .field("mcp_statuses", &self.mcp_statuses.len())
            .field("mcp_pool", &self.mcp_pool.is_some())
            .field("secret_count", &self.secret_snapshot.len())
            .field("skills", &self.skills.len())
            .field("hooks", &self.hooks.len())
            .field("plugin_permissions", &self.plugin_permissions.len())
            .finish()
    }
}

impl FreehandTurnConfig {
    pub(super) fn resolved_session_dir(&self) -> PathBuf {
        self.session_dir.clone().unwrap_or_else(|| {
            default_data_dir()
                .join("freehand")
                .join(self.session_id.as_str())
        })
    }

    pub(super) fn resolved_context_window_limit(&self) -> u64 {
        if self.context_window_limit == 0 {
            DEFAULT_CONTEXT_WINDOW_LIMIT
        } else {
            self.context_window_limit
        }
    }

    pub(super) fn resolved_worktree_base(&self, session_dir: &Path) -> PathBuf {
        if let Some(data_dir) = &self.data_dir {
            data_dir.join("worktrees").join(self.session_id.as_str())
        } else {
            session_dir.join("worktrees")
        }
    }
}

#[derive(Default)]
pub(super) struct StreamedToolCall {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) arguments: String,
    pub(super) raw_arguments: Option<String>,
    pub(super) thought_signature: Option<String>,
    pub(super) item_id: Option<String>,
}
