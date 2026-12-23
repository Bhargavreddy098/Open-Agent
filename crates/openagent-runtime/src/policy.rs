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

use openagent_protocol::PermissionMode;
use openagent_protocol::policy::{
    CapabilitySet, EffectivePolicy, EnvPolicy, HostExecution, NetworkPolicy, PolicyGeneration,
    SandboxRequirement, WorkspaceRoot, WorkspaceTrust,
};
use std::path::{Component, Path};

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
        self.is_active(now_ms) && self.scope_matches(action) && rule_matches(&self.rule, action)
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

/// Returns the baseline allowlist of inherited variable NAMES for ordinary
/// host shell commands.
///
/// The list covers the variables a normal shell needs on Windows, macOS, and
/// Linux: `PATH`, `PATHEXT`, `HOME`, `USERPROFILE`, `HOMEDRIVE`, `HOMEPATH`,
/// `USER`, `LOGNAME`, `SHELL`, `LANG`, `LC_ALL`, `TERM`, `TMPDIR`, `TEMP`,
/// `TMP`, `SYSTEMROOT`, `COMSPEC`, `WINDIR`, `APPDATA`, `LOCALAPPDATA`,
/// `PROGRAMDATA`, `PROGRAMFILES`, and `OS`.
///
/// Credential-like variables (API keys, tokens, secrets, provider keys) are
/// deliberately excluded: they never enter a child environment through the
/// baseline. Only names are listed; values are only read from the parent
/// environment at spawn time when present. Callers may extend the returned
/// policy for a specific request.
pub fn baseline_host_env_allowlist() -> EnvPolicy {
    EnvPolicy::new([
        "PATH",
        "PATHEXT",
        "HOME",
        "USERPROFILE",
        "HOMEDRIVE",
        "HOMEPATH",
        "USER",
        "LOGNAME",
        "SHELL",
        "LANG",
        "LC_ALL",
        "TERM",
        "TMPDIR",
        "TEMP",
        "TMP",
        "SYSTEMROOT",
        "COMSPEC",
        "WINDIR",
        "APPDATA",
        "LOCALAPPDATA",
        "PROGRAMDATA",
        "PROGRAMFILES",
        "OS",
    ])
}

/// Resolves the effective policy for `request`.
///
/// Pure: no IO, no globals, no clock reads. The returned generation is
/// [`PolicyGeneration::initial`] when there is no previous policy. When
/// `request.previous_policy` is present and its content is unchanged (ignoring
/// generation), the previous generation is preserved; otherwise the generation
/// is bumped with [`PolicyGeneration::next`].
///
/// Trust mapping:
///
/// - `Trusted` workspaces allow host execution. A sandbox is required only
///   when an admitted sandbox is available; otherwise host execution is
///   acceptable.
/// - `Untrusted` workspaces forbid host execution and always require a
///   sandbox, even when the capability probe reports no admitted backend so
///   the resolver fails closed instead of silently running on the host.
pub fn resolve_policy(request: &PolicyRequest) -> EffectivePolicy {
    let mut fs_roots = Vec::new();
    if let Some(root) = &request.workspace_root {
        fs_roots.push(root.clone());
    }
    let fs_read_roots = fs_roots.clone();
    let fs_write_roots = fs_roots;

    let sandbox_available = request.sandbox_capabilities.mandatory_sandbox_available();
    let trusted = request.trust.is_trusted();
    let host_execution = if trusted {
        HostExecution::Allowed
    } else {
        HostExecution::Forbidden
    };
    let sandbox_required = if trusted && !sandbox_available {
        SandboxRequirement::NotRequired
    } else {
        SandboxRequirement::Required
    };

    let candidate = EffectivePolicy {
        generation: request
            .previous_policy
            .as_ref()
            .map_or(PolicyGeneration::initial(), |previous| previous.generation),
        fs_read_roots,
        fs_write_roots,
        network: request.user_settings.network.clone(),
        env: request.user_settings.env_allowlist.clone(),
        host_execution,
        sandbox_required,
    };

    let generation = match &request.previous_policy {
        Some(previous) if previous.has_same_content(&candidate) => previous.generation,
        Some(previous) => previous.generation.next(),
        None => PolicyGeneration::initial(),
    };
    candidate.with_generation(generation)
}

/// Resolves the permission decision for `action` under `request`.
///
/// Pure: no IO, no globals, no clock reads. Evaluation follows
/// [`Precedence::ORDER`] exactly:
///
/// 1. Hard deny for any path inside `request.protected_roots` (component-wise,
///    ASCII case-insensitive), or for an unavailable mandatory sandbox.
/// 2. Explicit deny rules from [`UserPolicySettings::deny_rules`].
/// 3. Trust ceiling: a host-only action on an untrusted workspace.
/// 4. Active, scoped session grant matching the action.
/// 5. Persistent allow rule matching the action.
/// 6. Permission mode default within the ceiling.
/// 7. Default ask.
pub fn resolve_tool_permission(request: &PolicyRequest, action: &PolicyAction) -> PolicyDecision {
    let effective = resolve_policy(request);
    decide(request, &effective, action)
}

/// Resolves the effective policy and the decision for `action` together.
pub fn resolve(request: &PolicyRequest, action: &PolicyAction) -> ResolvedPolicy {
    let effective = resolve_policy(request);
    let decision = decide(request, &effective, action);
    ResolvedPolicy {
        effective,
        decision,
    }
}

