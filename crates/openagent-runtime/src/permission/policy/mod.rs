//! Pure workspace policy resolution: trust, rules, grants, permission mode, and
//! sandbox capabilities to one [`openagent_protocol::policy`] value.
//!
//! Phase 1.1 of `docs/refactor-plan.md`: the resolver is pure and owns the
//! deterministic precedence table. It never reads sandbox state, and sandbox
//! backends never read trust or settings.
//!
//! The resolver has no IO, no global state, and no clock reads: every input,
//! including the current time in milliseconds, is passed in [`PolicyRequest`].
//!
//! Enforcement is wired: the Freehand harness in `freehand.rs` builds a
//! [`PolicyRequest`] per run and calls [`resolve_tool_permission`] for every
//! bash, subagent bash, and MCP tool decision (rule precedence, session
//! grants, mode defaults, default ask, MCP plugin policies, and protected
//! roots are live). The trust ceiling is staged as `WorkspaceTrust::trusted`
//! and the sandbox demand as `CapabilitySet::host_process()` until the
//! `TrustStore` and sandbox slices land; see `docs/development/policy.md`.
//! The legacy `evaluate_permission` / `evaluate_mcp_permission` matchers in
//! `tools.rs` stay exported; the resolver mirrors their rule grammar, and the
//! Auto safe-command heuristic remains live through `is_safe_auto_bash_command`.
//!
//! # Precedence
//!
//! Highest to lowest, matching `docs/refactor-plan.md` Phase 1:
//!
//! 1. [`Precedence::HardDeny`]: protected paths and unavailable mandatory
//!    sandbox. Never overridable.
//! 2. [`Precedence::ExplicitDeny`]: user deny rules always win.
//! 3. [`Precedence::TrustCeiling`]: the workspace trust ceiling. Cannot be
//!    exceeded by allow rules, session grants, or bypass mode.
//! 4. [`Precedence::SessionGrant`]: scoped, expiring one-run or one-tool-call
//!    approvals. Expired or out-of-scope grants are ignored.
//! 5. [`Precedence::PersistentAllow`]: persistent user allow rules.
//! 6. [`Precedence::ModeDefault`]: `Plan`, `Ask`, `AcceptEdits`, `Auto`, and
//!    `Bypass` only choose a default inside the ceiling.
//! 7. [`Precedence::DefaultAsk`]: fallback prompt.

mod matching;
mod resolver;
mod types;

#[cfg(test)]
mod tests;

pub use resolver::{baseline_host_env_allowlist, resolve, resolve_policy, resolve_tool_permission};
pub use types::{
    ActionKind, DecisionOutcome, GrantScope, PolicyAction, PolicyDecision, PolicyRequest,
    PolicySource, Precedence, ResolvedPolicy, SandboxDemand, SessionGrant, UserPolicySettings,
};
