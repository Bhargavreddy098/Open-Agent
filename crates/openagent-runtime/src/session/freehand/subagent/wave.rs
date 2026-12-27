//! Parallel subagent wave scheduling, worktree isolation, and conflict detection.

use super::super::run_bounded_subagent;

use super::super::MAX_CONCURRENT_SUBAGENTS;
use super::{SubagentExecCtx, SubagentInvocation, SubagentRunResult};
use crate::agent::AgentEvent;
use crate::git::{add_worktree, read_git_status_full, remove_worktree};
use crate::store::{new_id, now_ms};
use openagent_protocol::{RunUsage, SubagentId, SubagentMode, SubagentRecord, SubagentStatus};
use std::collections::BTreeMap;

#[allow(clippy::too_many_lines)]
pub(crate) fn execute_subagent_wave(
    ctx: &SubagentExecCtx<'_>,
    invocations: &[SubagentInvocation],
) -> Vec<SubagentRunResult> {
    if invocations.is_empty() {
        return Vec::new();
    }
    let has_write = invocations
        .iter()
        .any(|inv| inv.mode == SubagentMode::Write);
    let is_git_repo = has_write && read_git_status_full(&ctx.parent.workspace_root).is_repo;
    let wt_base = ctx.parent.resolved_worktree_base(ctx.session_dir);

    let mut ordered_results: Vec<Option<SubagentRunResult>> =
        (0..invocations.len()).map(|_| None).collect();

    let mut read_only_indices = Vec::new();
    let mut write_indices = Vec::new();
    for (idx, inv) in invocations.iter().enumerate() {
        match inv.mode {
            SubagentMode::Write => write_indices.push(idx),
            _ => read_only_indices.push(idx),
        }
    }

    // Run read-only subagents in parallel waves capped at MAX_CONCURRENT_SUBAGENTS.
    for chunk in read_only_indices.chunks(MAX_CONCURRENT_SUBAGENTS) {
        let chunk_results: Vec<(usize, SubagentRunResult)> = std::thread::scope(|scope| {
            let handles: Vec<_> = chunk
                .iter()
                .map(|&idx| {
                    let inv = &invocations[idx];
                    let sub_id = SubagentId::new(new_id("sub"));
                    let ws = ctx.parent.workspace_root.clone();
                    let role = inv.role.clone();
                    let task = inv.task.clone();
                    scope.spawn(move || {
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
                        (idx, res)
                    })
                })
                .collect();
            handles.into_iter().filter_map(|h| h.join().ok()).collect()
        });
        for (idx, res) in chunk_results {
            ordered_results[idx] = Some(res);
        }
    }

    // Run write subagents: isolated git worktrees in parallel when git repo, else strictly serialized.
    if is_git_repo {
        for chunk in write_indices.chunks(MAX_CONCURRENT_SUBAGENTS) {
            let mut prepared = Vec::new();
            for &idx in chunk {
                let inv = &invocations[idx];
                let sub_id = SubagentId::new(new_id("sub"));
                let branch = format!("openagent/sub/{}", sub_id.as_str());
                let wt_path = wt_base.join(sub_id.as_str());
                if let Err(err) = std::fs::create_dir_all(&wt_base) {
                    let rec = SubagentRecord {
                        id: sub_id.clone(),
                        session_id: ctx.parent.session_id.clone(),
                        role: inv.role.clone(),
                        task: inv.task.clone(),
                        status: SubagentStatus::Failed,
                        activity: "Worktree setup failed".to_owned(),
                        output: None,
                        error: Some(format!("Failed to create worktree directory: {err}")),
                        started_at: now_ms(),
                        duration_ms: Some(0),
                        tokens_used: 0,
                        tool_calls_count: 0,
                    };
                    let _ = ctx.events.send(AgentEvent::SubagentUpdate(rec.clone()));
                    ordered_results[idx] = Some(SubagentRunResult {
                        ok: false,
                        output_text: format!("Failed to create worktree directory: {err}"),
                        duration_ms: 0,
                        child_usage: RunUsage::default(),
                        sub_id,
                        rec,
                        worktree_path: None,
                        worktree_branch: None,
                        changed_files: Vec::new(),
                    });
                    continue;
                }
                match add_worktree(&ctx.parent.workspace_root, &branch, &wt_path) {
                    Ok(_) => prepared.push((idx, sub_id, wt_path, branch)),
                    Err(err) => {
                        let msg = format!(
                            "Failed to create isolated git worktree `{}`: {err}",
                            wt_path.display()
                        );
                        let rec = SubagentRecord {
                            id: sub_id.clone(),
                            session_id: ctx.parent.session_id.clone(),
                            role: inv.role.clone(),
                            task: inv.task.clone(),
                            status: SubagentStatus::Failed,
                            activity: "Worktree setup failed".to_owned(),
                            output: None,
                            error: Some(msg.clone()),
                            started_at: now_ms(),
                            duration_ms: Some(0),
                            tokens_used: 0,
                            tool_calls_count: 0,
                        };
                        let _ = ctx.events.send(AgentEvent::SubagentUpdate(rec.clone()));
                        ordered_results[idx] = Some(SubagentRunResult {
                            ok: false,
                            output_text: msg,
                            duration_ms: 0,
                            child_usage: RunUsage::default(),
                            sub_id,
                            rec,
                            worktree_path: None,
                            worktree_branch: None,
                            changed_files: Vec::new(),
                        });
                    }
                }
            }

            let chunk_results: Vec<(usize, SubagentRunResult)> = std::thread::scope(|scope| {
                let handles: Vec<_> = prepared
                    .into_iter()
                    .map(|(idx, sub_id, wt_path, branch)| {
                        let inv = &invocations[idx];
                        let role = inv.role.clone();
                        let task = inv.task.clone();
                        let ws = wt_path.clone();
                        scope.spawn(move || {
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
                            (idx, res)
                        })
                    })
                    .collect();
                handles.into_iter().filter_map(|h| h.join().ok()).collect()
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
    } else {
        // Non-git workspace: serialize write subagents strictly one at a time.
        for idx in write_indices {
            let inv = &invocations[idx];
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
            ordered_results[idx] = Some(res);
        }
    }

    ordered_results
        .into_iter()
        .enumerate()
        .map(|(idx, slot)| {
            slot.unwrap_or_else(|| {
                let inv = &invocations[idx];
                let sub_id = SubagentId::new(new_id("sub"));
                let rec = SubagentRecord {
                    id: sub_id.clone(),
                    session_id: ctx.parent.session_id.clone(),
                    role: inv.role.clone(),
                    task: inv.task.clone(),
                    status: SubagentStatus::Failed,
                    activity: "Worker panicked".to_owned(),
                    output: None,
                    error: Some("Subagent worker thread terminated unexpectedly.".to_owned()),
                    started_at: now_ms(),
                    duration_ms: Some(0),
                    tokens_used: 0,
                    tool_calls_count: 0,
                };
                SubagentRunResult {
                    ok: false,
                    output_text: "Subagent worker thread terminated unexpectedly.".to_owned(),
                    duration_ms: 0,
                    child_usage: RunUsage::default(),
                    sub_id,
                    rec,
                    worktree_path: None,
                    worktree_branch: None,
                    changed_files: Vec::new(),
                }
            })
        })
        .collect()
}