fn decide(
    request: &PolicyRequest,
    effective: &EffectivePolicy,
    action: &PolicyAction,
) -> PolicyDecision {
    // 1. Hard deny: protected paths.
    if action
        .paths
        .iter()
        .any(|path| is_protected(path, &request.protected_roots))
    {
        return PolicyDecision::deny(PolicySource::HardDeny);
    }

    // 1. Hard deny: unavailable mandatory sandbox. An untrusted workspace
    // always requires a sandbox, and a `SandboxOnly` action demands one on
    // any workspace. Host execution is never silently substituted.
    let sandbox_available = request.sandbox_capabilities.mandatory_sandbox_available();
    let sandbox_unavailable_denial = !sandbox_available
        && match action.sandbox {
            SandboxDemand::HostOnly => false,
            SandboxDemand::HostOrSandbox => effective.sandbox_required.is_required(),
            SandboxDemand::SandboxOnly => true,
        };
    if sandbox_unavailable_denial {
        return PolicyDecision::deny(PolicySource::HardDeny);
    }

    // 2. Explicit deny rule.
    if matches_any_rule(&request.user_settings.deny_rules, action) {
        return PolicyDecision::deny(PolicySource::ExplicitDeny);
    }

    // 3. Workspace trust ceiling.
    if effective.host_execution == HostExecution::Forbidden
        && action.sandbox == SandboxDemand::HostOnly
    {
        return PolicyDecision::deny(PolicySource::TrustCeiling);
    }

    // 4. Explicit session grant, scoped and expiring.
    if request
        .session_grants
        .iter()
        .any(|grant| grant.applies_to(action, request.now_ms))
    {
        return PolicyDecision::allow(PolicySource::SessionGrant);
    }

    // 5. Persistent allow rule.
    if matches_any_rule(&request.user_settings.allow_rules, action) {
        return PolicyDecision::allow(PolicySource::PersistentAllow);
    }

    // 6. Permission mode default, only inside the ceiling already enforced.
    if let Some(outcome) = mode_default(request.permission_mode, action.kind) {
        return PolicyDecision {
            outcome,
            source: PolicySource::ModeDefault,
        };
    }

    // 7. Default ask.
    PolicyDecision::ask(PolicySource::DefaultAsk)
}

/// Returns the mode default outcome, or `None` when the mode defers to the
/// user and the resolver should fall through to default ask.
///
/// `Ask` allows read-only actions and defers on edits, execution, and network.
/// `AcceptEdits` allows reads and edits and defers on execution and network.
/// `Auto` allows reads, edits, and execution and defers on network;
/// command-level safe-command heuristics stay in the legacy permission
/// evaluator until enforcement wiring. `Plan` allows reads and denies every
/// mutating kind. `Bypass` allows everything inside the ceiling.
const fn mode_default(mode: PermissionMode, kind: ActionKind) -> Option<DecisionOutcome> {
    match mode {
        PermissionMode::Ask => match kind {
            ActionKind::Read => Some(DecisionOutcome::Allow),
            ActionKind::Write | ActionKind::Execute | ActionKind::Network => None,
        },
        PermissionMode::Plan => Some(match kind {
            ActionKind::Read => DecisionOutcome::Allow,
            ActionKind::Write | ActionKind::Execute | ActionKind::Network => DecisionOutcome::Deny,
        }),
        PermissionMode::AcceptEdits => match kind {
            ActionKind::Read | ActionKind::Write => Some(DecisionOutcome::Allow),
            ActionKind::Execute | ActionKind::Network => None,
        },
        PermissionMode::Auto => match kind {
            ActionKind::Read | ActionKind::Write | ActionKind::Execute => {
                Some(DecisionOutcome::Allow)
            }
            ActionKind::Network => None,
        },
        PermissionMode::Bypass => Some(DecisionOutcome::Allow),
        _ => None,
    }
}

fn matches_any_rule(rules: &[String], action: &PolicyAction) -> bool {
    rules.iter().any(|rule| rule_matches(rule, action))
}

fn rule_matches(rule: &str, action: &PolicyAction) -> bool {
    let trimmed = rule.trim();
    if trimmed.is_empty() {
        return false;
    }
    if trimmed == "*" || trimmed == action.tool_name || is_legacy_alias(trimmed, action) {
        return true;
    }
    let Some((tool_pattern, target_pattern)) = trimmed.split_once(':') else {
        return false;
    };
    let tool_matches = tool_pattern == "*"
        || tool_pattern == action.tool_name
        || is_legacy_alias(tool_pattern, action);
    if !tool_matches {
        return false;
    }
    if let Some(prefix) = target_pattern.strip_suffix('*') {
        return action.target.trim_start().starts_with(prefix);
    }
    action.target == target_pattern
}

fn is_legacy_alias(pattern: &str, action: &PolicyAction) -> bool {
    action.tool_name == "bash" && pattern == "run_command"
}

fn is_protected(path: &WorkspaceRoot, protected_roots: &[WorkspaceRoot]) -> bool {
    protected_roots
        .iter()
        .any(|root| path_is_within(path.as_path(), root.as_path()))
}

fn path_is_within(path: &Path, root: &Path) -> bool {
    let mut path_components = path.components();
    for root_component in root.components() {
        match path_components.next() {
            Some(component) if components_eq(component, root_component) => {}
            _ => return false,
        }
    }
    true
}

fn components_eq(left: Component<'_>, right: Component<'_>) -> bool {
    left.as_os_str()
        .to_string_lossy()
        .eq_ignore_ascii_case(&right.as_os_str().to_string_lossy())
}

#[cfg(test)]
mod tests {
    use super::*;
    use openagent_protocol::policy::SandboxCapability;

    const NOW_MS: u64 = 10_000;

    fn sandboxed() -> CapabilitySet {
        CapabilitySet::os_sandbox([
            SandboxCapability::FsReadConfinement,
            SandboxCapability::FsWriteConfinement,
            SandboxCapability::ProcessIsolation,
            SandboxCapability::NetworkControl,
            SandboxCapability::EnvControl,
        ])
    }

    fn no_sandbox() -> CapabilitySet {
        CapabilitySet::unavailable()
    }

    fn request(
        trust: WorkspaceTrust,
        mode: PermissionMode,
        sandbox: CapabilitySet,
    ) -> PolicyRequest {
        let mut req = PolicyRequest::new(trust, mode, sandbox);
        req.now_ms = NOW_MS;
        req
    }

    fn bash(target: &str) -> PolicyAction {
        PolicyAction::new(
            "bash",
            target,
            ActionKind::Execute,
            SandboxDemand::HostOrSandbox,
        )
    }

