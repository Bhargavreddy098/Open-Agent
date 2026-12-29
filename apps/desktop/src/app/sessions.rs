//! Session lifecycle, async lease cleanup, pending-op fencing, and session-start hooks.

use super::run_state::{PendingSessionOpKind, RunCoordinator};
use super::startup::{format_lease_owner, normalize_workspace_lease_id, short_title};
use super::{ActiveScreen, OpenAgentShell, WORKER_DONE_TIMEOUT};
use gpui_kit::Context;
use openagent_protocol::{
    AgentExecutionState, ChatMessage, ExecutionEnv, HookConfig, HookTrigger, MessageId,
    MessageRole, Session, SessionId, SessionUsage,
};
use openagent_runtime::db::{LeaseOwner, SqliteWriterHandle};
use openagent_runtime::{new_id, now_ms, redact_secrets, run_session_start_hooks};
use std::collections::BTreeSet;
use std::path::Path;

fn release_leases_for_session_bg(
    store: &SqliteWriterHandle,
    sid_owned: &str,
    workspace_ids: BTreeSet<String>,
) {
    let sid_str = sid_owned.to_owned();
    if let Err(err) = store.exec(move |db| {
        for workspace_id in workspace_ids {
            match db.active_lease(&workspace_id) {
                Ok(Some(lease)) if lease.owner_session_id == sid_str => {
                    let owner = LeaseOwner {
                        session_id: lease.owner_session_id,
                        run_id: lease.owner_run_id,
                        process_id: lease.owner_process_id,
                        boot_id: lease.boot_id,
                    };
                    if let Err(err) = db.release_lease(&lease.lease_id, &owner) {
                        eprintln!(
                            "[lease] Failed to release lease {} for deleted session {sid_str}: {err}",
                            lease.lease_id
                        );
                    }
                }
                Ok(_) => {}
                Err(err) => {
                    eprintln!("[lease] Failed to inspect active lease for {workspace_id}: {err}");
                }
            }
        }
        Ok(())
    }) {
        eprintln!("[lease] Failed to release leases for deleted session {sid_owned}: {err}");
    }
}

impl OpenAgentShell {
    pub(super) fn create_new_session(&mut self, cx: &mut Context<Self>) {
        if let Err(msg) = self.run_coord.check_session_action_allowed() {
            self.report_notice(msg, cx);
            return;
        }
        self.stop_streaming(cx);
        let sid = SessionId::new(new_id("sess"));
        let session = Session {
            id: sid.clone(),
            title: "New session".to_owned(),
            workspace_id: self.active_workspace_id.clone(),
            workspace_path: self.active_workspace_dir().map(|p| p.display().to_string()),
            branch: self.active_branch.clone(),
            env: ExecutionEnv::Local,
            model: self.store.data().settings.gateway.default_model.clone(),
            provider_id: None,
            permission_mode: self.chat.read(cx).permission_mode(),
            effort: self.chat.read(cx).effort(),
            pinned: false,
            archived: false,
            updated_at: now_ms(),
            total_tokens: 0,
            total_cost_usd: 0.0,
            plan: Vec::new(),
            last_state: AgentExecutionState::Idle,
            usage: SessionUsage::default(),
            runs: Vec::new(),
            applied_run_ids: Vec::new(),
            subagents: Vec::new(),
        };
        self.store.data_mut().sessions.insert(0, session);
        self.save_store(cx);
        self.active_session_id = Some(sid.clone());
        self.active_messages.clear();
        self.active_plan.clear();
        self.active_subagents.clear();
        self.run_coord.execution_state = AgentExecutionState::Idle;
        self.run_coord.session_allowed_tools.clear();
        self.cached_transcript_raw = Some((sid.clone(), None));
        self.screen = ActiveScreen::Workspace;
        self.fire_session_start_hooks(&sid);
        self.sync_views(cx);
    }

    fn clear_active_session_state(&mut self, cx: &mut Context<Self>) {
        self.active_session_id = None;
        self.active_messages.clear();
        self.active_plan.clear();
        self.active_subagents.clear();
        self.run_coord.session_allowed_tools.clear();
        self.run_coord.pending_permission_request = None;
        self.run_coord.execution_state = AgentExecutionState::Idle;
        self.cached_transcript_raw = None;
        let default_perm = self.store.data().settings.default_permission_mode;
        self.chat.update(cx, |chat, cx| {
            chat.set_permission_mode(default_perm, cx);
            chat.set_pending_permission(None, cx);
        });
    }

