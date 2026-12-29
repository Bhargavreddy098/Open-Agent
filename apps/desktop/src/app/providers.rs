//! Provider CRUD, managed gateway synchronization, model discovery, and
//! default model/effort selection.

use super::OpenAgentShell;
use super::catalog::{merge_provider_models, prune_models_for_deleted_provider};
use gpui_kit::{Context, Window};
use openagent_protocol::messages::ApiKind;
use openagent_protocol::{
    AuthHeaderMode, CredentialSource, EffortLevel, ProviderConnection, ProviderId,
    ProviderSaveRequest, ProviderSourceKind,
};
use openagent_runtime::gateway::managed::{
    MANAGED_PROVIDER_ID, MANAGED_PROVIDER_NAME, MANAGED_PROVIDER_PRESET, ManagedGatewayClient,
    ManagedGatewayErrorKind, configured_managed_gateway_url, managed_gateway_base_url,
};
use openagent_runtime::new_id;
use std::time::Duration;

const MANAGED_REFRESH_INTERVAL_SECS: u64 = 600;
const MANAGED_RETRY_INTERVAL_SECS: u64 = 30;

/// Returns whether `provider` is the optional organization-managed backend connection.
pub(super) fn is_managed_provider(provider: &ProviderConnection) -> bool {
    provider.id.as_str() == MANAGED_PROVIDER_ID
        || provider.provider_preset.as_deref() == Some(MANAGED_PROVIDER_PRESET)
}

/// Returns whether startup should automatically enroll and poll the optional
/// dev-only managed backend.
pub(super) const fn should_auto_sync_managed_backend(configured_url: Option<&str>) -> bool {
    configured_url.is_some()
}

/// Resolves the effective auth header mode when saving a provider.
///
/// Self-hosted gateways keep the caller's explicit header mode (for example
/// `AuthHeaderMode::BifrostVirtualKey`); BYOK providers derive from `ApiKind`.
pub(super) const fn resolve_save_auth_mode(
    source_kind: ProviderSourceKind,
    api_kind: ApiKind,
    requested_mode: AuthHeaderMode,
) -> AuthHeaderMode {
    if matches!(source_kind, ProviderSourceKind::SelfHostedGateway) {
        requested_mode
    } else {
        AuthHeaderMode::default_for_api_kind(api_kind)
    }
}

/// Promotes `source_kind` from explicit preset or `BifrostVirtualKey` auth mode
/// BEFORE resolving the final `AuthHeaderMode`, so `BifrostVirtualKey` is never
/// silently downgraded to `Bearer`.
pub(super) fn resolve_save_source_and_auth(
    req: &ProviderSaveRequest,
) -> (ProviderSourceKind, AuthHeaderMode) {
    let source_kind = if req.source_kind() == ProviderSourceKind::SelfHostedGateway
        || req.auth_header_mode() == AuthHeaderMode::BifrostVirtualKey
        || req.provider_preset().is_some_and(|p| {
            let lower = p.trim().to_ascii_lowercase();
            lower == "bifrost local" || lower == "self-hosted bifrost"
        }) {
        ProviderSourceKind::SelfHostedGateway
    } else {
        req.source_kind()
    };
    let auth_header_mode =
        resolve_save_auth_mode(source_kind, req.api_kind(), req.auth_header_mode());
    (source_kind, auth_header_mode)
}

/// Composes a provider status message while preserving any persistent
/// credential storage warning across synchronous and asynchronous updates.
pub(super) fn compose_provider_status(key_warning: Option<&str>, status: &str) -> String {
    match key_warning.map(str::trim).filter(|w| !w.is_empty()) {
        Some(warn) => format!("{warn} · {status}"),
        None => status.to_owned(),
    }
}

