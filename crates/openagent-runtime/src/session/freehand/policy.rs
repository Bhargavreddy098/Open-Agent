//! Workspace policy request construction, trust gates, and permission resolution.

use super::config::FreehandTurnConfig;
use crate::policy::{
    ActionKind, GrantScope, PolicyAction, PolicyDecision, PolicyRequest, PolicySource,
    SandboxDemand, SessionGrant, UserPolicySettings, baseline_host_env_allowlist,
    resolve_tool_permission,
};
use crate::store::default_data_dir;
use crate::tools::{ResolvedMcpTool, is_safe_auto_bash_command};
use openagent_protocol::policy::{
    CapabilitySet, EffectivePolicy, PolicyGeneration, TrustLevel, WorkspaceRoot, WorkspaceTrust,
};
use openagent_protocol::{PermissionMode, PluginPermissionPolicy, SkillInfo, ToolApprovalDefault};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::atomic::Ordering;

/// command. This matcher mirrors the rule semantics `tools.rs::evaluate_permission`
/// applies to persistent allow rules (`tool:prefix*` or exact `tool:argument`),
/// restricted to the scoped `tool:argument` form. Bare tool-name entries remain
/// handled by `evaluate_permission` itself for backward compatibility.
pub(super) fn session_grant_covers(
    session_allowed: &BTreeSet<String>,
    tool_name: &str,
    args: &BTreeMap<String, Value>,
) -> bool {
    session_allowed.iter().any(|rule| {
        let Some((pat_tool, pat_arg)) = rule.trim().split_once(':') else {
            return false;
        };
        let is_bash = tool_name == "bash";
        let tool_matches = pat_tool == tool_name || (is_bash && pat_tool == "run_command");
        if !tool_matches {
            return false;
        }
        let target = if is_bash {
            args.get("command").and_then(Value::as_str).unwrap_or("")
        } else {
            args.get("path").and_then(Value::as_str).unwrap_or("")
        };
        // Bash session grants are matched literally without `*`-stripping so a
        // command ending in `*` can never escalate into a prefix wildcard.
        if is_bash {
            return target == pat_arg;
        }
        match pat_arg.strip_suffix('*') {
            // Wildcard rules need a non-empty prefix so a scoped grant can never
            // degrade into a tool-wide `tool:*` allowance.
            Some(prefix) if !prefix.is_empty() => target.trim_start().starts_with(prefix),
            _ => target == pat_arg,
        }
    })
}

/// Data-directory entries that are always hard-denied for path-targeted actions.
///
/// `store.json` and `provider-secrets.json` are direct files under the data
/// directory (private constants in `store.rs` / `secrets.rs`); the log,
/// crash, and diagnostics directories use the public `telemetry` constants.
pub(super) const PROTECTED_FILE_ENTRIES: [&str; 2] = ["store.json", "provider-secrets.json"];
pub(super) const PROTECTED_DIR_ENTRIES: [&str; 3] = [
    crate::telemetry::LOG_DIR_NAME,
    crate::telemetry::CRASH_DIR_NAME,
    crate::telemetry::DIAGNOSTICS_DIR_NAME,
];

/// Builds the protected roots for one run from the application data directory.
///
/// Protected roots are hard-denied at precedence rank 1 for any action that
/// declares a path inside them. Only app-owned data is protected: the store
/// file, the secrets file, and the log/crash/diagnostics directories. The
/// data directory itself is deliberately NOT protected because isolated
/// subagent git worktrees live under `<data_dir>/worktrees` and must stay
/// usable.
///
/// OS-root handling: `WorkspaceRoot::new` rejects bare filesystem roots
/// (`C:\`, `/`), relative paths, and `..` components, so a degenerate data
/// directory entry can never become a protected root; such candidates are
/// skipped. Canonicalization is best-effort — entries that do not exist yet
/// fall back to their absolute spelling — and containment checks stay lexical
/// because handle-based TOCTOU-safe containment is Phase 1 work.
pub(super) fn protected_policy_roots(data_dir: &Path) -> Vec<WorkspaceRoot> {
    PROTECTED_FILE_ENTRIES
        .iter()
        .chain(PROTECTED_DIR_ENTRIES.iter())
        .map(|name| data_dir.join(name))
        .filter_map(|path| {
            let canonical = std::fs::canonicalize(&path).unwrap_or(path);
            WorkspaceRoot::new(canonical).ok()
        })
        .collect()
}

