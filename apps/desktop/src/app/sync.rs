//! Persistence helpers, memory/context builders, and full child-view synchronization.

use super::OpenAgentShell;
use super::catalog::resolve_model_with_fallback;
use gpui_kit::{Context, SharedString};
use openagent_feature_inspector::SubagentEntry;
use openagent_protocol::policy::TrustLevel;
use openagent_protocol::{
    ContextMetrics, CredentialSource, HarnessMode, ProviderConnection, ProviderId, SessionId,
    ToolCallRecord,
};
use openagent_runtime::{
    FREEHAND_SYSTEM_PROMPT, MAX_SKILLS_CATALOG_CHARS, build_active_skills_prompt,
    build_extension_tool_definitions, build_skills_catalog_prompt, builtin_tools,
    compute_freehand_context_metrics,
};
use std::path::{Path, PathBuf};

const MAX_WORKSPACE_MEMORY_CHARS: usize = 4_000;

impl OpenAgentShell {
    pub(super) fn active_workspace_dir(&self) -> Option<PathBuf> {
        if let Some(id) = &self.active_workspace_id
            && let Some(ws) = self.store.data().workspaces.iter().find(|w| &w.id == id)
        {
            return Some(PathBuf::from(&ws.path));
        }
        None
    }

    /// Returns whether the active workspace is recorded as trusted.
    ///
    /// A missing workspace, missing trust record, or trust lookup error fails
    /// closed as untrusted, keeping workspace hooks, plugin scripts, and
    /// workspace skills inactive until the user grants trust.
    pub(crate) fn active_workspace_trusted(&self) -> bool {
        let Some(root) = self.active_workspace_dir() else {
            return false;
        };
        matches!(
            openagent_runtime::trust::lookup(self.store.data(), &root),
            Ok(Some(record)) if record.is_trusted()
        )
    }

    pub(super) fn active_session_model(&self) -> String {
        let data = self.store.data();
        let session_model = self
            .active_session_id
            .as_ref()
            .and_then(|sid| data.sessions.iter().find(|s| &s.id == sid))
            .map(|sess| sess.model.as_str())
            .unwrap_or_default();
        resolve_model_with_fallback(
            &data.models,
            session_model,
            &data.settings.gateway.default_model,
        )
    }

    pub(super) fn resolve_context_window_limit(
        &self,
        provider_id: Option<&str>,
        model_id: &str,
    ) -> u64 {
        let fallback = self.store.data().settings.gateway.context_window_limit;
        openagent_runtime::gateway::router::resolve_context_limit(
            &self.store.data().models,
            provider_id.unwrap_or(""),
            model_id,
            fallback,
        )
    }