    fn with_run(mut action: PolicyAction, run_id: &str, tool_call_id: &str) -> PolicyAction {
        action.run_id = Some(run_id.to_owned());
        action.tool_call_id = Some(tool_call_id.to_owned());
        action
    }

    fn run_grant(rule: &str, run_id: &str) -> SessionGrant {
        SessionGrant::new(
            rule,
            GrantScope::Run {
                run_id: run_id.to_owned(),
            },
            NOW_MS - 1_000,
            None,
        )
    }

    fn tool_call_grant(rule: &str, run_id: &str, tool_call_id: &str) -> SessionGrant {
        SessionGrant::new(
            rule,
            GrantScope::ToolCall {
                run_id: run_id.to_owned(),
                tool_call_id: tool_call_id.to_owned(),
            },
            NOW_MS - 1_000,
            None,
        )
    }

    fn decision(outcome: DecisionOutcome, source: PolicySource) -> PolicyDecision {
        PolicyDecision { outcome, source }
    }

    #[test]
    fn precedence_order_matches_the_plan() {
        assert_eq!(Precedence::ORDER.len(), 7);
        let mut previous_rank = 0;
        for level in Precedence::ORDER {
            assert!(level.rank() > previous_rank, "rank must ascend");
            previous_rank = level.rank();
            assert_ne!(level.label(), "");
        }
        let sources = [
            PolicySource::HardDeny,
            PolicySource::ExplicitDeny,
            PolicySource::TrustCeiling,
            PolicySource::SessionGrant,
            PolicySource::PersistentAllow,
            PolicySource::ModeDefault,
            PolicySource::DefaultAsk,
        ];
        for (index, source) in sources.iter().enumerate() {
            let expected_rank = u8::try_from(index + 1).unwrap_or(0);
            assert_eq!(source.precedence(), Precedence::ORDER[index]);
            assert_eq!(source.precedence().rank(), expected_rank);
        }
        assert!(Precedence::HardDeny < Precedence::ExplicitDeny);
        assert!(Precedence::ExplicitDeny < Precedence::TrustCeiling);
        assert!(Precedence::TrustCeiling < Precedence::SessionGrant);
        assert!(Precedence::SessionGrant < Precedence::PersistentAllow);
        assert!(Precedence::PersistentAllow < Precedence::ModeDefault);
        assert!(Precedence::ModeDefault < Precedence::DefaultAsk);
    }

    #[test]
    fn resolve_policy_maps_trust_and_capabilities() -> Result<(), String> {
        let root = WorkspaceRoot::new(std::env::temp_dir().join("openagent-policy-ws"))?;
        let cases = [
            (
                WorkspaceTrust::trusted(1),
                sandboxed(),
                HostExecution::Allowed,
                SandboxRequirement::Required,
            ),
            (
                WorkspaceTrust::trusted(1),
                no_sandbox(),
                HostExecution::Allowed,
                SandboxRequirement::NotRequired,
            ),
            (
                WorkspaceTrust::untrusted(),
                sandboxed(),
                HostExecution::Forbidden,
                SandboxRequirement::Required,
            ),
            (
                WorkspaceTrust::untrusted(),
                no_sandbox(),
                HostExecution::Forbidden,
                SandboxRequirement::Required,
            ),
        ];
        for (trust, sandbox, expected_host, expected_sandbox) in cases {
            let mut req = request(trust, PermissionMode::Ask, sandbox);
            req.workspace_root = Some(root.clone());
            req.user_settings.network =
                NetworkPolicy::AllowDomains(std::collections::BTreeSet::from([
                    "crates.io".to_owned()
                ]));
            req.user_settings.env_allowlist = EnvPolicy::new(["PATH"]);
            let policy = resolve_policy(&req);
            assert_eq!(policy.generation, PolicyGeneration::initial());
            assert_eq!(policy.fs_read_roots, vec![root.clone()]);
            assert_eq!(policy.fs_write_roots, vec![root.clone()]);
            assert_eq!(
                policy.network,
                NetworkPolicy::AllowDomains(std::collections::BTreeSet::from([
                    "crates.io".to_owned()
                ]))
            );
            assert!(policy.env.allows("PATH"));
            assert!(!policy.env.allows("OPENAI_API_KEY"));
            assert_eq!(policy.host_execution, expected_host);
            assert_eq!(policy.sandbox_required, expected_sandbox);
        }

        let empty = resolve_policy(&request(
            WorkspaceTrust::trusted(1),
            PermissionMode::Ask,
            sandboxed(),
        ));
        assert_eq!(empty.fs_read_roots, Vec::new());
        assert_eq!(empty.fs_write_roots, Vec::new());
        assert!(empty.network.is_denied());
        assert!(empty.env.is_empty());
        Ok(())
    }

    #[test]
    fn generation_is_stable_when_effective_policy_is_unchanged() -> Result<(), String> {
        let root = WorkspaceRoot::new(std::env::temp_dir().join("openagent-policy-gen"))?;
        let mut req = request(WorkspaceTrust::trusted(1), PermissionMode::Ask, sandboxed());
        req.workspace_root = Some(root);
        let first = resolve_policy(&req);
        assert_eq!(first.generation, PolicyGeneration::initial());

        req.previous_policy = Some(first.clone());
        req.permission_mode = PermissionMode::Bypass;
        req.now_ms += 5_000;
        req.session_grants.push(run_grant("bash", "run-1"));
        req.user_settings.allow_rules.push("bash:cargo*".to_owned());
        req.user_settings.deny_rules.push("bash:rm*".to_owned());
        let second = resolve_policy(&req);
        assert_eq!(second.generation, first.generation);
        assert_eq!(second, first);

        req.previous_policy = Some(second);
        let third = resolve_policy(&req);
        assert_eq!(third.generation, first.generation);
        Ok(())
    }