/// Returns the trust level carried by a persisted workspace trust record.
pub(super) fn trust_level_of(trust: &WorkspaceTrust) -> TrustLevel {
    match trust {
        WorkspaceTrust::Trusted { .. } => TrustLevel::Trusted,
        WorkspaceTrust::Untrusted => TrustLevel::Untrusted,
    }
}

/// Returns whether extension lifecycle hooks may run for this run.
///
/// Workspace hooks are repository-authored shell commands. When the workspace
/// is untrusted they stay inactive even if the caller supplied an extension
/// snapshot: no `PreToolUse`, `PostToolUse`, or `OnTurnEnd` hook executes and
/// no `HookExecuted` event is emitted until trust is granted.
pub(super) fn hooks_active_for_trust(config: &FreehandTurnConfig) -> bool {
    matches!(trust_level_of(&config.workspace_trust), TrustLevel::Trusted)
}

/// Returns whether one discovered skill may be advertised and loaded in this run.
///
/// Skills from the workspace itself (`scope == "workspace"`) stay inactive
/// while the workspace is untrusted: they do not enable `load_skill` in the
/// tool definitions and cannot be loaded by id. Global and plugin skills stay
/// available.
pub(super) fn skill_usable_for_trust(skill: &SkillInfo, config: &FreehandTurnConfig) -> bool {
    matches!(trust_level_of(&config.workspace_trust), TrustLevel::Trusted)
        || skill.scope != "workspace"
}

/// Builds the pure [`PolicyRequest`] for one Freehand run.
///
/// Input mapping from the live harness state:
///
/// - `permission_mode` (+ `bypass_enabled`): `Bypass` only reaches the
///   resolver when the bypass toggle is on; otherwise a `Bypass` mode request
///   would auto-allow everything the legacy gate denies, so the mode
///   degrades to `Ask` for gating purposes.
/// - `persistent_rules` map to `allow_rules` and `deny_rules` map straight to
///   the resolver's explicit deny level (MCP plugin policies extend the
///   per-call request in [`mcp_policy_request`]).
/// - `session_allowed` entries become [`SessionGrant`]s scoped to this run,
///   issued at run start with no expiry; mid-run approvals are appended via
///   [`note_run_session_grant`].
/// - Protected roots come from the data directory via [`protected_policy_roots`].
/// - `now_ms` comes from [`now_ms`].
///
/// - Trust ceiling: `config.workspace_trust`, the persisted record resolved by
///   the caller through [`crate::trust`] (missing records fail closed to
///   `Untrusted`).
///
/// STAGED inputs (see `docs/development/policy.md`):
///
/// - Sandbox demand: [`CapabilitySet::host_process`] because no mandatory
///   sandbox backend exists yet; host-process execution is never a mandatory
///   sandbox, so trusted workspaces resolve to `sandbox_required: NotRequired`.
pub(super) fn build_policy_request(
    config: &FreehandTurnConfig,
    run_id: &str,
    session_allowed: &BTreeSet<String>,
    now: u64,
) -> PolicyRequest {
    let resolver_mode =
        if matches!(config.permission_mode, PermissionMode::Bypass) && !config.bypass_enabled {
            // Legacy gate: Bypass auto-allows only when the bypass toggle is on;
            // without it the mode behaves like Ask for tool gating.
            PermissionMode::Ask
        } else {
            config.permission_mode
        };
    let session_grants = session_allowed
        .iter()
        .map(|rule| {
            SessionGrant::new(
                rule.clone(),
                GrantScope::Run {
                    run_id: run_id.to_owned(),
                },
                now,
                None,
            )
        })
        .collect();
    let data_dir = config.data_dir.clone().unwrap_or_else(default_data_dir);
    PolicyRequest {
        trust: config.workspace_trust.clone(),
        user_settings: UserPolicySettings {
            deny_rules: config.deny_rules.clone(),
            allow_rules: config.persistent_rules.clone(),
            env_allowlist: baseline_host_env_allowlist(),
            ..UserPolicySettings::default()
        },
        session_grants,
        permission_mode: resolver_mode,
        // STAGED: no mandatory sandbox backend exists; host-process execution
        // is never a mandatory sandbox.
        sandbox_capabilities: CapabilitySet::host_process(),
        now_ms: now,
        workspace_root: WorkspaceRoot::new(&config.workspace_root).ok(),
        protected_roots: protected_policy_roots(&data_dir),
        previous_policy: None,
    }
}