    pub(super) fn schedule_transcript_refresh(&mut self, sid: &SessionId, cx: &mut Context<Self>) {
        if self.transcript_refresh_in_flight.as_ref() == Some(sid) {
            return;
        }
        let Ok(dir) = self.store.freehand_session_dir(sid.as_str()) else {
            self.cached_transcript_raw = Some((sid.clone(), None));
            return;
        };
        let path = dir.join("transcript.json");
        let sid_owned = sid.clone();
        self.transcript_refresh_in_flight = Some(sid.clone());
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let raw = cx
                .background_executor()
                .spawn(async move { std::fs::read_to_string(&path).ok() })
                .await;
            let _ = weak.update(cx, |this, cx| {
                if this.transcript_refresh_in_flight.as_ref() == Some(&sid_owned) {
                    this.transcript_refresh_in_flight = None;
                }
                if this.active_session_id.as_ref() != Some(&sid_owned) {
                    return;
                }
                let changed =
                    this.cached_transcript_raw.as_ref() != Some(&(sid_owned.clone(), raw.clone()));
                this.cached_transcript_raw = Some((sid_owned, raw));
                if changed {
                    let metrics = this.active_context_metrics();
                    this.context_metrics = metrics.clone();
                    this.chat.update(cx, |chat, cx| {
                        chat.set_context_metrics(metrics, cx);
                    });
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn schedule_workspace_instructions_refresh(
        &mut self,
        root: &Path,
        cx: &mut Context<Self>,
    ) {
        let root_buf = root.to_path_buf();
        if self.instructions_refresh_in_flight.as_ref() == Some(&root_buf) {
            return;
        }
        self.instructions_refresh_in_flight = Some(root_buf.clone());
        let root_bg = root_buf.clone();
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let loaded = cx
                .background_executor()
                .spawn(async move { Self::build_workspace_instructions(Some(&root_bg)) })
                .await;
            let _ = weak.update(cx, |this, cx| {
                if this.instructions_refresh_in_flight.as_ref() == Some(&root_buf) {
                    this.instructions_refresh_in_flight = None;
                }
                if this.active_workspace_dir().as_ref() != Some(&root_buf) {
                    return;
                }
                let changed = this.cached_workspace_instructions.as_ref()
                    != Some(&(root_buf.clone(), loaded.clone()));
                this.cached_workspace_instructions = Some((root_buf, loaded));
                if changed {
                    let metrics = this.active_context_metrics();
                    this.context_metrics = metrics.clone();
                    this.chat.update(cx, |chat, cx| {
                        chat.set_context_metrics(metrics, cx);
                    });
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn build_memory_context(&self, _ws_path: Option<&Path>) -> Option<String> {
        let mut sections = Vec::new();
        let settings = &self.store.data().settings;

        let global_mem = settings.global_memory.trim();
        if !global_mem.is_empty() {
            sections.push(format!("## Global Memory\n{global_mem}"));
        }

        // Workspace `AGENTS.md` is not part of the memory block: it is carried
        // by the trusted instruction bundle (`workspace_instructions`), which
        // labels it trusted or untrusted according to the workspace record.

        let extra = settings.system_prompt_extra.trim();
        if !extra.is_empty() {
            sections.push(format!("## Additional Instructions\n{extra}"));
        }

        let skills_prompt = build_active_skills_prompt(&self.discovered_skills);
        let skills_trimmed = skills_prompt.trim();
        if !skills_trimmed.is_empty() {
            sections.push(skills_trimmed.to_owned());
        }

        let catalog_prompt =
            build_skills_catalog_prompt(&self.discovered_skills, MAX_SKILLS_CATALOG_CHARS);
        let catalog_trimmed = catalog_prompt.trim();
        if !catalog_trimmed.is_empty() {
            sections.push(catalog_trimmed.to_owned());
        }

        (!sections.is_empty()).then(|| sections.join("\n\n"))
    }

    /// Raw workspace `AGENTS.md` text for the trusted instruction bundle.
    ///
    /// The bundle labels this text with the workspace trust level, so an
    /// untrusted workspace's guidance is wrapped as untrusted data instead of
    /// being injected as system authority.
    pub(super) fn build_workspace_instructions(ws_path: Option<&Path>) -> Option<String> {
        let root = ws_path?;
        let raw = std::fs::read_to_string(root.join("AGENTS.md")).ok()?;
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        if trimmed.chars().count() > MAX_WORKSPACE_MEMORY_CHARS {
            Some(trimmed.chars().take(MAX_WORKSPACE_MEMORY_CHARS).collect())
        } else {
            Some(trimmed.to_owned())
        }
    }

    fn active_context_metrics(&self) -> ContextMetrics {
        let ws_path = self.active_workspace_dir();
        let mut memory = self
            .build_memory_context(ws_path.as_deref())
            .unwrap_or_default();
        if let Some(root) = ws_path.as_ref()
            && let Some((cached_root, Some(instructions))) = &self.cached_workspace_instructions
            && cached_root == root
        {
            memory.push_str("\n\n");
            memory.push_str(instructions);
        }
        let has_enabled_skills = self.discovered_skills.iter().any(|s| s.enabled);
        let (ext_tools, _) =
            build_extension_tool_definitions(&self.mcp_statuses, has_enabled_skills);
        let tool_schemas = serde_json::to_string(&ext_tools).unwrap_or_default();
        let sid = self.active_session_id.as_ref();
        let transcript_raw = sid.and_then(|id| {
            self.cached_transcript_raw
                .as_ref()
                .and_then(|(cached_id, raw)| (cached_id == id).then_some(raw.as_deref()))
                .flatten()
        });
        let (active_provider_id, provider_last_ctx) = sid
            .and_then(|id| self.store.data().sessions.iter().find(|s| &s.id == id))
            .map_or((None, 0), |s| {
                (
                    s.provider_id.as_ref().map(ProviderId::as_str),
                    s.usage.last_context_tokens,
                )
            });
        let active_model = self.active_session_model();
        let limit = self.resolve_context_window_limit(active_provider_id, &active_model);
        compute_freehand_context_metrics(
            FREEHAND_SYSTEM_PROMPT,
            &memory,
            &tool_schemas,
            transcript_raw,
            &self.active_messages,
            provider_last_ctx,
            limit,
        )
    }

    fn provider_configured(&self) -> bool {
        let managed_enabled =
            openagent_runtime::gateway::managed::configured_managed_gateway_url().is_some();
        let has_provider = self.store.data().providers.iter().any(|p| {
            p.enabled
                && (managed_enabled
                    || p.effective_source_kind()
                        != openagent_protocol::ProviderSourceKind::ManagedBackend)
        });
        let has_model = !self.active_session_model().is_empty();
        has_provider && has_model
    }

    fn masked_providers(&self) -> Vec<ProviderConnection> {
        self.store
            .data()
            .providers
            .iter()
            .cloned()
            .map(|mut p| {
                let source_kind = p.effective_source_kind();
                p.source_kind = source_kind;
                p.credential_source = self.secrets.credential_source_for_target(
                    p.id.as_str(),
                    &p.base_url,
                    p.auth_header_mode,
                    source_kind,
                );
                p.has_api_key = p.credential_source != CredentialSource::None;
                p.masked_api_key = self.secrets.masked_key_for_target(
                    p.id.as_str(),
                    &p.base_url,
                    p.auth_header_mode,
                    source_kind,
                );
                p
            })
            .collect()
    }

    pub(crate) fn sync_views(&mut self, cx: &mut Context<Self>) {
        self.schedule_write_lease_refresh(cx);
        if let Some(sid) = self.active_session_id.clone()
            && self
                .cached_transcript_raw
                .as_ref()
                .is_none_or(|(cached_id, _)| cached_id != &sid)
        {
            self.schedule_transcript_refresh(&sid, cx);
        }
        if let Some(root) = self.active_workspace_dir()
            && self
                .cached_workspace_instructions
                .as_ref()
                .is_none_or(|(cached_root, _)| cached_root != &root)
        {
            self.schedule_workspace_instructions_refresh(&root, cx);
        }
        let configured = self.provider_configured();
        let active_model = self.active_session_model();
        let model_label = if active_model.is_empty() {
            "Select model".to_owned()
        } else {
            active_model
        };
        let ws_label = self.active_workspace_name.clone();
        let workspaces = self.store.data().workspaces.clone();
        let sessions = self.store.data().sessions.clone();
        let models = self.store.data().models.clone();
        let allow_rules = self.store.data().allow_rules.clone();
        let deny_rules = self.store.data().deny_rules.clone();
        let mut trusted_workspaces: Vec<String> =
            openagent_runtime::trust::records(self.store.data())
                .iter()
                .filter(|(_, record)| record.is_trusted())
                .map(|(path, _)| path.clone())
                .collect();
        trusted_workspaces.sort();
        let settings = self.store.data().settings.clone();
        let send_on_enter = settings.send_on_enter;
        let auto_scroll = settings.auto_scroll;
        let harness_mode = HarnessMode::Freehand;
        let usage = self.store.data().usage.clone();
        let db_path = self.store.db_path().display().to_string();
        let providers = self.masked_providers();

        let task_records: Vec<ToolCallRecord> = self
            .active_messages
            .iter()
            .rev()
            .flat_map(|m| m.tool_calls.iter().rev().cloned())
            .collect();
        let active_skill_names: Vec<String> = self
            .discovered_skills
            .iter()
            .filter(|s| s.enabled && s.active)
            .map(|s| s.name.clone())
            .collect();
        let ctx_metrics = self.active_context_metrics();
        self.context_metrics = ctx_metrics.clone();
        let checkpoints = self
            .active_session_id
            .as_ref()
            .map(|id| self.store.checkpoints_for(id.as_str()))
            .unwrap_or_default();
        let automations = self.store.data().automations.clone();
        let mcp_servers = self.store.data().mcp_servers.clone();
        let mcp_statuses = self.mcp_statuses.clone();
        let skills = self.discovered_skills.clone();
        let hooks = self.store.data().hooks.clone();
        let subagents: Vec<SubagentEntry> = self
            .active_subagents
            .iter()
            .map(|s| {
                SubagentEntry::new(
                    s.id.as_str().to_owned(),
                    format!("{} · {}", s.role, s.status.label()),
                    s.status.is_active(),
                )
            })
            .collect();
        let chat_subagents: Vec<(SharedString, SharedString, bool)> = self
            .active_subagents
            .iter()
            .map(|s| {
                (
                    s.role.clone().into(),
                    s.status.label().into(),
                    s.status.is_active(),
                )
            })
            .collect();

        self.sidebar.update(cx, |sb, cx| {
            sb.set_workspaces(workspaces, self.active_workspace_id.clone(), cx);
            sb.set_sessions(sessions, self.active_session_id.clone(), cx);
            sb.set_provider_connected(configured, cx);
            sb.set_provider_label(
                if configured {
                    model_label.clone()
                } else {
                    "Add LLM provider".to_owned()
                },
                cx,
            );
        });
        let workspace_untrusted = self.active_workspace_dir().is_some_and(|root| {
            !matches!(
                openagent_runtime::trust::trust_level(self.store.data(), &root).unwrap_or_default(),
                TrustLevel::Trusted
            )
        });
        let write_lease_owner = self.active_write_lease_owner();
        let active_session = self
            .active_session_id
            .as_ref()
            .and_then(|sid| self.store.data().sessions.iter().find(|s| &s.id == sid));
        let active_effort = active_session.map_or(settings.default_effort, |s| s.effort);
        let active_provider_id = active_session
            .and_then(|s| s.provider_id.as_ref())
            .cloned()
            .or_else(|| {
                super::catalog::resolve_provider_for_model(&providers, &models, &model_label, None)
                    .map(|r| r.provider.id)
            });
        let reasoning_supported = active_provider_id.as_ref().is_some_and(|pid| {
            super::turn::lookup_model_for_provider(&models, pid, &model_label)
                .is_some_and(|m| m.capabilities.reasoning)
        });
        self.chat.update(cx, |chat, cx| {
            chat.set_provider_configured(configured, cx);
            chat.set_workspace_untrusted(workspace_untrusted, cx);
            chat.set_write_lease_owner(write_lease_owner, cx);
            chat.set_workspace_label(ws_label, cx);
            chat.set_model_label(model_label, cx);
            chat.set_effort(active_effort, cx);
            chat.set_reasoning_supported(reasoning_supported, cx);
            chat.set_available_models(models.clone(), cx);
            chat.set_send_on_enter(send_on_enter, cx);
            chat.set_auto_scroll(auto_scroll, cx);
            chat.set_harness_mode(harness_mode, cx);
            chat.set_execution_state(self.run_coord.execution_state, cx);
            chat.set_context_metrics(ctx_metrics, cx);
            chat.set_active_skills(active_skill_names, cx);
            chat.set_subagents(chat_subagents, cx);
            chat.set_messages(
                self.active_messages.clone(),
                self.active_plan.clone(),
                self.run_coord.streaming,
                cx,
            );
        });
        self.inspector.update(cx, |panel, cx| {
            panel.set_subagents(subagents, cx);
            panel.set_background_tasks(task_records, cx);
            panel.set_checkpoints(checkpoints, cx);
            panel.set_automations(automations, cx);
            panel.set_plugins_count(skills.iter().filter(|s| s.active).count(), cx);
        });
        let detected_env_vars = self.secrets.detected_env_vars();
        self.settings_view.update(cx, |view, cx| {
            view.set_data(settings, providers, usage, "2.0.0".to_owned(), db_path, cx);
            view.set_detected_env_vars(detected_env_vars, cx);
            view.set_credential_storage(
                self.secrets.is_keychain_active(),
                self.secrets.storage_warning(),
                cx,
            );
            view.set_models(models, cx);
            view.set_allow_rules(allow_rules, cx);
            view.set_deny_rules(deny_rules, cx);
            view.set_trusted_workspaces(trusted_workspaces, cx);
            view.set_environment_tools(
                builtin_tools(),
                self.shell_label.clone(),
                self.rg_available,
                cx,
            );
            view.set_mcp_data(mcp_servers, mcp_statuses, cx);
            view.set_skills(skills, cx);
            view.set_hooks(hooks, cx);
        });
        self.sync_extensions_view(cx);
        cx.notify();
    }
}
