//! Session checkpoint creation, restoration, and transcript compaction.

use super::OpenAgentShell;
use super::startup::clamp_session_usage_to_ledger;
use gpui_kit::Context;
use openagent_protocol::{CheckpointId, SessionCheckpoint, SessionId, SessionUsage};
use openagent_runtime::{
    atomic_write_file, compact_messages, compact_transcript, head_short_sha, new_id, now_ms,
    validate_transcript,
};

impl OpenAgentShell {
    pub(super) fn create_checkpoint_for_session(
        &mut self,
        sid: &SessionId,
        label: String,
        cx: &mut Context<Self>,
    ) -> bool {
        let head = self.active_workspace_dir().and_then(|p| head_short_sha(&p));
        let transcript_snapshot = self.read_session_transcript(sid);
        let session_usage = self
            .store
            .data()
            .sessions
            .iter()
            .find(|s| &s.id == sid)
            .map(|s| s.usage.clone())
            .unwrap_or_default();
        let cp = SessionCheckpoint {
            id: CheckpointId::new(new_id("cp")),
            session_id: sid.clone(),
            label,
            created_at: now_ms(),
            git_head: head,
            dirty_files: self.changed_files,
            messages: self.active_messages.clone(),
            plan: self.active_plan.clone(),
            transcript_snapshot: None,
            session_usage: SessionUsage::default(),
        };
        if let Err(err) =
            self.store
                .add_checkpoint_with_snapshot(cp, transcript_snapshot, session_usage)
        {
            self.report_store_error(format!("Failed to save checkpoint: {err}"), cx);
            return false;
        }
        true
    }

    pub(super) fn create_checkpoint(&mut self, label: String, cx: &mut Context<Self>) {
        let sid = self.ensure_active_session(&label, cx);
        self.create_checkpoint_for_session(&sid, label, cx);
        self.sync_views(cx);
    }

    pub(super) fn restore_checkpoint(&mut self, cp_id: &str, cx: &mut Context<Self>) {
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

        // Validate and atomically restore transcript.json BEFORE mutating in-memory state.
        let prepared_transcript = if let Some(raw) = cp.transcript_snapshot.as_ref() {
            let val: serde_json::Value = match serde_json::from_str(raw) {
                Ok(v) => v,
                Err(err) => {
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
                self.report_store_error(
                    format!("Cannot restore checkpoint: invalid transcript snapshot: {err}"),
                    cx,
                );
                return;
            }
            let dir = match self.store.freehand_session_dir(sid.as_str()) {
                Ok(d) => d,
                Err(err) => {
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

        self.stop_streaming(cx);

        let prev_transcript_bytes = prepared_transcript
            .as_ref()
            .and_then(|(path, _)| std::fs::read(path).ok().map(|b| (path.clone(), b)));
        if let Some((path, bytes)) = prepared_transcript
            && let Err(err) = atomic_write_file(&path, &bytes)
        {
            self.report_store_error(
                format!("Cannot restore checkpoint: failed to write transcript.json: {err}"),
                cx,
            );
            return;
        }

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

        // Query authoritative append-only billed usage before mutating the session so
        // checkpoint restore never rewinds billed totals below the SQLite ledger.
        let ledger_totals = self.sqlite_store.as_ref().and_then(|store| {
            let db = store.lock().ok()?;
            match db.usage_totals_for_session(sid.as_str()) {
                Ok(totals) => Some(totals),
                Err(err) => {
                    eprintln!(
                        "[billing] Failed to read SQLite usage totals for session '{}': {err}",
                        sid.as_str()
                    );
                    None
                }
            }
        });

        if let Some(sess) = self
            .store
            .data_mut()
            .sessions
            .iter_mut()
            .find(|s| s.id == sid)
        {
            sess.usage = cp.session_usage.clone();
            if let Some(totals) = ledger_totals {
                clamp_session_usage_to_ledger(&mut sess.usage, totals);
            }
            sess.total_tokens = sess.usage.total_tokens;
            sess.total_cost_usd = sess.usage.total_cost_usd;
            sess.plan.clone_from(&cp.plan);
        }
        if !self.persist_messages(&sid, cp.messages.clone(), cx) {
            if let Some((path, bytes)) = prev_transcript_bytes {
                let _ = atomic_write_file(&path, &bytes);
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

        self.active_session_id = Some(sid);
        self.active_messages = cp.messages;
        self.active_plan = cp.plan;
        self.sync_views(cx);
    }

    pub(super) fn compact_active_context(&mut self, cx: &mut Context<Self>) {
        if self.streaming {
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
        if !self.create_checkpoint_for_session(&sid, "Before compaction".to_owned(), cx) {
            return;
        }

        let dir = match self.store.freehand_session_dir(sid.as_str()) {
            Ok(d) => d,
            Err(err) => {
                self.report_store_error(
                    format!("Compaction aborted: invalid session directory: {err}"),
                    cx,
                );
                return;
            }
        };
        let transcript_path = dir.join("transcript.json");
        if transcript_path.exists() {
            let raw = match std::fs::read_to_string(&transcript_path) {
                Ok(r) => r,
                Err(err) => {
                    self.report_store_error(
                        format!("Compaction aborted: failed to read transcript.json: {err}"),
                        cx,
                    );
                    return;
                }
            };
            let parsed: serde_json::Value = match serde_json::from_str(&raw) {
                Ok(v) => v,
                Err(err) => {
                    self.report_store_error(
                        format!("Compaction aborted: invalid transcript.json: {err}"),
                        cx,
                    );
                    return;
                }
            };
            let Some(msgs) = parsed.as_array() else {
                self.report_store_error(
                    "Compaction aborted: transcript.json must be a JSON array.".to_owned(),
                    cx,
                );
                return;
            };
            let (compacted_msgs, _removed) = match compact_transcript(msgs, 4) {
                Ok(res) => res,
                Err(err) => {
                    self.report_store_error(format!("Compaction aborted: {err}"), cx);
                    return;
                }
            };
            let compacted_val = serde_json::Value::Array(compacted_msgs);
            if let Err(err) = validate_transcript(&compacted_val, None) {
                self.report_store_error(
                    format!("Compaction aborted: compacted transcript invalid: {err}"),
                    cx,
                );
                return;
            }
            let serialized = match serde_json::to_string_pretty(&compacted_val) {
                Ok(s) => s,
                Err(err) => {
                    self.report_store_error(
                        format!("Compaction aborted: failed to serialize transcript: {err}"),
                        cx,
                    );
                    return;
                }
            };
            if let Err(err) = atomic_write_file(&transcript_path, serialized.as_bytes()) {
                self.report_store_error(
                    format!("Compaction aborted: failed to write transcript.json: {err}"),
                    cx,
                );
                return;
            }
        }

        let (compacted, removed) = compact_messages(&sid, &self.active_messages, 4);
        if removed > 0 {
            self.active_messages = compacted;
            self.persist_messages(&sid, self.active_messages.clone(), cx);
        }
        self.sync_views(cx);
    }
}
