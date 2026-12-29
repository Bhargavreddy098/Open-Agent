//! Session checkpoint creation, async restoration, and transcript compaction.

use super::run_state::{PendingSessionOpKind, RunCoordinator};
use super::startup::clamp_session_usage_to_ledger;
use super::{OpenAgentShell, WORKER_DONE_TIMEOUT};
use gpui_kit::Context;
use openagent_protocol::{CheckpointId, SessionCheckpoint, SessionId, SessionUsage};
use openagent_runtime::db::BilledTotals;
use openagent_runtime::{
    atomic_write_file, compact_messages, compact_transcript, head_short_sha, new_id, now_ms,
    validate_transcript,
};
use std::path::PathBuf;
use std::sync::mpsc::Receiver;

struct RestoreBgOutcome {
    prev_transcript_bytes: Option<(PathBuf, Vec<u8>)>,
    ledger_totals: Option<BilledTotals>,
}

enum RestoreBgError {
    WorkerTimeout(String, Vec<Receiver<()>>),
    Failed(String),
}

struct CompactBgPrepared {
    head: Option<String>,
    transcript_snapshot: Option<String>,
    compacted_bytes: Option<Vec<u8>>,
    prepare_error: Option<String>,
}

impl OpenAgentShell {
    pub(super) fn create_checkpoint(&mut self, label: String, cx: &mut Context<Self>) {
        if let Err(msg) = self.run_coord.check_session_action_allowed() {
            self.report_notice(msg, cx);
            return;
        }
        let sid = self.ensure_active_session(&label, cx);
        let ws_path = self.active_workspace_dir();
        let session_dir = self.store.freehand_session_dir(sid.as_str()).ok();
        let dirty_files = self.changed_files;
        let messages = self.active_messages.clone();
        let plan = self.active_plan.clone();
        let session_usage = self
            .store
            .data()
            .sessions
            .iter()
            .find(|s| s.id == sid)
            .map(|s| s.usage.clone())
            .unwrap_or_default();
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let (head, transcript_snapshot) = cx
                .background_executor()
                .spawn(async move {
                    let head = ws_path.and_then(|p| head_short_sha(&p));
                    let snapshot = session_dir
                        .and_then(|d| std::fs::read_to_string(d.join("transcript.json")).ok());
                    (head, snapshot)
                })
                .await;
            let _ = weak.update(cx, |this, cx| {
                let cp = SessionCheckpoint {
                    id: CheckpointId::new(new_id("cp")),
                    session_id: sid,
                    label,
                    created_at: now_ms(),
                    git_head: head,
                    dirty_files,
                    messages,
                    plan,
                    transcript_snapshot: None,
                    session_usage: SessionUsage::default(),
                };
                let store = &mut this.store;
                match this.store_writer.write_with(|| {
                    store.add_checkpoint_with_snapshot(cp, transcript_snapshot, session_usage)
                }) {
                    Ok(true | false) => {}
                    Err(err) => {
                        this.report_store_error(format!("Failed to save checkpoint: {err}"), cx);
                    }
                }
                this.sync_views(cx);
            });
        })
        .detach();
    }

    pub(super) fn restore_checkpoint(&mut self, cp_id: &str, cx: &mut Context<Self>) {
        if let Some(reason) = self.sqlite_mutating_blocked.clone() {
            self.report_store_error(
                format!(
                    "Cannot restore checkpoint while SQLite authority is unavailable: {reason}"
                ),
                cx,
            );
            return;
        }
        let Some(cp) = self
            .store
            .data()
            .checkpoints
            .iter()
            .find(|c| c.id.as_str() == cp_id)
            .cloned()
        else {
            return;
        };
        let sid = cp.session_id.clone();

        if let Err(msg) = self
            .run_coord
            .begin_pending_op(sid.clone(), PendingSessionOpKind::Restore)
        {
            self.report_notice(msg, cx);
            return;
        }

        // Validate transcript snapshot BEFORE stopping active workers or mutating anything.
        let prepared_transcript = if let Some(raw) = cp.transcript_snapshot.as_ref() {
            let val: serde_json::Value = match serde_json::from_str(raw) {
                Ok(v) => v,
                Err(err) => {
                    self.run_coord.finish_pending_op();
                    self.report_store_error(
                        format!(
                            "Cannot restore checkpoint: invalid transcript snapshot JSON: {err}"
                        ),
                        cx,
                    );
                    return;
                }
            };
            if let Err(err) = validate_transcript(&val, None) {
                self.run_coord.finish_pending_op();
                self.report_store_error(
                    format!("Cannot restore checkpoint: invalid transcript snapshot: {err}"),
                    cx,
                );
                return;
            }
            let dir = match self.store.freehand_session_dir(sid.as_str()) {
                Ok(d) => d,
                Err(err) => {
                    self.run_coord.finish_pending_op();
                    self.report_store_error(
                        format!("Cannot restore checkpoint: invalid session directory: {err}"),
                        cx,
                    );
                    return;
                }
            };
            Some((dir.join("transcript.json"), raw.as_bytes().to_vec()))
        } else {
            None
        };

        let run_matches = self
            .run_coord
            .active_run
            .as_ref()
            .is_some_and(|r| r.session_id == sid);
        let was_active = self.active_session_id.as_ref() == Some(&sid);
        if run_matches || (was_active && self.run_coord.streaming) {
            self.stop_streaming(cx);
        }
        let (workers, wait_id, mut wait_signal) =
            self.run_coord.take_session_workers_for_wait(&sid);
        let sqlite_store = self.sqlite_store.clone();
        let sid_owned = sid.as_str().to_owned();
        let weak = cx.entity().downgrade();

        cx.spawn(async move |_, cx| {
            let bg_res = cx
                .background_executor()
                .spawn(async move {
                    if let Err((msg, remaining)) =
                        RunCoordinator::wait_for_workers_retaining(workers, WORKER_DONE_TIMEOUT)
                    {
                        wait_signal.mark_timed_out();
                        return Err(RestoreBgError::WorkerTimeout(msg, remaining));
                    }

                    // Query authoritative append-only billed usage before touching transcript/store.
                    let ledger_totals = sqlite_store.as_ref().and_then(|store| {
                        let s = sid_owned.clone();
                        match store.exec(move |db| db.usage_totals_for_session(&s)) {
                            Ok(totals) => Some(totals),
                            Err(err) => {
                                eprintln!(
                                    "[billing] Failed to read SQLite usage totals for session '{sid_owned}': {err}"
                                );
                                None
                            }
                        }
                    });

                    let prev_transcript_bytes = prepared_transcript
                        .as_ref()
                        .and_then(|(path, _)| std::fs::read(path).ok().map(|b| (path.clone(), b)));
                    if let Some((path, bytes)) = prepared_transcript
                        && let Err(err) = atomic_write_file(&path, &bytes)
                    {
                        wait_signal.mark_done();
                        return Err(RestoreBgError::Failed(format!(
                            "Cannot restore checkpoint: failed to write transcript.json: {err}"
                        )));
                    }
                    wait_signal.mark_done();
                    Ok(RestoreBgOutcome {
                        prev_transcript_bytes,
                        ledger_totals,
                    })
                })
                .await;

            let _ = weak.update(cx, |this, cx| {
                this.run_coord.finish_session_worker_wait(wait_id);
                match bg_res {
                    Err(RestoreBgError::WorkerTimeout(err, remaining_workers)) => {
                        this.run_coord
                            .restore_session_workers(&sid, remaining_workers);
                        this.run_coord.finish_pending_op();
                        this.report_notice(err, cx);
                    }
                    Err(RestoreBgError::Failed(err)) => {
                        this.run_coord.finish_pending_op();
                        this.report_notice(err, cx);
                    }
                    Ok(outcome) => {
                        this.run_coord.finish_pending_op();
                        this.apply_restored_checkpoint(cp, outcome, cx);
                    }
                }
            });
        })
        .detach();
    }

    fn apply_restored_checkpoint(
        &mut self,
        cp: SessionCheckpoint,
        outcome: RestoreBgOutcome,
        cx: &mut Context<Self>,
    ) {
        let sid = cp.session_id;
        let prev_active_session = self.active_session_id.clone();
        let prev_messages = self.active_messages.clone();
        let prev_plan = self.active_plan.clone();
        let prev_session_state = self
            .store
            .data()
            .sessions
            .iter()
            .find(|s| s.id == sid)
            .map(|s| {
                (
                    s.usage.clone(),
                    s.total_tokens,
                    s.total_cost_usd,
                    s.plan.clone(),
                )
            });

        if let Some(sess) = self
            .store
            .data_mut()
            .sessions
            .iter_mut()
            .find(|s| s.id == sid)
        {
            sess.usage = cp.session_usage;
            if let Some(totals) = outcome.ledger_totals {
                clamp_session_usage_to_ledger(&mut sess.usage, totals);
            }
            sess.total_tokens = sess.usage.total_tokens;
            sess.total_cost_usd = sess.usage.total_cost_usd;
            sess.plan.clone_from(&cp.plan);
        }
        if !self.persist_messages(&sid, cp.messages.clone(), cx) {
            if let Some((path, bytes)) = outcome.prev_transcript_bytes {
                cx.background_executor()
                    .spawn(async move {
                        let _ = atomic_write_file(&path, &bytes);
                    })
                    .detach();
            }
            if let Some((usage, tokens, cost, plan)) = prev_session_state
                && let Some(sess) = self
                    .store
                    .data_mut()
                    .sessions
                    .iter_mut()
                    .find(|s| s.id == sid)
            {
                sess.usage = usage;
                sess.total_tokens = tokens;
                sess.total_cost_usd = cost;
                sess.plan = plan;
            }
            self.active_session_id = prev_active_session;
            self.active_messages = prev_messages;
            self.active_plan = prev_plan;
            return;
        }

        self.active_session_id = Some(sid.clone());
        self.active_messages = cp.messages;
        self.active_plan = cp.plan;
        self.schedule_transcript_refresh(&sid, cx);
        self.sync_views(cx);
    }

    pub(super) fn compact_active_context(&mut self, cx: &mut Context<Self>) {
        if let Err(msg) = self.run_coord.check_session_action_allowed() {
            self.report_notice(msg, cx);
            return;
        }
        if self.run_coord.streaming {
            self.report_notice(
                "Stop the active run before compacting context.".to_owned(),
                cx,
            );
            return;
        }
        if self.active_messages.len() <= 3 {
            self.report_notice("Conversation is already compact.".to_owned(), cx);
            return;
        }
        let sid = self.ensure_active_session("Compacted session", cx);
        if let Err(msg) = self
            .run_coord
            .begin_pending_op(sid.clone(), PendingSessionOpKind::Compact)
        {
            self.report_notice(msg, cx);
            return;
        }
        let dir = match self.store.freehand_session_dir(sid.as_str()) {
            Ok(d) => d,
            Err(err) => {
                self.run_coord.finish_pending_op();
                self.report_store_error(
                    format!("Compaction aborted: invalid session directory: {err}"),
                    cx,
                );
                return;
            }
        };
        let ws_path = self.active_workspace_dir();
        let dirty_files = self.changed_files;
        let orig_messages = self.active_messages.clone();
        let plan = self.active_plan.clone();
        let session_usage = self
            .store
            .data()
            .sessions
            .iter()
            .find(|s| s.id == sid)
            .map(|s| s.usage.clone())
            .unwrap_or_default();
        let transcript_path = dir.join("transcript.json");
        let transcript_path_for_bg = transcript_path.clone();
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            // Stage 1: read-only preparation off the UI thread. Never overwrite transcript.json
            // before the "Before compaction" checkpoint is durably saved (`G-NEW-1`).
            let prepared = cx
                .background_executor()
                .spawn(async move {
                    let head = ws_path.and_then(|p| head_short_sha(&p));
                    let transcript_snapshot = std::fs::read_to_string(&transcript_path_for_bg).ok();
                    let (compacted_bytes, prepare_error) = match transcript_snapshot.as_deref() {
                        Some(raw) => match prepare_compacted_transcript(raw) {
                            Ok(bytes) => (Some(bytes), None),
                            Err(err) => (None, Some(err)),
                        },
                        None => (None, None),
                    };
                    CompactBgPrepared {
                        head,
                        transcript_snapshot,
                        compacted_bytes,
                        prepare_error,
                    }
                })
                .await;
            let _ = weak.update(cx, |this, cx| {
                if this.run_coord.streaming {
                    this.run_coord.finish_pending_op();
                    this.report_notice(
                        "Stop the active run before compacting context.".to_owned(),
                        cx,
                    );
                    return;
                }
                if let Some(err) = prepared.prepare_error {
                    this.run_coord.finish_pending_op();
                    this.report_store_error(err, cx);
                    return;
                }
                let cp = SessionCheckpoint {
                    id: CheckpointId::new(new_id("cp")),
                    session_id: sid.clone(),
                    label: "Before compaction".to_owned(),
                    created_at: now_ms(),
                    git_head: prepared.head,
                    dirty_files,
                    messages: orig_messages.clone(),
                    plan,
                    transcript_snapshot: None,
                    session_usage: SessionUsage::default(),
                };
                let snapshot_for_cp = prepared.transcript_snapshot.clone();
                let store = &mut this.store;
                match this.store_writer.write_with(|| {
                    store.add_checkpoint_with_snapshot(cp, snapshot_for_cp, session_usage)
                }) {
                    Ok(true) => {}
                    Ok(false) => {
                        this.run_coord.finish_pending_op();
                        this.report_notice(
                            "Compaction aborted: shutdown is in progress.".to_owned(),
                            cx,
                        );
                        return;
                    }
                    Err(err) => {
                        this.run_coord.finish_pending_op();
                        this.report_store_error(format!("Failed to save checkpoint: {err}"), cx);
                        return;
                    }
                }
                let Some(bytes) = prepared.compacted_bytes else {
                    this.finish_compaction_messages(
                        &sid,
                        &orig_messages,
                        None,
                        prepared.transcript_snapshot,
                        cx,
                    );
                    return;
                };
                let write_path = transcript_path.clone();
                let write_weak = cx.entity().downgrade();
                let sid_after = sid.clone();
                let prev_snapshot = prepared.transcript_snapshot;
                cx.spawn(async move |_, cx| {
                    let write_error = cx
                        .background_executor()
                        .spawn(async move {
                            atomic_write_file(&write_path, &bytes).err().map(|err| {
                                format!(
                                    "Compaction aborted: failed to write transcript.json: {err}"
                                )
                            })
                        })
                        .await;
                    let _ = write_weak.update(cx, |this, cx| {
                        if let Some(err) = write_error {
                            this.run_coord.finish_pending_op();
                            this.report_store_error(err, cx);
                            return;
                        }
                        this.finish_compaction_messages(
                            &sid_after,
                            &orig_messages,
                            Some(transcript_path),
                            prev_snapshot,
                            cx,
                        );
                    });
                })
                .detach();
            });
        })
        .detach();
    }

    fn finish_compaction_messages(
        &mut self,
        sid: &SessionId,
        orig_messages: &[openagent_protocol::ChatMessage],
        written_transcript_path: Option<PathBuf>,
        prev_snapshot: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let (compacted, removed) = compact_messages(sid, orig_messages, 4);
        if removed > 0 {
            if !self.persist_messages(sid, compacted.clone(), cx) {
                if let (Some(path), Some(raw)) = (written_transcript_path, prev_snapshot) {
                    cx.background_executor()
                        .spawn(async move {
                            let _ = atomic_write_file(&path, raw.as_bytes());
                        })
                        .detach();
                }
                self.run_coord.finish_pending_op();
                return;
            }
            if self.active_session_id.as_ref() == Some(sid) {
                self.active_messages = compacted;
            }
        }
        self.run_coord.finish_pending_op();
        self.schedule_transcript_refresh(sid, cx);
        self.sync_views(cx);
    }
}

pub(super) fn prepare_compacted_transcript(raw: &str) -> Result<Vec<u8>, String> {
    let parsed: serde_json::Value = serde_json::from_str(raw)
        .map_err(|err| format!("Compaction aborted: invalid transcript.json: {err}"))?;
    let Some(msgs) = parsed.as_array() else {
        return Err("Compaction aborted: transcript.json must be a JSON array.".to_owned());
    };
    let (compacted_msgs, _removed) =
        compact_transcript(msgs, 4).map_err(|err| format!("Compaction aborted: {err}"))?;
    let compacted_val = serde_json::Value::Array(compacted_msgs);
    validate_transcript(&compacted_val, None)
        .map_err(|err| format!("Compaction aborted: compacted transcript invalid: {err}"))?;
    serde_json::to_vec_pretty(&compacted_val)
        .map_err(|err| format!("Compaction aborted: failed to serialize transcript: {err}"))
}