/// Returns the live policy generation from `config`, preferring `policy_epoch`
/// over the legacy atomic counter. Returns `None` when neither handle is set.
pub(super) fn live_policy_generation(config: &FreehandTurnConfig) -> Option<PolicyGeneration> {
    if let Some(epoch) = config.policy_epoch.as_ref() {
        return Some(epoch.live_generation());
    }
    config
        .live_policy_generation
        .as_ref()
        .map(|live| PolicyGeneration::new(live.load(Ordering::Acquire)))
}

/// Returns whether the run's pinned policy generation still matches the live
/// generation. Fails closed (`false`) when no live generation handle was supplied.
pub(super) fn policy_generation_is_current(
    config: &FreehandTurnConfig,
    pinned: PolicyGeneration,
) -> bool {
    live_policy_generation(config) == Some(pinned)
}

/// Records a mid-run session approval so the resolver sees it immediately.
///
/// The run request is built once at run start; "Allow session"/"Allow always"
/// approvals insert into `session_allowed` mid-run and must also enter the
/// request's grant list, scoped to this run with no expiry.
/// Returns the human-readable effective sandbox label shown in permission prompts.
pub(super) fn effective_sandbox_label(effective: &EffectivePolicy) -> String {
    if effective.sandbox_required.is_required() {
        "sandbox required (unavailable - no admitted backend)".to_owned()
    } else {
        "host-process (no OS sandbox admitted)".to_owned()
    }
}

/// Resolves the absolute working directory shown in permission prompts.
///
/// An already-absolute workspace root is kept verbatim so the prompt matches
/// the configured path; a relative root is canonicalized and falls back to the
/// configured spelling if canonicalization fails.
pub(super) fn permission_cwd(workspace_root: &Path) -> Option<String> {
    if workspace_root.as_os_str().is_empty() {
        return None;
    }
    let absolute = if workspace_root.is_absolute() {
        workspace_root.to_path_buf()
    } else {
        std::fs::canonicalize(workspace_root).unwrap_or_else(|_| workspace_root.to_path_buf())
    };
    Some(absolute.to_string_lossy().into_owned())
}

pub(super) fn note_run_session_grant(
    request: &mut PolicyRequest,
    rule: &str,
    run_id: &str,
    issued_at: u64,
) {
    request.session_grants.push(SessionGrant::new(
        rule,
        GrantScope::Run {
            run_id: run_id.to_owned(),
        },
        issued_at,
        None,
    ));
}

/// Keeps the legacy Auto-mode safe-command gate on top of the resolver.
///
/// The frozen resolver's `Auto` mode default allows execution, but pre-wiring
/// behavior (and `docs/runtime/tools-and-permissions.md`) only auto-runs safe,
/// non-chained bash prefixes in Auto mode. A mode-default `Allow` for a
/// non-safe command is therefore downgraded to a default ask; session grants,
/// persistent allow rules, and explicit denies keep their resolver outcomes.
pub(super) fn auto_mode_gate(
    request: &PolicyRequest,
    command: &str,
    decision: PolicyDecision,
) -> PolicyDecision {
    if decision.is_allow()
        && decision.source == PolicySource::ModeDefault
        && request.permission_mode == PermissionMode::Auto
        && !is_safe_auto_bash_command(command)
    {
        return PolicyDecision::ask(PolicySource::DefaultAsk);
    }
    decision
}

