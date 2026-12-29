use super::{
    DrainEffects, PermissionUiUpdate, RunCoordinator, SessionViewState, WORKER_DISCONNECT_ERROR,
    finalize_lingering_tools, upsert_subagent_capped,
};
use openagent_protocol::{
    AgentExecutionState, ChatMessage, MAX_SESSION_SUBAGENTS, MessageId, MessageRole, SessionId,
};
use openagent_runtime::{
    AgentEvent, BridgeItem, ControlEvent, DeltaKind, DrainedBridgeBatch, LocalStore, RunEnvelope,
    TerminalEvent, new_id, now_ms,
};

impl RunCoordinator {
    fn matches_run(&self, session_id: &str, run_id: &str) -> (bool, bool, u64) {
        match &self.active_run {
            Some(run) if run.session_id.as_str() == session_id && run.run_id == run_id => {
                (true, run.cancelled, run.policy_generation)
            }
            _ => (false, false, 0),
        }
    }

    pub(crate) fn apply_bridge_batch(
        &mut self,
        bridge_session_id: &SessionId,
        bridge_run_id: &str,
        batch: DrainedBridgeBatch,
        store: &mut LocalStore,
        mut view: SessionViewState<'_>,
    ) -> DrainEffects {
        let mut effects = DrainEffects::default();
        let live_gen = self.policy_epoch.live_generation().value();

        if let Some(env) = batch.approval {
            let (matches, cancelled, pinned_gen) = self.matches_run(&env.session_id, &env.run_id);
            let is_active = view.session_id.as_ref() == Some(bridge_session_id);
            if matches
                && !cancelled
                && env.session_id == bridge_session_id.as_str()
                && env.run_id == bridge_run_id
                && env.policy_generation == pinned_gen
                && env.policy_generation == live_gen
                && is_active
                && let AgentEvent::PermissionNeeded { request } = env.payload
            {
                self.pending_permission_request = Some(request.clone());
                effects.permission_update = PermissionUiUpdate::Set(Box::new(request));
            }
        }

        for env in batch.items {
            let (matches, cancelled, _) = self.matches_run(&env.session_id, &env.run_id);
            if !matches
                || cancelled
                || env.session_id != bridge_session_id.as_str()
                || env.run_id != bridge_run_id
            {
                continue;
            }
            self.apply_bridge_item(env, store, &mut view, &mut effects);
        }

        if let Some(term_env) = batch.terminal {
            effects.done = true;
            let (matches, cancelled, pinned_gen) =
                self.matches_run(&term_env.session_id, &term_env.run_id);
            if matches
                && term_env.session_id == bridge_session_id.as_str()
                && term_env.run_id == bridge_run_id
            {
                self.apply_terminal_event(
                    term_env,
                    cancelled,
                    pinned_gen,
                    live_gen,
                    store,
                    &mut view,
                    &mut effects,
                );
            }
        } else if batch.closed {
            effects.done = true;
            let (matches, cancelled, _) =
                self.matches_run(bridge_session_id.as_str(), bridge_run_id);
            if matches {
                if cancelled {
                    self.finalize_non_finished_terminal(
                        bridge_session_id,
                        AgentExecutionState::Interrupted,
                        Some("Generation stopped by user."),
                        false,
                        store,
                        &mut view,
                        &mut effects,
                    );
                } else {
                    self.finalize_non_finished_terminal(
                        bridge_session_id,
                        AgentExecutionState::Error,
                        Some(WORKER_DISCONNECT_ERROR),
                        true,
                        store,
                        &mut view,
                        &mut effects,
                    );
                }
            }
        }

        effects
    }

