//! Prompt dispatch and background Freehand agent turn execution.

use super::catalog::resolve_provider_for_model;
use super::{MAX_ATTACH_BYTES, OpenAgentShell};
use gpui_kit::Context;
use openagent_protocol::{
    ChatMessage, MessageId, MessageRole, ModelCapabilities, PermissionMode, SettingsSection,
};
use openagent_runtime::{
    AgentEvent, CancelHandle, ExecutionMode, FreehandTurnConfig, GatewayRuntimeHandle,
    HostShellExecutor, MAX_BRIDGE_BYTES, MAX_CONTROL_ITEMS, PushOutcome, RunEnvelope,
    RunEventBridge, TerminalEvent, new_id, now_ms, redact_secrets, run_freehand_turn,
};
use std::any::Any;
use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{self, Sender};
use std::time::Duration;

pub(super) fn format_worker_panic(payload: &(dyn Any + Send)) -> String {
    let raw = if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_owned()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "unknown panic payload".to_owned()
    };
    format!("Agent worker panicked: {}", redact_secrets(&raw))
}

pub(super) fn run_worker_with_catch_unwind<F>(
    bridge: &RunEventBridge,
    env: &RunEnvelope<()>,
    cancel: &CancelHandle,
    worker_done_tx: &Sender<()>,
    work: F,
) where
    F: FnOnce(&Sender<AgentEvent>) + Send,
{
    struct WorkerDoneGuard<'a>(&'a Sender<()>);
    impl Drop for WorkerDoneGuard<'_> {
        fn drop(&mut self) {
            let _ = self.0.send(());
        }
    }

    let _done_guard = WorkerDoneGuard(worker_done_tx);
    let outer = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        std::thread::scope(|s| {
            let (local_tx, local_rx) = mpsc::channel();
            let handle = s.spawn(move || {
                let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    work(&local_tx);
                }));
                drop(local_tx);
                res
            });
            for ev in local_rx {
                if bridge.send_agent_event_outcome(env, ev) == PushOutcome::ClosedOrCancelled {
                    break;
                }
            }
            match handle.join() {
                Ok(Ok(())) => {}
                Ok(Err(payload)) | Err(payload) => {
                    cancel.cancel_no_unwind();
                    let message = format_worker_panic(&*payload);
                    let _ =
                        bridge.push_terminal(env.with_payload(TerminalEvent::Failed { message }));
                }
            }
        });
    }));
    if let Err(payload) = outer {
        cancel.cancel_no_unwind();
        let message = format_worker_panic(&*payload);
        let _ = bridge.push_terminal(env.with_payload(TerminalEvent::Failed { message }));
    }
    bridge.close();
}

/// Strict `(provider_id, model_id)` catalog lookup with no cross-provider fallback.
pub(super) fn lookup_model_for_provider<'a>(
    models: &'a [openagent_protocol::ModelConfig],
    provider_id: &openagent_protocol::ProviderId,
    model_id: &str,
) -> Option<&'a openagent_protocol::ModelConfig> {
    models
        .iter()
        .find(|m| &m.provider_id == provider_id && m.id == model_id)
}

/// Wire reasoning effort depends strictly on model capability, never the UI `stream_reasoning` toggle.
pub(super) const fn resolve_reasoning_effort(
    capabilities: &ModelCapabilities,
    active_effort: openagent_protocol::EffortLevel,
) -> Option<openagent_protocol::EffortLevel> {
    if capabilities.reasoning {
        Some(active_effort)
    } else {
        None
    }
}