/// Resolves one bash action through the pure policy resolver.
///
/// Bash keeps command-string rule matching exactly as before: the action
/// target is the raw command text and `paths` stays empty because path
/// parsing of bash command strings is out of scope (TOCTOU minefield).
pub(super) fn resolve_bash_permission(
    request: &PolicyRequest,
    command: &str,
    run_id: &str,
    tool_call_id: Option<&str>,
) -> PolicyDecision {
    let mut action = PolicyAction::new(
        "bash",
        command,
        ActionKind::Execute,
        SandboxDemand::HostOrSandbox,
    );
    action.run_id = Some(run_id.to_owned());
    action.tool_call_id = tool_call_id.map(str::to_owned);
    let decision = resolve_tool_permission(request, &action);
    tracing::debug!(
        outcome = ?decision.outcome,
        precedence = decision.source.precedence().rank(),
        "policy decision for bash"
    );
    auto_mode_gate(request, command, decision)
}

/// Extends the run request for one MCP tool call with plugin and server policies.
///
/// The MCP action is shaped as tool `mcp__<server_id>` targeting the original
/// MCP tool name, so the resolver's single rule grammar covers the persistent
/// and session forms the legacy evaluator accepted (`mcp__<id>:<tool>`,
/// `mcp__<id>:*`, bare `mcp__<id>`). Plugin `denied_tools`/`allowed_tools`
/// patterns (matched against the original tool name) become
/// `mcp__<id>:<pattern>` deny/allow rules, and a `Deny`/`Allow` default policy
/// becomes `mcp__<id>:*`. Legacy bare slug-form entries (`mcp__<id>__<tool>`)
/// predate this wiring and are not matched by the frozen rule grammar.
pub(super) fn mcp_policy_request(
    base: &PolicyRequest,
    server_id: &str,
    server_default: ToolApprovalDefault,
    plugin_policy: Option<&PluginPermissionPolicy>,
) -> PolicyRequest {
    let mut request = base.clone();
    let server_prefix = format!("mcp__{server_id}:");
    if let Some(policy) = plugin_policy {
        for pattern in &policy.denied_tools {
            request
                .user_settings
                .deny_rules
                .push(format!("{server_prefix}{pattern}"));
        }
        for pattern in &policy.allowed_tools {
            request
                .user_settings
                .allow_rules
                .push(format!("{server_prefix}{pattern}"));
        }
        if matches!(policy.default_mcp_policy, ToolApprovalDefault::Deny) {
            request
                .user_settings
                .deny_rules
                .push(format!("{server_prefix}*"));
        }
        if matches!(policy.default_mcp_policy, ToolApprovalDefault::Allow) {
            request
                .user_settings
                .allow_rules
                .push(format!("{server_prefix}*"));
        }
    }
    if matches!(server_default, ToolApprovalDefault::Deny) {
        request
            .user_settings
            .deny_rules
            .push(format!("{server_prefix}*"));
    }
    if matches!(server_default, ToolApprovalDefault::Allow) {
        request
            .user_settings
            .allow_rules
            .push(format!("{server_prefix}*"));
    }
    request
}

/// Builds the [`PolicyAction`] for one resolved MCP tool call.
///
/// MCP tools are classified as [`ActionKind::Network`] because they are
/// outbound calls to a server; that kind reproduces the legacy mode behavior
/// exactly (`Ask`/`AcceptEdits`/`Auto` prompt, `Plan` denies, `Bypass` allows
/// inside the deny rules).
pub(super) fn mcp_policy_action(
    resolved: &ResolvedMcpTool,
    run_id: &str,
    tool_call_id: Option<&str>,
) -> PolicyAction {
    let mut action = PolicyAction::new(
        format!("mcp__{}", resolved.server_id),
        resolved.tool_name.clone(),
        ActionKind::Network,
        SandboxDemand::HostOrSandbox,
    );
    action.run_id = Some(run_id.to_owned());
    action.tool_call_id = tool_call_id.map(str::to_owned);
    action
}