    fn apply_bridge_item(
        &mut self,
        env: RunEnvelope<BridgeItem>,
        store: &mut LocalStore,
        view: &mut SessionViewState<'_>,
        effects: &mut DrainEffects,
    ) {
        let sid = SessionId::new(env.session_id.clone());
        let is_active = view.session_id.as_ref() == Some(&sid);
        match env.payload {
            BridgeItem::Delta {
                message_id,
                kind,
                text,
                ..
            } => {
                let mid = MessageId::new(message_id);
                if let Some(msg) = target_messages_mut(is_active, view.messages, store, &sid)
                    .and_then(|msgs| msgs.iter_mut().find(|m| m.id == mid))
                {
                    match kind {
                        DeltaKind::Text | DeltaKind::Refusal => msg.content.push_str(&text),
                        DeltaKind::Reasoning => {
                            msg.reasoning
                                .get_or_insert_with(String::new)
                                .push_str(&text);
                        }
                    }
                }
                effects.sync_views = true;
            }
            BridgeItem::Control(ctrl) => {
                self.apply_control_event(&sid, &env.run_id, ctrl, store, view, effects);
            }
        }
    }

    fn apply_control_event(
        &mut self,
        sid: &SessionId,
        run_id: &str,
        ctrl: ControlEvent,
        store: &mut LocalStore,
        view: &mut SessionViewState<'_>,
        effects: &mut DrainEffects,
    ) {
        let is_active = view.session_id.as_ref() == Some(sid);
        match ctrl {
            ControlEvent::MessageStart { message_id } => {
                let msg = ChatMessage {
                    id: MessageId::new(message_id),
                    session_id: sid.clone(),
                    role: MessageRole::Assistant,
                    content: String::new(),
                    reasoning: None,
                    tool_calls: Vec::new(),
                    plan: Vec::new(),
                    created_at: now_ms(),
                    model: view.model.map(str::to_owned),
                    error: None,
                    is_streaming: true,
                };
                if is_active {
                    view.messages.push(msg);
                } else if store.data().sessions.iter().any(|s| &s.id == sid) {
                    store
                        .data_mut()
                        .messages
                        .entry(sid.as_str().to_owned())
                        .or_default()
                        .push(msg);
                }
                effects.sync_views = true;
            }
            ControlEvent::MessageEnd {
                message_id,
                preview_truncated,
            } => {
                let mid = MessageId::new(message_id.clone());
                if let Some(msg) = target_messages_mut(is_active, view.messages, store, sid)
                    .and_then(|msgs| msgs.iter_mut().find(|m| m.id == mid))
                {
                    msg.is_streaming = false;
                }
                if is_active {
                    effects.persist_active_messages = true;
                } else if store.data().sessions.iter().any(|s| &s.id == sid) {
                    effects.save_store = true;
                }
                if preview_truncated {
                    effects.reconcile_truncated = Some((sid.clone(), message_id));
                }
                effects.sync_views = true;
            }
            ControlEvent::StateChange(AgentEvent::StateChange(state)) => {
                if let Some(sess) = store.data_mut().sessions.iter_mut().find(|s| &s.id == sid) {
                    sess.last_state = state;
                }
                if is_active {
                    self.execution_state = state;
                }
                effects.sync_views = true;
            }
            ControlEvent::ToolUpdate(AgentEvent::ToolUpdate { message_id, record }) => {
                if let Some(msg) = target_messages_mut(is_active, view.messages, store, sid)
                    .and_then(|msgs| msgs.iter_mut().find(|m| m.id == message_id))
                {
                    if let Some(existing) = msg.tool_calls.iter_mut().find(|tc| tc.id == record.id)
                    {
                        *existing = record;
                    } else {
                        msg.tool_calls.push(record);
                    }
                }
                effects.sync_views = true;
            }
            ControlEvent::Other(ev) => {
                self.apply_other_event(sid, run_id, ev, store, view, effects);
            }
            ControlEvent::StateChange(_) | ControlEvent::ToolUpdate(_) => {}
        }
    }

