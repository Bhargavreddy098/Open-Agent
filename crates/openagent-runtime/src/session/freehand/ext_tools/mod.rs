//! Extension tool handlers for Agent Skills (`load_skill`) and MCP calls.

mod mcp_call;
mod skill_call;

use super::artifacts::PendingToolArtifact;
use super::attempt::AttemptClaim;
use super::persistence::ToolOutcomeKind;
use crate::db::AttemptState;
pub(crate) use mcp_call::handle_mcp_tool_call;
pub(crate) use skill_call::handle_load_skill_call;

pub(crate) enum McpCallOutcome {
    /// Tool feedback for the transcript plus machine outcome and optional T5 finalization claim.
    Continue {
        feedback: String,
        artifact: Option<Box<PendingToolArtifact>>,
        ok: bool,
        outcome: ToolOutcomeKind,
        claim: Option<AttemptClaim>,
        attempt_state: Option<AttemptState>,
    },
    Cancelled,
    /// Run revoked because the live policy generation changed; carries feedback.
    PolicyRevoked(String),
    /// Workspace write lease is held by another session/run; carries `(error, feedback)`.
    LeaseConflict(String, String),
}
