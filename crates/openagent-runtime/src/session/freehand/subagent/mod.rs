//! Bounded parallel subagent lifecycle, context types, and wave orchestration.

mod bash;
mod request;
mod runner;
mod wave;

pub(crate) use self::bash::run_subagent_bash;
pub(crate) use self::request::{parse_subagent_message, subagent_tool_call_signature};
pub(crate) use self::runner::run_bounded_subagent;
pub(crate) use self::wave::execute_subagent_wave;

use super::config::FreehandTurnConfig;
use super::tools::BashExecutor;
use crate::agent::AgentEvent;
use openagent_protocol::policy::PolicyGeneration;
use openagent_protocol::{
    RunUsage, SessionUsage, SubagentId, SubagentMode, SubagentRecord, SubagentStatus, ToolCallId,
};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Sender;
use std::time::Instant;

pub(crate) const SUBAGENT_MAX_TURNS: usize = 10;
pub(crate) const SUBAGENT_MAX_TOKENS: u64 = 50_000;
pub(crate) const SUBAGENT_TIMEOUT_SECS: u64 = 90;
pub(crate) const SUBAGENT_MAX_REPEATED_CALLS: u32 = 2;
pub(crate) const SUBAGENT_MAX_CONSECUTIVE_FAILURES: u32 = 3;

pub(crate) struct SubagentInvocation {
    pub(crate) call_id: String,
    pub(crate) tool_id: ToolCallId,
    pub(crate) args_map: BTreeMap<String, Value>,
    pub(crate) role: String,
    pub(crate) task: String,
    pub(crate) mode: SubagentMode,
}

pub(crate) struct SubagentRunResult {
    pub(crate) ok: bool,
    pub(crate) output_text: String,
    pub(crate) duration_ms: u64,
    pub(crate) child_usage: RunUsage,
    pub(crate) sub_id: SubagentId,
    pub(crate) rec: SubagentRecord,
    pub(crate) worktree_path: Option<PathBuf>,
    pub(crate) worktree_branch: Option<String>,
    pub(crate) changed_files: Vec<String>,
}

pub(crate) struct SubagentExecCtx<'a> {
    pub(crate) parent: &'a FreehandTurnConfig,
    pub(crate) session_allowed: &'a BTreeSet<String>,
    pub(crate) executor: &'a dyn BashExecutor,
    pub(crate) events: &'a Sender<AgentEvent>,
    pub(crate) cancel: &'a AtomicBool,
    pub(crate) shared_budget: &'a Mutex<SessionUsage>,
    pub(crate) active_subagents: &'a Mutex<BTreeMap<SubagentId, SubagentRecord>>,
    pub(crate) session_dir: &'a Path,
    /// Run identifier of the parent run, used to scope policy session grants
    /// for subagent bash calls.
    pub(crate) policy_run_id: &'a str,
    /// Policy generation pinned by the parent run; subagents inherit it so a
    /// revoked run cannot keep executing subagent bash.
    pub(crate) pinned_generation: PolicyGeneration,
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn finish_subagent(
    events: &Sender<AgentEvent>,
    active_subagents: &Mutex<BTreeMap<SubagentId, SubagentRecord>>,
    mut rec: SubagentRecord,
    status: SubagentStatus,
    activity: &str,
    output: Option<String>,
    error: Option<String>,
    child_usage: RunUsage,
    start: Instant,
    worktree_path: Option<PathBuf>,
    worktree_branch: Option<String>,
) -> SubagentRunResult {
    let dur = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
    rec.status = status;
    activity.clone_into(&mut rec.activity);
    rec.duration_ms = Some(dur);
    rec.output.clone_from(&output);
    rec.error.clone_from(&error);
    rec.tokens_used = child_usage.total_tokens();
    if let Ok(mut guard) = active_subagents.lock() {
        guard.remove(&rec.id);
    }
    let _ = events.send(AgentEvent::SubagentUpdate(rec.clone()));
    let ok = matches!(status, SubagentStatus::Completed);
    let text = if ok {
        output.unwrap_or_else(|| "(no subagent response)".to_owned())
    } else {
        error.unwrap_or_else(|| "Subagent failed.".to_owned())
    };
    let sub_id = rec.id.clone();
    SubagentRunResult {
        ok,
        output_text: text,
        duration_ms: dur,
        child_usage,
        sub_id,
        rec,
        worktree_path,
        worktree_branch,
        changed_files: Vec::new(),
    }
}

pub(crate) fn update_active_subagent(
    events: &Sender<AgentEvent>,
    active_subagents: &Mutex<BTreeMap<SubagentId, SubagentRecord>>,
    rec: &SubagentRecord,
) {
    if let Ok(mut guard) = active_subagents.lock() {
        guard.insert(rec.id.clone(), rec.clone());
    }
    let _ = events.send(AgentEvent::SubagentUpdate(rec.clone()));
}

pub(crate) fn finalize_active_subagents(
    events: &Sender<AgentEvent>,
    active_subagents: &Mutex<BTreeMap<SubagentId, SubagentRecord>>,
    cancelled: bool,
) {
    let leftover: Vec<SubagentRecord> = match active_subagents.lock() {
        Ok(mut guard) => std::mem::take(&mut *guard).into_values().collect(),
        Err(poisoned) => std::mem::take(&mut *poisoned.into_inner())
            .into_values()
            .collect(),
    };
    for mut rec in leftover {
        if rec.status.is_active() {
            rec.status = if cancelled {
                SubagentStatus::Cancelled
            } else {
                SubagentStatus::Failed
            };
            rec.activity = if cancelled {
                "Cancelled".to_owned()
            } else {
                "Parent stopped".to_owned()
            };
            rec.error = Some(if cancelled {
                "Subagent cancelled with parent run.".to_owned()
            } else {
                "Parent run exited before subagent completed.".to_owned()
            });
            let _ = events.send(AgentEvent::SubagentUpdate(rec));
        }
    }
}