    pub(super) fn rename_session(&mut self, sid: &SessionId, title: &str, cx: &mut Context<Self>) {
        if let Err(msg) = self.run_coord.check_session_action_allowed() {
            self.report_notice(msg, cx);
            return;
        }
        let mut renamed = false;
        let store = &mut self.store;
        let res = self.store_writer.write_with(|| {
            renamed = store.rename_session(sid.as_str(), title)?;
            Ok(())
        });
        match res {
            Ok(true) if renamed => self.sync_views(cx),
            Ok(true | false) => {}
            Err(err) => self.report_store_error(format!("Failed to rename session: {err}"), cx),
        }
    }

    pub(super) fn toggle_pin_session(&mut self, sid: &SessionId, cx: &mut Context<Self>) {
        if let Err(msg) = self.run_coord.check_session_action_allowed() {
            self.report_notice(msg, cx);
            return;
        }
        let mut changed = false;
        let store = &mut self.store;
        let res = self.store_writer.write_with(|| {
            changed = store.toggle_pin_session(sid.as_str())?;
            Ok(())
        });
        match res {
            Ok(true) if changed => self.sync_views(cx),
            Ok(true | false) => {}
            Err(err) => {
                self.report_store_error(format!("Failed to update session pin state: {err}"), cx);
            }
        }
    }

    pub(super) fn toggle_archive_session(&mut self, sid: &SessionId, cx: &mut Context<Self>) {
        if let Err(msg) = self.run_coord.check_session_action_allowed() {
            self.report_notice(msg, cx);
            return;
        }
        let mut changed = false;
        let store = &mut self.store;
        let res = self.store_writer.write_with(|| {
            changed = store.toggle_archive_session(sid.as_str())?;
            Ok(())
        });
        match res {
            Ok(true) if changed => {
                let archived_active = self.active_session_id.as_ref() == Some(sid)
                    && self
                        .store
                        .data()
                        .sessions
                        .iter()
                        .find(|s| &s.id == sid)
                        .is_some_and(|s| s.archived);
                if archived_active {
                    let next_id = self
                        .store
                        .data()
                        .sessions
                        .iter()
                        .find(|s| !s.archived && &s.id != sid)
                        .map(|s| s.id.clone());
                    if let Some(next) = next_id {
                        self.select_session(&next, cx);
                        return;
                    }
                    self.stop_streaming(cx);
                    self.clear_active_session_state(cx);
                }
                self.sync_views(cx);
            }
            Ok(true | false) => {}
            Err(err) => {
                self.report_store_error(format!("Failed to archive session: {err}"), cx);
            }
        }
    }

    /// Returns the last asynchronously fetched write-lease owner for the active workspace.
    pub(super) fn active_write_lease_owner(&self) -> Option<String> {
        let ws_root = self.active_workspace_dir()?;
        let workspace_id = normalize_workspace_lease_id(&ws_root);
        if self.cached_write_lease_ws.as_deref() == Some(workspace_id.as_str()) {
            self.cached_write_lease_owner.clone()
        } else {
            None
        }
    }

