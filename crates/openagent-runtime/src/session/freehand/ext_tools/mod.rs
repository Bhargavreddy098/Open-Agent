//! Extension tool handlers for Agent Skills (`load_skill`) and MCP calls.

mod mcp_call;
mod skill_call;

pub(crate) use mcp_call::handle_mcp_tool_call;
pub(crate) use skill_call::handle_load_skill_call;

pub(crate) enum McpCallOutcome {
    /// Tool feedback for the transcript plus whether the call succeeded.
    Continue(String, bool),
    Cancelled,
    /// Run revoked because the live policy generation changed; carries feedback.
    PolicyRevoked(String),
    /// Workspace write lease is held by another session/run; carries `(error, feedback)`.
    LeaseConflict(String, String),
}