/// Builds the stable managed provider connection record.
pub(super) fn managed_provider_connection(base_url: &str) -> ProviderConnection {
    ProviderConnection {
        id: ProviderId::new(MANAGED_PROVIDER_ID),
        connection_id: Some(MANAGED_PROVIDER_ID.to_owned()),
        name: MANAGED_PROVIDER_NAME.to_owned(),
        base_url: base_url.to_owned(),
        api_kind: ApiKind::OpenAiChatCompletions,
        provider_preset: Some(MANAGED_PROVIDER_PRESET.to_owned()),
        source_kind: ProviderSourceKind::ManagedBackend,
        auth_header_mode: AuthHeaderMode::Bearer,
        enabled: true,
        has_api_key: false,
        masked_api_key: None,
        credential_source: CredentialSource::None,
    }
}

impl OpenAgentShell {
    /// Synchronizes the optional managed backend on startup only when
    /// `OPENAGENT_MANAGED_GATEWAY_URL` is explicitly configured.
    ///
    /// Preserves all existing provider records (including self-hosted Bifrost
    /// and any stale `"managed"` entry) without destructive cleanup.
    pub(super) fn sync_managed_gateway_on_startup(&mut self, cx: &mut Context<Self>) {
        let configured = configured_managed_gateway_url();
        if should_auto_sync_managed_backend(configured.as_deref()) {
            self.sync_managed_catalog(cx);
        } else {
            self.settings_view.update(cx, |view, cx| {
                view.set_managed_status(
                    Some(
                        "Optional (dev-only). Set OPENAGENT_MANAGED_GATEWAY_URL to enable."
                            .to_owned(),
                    ),
                    false,
                    cx,
                );
            });
        }
    }

    /// Ensures the stable managed provider record exists and points at `base_url`.
    fn ensure_managed_provider(&mut self, base_url: &str) {
        let managed = managed_provider_connection(base_url);
        let data = self.store.data_mut();
        if let Some(existing) = data
            .providers
            .iter_mut()
            .find(|provider| is_managed_provider(provider))
        {
            existing.id.clone_from(&managed.id);
            existing.name.clone_from(&managed.name);
            existing.base_url.clone_from(&managed.base_url);
            existing.api_kind = managed.api_kind;
            existing
                .provider_preset
                .clone_from(&managed.provider_preset);
            existing.source_kind = managed.source_kind;
            existing.auth_header_mode = managed.auth_header_mode;
            existing.enabled = true;
        } else {
            data.providers.insert(0, managed);
        }
    }

