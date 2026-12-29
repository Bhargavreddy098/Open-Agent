//! Pure policy resolver functions and the baseline host environment allowlist.

use super::matching::{is_protected, matches_any_allow_rule, matches_any_deny_rule};
use super::types::{
    ActionKind, DecisionOutcome, PolicyAction, PolicyDecision, PolicyRequest, PolicySource,
    ResolvedPolicy, SandboxDemand,
};
use openagent_protocol::PermissionMode;
use openagent_protocol::policy::{
    EffectivePolicy, EnvPolicy, HostExecution, PolicyGeneration, SandboxRequirement,
};

/// R3 deferral gate: trusted Windows workspaces only activate mandatory
/// `AppContainer` sandboxing when explicitly enabled here (default `false`).
/// `Untrusted` workspaces and explicit `SandboxRequirement::Required` always
/// require a sandbox regardless of this flag.
pub const TRUSTED_APPCONTAINER_ENABLED: bool = false;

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
    resolve_policy_with_appcontainer_gate(request, TRUSTED_APPCONTAINER_ENABLED)
}

/// Resolves the effective policy with an explicit `trusted_appcontainer_enabled`
/// gate split from the capability probe (`D9`, `R3`, `HR2-3`).
pub fn resolve_policy_with_appcontainer_gate(
    request: &PolicyRequest,
    trusted_appcontainer_enabled: bool,
) -> EffectivePolicy {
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
    let sandbox_required = if trusted && !(trusted_appcontainer_enabled && sandbox_available) {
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
/// [`super::Precedence::ORDER`] exactly:
///
/// 1. Hard deny for any path inside `request.protected_roots` (component-wise,
///    ASCII case-insensitive), or for an unavailable mandatory sandbox.
/// 2. Explicit deny rules from [`super::UserPolicySettings::deny_rules`].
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
    if matches_any_deny_rule(&request.user_settings.deny_rules, action) {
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
    if matches_any_allow_rule(&request.user_settings.allow_rules, action) {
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
