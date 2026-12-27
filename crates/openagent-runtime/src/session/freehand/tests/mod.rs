//! FREEHAND harness unit tests split by theme.

use super::compaction::guard_compaction_candidate;
use super::instructions::{compiled_request_messages, compiled_request_messages_cached};
use super::lease::normalize_lease_workspace_id;
use super::transcript::{INSTRUCTION_BUNDLE_FILE, load_transcript};
use super::*;
use crate::db::{LeaseOwner, LeaseRequest, RetryClass, SqliteError, SqliteStore};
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

mod billing_and_replay_guard;
mod core_loop;
mod leases_and_billing;
mod loop_limits_and_repair;
mod phase3_safety;
mod policy_modes_and_mcp;
mod r1_safety;
mod request_compilation_and_skills;
mod shell_and_permissions;
mod skills_and_policy_requests;
mod streams_and_grant_safety;
mod subagents_and_streams;
mod transcript_and_subagents;