    #[test]
    fn generation_bumps_when_effective_policy_changes() -> Result<(), String> {
        let root = WorkspaceRoot::new(std::env::temp_dir().join("openagent-policy-bump"))?;
        let mut req = request(WorkspaceTrust::trusted(1), PermissionMode::Ask, sandboxed());
        req.workspace_root = Some(root);
        let first = resolve_policy(&req);
        assert_eq!(first.generation.value(), 1);

        req.previous_policy = Some(first.clone());
        req.trust = WorkspaceTrust::untrusted();
        let second = resolve_policy(&req);
        assert_eq!(second.generation.value(), 2);
        assert!(!second.has_same_content(&first));

        req.previous_policy = Some(second.clone());
        req.sandbox_capabilities = no_sandbox();
        let unchanged = resolve_policy(&req);
        assert_eq!(
            unchanged.generation.value(),
            2,
            "untrusted workspaces require a sandbox with or without a backend"
        );
        assert!(unchanged.has_same_content(&second));

        req.previous_policy = Some(unchanged);
        req.trust = WorkspaceTrust::trusted(2);
        let third = resolve_policy(&req);
        assert_eq!(third.generation.value(), 3);
        assert_eq!(third.sandbox_required, SandboxRequirement::NotRequired);
        assert_eq!(third.host_execution, HostExecution::Allowed);

        req.previous_policy = Some(third);
        req.user_settings.network = NetworkPolicy::AllowAll;
        let fourth = resolve_policy(&req);
        assert_eq!(fourth.generation.value(), 4);
        assert_eq!(fourth.network, NetworkPolicy::AllowAll);

        req.previous_policy = Some(fourth);
        req.user_settings.env_allowlist = EnvPolicy::new(["PATH"]);
        let fifth = resolve_policy(&req);
        assert_eq!(fifth.generation.value(), 5);

        req.previous_policy = Some(fifth);
        req.workspace_root = None;
        let sixth = resolve_policy(&req);
        assert_eq!(sixth.generation.value(), 6);
        assert_eq!(sixth.fs_read_roots, Vec::new());
        Ok(())
    }

    #[test]
    fn explicit_deny_wins_over_grants_allow_rules_and_bypass() {
        let action = with_run(bash("cargo test"), "run-1", "call-1");
        let cases: Vec<(&str, PolicyRequest, PolicyAction, PolicyDecision)> = vec![
            (
                "explicit deny beats bypass",
                PolicyRequest {
                    user_settings: UserPolicySettings {
                        deny_rules: vec!["bash:*".to_owned()],
                        allow_rules: vec!["bash:*".to_owned()],
                        ..UserPolicySettings::default()
                    },
                    session_grants: vec![run_grant("bash", "run-1")],
                    ..request(
                        WorkspaceTrust::trusted(1),
                        PermissionMode::Bypass,
                        sandboxed(),
                    )
                },
                action.clone(),
                decision(DecisionOutcome::Deny, PolicySource::ExplicitDeny),
            ),
            (
                "explicit deny beats session grant",
                PolicyRequest {
                    user_settings: UserPolicySettings {
                        deny_rules: vec!["bash:cargo*".to_owned()],
                        ..UserPolicySettings::default()
                    },
                    session_grants: vec![run_grant("bash", "run-1")],
                    ..request(WorkspaceTrust::trusted(1), PermissionMode::Ask, sandboxed())
                },
                action.clone(),
                decision(DecisionOutcome::Deny, PolicySource::ExplicitDeny),
            ),
            (
                "explicit deny beats persistent allow",
                PolicyRequest {
                    user_settings: UserPolicySettings {
                        deny_rules: vec!["bash".to_owned()],
                        allow_rules: vec!["bash".to_owned()],
                        ..UserPolicySettings::default()
                    },
                    ..request(WorkspaceTrust::trusted(1), PermissionMode::Ask, sandboxed())
                },
                action.clone(),
                decision(DecisionOutcome::Deny, PolicySource::ExplicitDeny),
            ),
            (
                "explicit deny beats trust ceiling precedence",
                PolicyRequest {
                    user_settings: UserPolicySettings {
                        deny_rules: vec!["bash".to_owned()],
                        ..UserPolicySettings::default()
                    },
                    ..request(
                        WorkspaceTrust::untrusted(),
                        PermissionMode::Ask,
                        sandboxed(),
                    )
                },
                PolicyAction {
                    sandbox: SandboxDemand::HostOnly,
                    ..action.clone()
                },
                decision(DecisionOutcome::Deny, PolicySource::ExplicitDeny),
            ),
            (
                "non-matching deny rule falls through to ask",
                PolicyRequest {
                    user_settings: UserPolicySettings {
                        deny_rules: vec!["bash:rm*".to_owned()],
                        ..UserPolicySettings::default()
                    },
                    ..request(WorkspaceTrust::trusted(1), PermissionMode::Ask, sandboxed())
                },
                action,
                decision(DecisionOutcome::Ask, PolicySource::DefaultAsk),
            ),
        ];
        for (name, req, act, expected) in cases {
            assert_eq!(resolve_tool_permission(&req, &act), expected, "{name}");
        }
    }