    /// Fetches the managed catalog through the authenticated backend.
    ///
    /// Enrollment is automatic when no token is stored yet, tokens are stored
    /// in the OS keychain under the managed provider id, and transient
    /// availability failures schedule an automatic retry.
    pub(super) fn sync_managed_catalog(&mut self, cx: &mut Context<Self>) {
        let base_url = managed_gateway_base_url();
        self.ensure_managed_provider(&base_url);
        let existing_token = self
            .secrets
            .get_key_for_target(
                MANAGED_PROVIDER_ID,
                &base_url,
                AuthHeaderMode::Bearer,
                ProviderSourceKind::ManagedBackend,
            )
            .map(|(token, _)| token);
        self.settings_view.update(cx, |view, cx| {
            view.set_managed_status(Some("Syncing managed models…".to_owned()), false, cx);
        });
        let device_id = new_id("device");
        let client_base = base_url.clone();
        let (sync_cancel, done_tx) = self.register_background_job();
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let cancel_bg = sync_cancel.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    struct DoneGuard(Option<std::sync::mpsc::Sender<()>>);
                    impl Drop for DoneGuard {
                        fn drop(&mut self) {
                            if let Some(tx) = self.0.take() {
                                let _ = tx.send(());
                            }
                        }
                    }
                    let _done_guard = DoneGuard(Some(done_tx));
                    if cancel_bg.is_cancelled() {
                        return Err(openagent_runtime::gateway::managed::ManagedGatewayError {
                            kind: ManagedGatewayErrorKind::Unavailable,
                            message: "Managed catalog sync cancelled.".to_owned(),
                        });
                    }
                    let client = ManagedGatewayClient::new(&client_base);
                    client.sync_with_enrollment_cancellable(
                        &device_id,
                        existing_token.as_deref(),
                        &cancel_bg,
                    )
                })
                .await;
            if sync_cancel.is_cancelled() {
                return;
            }
            let _ = weak.update(cx, |this, cx| {
                this.apply_managed_sync_result(&base_url, result, cx);
            });
        })
        .detach();
    }

    fn apply_managed_sync_result(
        &mut self,
        base_url: &str,
        result: Result<
            (
                openagent_runtime::gateway::managed::ManagedCatalogSync,
                String,
            ),
            openagent_runtime::gateway::managed::ManagedGatewayError,
        >,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok((sync, token)) => {
                if let Err(err) = self.secrets.set_key(MANAGED_PROVIDER_ID, &token) {
                    self.report_notice(
                        format!("Could not persist managed session in keychain: {err}"),
                        cx,
                    );
                }
                self.ensure_managed_provider(base_url);
                let Some(managed) = self
                    .store
                    .data()
                    .providers
                    .iter()
                    .find(|provider| is_managed_provider(provider))
                    .cloned()
                else {
                    return;
                };
                let other_shares_name = self
                    .store
                    .data()
                    .providers
                    .iter()
                    .any(|provider| provider.id != managed.id && provider.name == managed.name);
                let count = merge_provider_models(
                    &mut self.store.data_mut().models,
                    &managed,
                    other_shares_name,
                    sync.models,
                );
                let first_managed_model = self
                    .store
                    .data()
                    .models
                    .iter()
                    .find(|model| model.provider_id.as_str() == MANAGED_PROVIDER_ID)
                    .map(|model| model.id.clone());
                if self.store.data().settings.gateway.default_model.is_empty()
                    && let Some(first_id) = first_managed_model
                {
                    let gateway = &mut self.store.data_mut().settings.gateway;
                    gateway.default_model = first_id;
                    gateway.default_provider_id = Some(ProviderId::new(MANAGED_PROVIDER_ID));
                }
                self.save_store(cx);
                let available = sync.gateway_available;
                let message = if available {
                    format!("Managed models synced ({count} available).")
                } else {
                    sync.availability_message
                        .unwrap_or_else(|| "Managed gateway is temporarily unavailable.".to_owned())
                };
                self.settings_view.update(cx, |view, cx| {
                    view.set_managed_status(Some(message.clone()), available, cx);
                    view.set_provider_status(Some(message), false, cx);
                });
                self.sync_views(cx);
                Self::schedule_managed_refresh(MANAGED_REFRESH_INTERVAL_SECS, cx);
            }
            Err(err) => {
                let available = false;
                let message = err.message.clone();
                let should_retry = matches!(
                    err.kind,
                    ManagedGatewayErrorKind::Unavailable | ManagedGatewayErrorKind::Unauthorized
                );
                self.settings_view.update(cx, |view, cx| {
                    view.set_managed_status(Some(message.clone()), available, cx);
                });
                self.report_notice(format!("Managed gateway: {message}"), cx);
                self.sync_views(cx);
                if should_retry {
                    Self::schedule_managed_refresh(MANAGED_RETRY_INTERVAL_SECS, cx);
                }
            }
        }
    }

    fn schedule_managed_refresh(delay_secs: u64, cx: &mut Context<Self>) {
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            cx.background_executor()
                .timer(Duration::from_secs(delay_secs))
                .await;
            let _ = weak.update(cx, |this, cx| {
                if !this
                    .shutting_down
                    .load(std::sync::atomic::Ordering::Acquire)
                    && !this.run_coord.streaming
                {
                    this.sync_managed_catalog(cx);
                }
            });
        })
        .detach();
    }

    pub(super) fn save_provider_and_fetch(
        &mut self,
        req: &ProviderSaveRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = req.name().trim();
        let base_url = req.base_url().trim();
        if name.is_empty() || base_url.is_empty() {
            return;
        }
        let api_kind = req.api_kind();
        let (source_kind, auth_header_mode) = resolve_save_source_and_auth(req);
        if let Err(err) = openagent_runtime::validate_gateway_endpoint(base_url, source_kind) {
            self.settings_view.update(cx, |view, cx| {
                view.set_provider_status(Some(err), false, cx);
            });
            return;
        }
        let api_key = req.api_key().map_or("", str::trim);
        let provider_preset = req.provider_preset().map(str::to_owned);
        let existing = self
            .store
            .data()
            .providers
            .iter()
            .find(|p| {
                !is_managed_provider(p)
                    && p.base_url.trim_end_matches('/') == base_url.trim_end_matches('/')
                    && p.api_kind == api_kind
            })
            .map(|p| (p.id.clone(), p.name.clone(), p.connection_id.clone()));
        let (pid, previous_name, connection_id) = match existing {
            Some((id, prev_name, existing_conn_id)) => (id, Some(prev_name), existing_conn_id),
            None => (ProviderId::new(new_id("prov")), None, Some(new_id("conn"))),
        };

        let mut key_warning: Option<String> = None;
        if !api_key.is_empty()
            && let Err(err) = self.secrets.set_key(pid.as_str(), api_key)
        {
            let warn = format!("Key encryption warning: {err}");
            self.report_notice(warn.clone(), cx);
            key_warning = Some(warn);
        }

        if let Some(old_name) = previous_name
            && old_name != name
        {
            let other_shares_old_name = self
                .store
                .data()
                .providers
                .iter()
                .any(|p| p.id != pid && p.name == old_name);
            if !other_shares_old_name {
                for model in &mut self.store.data_mut().models {
                    if model.provider == old_name {
                        name.clone_into(&mut model.provider);
                    }
                }
            }
        }

        let credential_source = self.secrets.credential_source_for_target(
            pid.as_str(),
            base_url,
            auth_header_mode,
            source_kind,
        );
        let conn = ProviderConnection {
            id: pid.clone(),
            connection_id,
            name: name.to_owned(),
            base_url: base_url.to_owned(),
            api_kind,
            provider_preset: provider_preset.clone(),
            source_kind,
            auth_header_mode,
            enabled: true,
            has_api_key: credential_source != CredentialSource::None,
            masked_api_key: self.secrets.masked_key_for_target(
                pid.as_str(),
                base_url,
                auth_header_mode,
                source_kind,
            ),
            credential_source,
        };
        self.store.data_mut().providers.retain(|p| p.id != pid);
        self.store.data_mut().providers.insert(0, conn);
        self.save_store(cx);
        let initial_status =
            compose_provider_status(key_warning.as_deref(), "Saved provider. Fetching models...");
        self.settings_view.update(cx, |v, cx| {
            v.clear_api_key_input(window, cx);
            v.set_provider_status(Some(initial_status), true, cx);
        });
        self.sync_views(cx);
        self.fetch_models_for_provider_with_warning(pid.as_str(), key_warning, cx);
    }

    pub(super) fn fetch_models_for_provider(&mut self, provider_id: &str, cx: &mut Context<Self>) {
        self.fetch_models_for_provider_with_warning(provider_id, None, cx);
    }

    fn fetch_models_for_provider_with_warning(
        &mut self,
        provider_id: &str,
        key_warning: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if provider_id == MANAGED_PROVIDER_ID {
            self.sync_managed_catalog(cx);
            return;
        }
        let Some(prov) = self
            .store
            .data()
            .providers
            .iter()
            .find(|p| p.id.as_str() == provider_id && !is_managed_provider(p))
            .cloned()
        else {
            return;
        };
        let source_kind = prov.effective_source_kind();
        if let Err(err) = openagent_runtime::validate_gateway_endpoint(&prov.base_url, source_kind)
        {
            let msg = compose_provider_status(key_warning.as_deref(), &err);
            self.settings_view.update(cx, |v, cx| {
                v.set_provider_status(Some(msg), false, cx);
            });
            return;
        }
        let key = self
            .secrets
            .get_key_for_target(
                prov.id.as_str(),
                &prov.base_url,
                prov.auth_header_mode,
                source_kind,
            )
            .map(|(k, _)| k);
        let prov_id = prov.id.clone();
        let name = prov.name.clone();
        let url = prov.base_url.clone();
        let api_kind = prov.api_kind;
        let mode = prov.auth_header_mode;
        let start_status = compose_provider_status(
            key_warning.as_deref(),
            &format!("Fetching models from {name}..."),
        );
        self.settings_view.update(cx, |v, cx| {
            v.set_provider_status(Some(start_status), true, cx);
        });
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    if source_kind == ProviderSourceKind::SelfHostedGateway
                        && let Err(err) =
                            openagent_runtime::gateway::discovery::probe_gateway_health(
                                &url,
                                source_kind,
                                key.as_deref(),
                                mode,
                            )
                    {
                        return Err(err);
                    }
                    openagent_runtime::gateway::discovery::discover_provider_models(
                        &name,
                        &prov_id,
                        &url,
                        api_kind,
                        key.as_deref(),
                        mode,
                    )
                })
                .await;
            let _ = weak.update(cx, |this, cx| {
                match result {
                    Ok(mut models) => {
                        let Some(live_prov) = this
                            .store
                            .data()
                            .providers
                            .iter()
                            .find(|p| p.id == prov.id)
                            .cloned()
                        else {
                            let ignored = models.len();
                            let msg = compose_provider_status(
                                key_warning.as_deref(),
                                &format!(
                                    "Ignored {ignored} models for removed provider {}.",
                                    prov.name
                                ),
                            );
                            this.settings_view.update(cx, |v, cx| {
                                v.set_provider_status(Some(msg), false, cx);
                            });
                            this.sync_views(cx);
                            return;
                        };
                        if live_prov.name != prov.name {
                            for model in &mut models {
                                model.provider.clone_from(&live_prov.name);
                            }
                        }
                        if this.store.data().settings.gateway.default_model.is_empty()
                            && let Some(first) = models.first()
                        {
                            this.store
                                .data_mut()
                                .settings
                                .gateway
                                .default_model
                                .clone_from(&first.id);
                        }
                        let other_shares_name = this
                            .store
                            .data()
                            .providers
                            .iter()
                            .any(|p| p.id != live_prov.id && p.name == live_prov.name);
                        let count = merge_provider_models(
                            &mut this.store.data_mut().models,
                            &live_prov,
                            other_shares_name,
                            models,
                        );
                        let total = this.store.data().models.len();
                        this.save_store(cx);
                        let msg = compose_provider_status(
                            key_warning.as_deref(),
                            &format!(
                                "Loaded {count} models from {} ({total} total).",
                                live_prov.name
                            ),
                        );
                        this.settings_view.update(cx, |v, cx| {
                            v.set_provider_status(Some(msg), false, cx);
                        });
                    }
                    Err(err) => {
                        let msg = compose_provider_status(
                            key_warning.as_deref(),
                            &format!("Failed to fetch models: {err}"),
                        );
                        this.settings_view.update(cx, |v, cx| {
                            v.set_provider_status(Some(msg), false, cx);
                        });
                    }
                }
                this.sync_views(cx);
            });
        })
        .detach();
    }

    pub(super) fn delete_provider(&mut self, provider_id: &str, cx: &mut Context<Self>) {
        if provider_id == MANAGED_PROVIDER_ID {
            return;
        }
        let Some(deleted) = self
            .store
            .data()
            .providers
            .iter()
            .find(|p| p.id.as_str() == provider_id)
            .cloned()
        else {
            return;
        };
        let other_shares_name = self
            .store
            .data()
            .providers
            .iter()
            .any(|p| p.id.as_str() != provider_id && p.name == deleted.name);
        let summary = {
            let data = self.store.data_mut();
            data.providers.retain(|p| p.id.as_str() != provider_id);
            data.settings
                .gateway
                .fallback_chain
                .retain(|r| r.provider_id.as_str() != provider_id);
            if data
                .settings
                .gateway
                .default_provider_id
                .as_ref()
                .is_some_and(|id| id.as_str() == provider_id)
            {
                data.settings.gateway.default_provider_id = None;
            }
            let default_model = data.settings.gateway.default_model.clone();
            let summary = prune_models_for_deleted_provider(
                &mut data.models,
                &deleted,
                other_shares_name,
                &data.sessions,
                &default_model,
            );
            if summary.default_orphaned {
                data.settings.gateway.default_model = data
                    .models
                    .first()
                    .map(|m| m.id.clone())
                    .unwrap_or_default();
                data.settings.gateway.default_provider_id = data
                    .models
                    .first()
                    .filter(|m| !m.provider_id.is_empty())
                    .map(|m| m.provider_id.clone());
            }
            summary
        };
        let _ = self.secrets.remove_key(provider_id);
        self.save_store(cx);

        let fallback = self.store.data().settings.gateway.default_model.clone();
        let fallback_desc = if fallback.is_empty() {
            "no models remain in the catalog".to_owned()
        } else {
            format!("fallback model is '{fallback}'")
        };
        let status_msg = if summary.affected_sessions > 0 {
            let msg = format!(
                "Deleted provider '{}' ({} model(s) removed). {} session(s) referenced its model(s); {fallback_desc}.",
                deleted.name, summary.removed_models, summary.affected_sessions
            );
            self.report_notice(msg.clone(), cx);
            msg
        } else if summary.default_orphaned {
            let msg = format!(
                "Deleted provider '{}' ({} model(s) removed); default model updated, {fallback_desc}.",
                deleted.name, summary.removed_models
            );
            self.report_notice(msg.clone(), cx);
            msg
        } else {
            format!(
                "Deleted provider '{}' ({} model(s) removed).",
                deleted.name, summary.removed_models
            )
        };
        self.settings_view.update(cx, |v, cx| {
            v.set_provider_status(Some(status_msg), false, cx);
        });
        self.sync_views(cx);
    }

    pub(super) fn select_default_model(&mut self, model_id: &str, cx: &mut Context<Self>) {
        let inferred_pid = self
            .store
            .data()
            .models
            .iter()
            .find(|m| m.id == model_id && !m.provider_id.is_empty())
            .map(|m| m.provider_id.as_str().to_owned())
            .unwrap_or_default();
        self.select_default_model_target(&inferred_pid, model_id, cx);
    }

    pub(super) fn select_default_model_target(
        &mut self,
        provider_id: &str,
        model_id: &str,
        cx: &mut Context<Self>,
    ) {
        model_id.clone_into(&mut self.store.data_mut().settings.gateway.default_model);
        let pid_opt = (!provider_id.is_empty()).then(|| ProviderId::new(provider_id));
        self.store
            .data_mut()
            .settings
            .gateway
            .default_provider_id
            .clone_from(&pid_opt);
        if let Some(sid) = self.active_session_id.clone()
            && let Some(sess) = self
                .store
                .data_mut()
                .sessions
                .iter_mut()
                .find(|s| s.id == sid)
        {
            model_id.clone_into(&mut sess.model);
            sess.provider_id = pid_opt;
        }
        self.save_store(cx);
        self.sync_views(cx);
    }

    pub(super) fn select_default_effort(&mut self, effort: EffortLevel, cx: &mut Context<Self>) {
        self.store.data_mut().settings.default_effort = effort;
        if let Some(sid) = self.active_session_id.clone()
            && let Some(sess) = self
                .store
                .data_mut()
                .sessions
                .iter_mut()
                .find(|s| s.id == sid)
        {
            sess.effort = effort;
        }
        self.save_store(cx);
        self.sync_views(cx);
    }
}
