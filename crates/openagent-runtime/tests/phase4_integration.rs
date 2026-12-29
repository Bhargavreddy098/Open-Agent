//! Consolidated Tier (`b1`) runtime integration test binary for Phase 4.

#[path = "phase4_integration/support.rs"]
mod support;

#[path = "phase4_integration/audit_f.rs"]
mod audit_f;
#[path = "phase4_integration/bridge_and_process.rs"]
mod bridge_and_process;
#[path = "phase4_integration/gateway_loops.rs"]
mod gateway_loops;
#[path = "phase4_integration/http_probes.rs"]
mod http_probes;
#[path = "phase4_integration/legacy_safety.rs"]
mod legacy_safety;
#[path = "phase4_integration/mcp_and_budgets.rs"]
mod mcp_and_budgets;
#[path = "phase4_integration/recovery_and_migrations.rs"]
mod recovery_and_migrations;
#[path = "phase4_integration/replay_and_multimodal.rs"]
mod replay_and_multimodal;
#[path = "phase4_integration/subagent_cas.rs"]
mod subagent_cas;
