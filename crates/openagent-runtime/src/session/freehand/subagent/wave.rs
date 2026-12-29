//! Parallel subagent wave scheduling, worktree isolation, and conflict detection.

use super::super::POLICY_CHANGED_TOOL_MESSAGE;
use super::super::policy::policy_generation_is_current;
use super::super::policy_gate::policy_gate_from_config;
use super::super::run_bounded_subagent;

use super::super::MAX_CONCURRENT_SUBAGENTS;
use super::{SubagentExecCtx, SubagentInvocation, SubagentRunResult};
use crate::agent::AgentEvent;
use crate::git::{add_worktree, read_git_status_full, remove_worktree};
use crate::store::{new_id, now_ms};
use openagent_protocol::{
    PermissionMode, RunUsage, SubagentId, SubagentMode, SubagentRecord, SubagentStatus,
};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::Ordering;

fn wave_revoked(ctx: &SubagentExecCtx<'_>) -> bool {
    !policy_generation_is_current(ctx.parent, ctx.pinned_generation)
        || policy_gate_from_config(ctx.parent)
            .is_some_and(|gate| gate.live_generation() != ctx.pinned_generation)
}

fn wave_cancelled(ctx: &SubagentExecCtx<'_>) -> bool {
    ctx.cancel_handle.is_cancelled() || ctx.cancel.load(Ordering::Relaxed)
}

#[allow(clippy::too_many_arguments)]
fn make_aborted_result(
    ctx: &SubagentExecCtx<'_>,
    inv: &SubagentInvocation,
    sub_id: SubagentId,
    status: SubagentStatus,
    activity: &str,
    msg: &str,
    worktree_path: Option<PathBuf>,
    worktree_branch: Option<String>,
) -> SubagentRunResult {
    if let Ok(mut guard) = ctx.active_subagents.lock() {
        guard.remove(&sub_id);
    }
    let rec = SubagentRecord {
        id: sub_id.clone(),
        session_id: ctx.parent.session_id.clone(),
        role: inv.role.clone(),
        task: inv.task.clone(),
        status,
        activity: activity.to_owned(),
        output: None,
        error: Some(msg.to_owned()),
        started_at: now_ms(),
        duration_ms: Some(0),
        tokens_used: 0,
        tool_calls_count: 0,
    };
    let _ = ctx.events.send(AgentEvent::SubagentUpdate(rec.clone()));
    SubagentRunResult {
        ok: false,
        output_text: msg.to_owned(),
        duration_ms: 0,
        child_usage: RunUsage::default(),
        sub_id,
        rec,
        worktree_path,
        worktree_branch,
        changed_files: Vec::new(),
    }
}

fn abort_status_and_msg(ctx: &SubagentExecCtx<'_>) -> (SubagentStatus, &'static str, &'static str) {
    if wave_revoked(ctx) {
        (
            SubagentStatus::Failed,
            "Policy revoked",
            POLICY_CHANGED_TOOL_MESSAGE,
        )
    } else {
        (
            SubagentStatus::Cancelled,
            "Cancelled",
            "Subagent cancelled.",
        )
    }
}

