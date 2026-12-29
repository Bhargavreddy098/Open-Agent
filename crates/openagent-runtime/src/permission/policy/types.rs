//! Types for the pure workspace policy resolver.

use super::matching::session_grant_rule_matches;
use openagent_protocol::PermissionMode;
use openagent_protocol::policy::{
    CapabilitySet, EffectivePolicy, EnvPolicy, NetworkPolicy, WorkspaceRoot, WorkspaceTrust,
};

/// Ordered precedence levels of the policy resolver, highest first.
///
/// The discriminant order is the precedence order: a lower rank number wins.
/// [`PolicySource::precedence`] maps each source to its level.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Precedence {
    /// Protected paths and unavailable mandatory sandbox.
    HardDeny = 1,
    /// Explicit user deny rules.
    ExplicitDeny = 2,
    /// Workspace trust ceiling.
    TrustCeiling = 3,
    /// Scoped, expiring session grant.
    SessionGrant = 4,
    /// Persistent user allow rule.
    PersistentAllow = 5,
    /// Permission mode default within the ceiling.
    ModeDefault = 6,
    /// Default ask fallback.
    DefaultAsk = 7,
}

impl Precedence {
    /// All precedence levels in evaluation order, highest first.
    pub const ORDER: [Self; 7] = [
        Self::HardDeny,
        Self::ExplicitDeny,
        Self::TrustCeiling,
        Self::SessionGrant,
        Self::PersistentAllow,
        Self::ModeDefault,
        Self::DefaultAsk,
    ];

    /// Returns the 1-based rank, where 1 is the highest precedence.
    pub const fn rank(self) -> u8 {
        self as u8
    }

    /// Returns the human-readable precedence label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::HardDeny => "hard deny",
            Self::ExplicitDeny => "explicit deny rule",
            Self::TrustCeiling => "workspace trust ceiling",
            Self::SessionGrant => "explicit session grant",
            Self::PersistentAllow => "persistent allow rule",
            Self::ModeDefault => "permission mode default",
            Self::DefaultAsk => "default ask",
        }
    }
}

/// Source that produced a [`PolicyDecision`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PolicySource {
    /// Hard deny: protected path or unavailable mandatory sandbox.
    HardDeny,
    /// Explicit user deny rule.
    ExplicitDeny,
    /// Workspace trust ceiling.
    TrustCeiling,
    /// Active scoped session grant.
    SessionGrant,
    /// Persistent user allow rule.
    PersistentAllow,
    /// Permission mode default.
    ModeDefault,
    /// Default ask fallback.
    DefaultAsk,
}

impl PolicySource {
    /// Returns the precedence level of this source.
    pub const fn precedence(self) -> Precedence {
        match self {
            Self::HardDeny => Precedence::HardDeny,
            Self::ExplicitDeny => Precedence::ExplicitDeny,
            Self::TrustCeiling => Precedence::TrustCeiling,
            Self::SessionGrant => Precedence::SessionGrant,
            Self::PersistentAllow => Precedence::PersistentAllow,
            Self::ModeDefault => Precedence::ModeDefault,
            Self::DefaultAsk => Precedence::DefaultAsk,
        }
    }
}

/// Outcome of resolving a tool permission request.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DecisionOutcome {
    /// Execute without prompting.
    Allow,
    /// Prompt the user for approval.
    Ask,
    /// Reject automatically.
    Deny,
}

/// Resolved decision together with the source that won.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PolicyDecision {
    /// Final outcome.
    pub outcome: DecisionOutcome,
    /// Source that produced the outcome.
    pub source: PolicySource,
}

impl PolicyDecision {
    /// Builds an allow decision attributed to `source`.
    pub const fn allow(source: PolicySource) -> Self {
        Self {
            outcome: DecisionOutcome::Allow,
            source,
        }
    }

    /// Builds an ask decision attributed to `source`.
    pub const fn ask(source: PolicySource) -> Self {
        Self {
            outcome: DecisionOutcome::Ask,
            source,
        }
    }

    /// Builds a deny decision attributed to `source`.
    pub const fn deny(source: PolicySource) -> Self {
        Self {
            outcome: DecisionOutcome::Deny,
            source,
        }
    }

    /// Returns `true` when the outcome is [`DecisionOutcome::Allow`].
    pub const fn is_allow(self) -> bool {
        matches!(self.outcome, DecisionOutcome::Allow)
    }

    /// Returns `true` when the outcome is [`DecisionOutcome::Ask`].
    pub const fn is_ask(self) -> bool {
        matches!(self.outcome, DecisionOutcome::Ask)
    }

    /// Returns `true` when the outcome is [`DecisionOutcome::Deny`].
    pub const fn is_deny(self) -> bool {
        matches!(self.outcome, DecisionOutcome::Deny)
    }
}

/// Kind of capability an action needs, used only for mode defaults.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ActionKind {
    /// Read-only inspection of workspace files or state.
    Read,
    /// Mutation of workspace files.
    Write,
    /// Execution of a command or process.
    Execute,
    /// Outbound network access.
    Network,
}

/// Execution location an action demands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SandboxDemand {
    /// The action must run on the host and cannot be confined.
    HostOnly,
    /// The action can run in a sandbox or on the host when policy allows.
    HostOrSandbox,
    /// The action must run inside an admitted sandbox.
    SandboxOnly,
}

/// Scope of a session grant.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum GrantScope {
    /// Valid for every matching action in one run.
    Run {
        /// Run the grant applies to.
        run_id: String,
    },
    /// Valid for exactly one tool call in one run.
    ToolCall {
        /// Run the grant applies to.
        run_id: String,
        /// Tool call the grant applies to.
        tool_call_id: String,
    },
}