    #[test]
    fn trust_ceiling_wins_over_bypass_grants_and_allow_rules() {
        let action = with_run(bash("cargo test"), "run-1", "call-1");
        let host_only = PolicyAction {
            sandbox: SandboxDemand::HostOnly,
            ..action.clone()
        };
        let cases: Vec<(&str, PolicyRequest, PolicyAction, PolicyDecision)> = vec![
            (
                "bypass cannot exceed trust ceiling",
                request(
                    WorkspaceTrust::untrusted(),
                    PermissionMode::Bypass,
                    sandboxed(),
                ),
                host_only.clone(),
                decision(DecisionOutcome::Deny, PolicySource::TrustCeiling),
            ),
            (
                "session grant cannot exceed trust ceiling",
                PolicyRequest {
                    session_grants: vec![run_grant("bash", "run-1")],
                    ..request(
                        WorkspaceTrust::untrusted(),
                        PermissionMode::Ask,
                        sandboxed(),
                    )
                },
                host_only.clone(),
                decision(DecisionOutcome::Deny, PolicySource::TrustCeiling),
            ),
            (
                "persistent allow cannot exceed trust ceiling",
                PolicyRequest {
                    user_settings: UserPolicySettings {
                        allow_rules: vec!["bash".to_owned()],
                        ..UserPolicySettings::default()
                    },
                    ..request(
                        WorkspaceTrust::untrusted(),
                        PermissionMode::Ask,
                        sandboxed(),
                    )
                },
                host_only.clone(),
                decision(DecisionOutcome::Deny, PolicySource::TrustCeiling),
            ),
            (
                "trust ceiling beats default ask",
                request(
                    WorkspaceTrust::untrusted(),
                    PermissionMode::Ask,
                    sandboxed(),
                ),
                host_only.clone(),
                decision(DecisionOutcome::Deny, PolicySource::TrustCeiling),
            ),
            (
                "trusted workspace allows host-only action under bypass",
                request(
                    WorkspaceTrust::trusted(1),
                    PermissionMode::Bypass,
                    sandboxed(),
                ),
                host_only.clone(),
                decision(DecisionOutcome::Allow, PolicySource::ModeDefault),
            ),
            (
                "untrusted workspace still denies host-only under plan",
                request(
                    WorkspaceTrust::untrusted(),
                    PermissionMode::Plan,
                    sandboxed(),
                ),
                host_only,
                decision(DecisionOutcome::Deny, PolicySource::TrustCeiling),
            ),
            (
                "untrusted workspace allows sandboxed action under bypass",
                request(
                    WorkspaceTrust::untrusted(),
                    PermissionMode::Bypass,
                    sandboxed(),
                ),
                action,
                decision(DecisionOutcome::Allow, PolicySource::ModeDefault),
            ),
        ];
        for (name, req, act, expected) in cases {
            assert_eq!(resolve_tool_permission(&req, &act), expected, "{name}");
        }
    }

    #[test]
    fn grants_win_over_allow_rules_and_mode_defaults_when_active() {
        let action = with_run(bash("cargo test"), "run-1", "call-1");
        let cases: Vec<(&str, PolicyRequest, PolicyAction, PolicyDecision)> = vec![
            (
                "active run grant allows in ask mode",
                PolicyRequest {
                    session_grants: vec![run_grant("bash", "run-1")],
                    ..request(WorkspaceTrust::trusted(1), PermissionMode::Ask, sandboxed())
                },
                action.clone(),
                decision(DecisionOutcome::Allow, PolicySource::SessionGrant),
            ),
            (
                "grant beats persistent allow",
                PolicyRequest {
                    session_grants: vec![run_grant("bash", "run-1")],
                    user_settings: UserPolicySettings {
                        allow_rules: vec!["bash".to_owned()],
                        ..UserPolicySettings::default()
                    },
                    ..request(WorkspaceTrust::trusted(1), PermissionMode::Ask, sandboxed())
                },
                action.clone(),
                decision(DecisionOutcome::Allow, PolicySource::SessionGrant),
            ),
            (
                "tool call grant matches scoped call",
                PolicyRequest {
                    session_grants: vec![tool_call_grant("bash:cargo*", "run-1", "call-1")],
                    ..request(WorkspaceTrust::trusted(1), PermissionMode::Ask, sandboxed())
                },
                action.clone(),
                decision(DecisionOutcome::Allow, PolicySource::SessionGrant),
            ),
            (
                "persistent allow wins when no grant matches",
                PolicyRequest {
                    session_grants: vec![run_grant("bash", "other-run")],
                    user_settings: UserPolicySettings {
                        allow_rules: vec!["bash:cargo*".to_owned()],
                        ..UserPolicySettings::default()
                    },
                    ..request(WorkspaceTrust::trusted(1), PermissionMode::Ask, sandboxed())
                },
                action.clone(),
                decision(DecisionOutcome::Allow, PolicySource::PersistentAllow),
            ),
            (
                "grant and allow together still lose to deny",
                PolicyRequest {
                    session_grants: vec![run_grant("bash", "run-1")],
                    user_settings: UserPolicySettings {
                        allow_rules: vec!["bash".to_owned()],
                        deny_rules: vec!["bash".to_owned()],
                        ..UserPolicySettings::default()
                    },
                    ..request(
                        WorkspaceTrust::trusted(1),
                        PermissionMode::Bypass,
                        sandboxed(),
                    )
                },
                action,
                decision(DecisionOutcome::Deny, PolicySource::ExplicitDeny),
            ),
        ];
        for (name, req, act, expected) in cases {
            assert_eq!(resolve_tool_permission(&req, &act), expected, "{name}");
        }
    }

