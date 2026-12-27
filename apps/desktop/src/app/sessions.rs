//! Session lifecycle, lease cleanup, and session-start hook dispatch.

use super::startup::{format_lease_owner, normalize_workspace_lease_id, short_title};
use super::{ActiveScreen, OpenAgentShell};
use gpui_kit::Context;
use openagent_protocol::{
    AgentExecutionState, ChatMessage, ExecutionEnv, HookConfig, HookTrigger, MessageId,
    MessageRole, Session, SessionId, SessionUsage,
};
use openagent_runtime::db::LeaseOwner;
use openagent_runtime::{new_id, now_ms, redact_secrets, run_session_start_hooks};
use std::collections::BTreeSet;
use std::path::Path;

impl OpenAgentShell {
    pub(super) fn create_new_session(&mut self, cx: &mut Context<Self>) {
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
        self.execution_state = AgentExecutionState::Idle;
        self.session_allowed_tools.clear();
        self.screen = ActiveScreen::Workspace;
        self.fire_session_start_hooks(&sid);
        self.sync_views(cx);
    }

    fn clear_active_session_state(&mut self, cx: &mut Context<Self>) {
        self.active_session_id = None;
        self.active_messages.clear();
        self.active_plan.clear();
        self.active_subagents.clear();
        self.session_allowed_tools.clear();
        self.execution_state = AgentExecutionState::Idle;
        let default_perm = self.store.data().settings.default_permission_mode;
        self.chat.update(cx, |chat, cx| {
            chat.set_permission_mode(default_perm, cx);
            chat.set_pending_permission(None, cx);
        });
    }

    pub(super) fn rename_session(&mut self, sid: &SessionId, title: &str, cx: &mut Context<Self>) {
        match self.store.rename_session(sid.as_str(), title) {
            Ok(true) => self.sync_views(cx),
            Ok(false) => {}
            Err(err) => self.report_store_error(format!("Failed to rename session: {err}"), cx),
        }
    }

    pub(super) fn toggle_pin_session(&mut self, sid: &SessionId, cx: &mut Context<Self>) {
        match self.store.toggle_pin_session(sid.as_str()) {
            Ok(true) => self.sync_views(cx),
            Ok(false) => {}
            Err(err) => {
                self.report_store_error(format!("Failed to update session pin state: {err}"), cx);
            }
        }
    }

    pub(super) fn toggle_archive_session(&mut self, sid: &SessionId, cx: &mut Context<Self>) {
        match self.store.toggle_archive_session(sid.as_str()) {
            Ok(true) => {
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
            Ok(false) => {}
            Err(err) => {
                self.report_store_error(format!("Failed to archive session: {err}"), cx);
            }
        }
    }

    pub(super) fn active_write_lease_owner(&self) -> Option<String> {
        let store = self.sqlite_store.as_ref()?;
        let ws_root = self.active_workspace_dir()?;
        let workspace_id = normalize_workspace_lease_id(&ws_root);
        let db = store.lock().ok()?;
        let lease = db.active_lease(&workspace_id).ok()??;
        Some(format_lease_owner(
            &lease.owner_session_id,
            lease.owner_run_id.as_deref(),
        ))
    }

    fn release_leases_for_session(&self, sid: &SessionId) {
        let Some(store) = self.sqlite_store.as_ref() else {
            return;
        };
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
        let Ok(mut db) = store.lock() else {
            return;
        };
        for workspace_id in workspace_ids {
            match db.active_lease(&workspace_id) {
                Ok(Some(lease)) if lease.owner_session_id == sid.as_str() => {
                    let owner = LeaseOwner {
                        session_id: lease.owner_session_id,
                        run_id: lease.owner_run_id,
                        process_id: lease.owner_process_id,
                        boot_id: lease.boot_id,
                    };
                    if let Err(err) = db.release_lease(&lease.lease_id, &owner) {
                        eprintln!(
                            "[lease] Failed to release lease {} for deleted session {}: {err}",
                            lease.lease_id,
                            sid.as_str()
                        );
                    }
                }
                Ok(_) => {}
                Err(err) => {
                    eprintln!("[lease] Failed to inspect active lease for {workspace_id}: {err}");
                }
            }
        }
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
        let was_active = self.active_session_id.as_ref() == Some(sid);
        if was_active {
            self.stop_streaming(cx);
        }
        self.release_leases_for_session(sid);
        match self.store.delete_session_with_files(sid.as_str()) {
            Ok(_) => {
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
                        return;
                    }
                    self.clear_active_session_state(cx);
                }
                self.sync_views(cx);
            }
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

    fn fire_session_start_hooks(&self, session_id: &SessionId) {
        if !self.active_workspace_trusted() {
            return;
        }
        let Some(workspace_root) = self.active_workspace_dir() else {
            return;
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
        let session_label = session_id.as_str().to_owned();
        std::thread::spawn(move || {
            for record in run_session_start_hooks(&hooks, &workspace_root) {
                if !record.ok {
                    let output = redact_secrets(&record.output);
                    eprintln!(
                        "OnSessionStart hook `{}` failed for session {session_label}: {output}",
                        record.name
                    );
                }
            }
        });
    }

    pub(super) fn select_session(&mut self, sid: &SessionId, cx: &mut Context<Self>) {
        self.stop_streaming(cx);
        self.session_allowed_tools.clear();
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
            self.execution_state = sess.last_state;
            let perm = sess.permission_mode;
            self.chat.update(cx, |chat, cx| {
                chat.set_permission_mode(perm, cx);
                // Note: ChatWorkspaceView does not expose set_effort yet; session.effort is
                // retained on the Session record.
            });
        } else {
            self.active_plan.clear();
            self.active_subagents.clear();
            self.execution_state = AgentExecutionState::Idle;
        }
        self.screen = ActiveScreen::Workspace;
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