    /// Refreshes the workspace write-lease owner off the GPUI UI thread.
    pub(super) fn schedule_write_lease_refresh(&mut self, cx: &mut Context<Self>) {
        let Some(store) = self.sqlite_store.clone() else {
            self.cached_write_lease_owner = None;
            self.cached_write_lease_ws = None;
            return;
        };
        let Some(ws_root) = self.active_workspace_dir() else {
            self.cached_write_lease_owner = None;
            self.cached_write_lease_ws = None;
            return;
        };
        let workspace_id = normalize_workspace_lease_id(&ws_root);
        if self.lease_refresh_in_flight
            && self.cached_write_lease_ws.as_deref() == Some(workspace_id.as_str())
        {
            return;
        }
        self.lease_refresh_in_flight = true;
        let ws_for_bg = workspace_id.clone();
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let owner = cx
                .background_executor()
                .spawn(async move {
                    let lease = store.exec(move |db| db.active_lease(&ws_for_bg)).ok()??;
                    Some(format_lease_owner(
                        &lease.owner_session_id,
                        lease.owner_run_id.as_deref(),
                    ))
                })
                .await;
            let _ = weak.update(cx, |this, cx| {
                this.lease_refresh_in_flight = false;
                let current_ws = this
                    .active_workspace_dir()
                    .map(|p| normalize_workspace_lease_id(&p));
                if current_ws.as_deref() != Some(workspace_id.as_str()) {
                    return;
                }
                let changed = this.cached_write_lease_ws.as_deref() != Some(workspace_id.as_str())
                    || this.cached_write_lease_owner != owner;
                this.cached_write_lease_ws = Some(workspace_id);
                this.cached_write_lease_owner.clone_from(&owner);
                if changed {
                    this.chat.update(cx, |chat, cx| {
                        chat.set_write_lease_owner(owner, cx);
                    });
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn terminal_lease_workspace_id(&self, cwd: &Path) -> String {
        let norm_cwd = normalize_workspace_lease_id(cwd);
        if let Some(ws_root) = self.active_workspace_dir() {
            let norm_root = normalize_workspace_lease_id(&ws_root);
            let sep = std::path::MAIN_SEPARATOR;
            if norm_cwd == norm_root
                || norm_cwd
                    .strip_prefix(&norm_root)
                    .is_some_and(|rest| rest.starts_with(sep) || rest.starts_with('/'))
            {
                return norm_root;
            }
        }
        norm_cwd
    }

    pub(super) fn delete_session(&mut self, sid: &SessionId, cx: &mut Context<Self>) {
        if let Err(msg) = self
            .run_coord
            .begin_pending_op(sid.clone(), PendingSessionOpKind::Delete)
        {
            self.report_notice(msg, cx);
            return;
        }
        let run_matches = self
            .run_coord
            .active_run
            .as_ref()
            .is_some_and(|r| &r.session_id == sid);
        let was_active = self.active_session_id.as_ref() == Some(sid);
        if run_matches || (was_active && self.run_coord.streaming) {
            self.stop_streaming(cx);
        }

        let (workers, wait_id, mut wait_signal) = self.run_coord.take_session_workers_for_wait(sid);
        let mut workspace_ids = BTreeSet::new();
        if let Some(ws_root) = self.active_workspace_dir() {
            workspace_ids.insert(normalize_workspace_lease_id(&ws_root));
        }
        if let Some(ws_path) = self
            .store
            .data()
            .sessions
            .iter()
            .find(|s| &s.id == sid)
            .and_then(|s| s.workspace_path.as_deref())
        {
            workspace_ids.insert(normalize_workspace_lease_id(Path::new(ws_path)));
        }

        let sqlite_store = self.sqlite_store.clone();
        let sid_owned = sid.clone();
        let sid_str = sid.as_str().to_owned();
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let bg_res = cx
                .background_executor()
                .spawn(async move {
                    if let Err((msg, remaining)) =
                        RunCoordinator::wait_for_workers_retaining(workers, WORKER_DONE_TIMEOUT)
                    {
                        wait_signal.mark_timed_out();
                        return Err((msg, remaining));
                    }
                    if let Some(store) = sqlite_store {
                        release_leases_for_session_bg(&store, &sid_str, workspace_ids);
                    }
                    wait_signal.mark_done();
                    Ok(())
                })
                .await;
            let _ = weak.update(cx, |this, cx| {
                this.run_coord.finish_session_worker_wait(wait_id);
                if let Err((timeout_msg, remaining_workers)) = bg_res {
                    this.run_coord
                        .restore_session_workers(&sid_owned, remaining_workers);
                    this.run_coord.finish_pending_op();
                    this.report_notice(
                        format!(
                            "Cannot delete session `{}`: {timeout_msg}",
                            sid_owned.as_str()
                        ),
                        cx,
                    );
                } else {
                    this.run_coord.finish_pending_op();
                    this.finish_delete_session(&sid_owned, cx);
                }
            });
        })
        .detach();
    }

    fn finish_delete_session(&mut self, sid: &SessionId, cx: &mut Context<Self>) {
        let was_active = self.active_session_id.as_ref() == Some(sid);
        let store = &mut self.store;
        let res = self.store_writer.write_with(|| {
            store.delete_session_with_files(sid.as_str())?;
            Ok(())
        });
        match res {
            Ok(true) => {
                self.run_coord.remove_hooks_for_session(sid.as_str());
                if was_active {
                    let next_id = self
                        .store
                        .data()
                        .sessions
                        .iter()
                        .find(|s| !s.archived)
                        .or_else(|| self.store.data().sessions.first())
                        .map(|s| s.id.clone());
                    if let Some(next) = next_id {
                        self.select_session(&next, cx);
                        self.schedule_write_lease_refresh(cx);
                        return;
                    }
                    self.clear_active_session_state(cx);
                }
                self.schedule_write_lease_refresh(cx);
                self.sync_views(cx);
            }
            Ok(false) => self.report_notice(
                format!(
                    "Cannot delete session `{}`: shutdown is in progress.",
                    sid.as_str()
                ),
                cx,
            ),
            Err(err) => self.report_store_error(format!("Failed to delete session: {err}"), cx),
        }
    }

    pub(super) fn push_transcript_error(
        &mut self,
        session_id: &SessionId,
        message: String,
        cx: &mut Context<Self>,
    ) {
        self.active_messages.push(ChatMessage {
            id: MessageId::new(new_id("msg")),
            session_id: session_id.clone(),
            role: MessageRole::Assistant,
            content: String::new(),
            reasoning: None,
            tool_calls: Vec::new(),
            plan: Vec::new(),
            created_at: now_ms(),
            model: None,
            error: Some(message),
            is_streaming: false,
        });
        self.persist_messages(session_id, self.active_messages.clone(), cx);
        self.sync_views(cx);
    }

    fn fire_session_start_hooks(&mut self, session_id: &SessionId) {
        if !self.active_workspace_trusted() {
            return;
        }
        let Some(workspace_root) = self.active_workspace_dir() else {
            return;
        };
        let trust = match openagent_runtime::trust::lookup(self.store.data(), &workspace_root) {
            Ok(Some(record)) if record.is_trusted() => {
                openagent_protocol::policy::WorkspaceTrust::trusted(0)
            }
            _ => return,
        };
        let hooks: Vec<HookConfig> = self
            .store
            .data()
            .hooks
            .iter()
            .filter(|hook| hook.enabled && hook.trigger == HookTrigger::OnSessionStart)
            .cloned()
            .collect();
        if hooks.is_empty() {
            return;
        }
        let (cancel_bg, done_tx) = self.register_background_job();
        let session_label = session_id.as_str().to_owned();
        std::thread::spawn(move || {
            for record in run_session_start_hooks(&hooks, &workspace_root, &trust, Some(&cancel_bg))
            {
                if !record.ok {
                    let output = redact_secrets(&record.output);
                    eprintln!(
                        "OnSessionStart hook `{}` failed for session {session_label}: {output}",
                        record.name
                    );
                }
            }
            let _ = done_tx.send(());
        });
    }

    pub(super) fn select_session(&mut self, sid: &SessionId, cx: &mut Context<Self>) {
        if let Err(msg) = self.run_coord.check_session_action_allowed() {
            self.report_notice(msg, cx);
            return;
        }
        self.stop_streaming(cx);
        self.run_coord.session_allowed_tools.clear();
        self.active_session_id = Some(sid.clone());
        self.active_messages = self.store.messages_for(sid.as_str());
        let session = self
            .store
            .data()
            .sessions
            .iter()
            .find(|s| &s.id == sid)
            .cloned();
        if let Some(sess) = session {
            self.active_plan = sess.plan;
            self.active_subagents = sess.subagents;
            self.run_coord.execution_state = sess.last_state;
            let perm = sess.permission_mode;
            self.chat.update(cx, |chat, cx| {
                chat.set_permission_mode(perm, cx);
                // Note: ChatWorkspaceView does not expose set_effort yet; session.effort is
                // retained on the Session record.
            });
        } else {
            self.active_plan.clear();
            self.active_subagents.clear();
            self.run_coord.execution_state = AgentExecutionState::Idle;
        }
        self.screen = ActiveScreen::Workspace;
        self.schedule_transcript_refresh(sid, cx);
        self.sync_views(cx);
    }

    pub(super) fn ensure_active_session(
        &mut self,
        title_hint: &str,
        cx: &mut Context<Self>,
    ) -> SessionId {
        if let Some(id) = self.active_session_id.clone() {
            let mut renamed = false;
            if let Some(sess) = self
                .store
                .data_mut()
                .sessions
                .iter_mut()
                .find(|s| s.id == id)
                && sess.title == "New session"
            {
                sess.title = short_title(title_hint);
                sess.updated_at = now_ms();
                renamed = true;
            }
            if renamed {
                self.save_store(cx);
            }
            return id;
        }
        let sid = SessionId::new(new_id("sess"));
        let session = Session {
            id: sid.clone(),
            title: short_title(title_hint),
            workspace_id: self.active_workspace_id.clone(),
            workspace_path: self.active_workspace_dir().map(|p| p.display().to_string()),
            branch: self.active_branch.clone(),
            env: ExecutionEnv::Local,
            model: self.store.data().settings.gateway.default_model.clone(),
            provider_id: None,
            permission_mode: self.chat.read(cx).permission_mode(),
            effort: self.chat.read(cx).effort(),
            pinned: false,
            archived: false,
            updated_at: now_ms(),
            total_tokens: 0,
            total_cost_usd: 0.0,
            plan: Vec::new(),
            last_state: AgentExecutionState::Idle,
            usage: SessionUsage::default(),
            runs: Vec::new(),
            applied_run_ids: Vec::new(),
            subagents: Vec::new(),
        };
        self.store.data_mut().sessions.insert(0, session);
        self.save_store(cx);
        self.active_session_id = Some(sid.clone());
        self.fire_session_start_hooks(&sid);
        sid
    }
}