    #[test]
    fn session_grants_expire_and_are_scoped() {
        let action = with_run(bash("cargo test"), "run-1", "call-1");
        let make_grant = |scope: GrantScope, issued: u64, expires: Option<u64>| SessionGrant {
            rule: "bash".to_owned(),
            scope,
            issued_at_ms: issued,
            expires_at_ms: expires,
        };
        let run_scope = GrantScope::Run {
            run_id: "run-1".to_owned(),
        };
        let bare_action = bash("cargo test");
        let cases: Vec<(&str, SessionGrant, &PolicyAction, PolicyDecision)> = vec![
            (
                "active grant without expiry",
                make_grant(run_scope.clone(), NOW_MS - 1, None),
                &action,
                decision(DecisionOutcome::Allow, PolicySource::SessionGrant),
            ),
            (
                "grant is active one millisecond before expiry",
                make_grant(run_scope.clone(), NOW_MS - 1, Some(NOW_MS + 1)),
                &action,
                decision(DecisionOutcome::Allow, PolicySource::SessionGrant),
            ),
            (
                "grant is expired at exact expiry time",
                make_grant(run_scope.clone(), NOW_MS - 1, Some(NOW_MS)),
                &action,
                decision(DecisionOutcome::Ask, PolicySource::DefaultAsk),
            ),
            (
                "grant is expired after expiry time",
                make_grant(run_scope.clone(), NOW_MS - 5, Some(NOW_MS - 1)),
                &action,
                decision(DecisionOutcome::Ask, PolicySource::DefaultAsk),
            ),
            (
                "grant issued in the future is ignored",
                make_grant(run_scope.clone(), NOW_MS + 1, None),
                &action,
                decision(DecisionOutcome::Ask, PolicySource::DefaultAsk),
            ),
            (
                "grant for another run is ignored",
                make_grant(
                    GrantScope::Run {
                        run_id: "run-2".to_owned(),
                    },
                    NOW_MS - 1,
                    None,
                ),
                &action,
                decision(DecisionOutcome::Ask, PolicySource::DefaultAsk),
            ),
            (
                "tool call grant ignores another tool call",
                make_grant(
                    GrantScope::ToolCall {
                        run_id: "run-1".to_owned(),
                        tool_call_id: "call-2".to_owned(),
                    },
                    NOW_MS - 1,
                    None,
                ),
                &action,
                decision(DecisionOutcome::Ask, PolicySource::DefaultAsk),
            ),
            (
                "tool call grant does not match missing identifiers",
                make_grant(
                    GrantScope::ToolCall {
                        run_id: "run-1".to_owned(),
                        tool_call_id: "call-1".to_owned(),
                    },
                    NOW_MS - 1,
                    None,
                ),
                &bare_action,
                decision(DecisionOutcome::Ask, PolicySource::DefaultAsk),
            ),
        ];
        for (name, grant, act, expected) in cases {
            let req = PolicyRequest {
                session_grants: vec![grant],
                ..request(WorkspaceTrust::trusted(1), PermissionMode::Ask, sandboxed())
            };
            assert_eq!(resolve_tool_permission(&req, act), expected, "{name}");
        }
    }

    #[test]
    fn expired_grant_is_inactive_and_falls_through() {
        let action = with_run(bash("cargo test"), "run-1", "call-1");
        let expired = SessionGrant {
            rule: "bash".to_owned(),
            scope: GrantScope::Run {
                run_id: "run-1".to_owned(),
            },
            issued_at_ms: NOW_MS - 5,
            expires_at_ms: Some(NOW_MS),
        };
        assert!(!expired.is_active(NOW_MS));
        let req = PolicyRequest {
            session_grants: vec![expired],
            user_settings: UserPolicySettings {
                allow_rules: vec!["bash".to_owned()],
                ..UserPolicySettings::default()
            },
            ..request(WorkspaceTrust::trusted(1), PermissionMode::Ask, sandboxed())
        };
        assert_eq!(
            resolve_tool_permission(&req, &action),
            decision(DecisionOutcome::Allow, PolicySource::PersistentAllow),
            "expired grant must fall through to the persistent allow rule"
        );
    }

    fn assert_mode_default(
        trust: &WorkspaceTrust,
        mode: PermissionMode,
        kind: ActionKind,
        expected: PolicyDecision,
    ) {
        let req = request(trust.clone(), mode, sandboxed());
        let action = PolicyAction::new("bash", "cargo test", kind, SandboxDemand::HostOrSandbox);
        assert_eq!(
            resolve_tool_permission(&req, &action),
            expected,
            "mode={mode:?} kind={kind:?} trust={trust:?}"
        );
    }

    #[test]
    fn ask_and_accept_edits_mode_defaults() {
        let allow = decision(DecisionOutcome::Allow, PolicySource::ModeDefault);
        let ask = decision(DecisionOutcome::Ask, PolicySource::DefaultAsk);
        let cases = [
            (PermissionMode::Ask, ActionKind::Read, allow),
            (PermissionMode::Ask, ActionKind::Write, ask),
            (PermissionMode::Ask, ActionKind::Execute, ask),
            (PermissionMode::Ask, ActionKind::Network, ask),
            (PermissionMode::AcceptEdits, ActionKind::Read, allow),
            (PermissionMode::AcceptEdits, ActionKind::Write, allow),
            (PermissionMode::AcceptEdits, ActionKind::Execute, ask),
            (PermissionMode::AcceptEdits, ActionKind::Network, ask),
        ];
        for trust in [WorkspaceTrust::trusted(1), WorkspaceTrust::untrusted()] {
            for (mode, kind, expected) in cases {
                assert_mode_default(&trust, mode, kind, expected);
            }
        }
    }

    #[test]
    fn plan_auto_and_bypass_mode_defaults() {
        let allow = decision(DecisionOutcome::Allow, PolicySource::ModeDefault);
        let ask = decision(DecisionOutcome::Ask, PolicySource::DefaultAsk);
        let deny = decision(DecisionOutcome::Deny, PolicySource::ModeDefault);
        let cases = [
            (PermissionMode::Plan, ActionKind::Read, allow),
            (PermissionMode::Plan, ActionKind::Write, deny),
            (PermissionMode::Plan, ActionKind::Execute, deny),
            (PermissionMode::Plan, ActionKind::Network, deny),
            (PermissionMode::Auto, ActionKind::Read, allow),
            (PermissionMode::Auto, ActionKind::Write, allow),
            (PermissionMode::Auto, ActionKind::Execute, allow),
            (PermissionMode::Auto, ActionKind::Network, ask),
            (PermissionMode::Bypass, ActionKind::Read, allow),
            (PermissionMode::Bypass, ActionKind::Write, allow),
            (PermissionMode::Bypass, ActionKind::Execute, allow),
            (PermissionMode::Bypass, ActionKind::Network, allow),
        ];
        for trust in [WorkspaceTrust::trusted(1), WorkspaceTrust::untrusted()] {
            for (mode, kind, expected) in cases {
                assert_mode_default(&trust, mode, kind, expected);
            }
        }
    }

    #[test]
    fn untrusted_without_sandbox_denies_before_mode_defaults() {
        for mode in [
            PermissionMode::Ask,
            PermissionMode::AcceptEdits,
            PermissionMode::Plan,
            PermissionMode::Auto,
            PermissionMode::Bypass,
        ] {
            let req = request(WorkspaceTrust::untrusted(), mode, no_sandbox());
            let action = bash("cargo test");
            assert_eq!(
                resolve_tool_permission(&req, &action),
                decision(DecisionOutcome::Deny, PolicySource::HardDeny),
                "untrusted without sandbox must deny before mode defaults: {mode:?}"
            );
        }
    }