/// Resolves replay provenance `connection_id`, returning `None` for legacy or
/// blank records without falling back to mutable `provider.id` (`P1`, IMP-3).
pub(super) fn resolve_provider_connection_id(
    provider: &openagent_protocol::ProviderConnection,
) -> Option<String> {
    provider
        .connection_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

impl OpenAgentShell {
    pub(super) fn send_prompt(&mut self, raw_prompt: String, cx: &mut Context<Self>) {
        if let Err(msg) = self.run_coord.check_session_action_allowed() {
            self.report_notice(msg, cx);
            return;
        }
        if self.run_coord.streaming {
            return;
        }
        if let Some(reason) = self.sqlite_mutating_blocked.clone() {
            self.report_store_error(reason, cx);
            return;
        }
        let attached_paths: Vec<PathBuf> = self
            .chat
            .read(cx)
            .attached_files()
            .iter()
            .map(|f| f.path().clone())
            .collect();
        if attached_paths.is_empty() {
            self.dispatch_prompt(raw_prompt.clone(), raw_prompt, &[], cx);
            return;
        }
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let prompt_bg = raw_prompt.clone();
            let (enriched_prompt, skipped_notes) = cx
                .background_executor()
                .spawn(async move { read_prompt_attachments(prompt_bg, attached_paths) })
                .await;
            let _ = weak.update(cx, |this, cx| {
                this.dispatch_prompt(raw_prompt, enriched_prompt, &skipped_notes, cx);
            });
        })
        .detach();
    }

    fn dispatch_prompt(
        &mut self,
        raw_prompt: String,
        enriched_prompt: String,
        skipped_notes: &[String],
        cx: &mut Context<Self>,
    ) {
        if let Err(msg) = self.run_coord.check_session_action_allowed() {
            self.report_notice(msg, cx);
            return;
        }
        if self.run_coord.streaming {
            return;
        }
        if let Some(reason) = self.sqlite_mutating_blocked.clone() {
            self.report_store_error(reason, cx);
            return;
        }
        let session_id = self.ensure_active_session(&raw_prompt, cx);

        let user_msg = ChatMessage {
            id: MessageId::new(new_id("msg")),
            session_id: session_id.clone(),
            role: MessageRole::User,
            content: raw_prompt,
            reasoning: None,
            tool_calls: Vec::new(),
            plan: Vec::new(),
            created_at: now_ms(),
            model: None,
            error: None,
            is_streaming: false,
        };
        self.active_messages.push(user_msg);
        if !skipped_notes.is_empty() {
            self.active_messages.push(ChatMessage {
                id: MessageId::new(new_id("msg")),
                session_id: session_id.clone(),
                role: MessageRole::Assistant,
                content: format!("[harness] {}", skipped_notes.join("\n")),
                reasoning: None,
                tool_calls: Vec::new(),
                plan: Vec::new(),
                created_at: now_ms(),
                model: None,
                error: None,
                is_streaming: false,
            });
        }
        self.persist_messages(&session_id, self.active_messages.clone(), cx);

        let managed_enabled =
            openagent_runtime::gateway::managed::configured_managed_gateway_url().is_some();
        let usable_providers: Vec<openagent_protocol::ProviderConnection> = self
            .store
            .data()
            .providers
            .iter()
            .filter(|p| {
                managed_enabled
                    || p.effective_source_kind()
                        != openagent_protocol::ProviderSourceKind::ManagedBackend
            })
            .cloned()
            .collect();
        if usable_providers.is_empty() {
            let notice = ChatMessage {
                id: MessageId::new(new_id("msg")),
                session_id: session_id.clone(),
                role: MessageRole::Assistant,
                content: "No LLM provider is configured yet. Open **Settings → Providers & Models** and add **Self-hosted Bifrost** or a direct BYOK provider (credentials are stored in the operating system keychain), then click **Save & Fetch Models**.".to_owned(),
                reasoning: None,
                tool_calls: Vec::new(),
                plan: Vec::new(),
                created_at: now_ms(),
                model: None,
                error: Some("Provider not configured".to_owned()),
                is_streaming: false,
            };
            self.active_messages.push(notice);
            self.persist_messages(&session_id, self.active_messages.clone(), cx);
            self.sync_views(cx);
            return;
        }

        let (raw_session_model, session_provider_id) = self
            .active_session_id
            .as_ref()
            .and_then(|sid| self.store.data().sessions.iter().find(|s| &s.id == sid))
            .map(|sess| (sess.model.clone(), sess.provider_id.clone()))
            .unwrap_or_default();
        let model = self.active_session_model();
        if model.is_empty() {
            self.open_settings(SettingsSection::Gateway, cx);
            return;
        }

        let Some(resolved) = resolve_provider_for_model(
            &usable_providers,
            &self.store.data().models,
            &model,
            session_provider_id.as_ref(),
        ) else {
            return;
        };
        let mut routing_notices = Vec::new();
        if !raw_session_model.is_empty() && raw_session_model != model {
            routing_notices.push(format!(
                "Session model '{raw_session_model}' is no longer in the catalog; using '{model}'."
            ));
        }
        if let Some(notice) = resolved.fallback_notice {
            routing_notices.push(notice);
        }
        if !routing_notices.is_empty() {
            self.report_notice(routing_notices.join(" · "), cx);
        }
        let provider = resolved.provider;
        if let Err(err) = openagent_runtime::validate_gateway_endpoint(
            &provider.base_url,
            provider.effective_source_kind(),
        ) {
            self.push_transcript_error(&session_id, err, cx);
            return;
        }

        let api_key = self
            .secrets
            .get_key_for_target(
                provider.id.as_str(),
                &provider.base_url,
                provider.auth_header_mode,
                provider.effective_source_kind(),
            )
            .map(|(k, _)| k);
        let base_url = provider.base_url.clone();
        let auth_mode = provider.auth_header_mode;
        let workspace_path = self.active_workspace_dir();
        let gw_settings = self.store.data().settings.gateway.clone();
        let max_retries = gw_settings.max_retries;
        let active_model_cfg =
            lookup_model_for_provider(&self.store.data().models, &provider.id, &model).cloned();
        let active_capabilities = active_model_cfg.as_ref().map_or_else(
            || ModelCapabilities::conservative_for(provider.api_kind, &model),
            |m| m.capabilities,
        );
        let active_pricing = active_model_cfg.as_ref().and_then(|m| m.pricing);
        let primary_route =
            openagent_protocol::ModelRouteTarget::new(provider.id.clone(), model.clone());
        let resolved_chain = openagent_runtime::gateway::router::resolve_route_chain(
            &primary_route,
            &gw_settings.fallback_chain,
            &usable_providers,
        );
        let fallback_targets: Vec<openagent_runtime::gateway::transport::ProviderFallbackTarget> =
            resolved_chain
                .into_iter()
                .skip(1)
                .filter_map(|route| {
                    let fp = usable_providers
                        .iter()
                        .find(|p| p.id == route.provider_id && p.enabled)?;
                    if openagent_runtime::validate_gateway_endpoint(
                        &fp.base_url,
                        fp.effective_source_kind(),
                    )
                    .is_err()
                    {
                        return None;
                    }
                    let fm = self
                        .store
                        .data()
                        .models
                        .iter()
                        .find(|m| m.provider_id == fp.id && m.id == route.model_id);
                    let f_key = self
                        .secrets
                        .get_key_for_target(
                            fp.id.as_str(),
                            &fp.base_url,
                            fp.auth_header_mode,
                            fp.effective_source_kind(),
                        )
                        .map(|(k, _)| k);
                    Some(
                        openagent_runtime::gateway::transport::ProviderFallbackTarget {
                            target: openagent_runtime::gateway::ProviderTarget {
                                provider_id: fp.id.clone(),
                                api_kind: fp.api_kind,
                                base_url: fp.base_url.clone(),
                                auth_mode: fp.auth_header_mode,
                                provider_preset: fp.provider_preset.clone(),
                                model_id: route.model_id.clone(),
                                capabilities: fm.map_or_else(
                                    || {
                                        ModelCapabilities::conservative_for(
                                            fp.api_kind,
                                            &route.model_id,
                                        )
                                    },
                                    |m| m.capabilities,
                                ),
                            },
                            api_key: f_key,
                            source_kind: fp.effective_source_kind(),
                            connection_id: resolve_provider_connection_id(fp),
                            pricing: fm.and_then(|m| m.pricing),
                        },
                    )
                })
                .collect();
        let active_effort = self
            .active_session_id
            .as_ref()
            .and_then(|sid| self.store.data().sessions.iter().find(|s| &s.id == sid))
            .map_or(self.store.data().settings.default_effort, |s| s.effort);
        let mut freehand_config = self.store.data().settings.freehand.clone();
        freehand_config.reasoning_effort =
            resolve_reasoning_effort(&active_capabilities, active_effort);
        let gateway_exec_cfg = openagent_runtime::gateway::transport::GatewayExecutionConfig {
            provider_id: provider.id.clone(),
            connection_id: resolve_provider_connection_id(&provider),
            api_kind: provider.api_kind,
            provider_preset: provider.provider_preset.clone(),
            capabilities: active_capabilities,
            pricing: active_pricing,
            timeout_ms: gw_settings.timeout_ms,
            stream_stall_timeout_secs: freehand_config.stream_stall_timeout_secs.max(1),
            stream_reasoning: gw_settings.stream_reasoning,
            enable_parallel_tool_calls: gw_settings.enable_parallel_tool_calls,
            generation: gw_settings.generation_defaults.validated(),
            fallback_targets,
            continuation: None,
        };
        {
            // AppSettings owns the user-facing safety caps; FreehandConfig is the
            // runtime mirror consumed by run_freehand_turn. Copy so stored
            // settings always win over the mirror defaults.
            let settings = &self.store.data().settings;
            freehand_config.max_agent_turns = settings.max_agent_turns;
            freehand_config.max_consecutive_tool_failures = settings.max_consecutive_tool_failures;
            freehand_config.max_repeated_tool_calls = settings.max_repeated_tool_calls;
            freehand_config.max_turn_tokens = settings.max_turn_tokens;
            freehand_config.turn_timeout_secs = settings.turn_timeout_secs;
        }
        let Some(ws_root) = workspace_path else {
            self.push_transcript_error(
                &session_id,
                "FREEHAND requires an open project folder. Click Open folder to select a workspace.".to_owned(),
                cx,
            );
            return;
        };
        let session_dir = match self.store.freehand_session_dir(session_id.as_str()) {
            Ok(dir) => dir,
            Err(err) => {
                self.push_transcript_error(
                    &session_id,
                    format!("Invalid FREEHAND session directory: {err}"),
                    cx,
                );
                return;
            }
        };
        let permission_mode = self.chat.read(cx).permission_mode();
        let bypass_enabled = self.store.data().settings.bypass_enabled
            || matches!(permission_mode, PermissionMode::Bypass);
        let memory_context = self.build_memory_context(Some(&ws_root));
        let workspace_instructions = self
            .cached_workspace_instructions
            .as_ref()
            .and_then(|(cached_root, text)| (cached_root == &ws_root).then_some(text.clone()))
            .flatten();
        let initial_session_usage = self
            .store
            .data()
            .sessions
            .iter()
            .find(|s| s.id == session_id)
            .map(|s| s.usage.clone())
            .unwrap_or_default();
        let context_window_limit =
            self.resolve_context_window_limit(Some(provider.id.as_str()), &model);
        let data_dir = self.store.data_dir().to_path_buf();

        let (perm_tx, perm_rx) = mpsc::channel();
        let (worker_done_tx, worker_done_rx) = mpsc::channel();
        let cancel = CancelHandle::new();
        let cancel_worker = cancel.clone();
        let run_id = new_id("run");
        let pinned_gen = self.run_coord.policy_epoch.live_generation();
        let bridge = Arc::new(RunEventBridge::with_limits(
            self.run_coord.bridge_budget.clone(),
            MAX_CONTROL_ITEMS,
            MAX_BRIDGE_BYTES,
            Some(cancel.observer()),
        ));

        self.run_coord.start_run(
            session_id.clone(),
            run_id.clone(),
            pinned_gen.value(),
            cancel,
            perm_tx,
            worker_done_rx,
        );
        self.run_coord.set_active_bridge(Arc::clone(&bridge));
        self.sync_views(cx);

        let executor = HostShellExecutor::new(
            freehand_config.clone(),
            ws_root.clone(),
            session_dir.clone(),
        );
        // Fail closed: an unrecorded workspace resolves to `Untrusted`, which
        // the policy resolver treats as no host execution until the user grants
        // trust from the chat banner.
        let workspace_trust = openagent_runtime::trust::lookup(self.store.data(), &ws_root)
            .ok()
            .flatten()
            .cloned()
            .unwrap_or_default();
        let execution_mode = self
            .gateway_handle
            .as_ref()
            .map_or_else(ExecutionMode::default, GatewayRuntimeHandle::execution_mode);
        let mut config = FreehandTurnConfig {
            session_id: session_id.clone(),
            workspace_root: ws_root,
            base_url,
            api_key,
            auth_mode,
            model,
            max_retries,
            permission_mode,
            bypass_enabled,
            persistent_rules: self.store.data().allow_rules.clone(),
            deny_rules: self.store.data().deny_rules.clone(),
            session_allowed: self.run_coord.session_allowed_tools.clone(),
            workspace_trust,
            freehand: freehand_config,
            session_dir: Some(session_dir),
            user_prompt: enriched_prompt,
            initial_transcript: None,
            memory_context,
            workspace_instructions,
            initial_session_usage,
            run_id: Some(run_id.clone()),
            context_window_limit,
            data_dir: Some(data_dir),
            pinned_policy_generation: Some(pinned_gen),
            live_policy_generation: Some(Arc::clone(&self.run_coord.live_policy_generation)),
            extensions: Some(self.build_freehand_extensions()),
            sqlite_store: self.sqlite_store.clone(),
            boot_id: Some(self.boot_id.clone()),
            gateway: Some(gateway_exec_cfg),
            gateway_handle: (execution_mode == ExecutionMode::Unified)
                .then(|| self.gateway_handle.clone())
                .flatten(),
            policy_epoch: Some(self.run_coord.policy_epoch.clone()),
            execution_mode,
        };
        let bridge_worker = Arc::clone(&bridge);
        let cancel_for_unwind = cancel_worker.clone();
        let env_worker =
            RunEnvelope::new(session_id.as_str(), run_id.clone(), pinned_gen.value(), ());
        std::thread::spawn(move || {
            run_worker_with_catch_unwind(
                &bridge_worker,
                &env_worker,
                &cancel_for_unwind,
                &worker_done_tx,
                move |event_tx| {
                    if let Some(dir) = config.session_dir.as_ref()
                        && let Err(err) = std::fs::create_dir_all(dir)
                    {
                        let _ = event_tx.send(AgentEvent::Finished {
                            ok: false,
                            error: Some(format!(
                                "Failed to create FREEHAND session directory: {err}"
                            )),
                            session_allowed: std::collections::BTreeSet::new(),
                            new_permanent_rules: Vec::new(),
                            run_usage: openagent_protocol::RunUsage::default(),
                        });
                        return;
                    }
                    config.workspace_instructions =
                        Self::build_workspace_instructions(Some(&config.workspace_root));
                    run_freehand_turn(&config, &executor, event_tx, &perm_rx, &cancel_worker);
                },
            );
        });

        let bridge_ui = Arc::clone(&bridge);
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                let batch = bridge_ui.drain();
                if batch.items.is_empty()
                    && batch.approval.is_none()
                    && batch.terminal.is_none()
                    && !batch.closed
                {
                    continue;
                }
                let mut done = false;
                let updated = weak.update(cx, |this, cx| {
                    done = this.apply_bridge_batch(&session_id, &run_id, batch, cx);
                });
                if updated.is_err() || done {
                    break;
                }
            }
        })
        .detach();
    }
}

fn read_prompt_attachments(
    mut enriched_prompt: String,
    attached_paths: Vec<PathBuf>,
) -> (String, Vec<String>) {
    let mut skipped_notes = Vec::new();
    for path in attached_paths {
        match std::fs::metadata(&path) {
            Ok(meta) if meta.len() > MAX_ATTACH_BYTES => {
                skipped_notes.push(format!(
                    "Skipped attachment `{}` ({} bytes exceeds {} byte limit).",
                    path.display(),
                    meta.len(),
                    MAX_ATTACH_BYTES
                ));
            }
            Ok(_) => match std::fs::read_to_string(&path) {
                Ok(text) => {
                    let _ = write!(
                        enriched_prompt,
                        "\n\n--- File: {} ---\n{}\n--- End File ---",
                        path.display(),
                        text
                    );
                }
                Err(_) => {
                    skipped_notes.push(format!(
                        "Skipped attachment `{}` (binary or non-UTF-8 file).",
                        path.display()
                    ));
                }
            },
            Err(err) => {
                skipped_notes.push(format!("Skipped attachment `{}` ({err}).", path.display()));
            }
        }
    }
    (enriched_prompt, skipped_notes)
}