/// Explicit session grant: one run or one command approval, scoped and expiring.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionGrant {
    /// Allow rule pattern, using the same grammar as persistent rules.
    pub rule: String,
    /// Run or tool call the grant is scoped to.
    pub scope: GrantScope,
    /// Epoch milliseconds at which the grant was issued.
    pub issued_at_ms: u64,
    /// Exclusive expiry time in epoch milliseconds, or `None` when the grant
    /// stays valid for the pinned policy generation.
    pub expires_at_ms: Option<u64>,
}

impl SessionGrant {
    /// Creates a session grant.
    pub fn new(
        rule: impl Into<String>,
        scope: GrantScope,
        issued_at_ms: u64,
        expires_at_ms: Option<u64>,
    ) -> Self {
        Self {
            rule: rule.into(),
            scope,
            issued_at_ms,
            expires_at_ms,
        }
    }

    /// Returns `true` when `now_ms` is within the grant lifetime.
    ///
    /// Expiry is exclusive: a grant is expired once `now_ms >= expires_at_ms`.
    /// Grants issued in the future are inactive.
    pub const fn is_active(&self, now_ms: u64) -> bool {
        if now_ms < self.issued_at_ms {
            return false;
        }
        match self.expires_at_ms {
            Some(expires_at_ms) => now_ms < expires_at_ms,
            None => true,
        }
    }

    /// Returns `true` when the grant scope matches the action's run and tool
    /// call identifiers.
    pub fn scope_matches(&self, action: &PolicyAction) -> bool {
        match &self.scope {
            GrantScope::Run { run_id } => action.run_id.as_deref() == Some(run_id.as_str()),
            GrantScope::ToolCall {
                run_id,
                tool_call_id,
            } => {
                action.run_id.as_deref() == Some(run_id.as_str())
                    && action.tool_call_id.as_deref() == Some(tool_call_id.as_str())
            }
        }
    }

    /// Returns `true` when the grant is active at `now_ms`, is scoped to the
    /// action, and its rule matches the action.
    pub fn applies_to(&self, action: &PolicyAction, now_ms: u64) -> bool {
        self.is_active(now_ms)
            && self.scope_matches(action)
            && session_grant_rule_matches(&self.rule, action)
    }
}

/// A concrete action evaluated by the resolver.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PolicyAction {
    /// Tool name, for example `bash`.
    pub tool_name: String,
    /// Command text or path the tool targets.
    pub target: String,
    /// Capability kind used for mode defaults.
    pub kind: ActionKind,
    /// Execution location the action demands.
    pub sandbox: SandboxDemand,
    /// Paths the action would touch, checked against protected roots.
    pub paths: Vec<WorkspaceRoot>,
    /// Run that requested the action, matched against grant scopes.
    pub run_id: Option<String>,
    /// Tool call that requested the action, matched against grant scopes.
    pub tool_call_id: Option<String>,
}

impl PolicyAction {
    /// Creates an action without paths or run identifiers.
    pub fn new(
        tool_name: impl Into<String>,
        target: impl Into<String>,
        kind: ActionKind,
        sandbox: SandboxDemand,
    ) -> Self {
        Self {
            tool_name: tool_name.into(),
            target: target.into(),
            kind,
            sandbox,
            paths: Vec::new(),
            run_id: None,
            tool_call_id: None,
        }
    }
}

/// User policy settings persisted across sessions.
///
/// Rules use the grammar `tool`, `tool:exact-target`, `tool:prefix*`, or `*`.
/// The legacy `run_command` alias for `bash` is accepted for compatibility.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UserPolicySettings {
    /// Explicit deny rules. Always win over grants, allow rules, and modes.
    pub deny_rules: Vec<String>,
    /// Persistent allow rules.
    pub allow_rules: Vec<String>,
    /// Outbound network policy carried into the effective policy.
    pub network: NetworkPolicy,
    /// Environment variable name allowlist carried into the effective policy.
    pub env_allowlist: EnvPolicy,
}

/// Complete input to the pure policy resolver.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PolicyRequest {
    /// Workspace trust record, the trust ceiling.
    pub trust: WorkspaceTrust,
    /// User deny rules, allow rules, network, and environment settings.
    pub user_settings: UserPolicySettings,
    /// Scoped, expiring session grants.
    pub session_grants: Vec<SessionGrant>,
    /// Active permission mode.
    pub permission_mode: PermissionMode,
    /// Capabilities reported by the sandbox capability probe.
    pub sandbox_capabilities: CapabilitySet,
    /// Current time in epoch milliseconds, used to evaluate grant expiry.
    pub now_ms: u64,
    /// Workspace root used for the effective filesystem roots.
    pub workspace_root: Option<WorkspaceRoot>,
    /// Protected roots that are always hard denied when touched.
    pub protected_roots: Vec<WorkspaceRoot>,
    /// Previously resolved policy. Its generation is preserved when the
    /// effective policy content is unchanged and bumped otherwise.
    pub previous_policy: Option<EffectivePolicy>,
}

impl PolicyRequest {
    /// Creates a request with default settings, no grants, no roots, and
    /// `now_ms` set to zero.
    pub fn new(
        trust: WorkspaceTrust,
        permission_mode: PermissionMode,
        sandbox_capabilities: CapabilitySet,
    ) -> Self {
        Self {
            trust,
            user_settings: UserPolicySettings::default(),
            session_grants: Vec::new(),
            permission_mode,
            sandbox_capabilities,
            now_ms: 0,
            workspace_root: None,
            protected_roots: Vec::new(),
            previous_policy: None,
        }
    }
}

/// Effective policy plus the permission decision for one action.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedPolicy {
    /// Effective policy consumed by sandbox backends and process services.
    pub effective: EffectivePolicy,
    /// Permission decision for the evaluated action.
    pub decision: PolicyDecision,
}
