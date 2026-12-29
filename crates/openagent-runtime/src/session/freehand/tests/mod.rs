//! FREEHAND harness unit tests split by theme.

use super::compaction::guard_compaction_candidate;
use super::instructions::{compiled_request_messages, compiled_request_messages_cached};
use super::lease::normalize_lease_workspace_id;
use super::transcript::{INSTRUCTION_BUNDLE_FILE, load_transcript};
use super::*;
use crate::db::{
    LeaseOwner, LeaseRequest, RetryClass, SqliteError, SqliteStore, SqliteWriterHandle,
};
use crate::gateway::handle::CancelHandle;
use crate::mcp::McpConnectionPool;
use crate::policy::{ActionKind, GrantScope, PolicyAction, SandboxDemand, resolve_tool_permission};
use openagent_protocol::policy::{
    EffectivePolicy, EnvPolicy, HostExecution, NetworkPolicy, SandboxRequirement, WorkspaceRoot,
    WorkspaceTrust,
};
use openagent_protocol::{
    AuthHeaderMode, EffortLevel, FreehandConfig, HookConfig, McpServerConfig, McpServerStatus,
    PluginPermissionPolicy, SessionId, SkillInfo, ToolApprovalDefault,
};
use serde_json::json;
use std::io::{Read as _, Write as _};
use std::net::TcpListener;
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

mod support;
use support::*;

mod artifacts;
mod billing_and_replay_guard;
mod canonical_blocks;
mod core_loop;
mod durability_t0_t5;
mod durability_t0_t5_guards;
mod g1_g6_compaction_privacy;
mod g2_pre_approval_validation;
mod leases_and_billing;
mod loop_limits_and_repair;
mod phase3_safety;
mod policy_gate;
mod policy_modes_and_mcp;
mod r1_safety;
mod r3_safety;
mod r5_safety;
mod recovery_471;
mod request_compilation_and_skills;
mod shell_and_permissions;
mod skills_and_policy_requests;
mod streams_and_grant_safety;
mod subagents_and_streams;
mod transcript_and_subagents;
mod unified_main_turn;
mod unified_subagent;