    fn apply_other_event(
        &mut self,
        sid: &SessionId,
        run_id: &str,
        ev: AgentEvent,
        store: &mut LocalStore,
        view: &mut SessionViewState<'_>,
        effects: &mut DrainEffects,
    ) {
        let is_active = view.session_id.as_ref() == Some(sid);
        match ev {
            AgentEvent::PlanUpdate(plan) => {
                if is_active {
                    view.plan.clone_from(&plan);
                }
                if let Some(sess) = store.data_mut().sessions.iter_mut().find(|s| &s.id == sid) {
                    sess.plan = plan;
                    effects.save_store = true;
                }
                effects.sync_views = true;
            }
            AgentEvent::SubagentUpdate(sub) => {
                let target_sid = sub.session_id.clone();
                if let Some(sess) = store
                    .data_mut()
                    .sessions
                    .iter_mut()
                    .find(|s| s.id == target_sid)
                {
                    upsert_subagent_capped(&mut sess.subagents, sub.clone());
                }
                if view.session_id.as_ref() == Some(&target_sid) {
                    upsert_subagent_capped(view.subagents, sub);
                }
                effects.sync_views = true;
            }
            AgentEvent::HookExecuted(rec) => {
                if store.data().sessions.iter().any(|s| &s.id == sid) {
                    self.record_hook(sid.as_str(), run_id, rec);
                    effects.sync_views = true;
                }
            }
            AgentEvent::WorkspaceMutated => {
                if is_active {
                    effects.workspace_mutated = true;
                }
            }
            AgentEvent::HarnessNotice(notice) if is_active => {
                let is_error = matches!(
                    notice.kind,
                    openagent_runtime::HarnessNoticeKind::SecretBlocked
                        | openagent_runtime::HarnessNoticeKind::CrossStoreReconciliationPending
                );
                effects.notice = Some((notice.message, is_error));
            }
            _ => {}
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_terminal_event(
        &mut self,
        term_env: RunEnvelope<TerminalEvent>,
        cancelled: bool,
        pinned_gen: u64,
        live_gen: u64,
        store: &mut LocalStore,
        view: &mut SessionViewState<'_>,
        effects: &mut DrainEffects,
    ) {
        let sid = SessionId::new(term_env.session_id.clone());
        match term_env.payload {
            TerminalEvent::Finished(AgentEvent::Finished {
                ok,
                error,
                session_allowed,
                new_permanent_rules,
                mut run_usage,
            }) => {
                let session_exists = store.data().sessions.iter().any(|s| s.id == sid);
                let is_active = view.session_id.as_ref() == Some(&sid);
                let policy_current = term_env.policy_generation == pinned_gen
                    && term_env.policy_generation == live_gen;
                // All four fences (`ER-C7`, `HR5-2`, `HPE-7`):
                // (1) active run_id match (checked by caller), (2) policy_generation == live_gen,
                // (3) !cancelled, (4) session still exists.
                let allow_rules_permitted = policy_current && !cancelled && session_exists;

                let effective_ok = ok && !cancelled;
                let effective_err: Option<&str> = if cancelled {
                    Some("Generation stopped by user.")
                } else {
                    error.as_deref()
                };
                let final_state =
                    if cancelled || effective_err == Some("Generation stopped by user.") {
                        AgentExecutionState::Interrupted
                    } else if effective_ok {
                        AgentExecutionState::Completed
                    } else if effective_err.is_some() {
                        AgentExecutionState::Error
                    } else {
                        AgentExecutionState::Idle
                    };

                let mut added_rules = false;
                {
                    let data = store.data_mut();
                    if allow_rules_permitted {
                        for rule in new_permanent_rules {
                            if !data.allow_rules.contains(&rule) {
                                data.allow_rules.push(rule);
                                added_rules = true;
                            }
                        }
                    }
                    if let Some(sess) = data.sessions.iter_mut().find(|s| s.id == sid) {
                        if run_usage.run_id.is_empty() {
                            run_usage.run_id.clone_from(&term_env.run_id);
                        }
                        // Reuses Session::apply_run_usage (MAX_APPLIED_RUN_IDS = 200 FIFO ring eviction).
                        sess.apply_run_usage(run_usage, &mut data.usage);
                        sess.updated_at = now_ms();
                        sess.last_state = final_state;
                        if is_active {
                            let mut synced = view.subagents.clone();
                            synced.truncate(MAX_SESSION_SUBAGENTS);
                            sess.subagents = synced;
                        }
                    }
                }

                if is_active {
                    if !effective_ok
                        && let Some(err) = effective_err
                        && err != "Generation stopped by user."
                        && view
                            .messages
                            .last()
                            .is_none_or(|m| m.error.as_deref() != Some(err))
                    {
                        view.messages.push(ChatMessage {
                            id: MessageId::new(new_id("msg")),
                            session_id: sid.clone(),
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
                    finalize_lingering_tools(view.messages, effective_ok, effective_err);
                    self.execution_state = final_state;
                    if allow_rules_permitted {
                        self.session_allowed_tools = session_allowed;
                    }
                    effects.persist_active_messages = true;
                } else if session_exists {
                    if let Some(msgs) = store.data_mut().messages.get_mut(sid.as_str()) {
                        finalize_lingering_tools(msgs, effective_ok, effective_err);
                    }
                    effects.save_store = true;
                }

                self.clear_active_run_state(effects);
                if added_rules {
                    let _ =
                        self.bump_policy_generation(store, view.session_id.as_ref(), view.messages);
                    effects.bump_policy_generation = true;
                }
                effects.sync_views = true;
            }
            TerminalEvent::Failed { message } => {
                self.finalize_non_finished_terminal(
                    &sid,
                    AgentExecutionState::Error,
                    Some(&message),
                    true,
                    store,
                    view,
                    effects,
                );
            }
            TerminalEvent::Cancelled { message } => {
                let reason = if message.is_empty() {
                    "Generation stopped by user."
                } else {
                    message.as_str()
                };
                self.finalize_non_finished_terminal(
                    &sid,
                    AgentExecutionState::Interrupted,
                    Some(reason),
                    false,
                    store,
                    view,
                    effects,
                );
            }
            TerminalEvent::Finished(_) => {}
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn finalize_non_finished_terminal(
        &mut self,
        sid: &SessionId,
        final_state: AgentExecutionState,
        error_msg: Option<&str>,
        append_error_bubble: bool,
        store: &mut LocalStore,
        view: &mut SessionViewState<'_>,
        effects: &mut DrainEffects,
    ) {
        let session_exists = store.data().sessions.iter().any(|s| &s.id == sid);
        let is_active = view.session_id.as_ref() == Some(sid);
        if let Some(sess) = store.data_mut().sessions.iter_mut().find(|s| &s.id == sid) {
            sess.last_state = final_state;
            sess.updated_at = now_ms();
        }
        if is_active {
            if append_error_bubble
                && let Some(err) = error_msg
                && view
                    .messages
                    .last()
                    .is_none_or(|m| m.error.as_deref() != Some(err))
            {
                view.messages.push(ChatMessage {
                    id: MessageId::new(new_id("msg")),
                    session_id: sid.clone(),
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
            finalize_lingering_tools(view.messages, false, error_msg);
            self.execution_state = final_state;
            effects.persist_active_messages = true;
            if append_error_bubble && let Some(err) = error_msg {
                effects.notice = Some((err.to_owned(), true));
            }
        } else if session_exists {
            if let Some(msgs) = store.data_mut().messages.get_mut(sid.as_str()) {
                finalize_lingering_tools(msgs, false, error_msg);
            }
            effects.save_store = true;
        }
        self.clear_active_run_state(effects);
        effects.sync_views = true;
    }

    fn clear_active_run_state(&mut self, effects: &mut DrainEffects) {
        self.streaming = false;
        self.active_run = None;
        self.active_bridge = None;
        self.pending_permission_request = None;
        effects.permission_update = PermissionUiUpdate::Clear;
    }
}

fn target_messages_mut<'a>(
    is_active: bool,
    active_messages: &'a mut Vec<ChatMessage>,
    store: &'a mut LocalStore,
    sid: &SessionId,
) -> Option<&'a mut Vec<ChatMessage>> {
    if is_active {
        Some(active_messages)
    } else {
        store.data_mut().messages.get_mut(sid.as_str())
    }
}
