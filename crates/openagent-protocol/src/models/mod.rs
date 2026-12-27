//! Domain data models serialized between the openagent server and GPUI frontend.

mod auth;
mod automation;
mod git;
mod mcp;
mod provider;
mod session;
#[cfg(test)]
mod tests;
mod tools;
mod usage;

pub use auth::{
    AuthHeaderMode, BearerToken, CredentialSource, ProviderConnection, ProviderSaveRequest,
    ProviderSourceKind,
};
pub use automation::{
    AutomationKind, AutomationTask, HookConfig, HookExecutionRecord, HookTrigger, SkillInfo,
    SubagentMode, SubagentRecord, SubagentStatus,
};
pub use git::{
    FileNode, GitCommitInfo, GitFileStatus, GitInspectorSnapshot, GitStatusInfo, GitWorktreeInfo,
};
pub use mcp::{
    McpConnectionState, McpServerConfig, McpServerStatus, McpToolInfo, McpTransportKind,
};
pub use provider::{ModelCapabilities, ModelConfig, ModelPricingMeta};
pub use session::{
    AppBootstrap, ChatMessage, ExecutionEnv, MessageRole, PlanStatus, PlanStep, Session,
    SessionCheckpoint, Workspace,
};
pub use tools::{
    BuiltinToolInfo, PermissionDecision, PermissionRequest, PermissionResponse, ToolCallCategory,
    ToolCallRecord, ToolStatus,
};
pub use usage::{
    ContextMetrics, MAX_APPLIED_RUN_IDS, MAX_SESSION_RUNS, MAX_SESSION_SUBAGENTS, RunUsage,
    SessionUsage, UsageSummary,
};