    #[test]
    fn persistent_allow_and_grant_precede_mode_defaults() {
        let action = bash("cargo test");
        let allow_req = PolicyRequest {
            user_settings: UserPolicySettings {
                allow_rules: vec!["bash".to_owned()],
                ..UserPolicySettings::default()
            },
            ..request(
                WorkspaceTrust::trusted(1),
                PermissionMode::Plan,
                sandboxed(),
            )
        };
        assert_eq!(
            resolve_tool_permission(&allow_req, &action),
            decision(DecisionOutcome::Allow, PolicySource::PersistentAllow),
            "precedence 5 (persistent allow) outranks precedence 6 (mode default)"
        );
        let grant_req = PolicyRequest {
            session_grants: vec![run_grant("bash", "run-1")],
            ..request(
                WorkspaceTrust::trusted(1),
                PermissionMode::Plan,
                sandboxed(),
            )
        };
        let with_ids = with_run(action, "run-1", "call-1");
        assert_eq!(
            resolve_tool_permission(&grant_req, &with_ids),
            decision(DecisionOutcome::Allow, PolicySource::SessionGrant)
        );
    }

    #[test]
    fn rule_matching_grammar_and_legacy_alias() {
        let action = bash("cargo test");
        let cases = [
            ("bash", true),
            ("*", true),
            ("bash:cargo test", true),
            ("bash:cargo*", true),
            ("bash:cargo", false),
            ("bash:rm*", false),
            ("run_command", true),
            ("run_command:cargo*", true),
            ("  bash  ", true),
            ("", false),
            ("other", false),
            ("other:cargo*", false),
        ];
        for (rule, expected) in cases {
            let req = PolicyRequest {
                user_settings: UserPolicySettings {
                    allow_rules: vec![rule.to_owned()],
                    ..UserPolicySettings::default()
                },
                ..request(WorkspaceTrust::trusted(1), PermissionMode::Ask, sandboxed())
            };
            let result = resolve_tool_permission(&req, &action);
            assert_eq!(result.is_allow(), expected, "rule {rule:?}");
            if expected {
                assert_eq!(result.source, PolicySource::PersistentAllow);
            }
        }
        let mcp_action = PolicyAction::new(
            "mcp__github:search",
            "issues",
            ActionKind::Read,
            SandboxDemand::HostOrSandbox,
        );
        let req = PolicyRequest {
            user_settings: UserPolicySettings {
                deny_rules: vec!["mcp__github:search".to_owned()],
                ..UserPolicySettings::default()
            },
            ..request(WorkspaceTrust::trusted(1), PermissionMode::Ask, sandboxed())
        };
        assert_eq!(
            resolve_tool_permission(&req, &mcp_action),
            decision(DecisionOutcome::Deny, PolicySource::ExplicitDeny)
        );
    }

    #[test]
    fn unavailable_mandatory_sandbox_sets_effective_policy_and_decision() {
        let cases = [
            (
                "trusted host workspace asks instead of denying host-or-sandbox work",
                WorkspaceTrust::trusted(1),
                PermissionMode::Ask,
                no_sandbox(),
                SandboxDemand::HostOrSandbox,
                decision(DecisionOutcome::Ask, PolicySource::DefaultAsk),
            ),
            (
                "untrusted workspace cannot host-execute without sandbox",
                WorkspaceTrust::untrusted(),
                PermissionMode::Ask,
                no_sandbox(),
                SandboxDemand::HostOrSandbox,
                decision(DecisionOutcome::Deny, PolicySource::HardDeny),
            ),
            (
                "untrusted bypass cannot host-execute without sandbox",
                WorkspaceTrust::untrusted(),
                PermissionMode::Bypass,
                no_sandbox(),
                SandboxDemand::HostOrSandbox,
                decision(DecisionOutcome::Deny, PolicySource::HardDeny),
            ),
            (
                "trusted workspace denies sandbox-only work without sandbox",
                WorkspaceTrust::trusted(1),
                PermissionMode::Bypass,
                no_sandbox(),
                SandboxDemand::SandboxOnly,
                decision(DecisionOutcome::Deny, PolicySource::HardDeny),
            ),
            (
                "untrusted workspace denies host-only work as a trust-ceiling violation",
                WorkspaceTrust::untrusted(),
                PermissionMode::Bypass,
                no_sandbox(),
                SandboxDemand::HostOnly,
                decision(DecisionOutcome::Deny, PolicySource::TrustCeiling),
            ),
            (
                "trusted workspace allows host-only work without sandbox",
                WorkspaceTrust::trusted(1),
                PermissionMode::Bypass,
                no_sandbox(),
                SandboxDemand::HostOnly,
                decision(DecisionOutcome::Allow, PolicySource::ModeDefault),
            ),
            (
                "trusted workspace asks for sandbox-only work with sandbox",
                WorkspaceTrust::trusted(1),
                PermissionMode::Ask,
                sandboxed(),
                SandboxDemand::SandboxOnly,
                decision(DecisionOutcome::Ask, PolicySource::DefaultAsk),
            ),
        ];
        for (name, trust, mode, capabilities, demand, expected) in cases {
            let req = request(trust, mode, capabilities);
            let action = PolicyAction {
                sandbox: demand,
                ..bash("cargo test")
            };
            let resolved = resolve(&req, &action);
            assert_eq!(resolved.decision, expected, "{name}");
            let sandbox_available = req.sandbox_capabilities.mandatory_sandbox_available();
            let expected_requirement = if req.trust.is_trusted() && !sandbox_available {
                SandboxRequirement::NotRequired
            } else {
                SandboxRequirement::Required
            };
            assert_eq!(
                resolved.effective.sandbox_required, expected_requirement,
                "{name}"
            );
            let expected_host = if req.trust.is_trusted() {
                HostExecution::Allowed
            } else {
                HostExecution::Forbidden
            };
            assert_eq!(resolved.effective.host_execution, expected_host, "{name}");
        }
    }

