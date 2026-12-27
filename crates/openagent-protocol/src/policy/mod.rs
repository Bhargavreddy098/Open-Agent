//! Workspace trust, capability, and effective-policy contracts.
//!
//! Phase 0/1 of `docs/refactor-plan.md` places the foundational policy types
//! here so the pure resolver in `openagent-runtime` and the desktop shell share
//! one authority for trust, capability, and instruction provenance.

mod effective;
mod instructions;
#[cfg(test)]
mod tests;
mod trust;

pub use effective::{
    EffectivePolicy, EnvPolicy, HostExecution, NetworkPolicy, PolicyGeneration, SandboxRequirement,
};
pub use instructions::{ContentOrigin, InstructionBundle, PinnedSkill, WorkspaceInstructions};
pub use trust::{
    CapabilitySet, SandboxBackendKind, SandboxCapability, TrustLevel, WorkspaceRoot, WorkspaceTrust,
};
