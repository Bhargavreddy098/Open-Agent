//! Shared protocol contracts and domain types for openagent.
//!
//! This crate sits at Layer 1 of the workspace DAG and has zero UI or transport
//! dependencies. All identifiers use typed newtypes and secrets redact their
//! contents in [`std::fmt::Debug`].

mod extensions;
mod ids;
mod models;
mod settings;
mod stream;

pub mod policy;

pub use extensions::{
    CredentialSpec, InstalledPlugin, OpenAiMarketplaceEntry, PluginCatalogEntry, PluginManifest,
    PluginMcpSpec, PluginPermissionPolicy, PluginSource, PrerequisiteStatus, SkillMode,
    ToolApprovalDefault,
};

pub use ids::{
    AutomationId, CheckpointId, HookId, MessageId, PermissionId, ProviderId, SessionId, SubagentId,
    ToolCallId, WorkspaceId,
};
pub use models::{
    AppBootstrap, AuthHeaderMode, AutomationKind, AutomationTask, BearerToken, BuiltinToolInfo,
    ChatMessage, ContextMetrics, ExecutionEnv, FileNode, GitCommitInfo, GitFileStatus,
    GitInspectorSnapshot, GitStatusInfo, GitWorktreeInfo, HookConfig, HookExecutionRecord,
    HookTrigger, MAX_APPLIED_RUN_IDS, MAX_SESSION_RUNS, MAX_SESSION_SUBAGENTS, McpConnectionState,
    McpServerConfig, McpServerStatus, McpToolInfo, McpTransportKind, MessageRole, ModelConfig,
    PermissionDecision, PermissionRequest, PlanStatus, PlanStep, ProviderConnection,
    ProviderSaveRequest, RunUsage, Session, SessionCheckpoint, SessionUsage, SkillInfo,
    SubagentMode, SubagentRecord, SubagentStatus, ToolCallCategory, ToolCallRecord, ToolStatus,
    UsageSummary, Workspace,
};
pub use settings::{
    AppSettings, ContextManagementConfig, DiffViewMode, EffortLevel, FreehandConfig,
    GatewaySettings, HarnessMode, InspectorView, PermissionMode, SettingsSection, ThemeAppearance,
};
pub use stream::{AgentExecutionState, StreamEvent, StreamEventKind, parse_sse_line};