#[allow(clippy::too_many_lines)]
pub(crate) fn execute_subagent_wave<F>(
    ctx: &SubagentExecCtx<'_>,
    invocations: &[SubagentInvocation],
    on_child_done: &F,
) -> Vec<SubagentRunResult>
where
    F: Fn(usize, &SubagentRunResult) + Sync,
{
    if invocations.is_empty() {
        return Vec::new();
    }
    // Defense-in-depth: never create worktrees or spawn write subagents in Plan mode,
    // when already cancelled, or under a revoked policy generation.
    let mut ordered_results: Vec<Option<SubagentRunResult>> =
        (0..invocations.len()).map(|_| None).collect();
    let initial_revoked = wave_revoked(ctx);
    let initial_cancelled = wave_cancelled(ctx);

    let mut read_only_indices = Vec::new();
    let mut write_indices = Vec::new();
    for (idx, inv) in invocations.iter().enumerate() {
        if initial_revoked || initial_cancelled {
            let (status, activity, msg) = if initial_revoked {
                (
                    SubagentStatus::Failed,
                    "Policy revoked",
                    POLICY_CHANGED_TOOL_MESSAGE,
                )
            } else {
                (
                    SubagentStatus::Cancelled,
                    "Cancelled",
                    "Subagent cancelled.",
                )
            };
            let res = make_aborted_result(
                ctx,
                inv,
                SubagentId::new(new_id("sub")),
                status,
                activity,
                msg,
                None,
                None,
            );
            on_child_done(idx, &res);
            ordered_results[idx] = Some(res);
            continue;
        }
        match inv.mode {
            SubagentMode::Write if matches!(ctx.parent.permission_mode, PermissionMode::Plan) => {
                let res = make_aborted_result(
                    ctx,
                    inv,
                    SubagentId::new(new_id("sub")),
                    SubagentStatus::Failed,
                    "Denied in Plan mode",
                    "Write subagents are denied in Plan mode (read-only).",
                    None,
                    None,
                );
                on_child_done(idx, &res);
                ordered_results[idx] = Some(res);
            }
            SubagentMode::Write => write_indices.push(idx),
            _ => read_only_indices.push(idx),
        }
    }

    let has_write = !write_indices.is_empty();
    let is_git_repo = has_write && read_git_status_full(&ctx.parent.workspace_root).is_repo;
    let wt_base = ctx.parent.resolved_worktree_base(ctx.session_dir);

    // Run read-only subagents in parallel waves capped at MAX_CONCURRENT_SUBAGENTS.
    let mut ro_chunks = read_only_indices.chunks(MAX_CONCURRENT_SUBAGENTS);
    while let Some(chunk) = ro_chunks.next() {
        if wave_revoked(ctx) || wave_cancelled(ctx) {
            let (status, activity, msg) = abort_status_and_msg(ctx);
            for idx in std::iter::once(chunk).chain(ro_chunks).flatten().copied() {
                let res = make_aborted_result(
                    ctx,
                    &invocations[idx],
                    SubagentId::new(new_id("sub")),
                    status,
                    activity,
                    msg,
                    None,
                    None,
                );
                on_child_done(idx, &res);
                ordered_results[idx] = Some(res);
            }
            break;
        }
        let chunk_results: Vec<(usize, SubagentRunResult)> = std::thread::scope(|scope| {
            let handles: Vec<_> = chunk
                .iter()
                .map(|&idx| {
                    let inv = &invocations[idx];
                    let sub_id = SubagentId::new(new_id("sub"));
                    let sub_id_join = sub_id.clone();
                    let ws = ctx.parent.workspace_root.clone();
                    let role = inv.role.clone();
                    let task = inv.task.clone();
                    let handle = scope.spawn(move || {
                        let res = run_bounded_subagent(
                            ctx,
                            &sub_id,
                            &role,
                            &task,
                            SubagentMode::ReadOnly,
                            &ws,
                            None,
                            None,
                        );
                        on_child_done(idx, &res);
                        (idx, res)
                    });
                    (idx, sub_id_join, handle)
                })
                .collect();
            handles
                .into_iter()
                .map(|(idx, sub_id, h)| {
                    if let Ok(pair) = h.join() {
                        pair
                    } else {
                        let res = make_aborted_result(
                            ctx,
                            &invocations[idx],
                            sub_id,
                            SubagentStatus::Failed,
                            "Worker panicked",
                            "Subagent worker thread terminated unexpectedly.",
                            None,
                            None,
                        );
                        on_child_done(idx, &res);
                        (idx, res)
                    }
                })
                .collect()
        });
        for (idx, res) in chunk_results {
            ordered_results[idx] = Some(res);
        }
    }

    // Run write subagents: isolated git worktrees in parallel when git repo, else strictly serialized.
    if is_git_repo {
        let mut reported = vec![false; invocations.len()];
        let mut wt_chunks = write_indices.chunks(MAX_CONCURRENT_SUBAGENTS);
        while let Some(chunk) = wt_chunks.next() {
            if wave_revoked(ctx) || wave_cancelled(ctx) {
                let (status, activity, msg) = abort_status_and_msg(ctx);
                for idx in std::iter::once(chunk).chain(wt_chunks).flatten().copied() {
                    let res = make_aborted_result(
                        ctx,
                        &invocations[idx],
                        SubagentId::new(new_id("sub")),
                        status,
                        activity,
                        msg,
                        None,
                        None,
                    );
                    on_child_done(idx, &res);
                    reported[idx] = true;
                    ordered_results[idx] = Some(res);
                }
                break;
            }
            let mut prepared = Vec::new();
            for &idx in chunk {
                if wave_revoked(ctx) || wave_cancelled(ctx) {
                    let (status, activity, msg) = abort_status_and_msg(ctx);
                    let res = make_aborted_result(
                        ctx,
                        &invocations[idx],
                        SubagentId::new(new_id("sub")),
                        status,
                        activity,
                        msg,
                        None,
                        None,
                    );
                    on_child_done(idx, &res);
                    reported[idx] = true;
                    ordered_results[idx] = Some(res);
                    continue;
                }
                let inv = &invocations[idx];
                let sub_id = SubagentId::new(new_id("sub"));
                let branch = format!("openagent/sub/{}", sub_id.as_str());
                let wt_path = wt_base.join(sub_id.as_str());
                if let Err(err) = std::fs::create_dir_all(&wt_base) {
                    let res = make_aborted_result(
                        ctx,
                        inv,
                        sub_id,
                        SubagentStatus::Failed,
                        "Worktree setup failed",
                        &format!("Failed to create worktree directory: {err}"),
                        None,
                        None,
                    );
                    on_child_done(idx, &res);
                    reported[idx] = true;
                    ordered_results[idx] = Some(res);
                    continue;
                }
                if wave_revoked(ctx) || wave_cancelled(ctx) {
                    let (status, activity, msg) = abort_status_and_msg(ctx);
                    let res =
                        make_aborted_result(ctx, inv, sub_id, status, activity, msg, None, None);
                    on_child_done(idx, &res);
                    reported[idx] = true;
                    ordered_results[idx] = Some(res);
                    continue;
                }
                match add_worktree(&ctx.parent.workspace_root, &branch, &wt_path) {
                    Ok(_) => prepared.push((idx, sub_id, wt_path, branch)),
                    Err(err) => {
                        let msg = format!(
                            "Failed to create isolated git worktree `{}`: {err}",
                            wt_path.display()
                        );
                        let res = make_aborted_result(
                            ctx,
                            inv,
                            sub_id,
                            SubagentStatus::Failed,
                            "Worktree setup failed",
                            &msg,
                            None,
                            None,
                        );
                        on_child_done(idx, &res);
                        reported[idx] = true;
                        ordered_results[idx] = Some(res);
                    }
                }
            }

            if prepared.is_empty() {
                continue;
            }
            let chunk_results: Vec<(usize, SubagentRunResult)> = std::thread::scope(|scope| {
                let handles: Vec<_> = prepared
                    .into_iter()
                    .map(|(idx, sub_id, wt_path, branch)| {
                        let inv = &invocations[idx];
                        let role = inv.role.clone();
                        let task = inv.task.clone();
                        let ws = wt_path.clone();
                        let sub_id_join = sub_id.clone();
                        let wt_join = wt_path.clone();
                        let branch_join = branch.clone();
                        let handle = scope.spawn(move || {
                            let res = run_bounded_subagent(
                                ctx,
                                &sub_id,
                                &role,
                                &task,
                                SubagentMode::Write,
                                &ws,
                                Some(wt_path),
                                Some(branch),
                            );
                            // Git-repo write waves defer `on_child_done` until after same-file
                            // conflict detection so a conflicted child is never durably recorded
                            // as `confirmed` before flipping to `Failed`.
                            (idx, res)
                        });
                        (idx, sub_id_join, wt_join, branch_join, handle)
                    })
                    .collect();
                handles
                    .into_iter()
                    .map(|(idx, sub_id, wt_path, branch, h)| {
                        if let Ok(pair) = h.join() {
                            pair
                        } else {
                            (
                                idx,
                                make_aborted_result(
                                    ctx,
                                    &invocations[idx],
                                    sub_id,
                                    SubagentStatus::Failed,
                                    "Worker panicked",
                                    "Subagent worker thread terminated unexpectedly.",
                                    Some(wt_path),
                                    Some(branch),
                                ),
                            )
                        }
                    })
                    .collect()
            });
            for (idx, res) in chunk_results {
                ordered_results[idx] = Some(res);
            }
        }

        // Same-file write conflict detection across all write worktrees in this wave.
        let mut file_owners: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for &idx in &write_indices {
            if let Some(Some(res)) = ordered_results.get_mut(idx)
                && let Some(wt_path) = res.worktree_path.as_deref()
            {
                let status = read_git_status_full(wt_path);
                let changed: Vec<String> = status.files.into_iter().map(|f| f.path).collect();
                for path in &changed {
                    file_owners.entry(path.clone()).or_default().push(idx);
                }
                res.changed_files = changed;
            }
        }
        let conflicting_files: Vec<String> = file_owners
            .iter()
            .filter(|(_, owners)| owners.len() >= 2)
            .map(|(path, _)| path.clone())
            .collect();

        for &idx in &write_indices {
            if let Some(Some(res)) = ordered_results.get_mut(idx)
                && let Some(wt_path) = res.worktree_path.clone()
            {
                let branch = res.worktree_branch.clone().unwrap_or_default();
                let wt_str = wt_path.display().to_string();
                if res.changed_files.is_empty() {
                    let _ = remove_worktree(&ctx.parent.workspace_root, &wt_str);
                    continue;
                }
                let my_conflicts: Vec<&str> = res
                    .changed_files
                    .iter()
                    .filter(|p| conflicting_files.contains(p))
                    .map(String::as_str)
                    .collect();
                if my_conflicts.is_empty() {
                    let note = format!(
                        "\n\n[worktree changes] Preserved worktree `{wt_str}` (branch `{branch}`). Changed file(s): {}.",
                        res.changed_files.join(", ")
                    );
                    res.output_text.push_str(&note);
                    res.rec.output = Some(res.output_text.clone());
                    let _ = ctx.events.send(AgentEvent::SubagentUpdate(res.rec.clone()));
                } else {
                    let report = format!(
                        "\n\n[worktree conflict] Preserved worktree `{wt_str}` (branch `{branch}`). Conflicting file(s) modified by multiple write subagents: {}. Modified files: {}. Resolve manually before merging or removing.",
                        my_conflicts.join(", "),
                        res.changed_files.join(", ")
                    );
                    res.ok = false;
                    res.output_text.push_str(&report);
                    res.rec.status = SubagentStatus::Failed;
                    "Worktree conflict".clone_into(&mut res.rec.activity);
                    res.rec.error =
                        Some(format!("Conflicting file(s): {}", my_conflicts.join(", ")));
                    let _ = ctx.events.send(AgentEvent::SubagentUpdate(res.rec.clone()));
                }
            }
        }
        for &idx in &write_indices {
            if !reported[idx]
                && let Some(res) = ordered_results[idx].as_ref()
            {
                on_child_done(idx, res);
            }
        }
    } else {
        // Non-git workspace: serialize write subagents strictly one at a time.
        for idx in write_indices {
            let inv = &invocations[idx];
            if wave_revoked(ctx) || wave_cancelled(ctx) {
                let (status, activity, msg) = abort_status_and_msg(ctx);
                let res = make_aborted_result(
                    ctx,
                    inv,
                    SubagentId::new(new_id("sub")),
                    status,
                    activity,
                    msg,
                    None,
                    None,
                );
                on_child_done(idx, &res);
                ordered_results[idx] = Some(res);
                continue;
            }
            let sub_id = SubagentId::new(new_id("sub"));
            let res = run_bounded_subagent(
                ctx,
                &sub_id,
                &inv.role,
                &inv.task,
                SubagentMode::Write,
                &ctx.parent.workspace_root,
                None,
                None,
            );
            on_child_done(idx, &res);
            ordered_results[idx] = Some(res);
        }
    }

    ordered_results
        .into_iter()
        .enumerate()
        .map(|(idx, slot)| {
            slot.unwrap_or_else(|| {
                make_aborted_result(
                    ctx,
                    &invocations[idx],
                    SubagentId::new(new_id("sub")),
                    SubagentStatus::Failed,
                    "Worker panicked",
                    "Subagent worker thread terminated unexpectedly.",
                    None,
                    None,
                )
            })
        })
        .collect()
}
