use super::*;
use openagent_protocol::PermissionMode;
use openagent_protocol::policy::{
    CapabilitySet, EnvPolicy, HostExecution, NetworkPolicy, PolicyGeneration, SandboxCapability,
    SandboxRequirement, WorkspaceRoot, WorkspaceTrust,
};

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

fn request(trust: WorkspaceTrust, mode: PermissionMode, sandbox: CapabilitySet) -> PolicyRequest {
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

mod grants;
mod modes;
mod overrides;
mod sandbox;
