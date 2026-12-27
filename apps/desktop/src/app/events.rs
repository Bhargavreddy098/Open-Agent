//! Streaming agent event application, cancellation, and permission responses.

use super::OpenAgentShell;
use super::startup::{finalize_lingering_tools, upsert_subagent_capped};
use gpui_kit::Context;
use openagent_protocol::{
    AgentExecutionState, ChatMessage, MAX_SESSION_SUBAGENTS, MessageId, MessageRole,
    PermissionDecision, PermissionResponse, SessionId,
};
use openagent_runtime::{AgentEvent, new_id, now_ms, read_git_status_full};
use std::sync::atomic::Ordering;

impl OpenAgentShell {
    pub(super) fn apply_agent_event(
        &mut self,
        session_id: &SessionId,
        event: AgentEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        let is_active = self.active_session_id.as_ref() == Some(session_id);
        match event {
            AgentEvent::StateChange(state) => {
                if let Some(sess) = self
                    .store
                    .data_mut()
                    .sessions
                    .iter_mut()
                    .find(|s| &s.id == session_id)
                {
                    sess.last_state = state;
                }
                if is_active {
                    self.execution_state = state;
                }
                false
            }
            AgentEvent::SubagentUpdate(sub) => {
                let target_sid = sub.session_id.clone();
                if let Some(sess) = self
                    .store
                    .data_mut()
                    .sessions
                    .iter_mut()
                    .find(|s| s.id == target_sid)
                {
                    upsert_subagent_capped(&mut sess.subagents, sub.clone());
                }
                if self.active_session_id.as_ref() == Some(&target_sid) {
                    upsert_subagent_capped(&mut self.active_subagents, sub);
                }
                false
            }
            AgentEvent::HookExecuted(rec) => {
                self.recent_hooks.insert(0, rec);
                self.recent_hooks.truncate(30);
                false
            }
            AgentEvent::MessageStart(msg) => {
                if is_active {
                    self.active_messages.push(msg);
                } else if self
                    .store
                    .data()
                    .sessions
                    .iter()
                    .any(|s| &s.id == session_id)
                {
                    self.store
                        .data_mut()
                        .messages
                        .entry(session_id.as_str().to_owned())
                        .or_default()
                        .push(msg);
                }
                false
            }
            AgentEvent::Token { message_id, delta } => {
                let target = if is_active {
                    Some(self.active_messages.as_mut_slice())
                } else {
                    self.store
                        .data_mut()
                        .messages
                        .get_mut(session_id.as_str())
                        .map(Vec::as_mut_slice)
                };
                if let Some(msgs) = target
                    && let Some(msg) = msgs.iter_mut().find(|m| m.id == message_id)
                {
                    msg.content.push_str(&delta);
                }
                false
            }
            AgentEvent::Reasoning { message_id, delta } => {
                let target = if is_active {
                    Some(self.active_messages.as_mut_slice())
                } else {
                    self.store
                        .data_mut()
                        .messages
                        .get_mut(session_id.as_str())
                        .map(Vec::as_mut_slice)
                };
                if let Some(msgs) = target
                    && let Some(msg) = msgs.iter_mut().find(|m| m.id == message_id)
                {
                    msg.reasoning
                        .get_or_insert_with(String::new)
                        .push_str(&delta);
                }
                false
            }
            AgentEvent::ToolUpdate { message_id, record } => {
                let target = if is_active {
                    Some(self.active_messages.as_mut_slice())
                } else {
                    self.store
                        .data_mut()
                        .messages
                        .get_mut(session_id.as_str())
                        .map(Vec::as_mut_slice)
                };
                if let Some(msgs) = target
                    && let Some(msg) = msgs.iter_mut().find(|m| m.id == message_id)
                {
                    if let Some(existing) = msg.tool_calls.iter_mut().find(|tc| tc.id == record.id)
                    {
                        *existing = record;
                    } else {
                        msg.tool_calls.push(record);
                    }
                }
                false
            }
            AgentEvent::PlanUpdate(plan) => {
                if is_active {
                    self.active_plan.clone_from(&plan);
                }
                let mut found = false;
                if let Some(sess) = self
                    .store
                    .data_mut()
                    .sessions
                    .iter_mut()
                    .find(|s| &s.id == session_id)
                {
                    sess.plan = plan;
                    found = true;
                }
                if found {
                    self.save_store(cx);
                }
                false
            }
            AgentEvent::PermissionNeeded { request } => {
                if is_active {
                    self.pending_permission_generation = request.policy_generation;
                    self.chat.update(cx, |chat, cx| {
                        chat.set_pending_permission(Some(request), cx);
                    });
                }
                false
            }
            AgentEvent::WorkspaceMutated => {
                if is_active && let Some(ws_path) = self.active_workspace_dir() {
                    let git_status = read_git_status_full(&ws_path);
                    if git_status.is_repo && !git_status.branch.is_empty() {
                        self.active_branch = Some(git_status.branch);
                    }
                    self.changed_files = git_status.files.len();
                    self.inspector.update(cx, |panel, cx| {
                        panel.set_workspace_path(Some(ws_path), cx);
                    });
                }
                false
            }
            AgentEvent::HarnessNotice(notice) => {
                if is_active {
                    let is_error = matches!(
                        notice.kind,
                        openagent_runtime::HarnessNoticeKind::SecretBlocked
                            | openagent_runtime::HarnessNoticeKind::CrossStoreReconciliationPending
                    );
                    self.store_notice = Some((notice.message, is_error));
                    cx.notify();
                }
                false
            }
            AgentEvent::MessageEnd { message_id, error } => {
                if is_active {
                    if let Some(msg) = self.active_messages.iter_mut().find(|m| m.id == message_id)
                    {
                        msg.is_streaming = false;
                        if error.is_some() {
                            msg.error = error;
                        }
                    }
                    self.persist_messages(session_id, self.active_messages.clone(), cx);
                } else if self
                    .store
                    .data()
                    .sessions
                    .iter()
                    .any(|s| &s.id == session_id)
                {
                    let mut updated = false;
                    if let Some(msgs) = self.store.data_mut().messages.get_mut(session_id.as_str())
                        && let Some(msg) = msgs.iter_mut().find(|m| m.id == message_id)
                    {
                        msg.is_streaming = false;
                        if error.is_some() {
                            msg.error = error;
                        }
                        updated = true;
                    }
                    if updated {
                        self.save_store(cx);
                    }
                }
                false
            }
            AgentEvent::Finished {
                ok,
                error,
                session_allowed,
                new_permanent_rules,
                run_usage,
            } => {
                let final_state = if ok {
                    AgentExecutionState::Completed
                } else if error.as_deref() == Some("Generation stopped by user.") {
                    AgentExecutionState::Interrupted
                } else if error.is_some() {
                    AgentExecutionState::Error
                } else {
                    AgentExecutionState::Idle
                };

                let mut added_rules = false;
                {
                    let data = self.store.data_mut();
                    for rule in new_permanent_rules {
                        if !data.allow_rules.contains(&rule) {
                            data.allow_rules.push(rule);
                            added_rules = true;
                        }
                    }
                    if let Some(sess) = data.sessions.iter_mut().find(|s| &s.id == session_id) {
                        sess.apply_run_usage(run_usage, &mut data.usage);
                        sess.updated_at = now_ms();
                        sess.last_state = final_state;
                        if is_active {
                            let mut synced = self.active_subagents.clone();
                            synced.truncate(MAX_SESSION_SUBAGENTS);
                            sess.subagents = synced;
                        }
                    }
                }

                if is_active {
                    if !ok
                        && let Some(err) = error.as_deref()
                        && err != "Generation stopped by user."
                        && self
                            .active_messages
                            .last()
                            .is_none_or(|m| m.error.as_deref() != Some(err))
                    {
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
                            error: Some(err.to_owned()),
                            is_streaming: false,
                        });
                    }
                    finalize_lingering_tools(&mut self.active_messages, ok, error.as_deref());
                    self.streaming = false;
                    self.execution_state = final_state;
                    self.cancel_flag = None;
                    self.permission_tx = None;
                    self.pending_permission_generation = None;
                    self.session_allowed_tools = session_allowed;
                    self.persist_messages(session_id, self.active_messages.clone(), cx);
                    self.chat.update(cx, |chat, cx| {
                        chat.set_pending_permission(None, cx);
                    });
                } else {
                    let exists = self
                        .store
                        .data()
                        .sessions
                        .iter()
                        .any(|s| &s.id == session_id);
                    if exists {
                        if let Some(msgs) =
                            self.store.data_mut().messages.get_mut(session_id.as_str())
                        {
                            finalize_lingering_tools(msgs, ok, error.as_deref());
                        }
                        self.save_store(cx);
                    }
                }
                if added_rules {
                    self.bump_policy_generation(cx);
                }
                true
            }
        }
    }

    /// Advances the live policy generation and cancels any active run at its
    /// next boundary.
    ///
    /// Called whenever workspace trust or a policy-affecting setting changes.
    /// An active run has its cancel flag set and any pending approval denied so
    /// work bound to the superseded policy cannot continue.
    pub(crate) fn bump_policy_generation(&mut self, cx: &mut Context<Self>) {
        self.live_policy_generation.fetch_add(1, Ordering::Relaxed);
        if self.streaming {
            self.stop_streaming(cx);
            self.report_notice(
                "Workspace policy changed (trust or permissions); the active run was cancelled."
                    .to_owned(),
                cx,
            );
        }
        self.sync_views(cx);
    }

    pub(super) fn stop_streaming(&mut self, cx: &mut Context<Self>) {
        if let Some(flag) = &self.cancel_flag {
            flag.store(true, Ordering::Relaxed);
        }
        let generation = self.pending_permission_generation.take();
        if let Some(tx) = self.permission_tx.take() {
            let _ = tx.send(PermissionResponse::new(
                PermissionDecision::Deny,
                generation,
            ));
        }
        self.streaming = false;
        self.chat.update(cx, |chat, cx| {
            chat.set_pending_permission(None, cx);
        });
        cx.notify();
    }

    pub(super) fn resolve_permission(
        &mut self,
        decision: PermissionDecision,
        cx: &mut Context<Self>,
    ) {
        let generation = self.pending_permission_generation.take();
        if let Some(tx) = &self.permission_tx {
            let _ = tx.send(PermissionResponse::user_confirmed(decision, generation));
        }
        self.chat.update(cx, |chat, cx| {
            chat.set_pending_permission(None, cx);
        });
        cx.notify();
    }
}