    #[test]
    fn unavailable_mandatory_sandbox_hard_deny_precedes_explicit_deny() {
        let req = PolicyRequest {
            user_settings: UserPolicySettings {
                deny_rules: vec!["bash".to_owned()],
                ..UserPolicySettings::default()
            },
            ..request(
                WorkspaceTrust::untrusted(),
                PermissionMode::Bypass,
                no_sandbox(),
            )
        };
        let action = bash("cargo test");
        assert_eq!(
            resolve_tool_permission(&req, &action),
            decision(DecisionOutcome::Deny, PolicySource::HardDeny)
        );
    }

    #[test]
    fn protected_paths_are_hard_denied_regardless_of_rules_grants_or_bypass() -> Result<(), String>
    {
        let temp = std::env::temp_dir();
        let protected_root = WorkspaceRoot::new(temp.join("openagent-protected-vault"))?;
        let protected_child = WorkspaceRoot::new(
            temp.join("openagent-protected-vault")
                .join("keys")
                .join("vault.json"),
        )?;
        let sibling = WorkspaceRoot::new(temp.join("openagent-protected-vault-other"))?;
        let workspace_file =
            WorkspaceRoot::new(temp.join("openagent-workspace").join("src").join("main.rs"))?;
        let case_variant = WorkspaceRoot::new(protected_child.as_str().to_uppercase())?;

        let modes = [
            PermissionMode::Ask,
            PermissionMode::AcceptEdits,
            PermissionMode::Plan,
            PermissionMode::Auto,
            PermissionMode::Bypass,
        ];
        for mode in modes {
            let req = PolicyRequest {
                user_settings: UserPolicySettings {
                    allow_rules: vec!["*".to_owned()],
                    ..UserPolicySettings::default()
                },
                session_grants: vec![run_grant("bash", "run-1")],
                protected_roots: vec![protected_root.clone()],
                ..request(WorkspaceTrust::trusted(1), mode, sandboxed())
            };
            let base = with_run(bash("cargo test"), "run-1", "call-1");
            for path in [
                protected_root.clone(),
                protected_child.clone(),
                case_variant.clone(),
            ] {
                let action = PolicyAction {
                    paths: vec![path],
                    ..base.clone()
                };
                assert_eq!(
                    resolve_tool_permission(&req, &action),
                    decision(DecisionOutcome::Deny, PolicySource::HardDeny),
                    "mode={mode:?} must hard deny protected path"
                );
            }
            for path in [sibling.clone(), workspace_file.clone()] {
                let action = PolicyAction {
                    paths: vec![path],
                    ..base.clone()
                };
                assert!(
                    !resolve_tool_permission(&req, &action).is_deny(),
                    "mode={mode:?} must not deny non-protected sibling or workspace path"
                );
            }
            let no_paths = resolve_tool_permission(&req, &base);
            assert!(!no_paths.is_deny());
        }

        let untrusted_req = PolicyRequest {
            protected_roots: vec![protected_root],
            ..request(
                WorkspaceTrust::untrusted(),
                PermissionMode::Bypass,
                no_sandbox(),
            )
        };
        let action = PolicyAction {
            paths: vec![protected_child],
            ..bash("cargo test")
        };
        assert_eq!(
            resolve_tool_permission(&untrusted_req, &action),
            decision(DecisionOutcome::Deny, PolicySource::HardDeny)
        );
        Ok(())
    }

    #[test]
    fn baseline_host_env_allowlist_allows_ordinary_shell_variables() {
        let policy = baseline_host_env_allowlist();
        assert!(!policy.is_empty());
        let expected = [
            "PATH",
            "PATHEXT",
            "HOME",
            "USERPROFILE",
            "HOMEDRIVE",
            "HOMEPATH",
            "USER",
            "LOGNAME",
            "SHELL",
            "LANG",
            "LC_ALL",
            "TERM",
            "TMPDIR",
            "TEMP",
            "TMP",
            "SYSTEMROOT",
            "COMSPEC",
            "WINDIR",
            "APPDATA",
            "LOCALAPPDATA",
            "PROGRAMDATA",
            "PROGRAMFILES",
            "OS",
        ];
        for name in expected {
            assert!(policy.allows(name), "baseline must allow {name}");
        }
        assert_eq!(policy.names().len(), expected.len());
        assert!(policy.allows("PATH"));
    }

    #[test]
    fn baseline_host_env_allowlist_matches_case_insensitively_on_windows() {
        let policy = baseline_host_env_allowlist();
        assert_eq!(
            policy.allows("Path"),
            cfg!(windows),
            "EnvPolicy::allows is ASCII case-insensitive on Windows and exact elsewhere"
        );
        assert_eq!(
            policy.allows("systemroot"),
            cfg!(windows),
            "EnvPolicy::allows is ASCII case-insensitive on Windows and exact elsewhere"
        );
    }

    #[test]
    fn baseline_host_env_allowlist_rejects_credential_like_variables() {
        let policy = baseline_host_env_allowlist();
        let denied = [
            "OPENAI_API_KEY",
            "OPENROUTER_API_KEY",
            "AWS_SECRET_ACCESS_KEY",
            "OPENAGENT_TEST_CANARY",
            "GITHUB_TOKEN",
            "DEEPSEEK_API_KEY",
        ];
        for name in denied {
            assert!(
                !policy.allows(name),
                "baseline must exclude credential-like variable {name}"
            );
        }
    }

    #[test]
    fn resolve_policy_carries_baseline_host_env_allowlist() {
        let mut req = request(
            WorkspaceTrust::trusted(1),
            PermissionMode::Ask,
            no_sandbox(),
        );
        req.user_settings.env_allowlist = baseline_host_env_allowlist();
        let policy = resolve_policy(&req);
        assert!(policy.env.allows("PATH"));
        assert!(policy.env.allows("HOME"));
        assert!(!policy.env.allows("OPENAI_API_KEY"));
        assert!(!policy.env.allows("OPENAGENT_TEST_CANARY"));
    }
}
