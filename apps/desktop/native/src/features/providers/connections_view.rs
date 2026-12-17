//! Provider connections panel: configured connections, connect form, key
//! rotation, disconnect, recovery, and model discovery.
//!
//! Every write is gated by one in-flight lock, the API key lives only in a
//! transient masked input, and the key is cleared on submit or cancel.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IconName, Sizable as _,
    alert::Alert,
    button::{Button, ButtonVariants as _},
    empty::{Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyTitle},
    form::{Field, Form},
    h_flex,
    input::{Input, InputState},
    marker::{Marker, MarkerContent},
    radio::{Radio, RadioGroup},
    skeleton::Skeleton,
    tag::{Tag, TagVariant},
    v_flex,
};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Context, Entity, EventEmitter, FontWeight, IntoElement, Render, SharedString,
    TestSupportExt as _, Window, div,
};

use crate::contracts::{
    ConnectionInput, DiscoveredModel, ModelOption, ProviderConnection, SIMPLE_API_KEY_PROVIDER_IDS,
    is_valid_custom_base_url, is_valid_provider_slug,
};
use crate::features::providers::brand::render_provider_badge;
use crate::features::providers::connections::{
    ConnectionActions, ConnectionsLoad, ConnectionsState, ModelsState, describe_connection_error,
};
use crate::platform::host::HostRuntime;
use crate::platform::preferences::is_valid_alias;

/// Emitted when the user picks a model to use in chat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelSelected {
    pub connection_id: String,
    pub provider_id: String,
    pub display_name: String,
    pub model_id: String,
}

/// Emitted whenever the list of selectable models across connected providers changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AvailableModelsUpdated(pub Vec<ModelOption>);

/// Emitted when the user saves or clears a display alias for a provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AliasUpdated {
    pub provider_id: String,
    pub alias: Option<String>,
}

/// Emitted whenever the set of connected provider IDs changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectedProvidersUpdated(pub BTreeSet<String>);

/// Emitted after a connection mutation that may add or remove a catalog provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogRefreshRequested;

impl EventEmitter<ModelSelected> for ConnectionsView {}
impl EventEmitter<AvailableModelsUpdated> for ConnectionsView {}
impl EventEmitter<AliasUpdated> for ConnectionsView {}
impl EventEmitter<ConnectedProvidersUpdated> for ConnectionsView {}
impl EventEmitter<CatalogRefreshRequested> for ConnectionsView {}

/// Which transient form is open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormMode {
    Closed,
    /// Connecting a provider from the catalog.
    Connect {
        provider_id: String,
        display_name: String,
    },
    /// Connecting a custom OpenAI/Anthropic-compatible provider.
    ConnectCustom {
        custom_base_provider: String,
    },
    /// Rotating the key of an existing connection.
    Rotate {
        connection_id: String,
        display_name: String,
    },
    /// Renaming a provider's local display alias.
    RenameAlias {
        provider_id: String,
        display_name: String,
    },
    /// Confirming permanent deletion of a provider connection.
    DeleteConfirm {
        connection_id: String,
        display_name: String,
        is_custom: bool,
    },
}

/// Owns the connections panel state and its transient forms.
pub struct ConnectionsView {
    actions: Option<Arc<dyn ConnectionActions>>,
    state: ConnectionsState,
    mode: FormMode,
    api_key: Entity<InputState>,
    custom_id: Entity<InputState>,
    custom_name: Entity<InputState>,
    custom_base_url: Entity<InputState>,
    alias_input: Entity<InputState>,
    aliases: BTreeMap<String, String>,
    revision: u64,
    models_by_connection: BTreeMap<String, Vec<DiscoveredModel>>,
    loading_model_ids: BTreeSet<String>,
}

impl ConnectionsView {
    /// Builds the panel over the real host, or with no actions when the host
    /// failed to start.
    pub fn new(
        host: Option<Arc<HostRuntime>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let actions = host.map(|host| Arc::new(host) as Arc<dyn ConnectionActions>);
        Self::with_actions(actions, window, cx)
    }

    /// Builds the panel over an injected action source. Used by tests.
    pub fn with_actions(
        actions: Option<Arc<dyn ConnectionActions>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let api_key = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("API key")
        });
        let custom_id =
            cx.new(|cx| InputState::new(window, cx).placeholder("Provider ID (e.g. my-gateway)"));
        let custom_name =
            cx.new(|cx| InputState::new(window, cx).placeholder("Display name (e.g. My Gateway)"));
        let custom_base_url =
            cx.new(|cx| InputState::new(window, cx).placeholder("https://api.tokenrouter.com"));
        let alias_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Custom display name"));
        Self {
            actions,
            state: ConnectionsState::default(),
            mode: FormMode::Closed,
            api_key,
            custom_id,
            custom_name,
            custom_base_url,
            alias_input,
            aliases: BTreeMap::new(),
            revision: 0,
            models_by_connection: BTreeMap::new(),
            loading_model_ids: BTreeSet::new(),
        }
    }

    /// Replaces the known provider display aliases loaded from user preferences.
    pub fn set_aliases(&mut self, aliases: BTreeMap<String, String>, cx: &mut Context<Self>) {
        self.aliases = aliases;
        let connected_provider_ids: BTreeSet<String> = self
            .state
            .connected()
            .into_iter()
            .map(|row| row.provider_id.clone())
            .collect();
        cx.emit(ConnectedProvidersUpdated(connected_provider_ids));

        self.emit_available_models(cx);
        cx.notify();
    }

    /// Display name for a connection, applying any user-configured alias.
    pub fn display_name_for(&self, provider_id: &str, canonical: &str) -> String {
        self.aliases
            .get(provider_id)
            .cloned()
            .unwrap_or_else(|| canonical.to_owned())
    }

    /// Current panel state, for tests and the render path.
    pub fn state(&self) -> &ConnectionsState {
        &self.state
    }

    /// Current form mode, for tests.
    pub fn mode(&self) -> &FormMode {
        &self.mode
    }

    /// Loads the connection list.
    pub fn load(&mut self, cx: &mut Context<Self>) {
        if matches!(self.state.load, ConnectionsLoad::Loading) {
            return;
        }
        self.start_load(cx);
    }

    fn start_load(&mut self, cx: &mut Context<Self>) {
        let Some(actions) = self.actions.clone() else {
            self.state.load =
                ConnectionsLoad::Failed("The background host is not running".to_owned());
            cx.notify();
            return;
        };
        self.revision = self.revision.wrapping_add(1);
        let revision = self.revision;
        self.state.load = ConnectionsLoad::Loading;
        cx.notify();

        let receiver = actions.list_connections();
        cx.spawn(async move |this, cx| {
            let result = receiver.await;
            let _ = this.update(cx, |this, cx| {
                if this.revision != revision {
                    return;
                }
                this.state.load = match result {
                    Ok(Ok(rows)) => ConnectionsLoad::Loaded(rows),
                    Ok(Err(error)) => ConnectionsLoad::Failed(describe_connection_error(&error)),
                    Err(_) => ConnectionsLoad::Failed(
                        "The connection request was cancelled before it finished".to_owned(),
                    ),
                };
                this.sync_connected_models(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Opens the connect form for a built-in provider.
    pub fn open_connect(
        &mut self,
        provider_id: String,
        display_name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.clear_form_inputs(window, cx);
        self.mode = FormMode::Connect {
            provider_id,
            display_name,
        };
        self.state.error = None;
        cx.notify();
    }

    /// Opens the rotate form for a connection.
    pub fn open_rotate(
        &mut self,
        connection_id: String,
        display_name: String,
        cx: &mut Context<Self>,
    ) {
        self.mode = FormMode::Rotate {
            connection_id,
            display_name,
        };
        self.state.error = None;
        cx.notify();
    }

    /// Opens the custom OpenAI/Anthropic-compatible provider form.
    pub fn open_custom_connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.mode = FormMode::ConnectCustom {
            custom_base_provider: "openai".to_owned(),
        };
        self.state.error = None;
        self.clear_form_inputs(window, cx);
        cx.notify();
    }

    /// Opens the custom provider form pre-filled with an existing provider ID and display name.
    pub fn open_custom_connect_for(
        &mut self,
        provider_id: String,
        display_name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_custom_connect(window, cx);
        self.custom_id
            .update(cx, |input, cx| input.set_value(provider_id, window, cx));
        self.custom_name
            .update(cx, |input, cx| input.set_value(display_name, window, cx));
        cx.notify();
    }

    /// Opens the inline provider alias editor.
    pub fn open_rename_alias(
        &mut self,
        provider_id: String,
        display_name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = self.aliases.get(&provider_id).cloned().unwrap_or_default();
        self.alias_input
            .update(cx, |input, cx| input.set_value(current, window, cx));
        self.mode = FormMode::RenameAlias {
            provider_id,
            display_name,
        };
        self.state.error = None;
        cx.notify();
    }

    /// Opens the inline delete confirmation for a connection.
    pub fn open_delete_confirm(
        &mut self,
        connection_id: String,
        display_name: String,
        is_custom: bool,
        cx: &mut Context<Self>,
    ) {
        self.mode = FormMode::DeleteConfirm {
            connection_id,
            display_name,
            is_custom,
        };
        self.state.error = None;
        cx.notify();
    }

    /// Closes the transient form and clears the key input.
    pub fn cancel_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.mode = FormMode::Closed;
        self.state.error = None;
        self.clear_form_inputs(window, cx);
        cx.notify();
    }

    fn clear_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.api_key
            .update(cx, |input, cx| input.set_value("", window, cx));
    }

    fn clear_form_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_key(window, cx);
        self.custom_id
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.custom_name
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.custom_base_url
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.alias_input
            .update(cx, |input, cx| input.set_value("", window, cx));
    }

    /// Submits the open form. Secrets are read once, then cleared.
    pub fn submit_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.is_busy() {
            return;
        }

        match self.mode.clone() {
            FormMode::Closed => {}
            FormMode::RenameAlias { provider_id, .. } => {
                let raw = self.alias_input.read(cx).value().trim().to_owned();
                let next_alias = if raw.is_empty() {
                    self.aliases.remove(&provider_id);
                    None
                } else if is_valid_alias(&raw) {
                    self.aliases.insert(provider_id.clone(), raw.clone());
                    Some(raw)
                } else {
                    self.state.error =
                        Some("Enter a display alias (1–100 printable characters).".to_owned());
                    cx.notify();
                    return;
                };
                self.mode = FormMode::Closed;
                self.state.error = None;
                self.alias_input
                    .update(cx, |input, cx| input.set_value("", window, cx));
                cx.emit(AliasUpdated {
                    provider_id,
                    alias: next_alias,
                });
                let connected_provider_ids: BTreeSet<String> = self
                    .state
                    .connected()
                    .into_iter()
                    .map(|row| row.provider_id.clone())
                    .collect();
                cx.emit(ConnectedProvidersUpdated(connected_provider_ids));

                self.emit_available_models(cx);
                cx.notify();
            }
            FormMode::ConnectCustom {
                custom_base_provider,
            } => {
                let slug = self.custom_id.read(cx).value().trim().to_owned();
                let name = self.custom_name.read(cx).value().trim().to_owned();
                let base_url = self.custom_base_url.read(cx).value().trim().to_owned();
                let key = self.api_key.read(cx).value().to_string();

                if !is_valid_provider_slug(&slug)
                    || SIMPLE_API_KEY_PROVIDER_IDS.contains(&slug.as_str())
                {
                    self.state.error = Some(
                        "Enter a lowercase slug (a-z, 0-9, -, _) not reserved by a built-in provider."
                            .to_owned(),
                    );
                    cx.notify();
                    return;
                }
                if name.is_empty()
                    || name.chars().count() > 100
                    || name.chars().any(char::is_control)
                {
                    self.state.error = Some("Enter a provider display name.".to_owned());
                    cx.notify();
                    return;
                }
                if !is_valid_custom_base_url(&base_url) {
                    self.state.error = Some(
                        "Enter a valid https:// provider origin without query, credentials or local addresses."
                            .to_owned(),
                    );
                    cx.notify();
                    return;
                }
                if key.trim().is_empty() {
                    self.state.error = Some("Enter an API key.".to_owned());
                    cx.notify();
                    return;
                }

                self.clear_form_inputs(window, cx);
                self.mode = FormMode::Closed;
                let input = ConnectionInput {
                    provider_id: slug,
                    display_name: name,
                    api_key: key,
                    base_url: Some(base_url),
                    custom_base_provider: Some(custom_base_provider),
                };
                self.run_write("connect".to_owned(), cx, move |actions| {
                    actions.connect(input)
                });
            }
            FormMode::Connect {
                provider_id,
                display_name,
            } => {
                let base_url = self.custom_base_url.read(cx).value().trim().to_owned();
                if !base_url.is_empty() && !is_valid_custom_base_url(&base_url) {
                    self.state.error = Some(
                        "Enter a valid https:// provider origin without query, credentials or local addresses."
                            .to_owned(),
                    );
                    cx.notify();
                    return;
                }
                let key = self.api_key.read(cx).value().to_string();
                if key.trim().is_empty() {
                    self.state.error = Some("Enter an API key.".to_owned());
                    cx.notify();
                    return;
                }
                self.clear_form_inputs(window, cx);
                self.mode = FormMode::Closed;
                let input = ConnectionInput {
                    provider_id,
                    display_name,
                    api_key: key,
                    base_url: (!base_url.is_empty()).then_some(base_url),
                    custom_base_provider: None,
                };
                self.run_write("connect".to_owned(), cx, move |actions| {
                    actions.connect(input)
                });
            }
            FormMode::Rotate {
                connection_id,
                display_name: _,
            } => {
                let key = self.api_key.read(cx).value().to_string();
                if key.trim().is_empty() {
                    self.state.error = Some("Enter an API key.".to_owned());
                    cx.notify();
                    return;
                }
                self.clear_key(window, cx);
                self.mode = FormMode::Closed;
                let id = connection_id.clone();
                self.run_write(connection_id, cx, move |actions| actions.rotate(id, key));
            }
            FormMode::DeleteConfirm { connection_id, .. } => {
                self.clear_form_inputs(window, cx);
                self.mode = FormMode::Closed;
                let id = connection_id.clone();
                self.run_write(connection_id, cx, move |actions| actions.delete(id));
            }
        }
    }

    /// Disconnects a connection.
    pub fn disconnect(&mut self, connection_id: String, cx: &mut Context<Self>) {
        if self.state.is_busy() {
            return;
        }
        let id = connection_id.clone();
        self.run_write(connection_id, cx, move |actions| actions.disconnect(id));
    }

    /// Recovers a connection that needs recovery.
    pub fn recover(&mut self, connection_id: String, cx: &mut Context<Self>) {
        if self.state.is_busy() {
            return;
        }
        let id = connection_id.clone();
        self.run_write(connection_id, cx, move |actions| actions.recover(id));
    }

    /// Clears cached model options (for example on sidecar restart).
    pub fn reset_on_restart(&mut self, cx: &mut Context<Self>) {
        self.models_by_connection.clear();
        self.loading_model_ids.clear();
        self.state.models = ModelsState::Idle;
        let connected_provider_ids: BTreeSet<String> = self
            .state
            .connected()
            .into_iter()
            .map(|row| row.provider_id.clone())
            .collect();
        cx.emit(ConnectedProvidersUpdated(connected_provider_ids));

        self.emit_available_models(cx);
        cx.notify();
    }

    /// Loads the model catalog for a connection.
    pub fn load_models(&mut self, connection_id: String, refresh: bool, cx: &mut Context<Self>) {
        let Some(actions) = self.actions.clone() else {
            self.state.models =
                ModelsState::Failed("The background host is not running".to_owned());
            cx.notify();
            return;
        };
        self.state.models = ModelsState::Loading;
        cx.notify();

        let revision = self.revision;
        let receiver = actions.models(connection_id.clone(), refresh);
        cx.spawn(async move |this, cx| {
            let result = receiver.await;
            let _ = this.update(cx, |this, cx| {
                if this.revision != revision {
                    return;
                }
                this.state.models = match result {
                    Ok(Ok(catalog)) => {
                        if !catalog.stale {
                            this.models_by_connection
                                .insert(connection_id.clone(), catalog.models.clone());
                        } else {
                            this.models_by_connection.remove(&connection_id);
                        }
                        this.emit_available_models(cx);
                        ModelsState::Loaded {
                            connection_id,
                            models: catalog.models,
                            source: catalog.source,
                        }
                    }
                    Ok(Err(error)) => ModelsState::Failed(describe_connection_error(&error)),
                    Err(_) => ModelsState::Failed(
                        "The model request was cancelled before it finished".to_owned(),
                    ),
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn sync_connected_models(&mut self, cx: &mut Context<Self>) {
        let connected_ids: Vec<String> = self
            .state
            .connected()
            .into_iter()
            .map(|row| row.id.clone())
            .collect();
        let active_set: BTreeSet<&str> = connected_ids.iter().map(String::as_str).collect();
        self.models_by_connection
            .retain(|id, _| active_set.contains(id.as_str()));
        self.loading_model_ids
            .retain(|id| active_set.contains(id.as_str()));

        let connected_provider_ids: BTreeSet<String> = self
            .state
            .connected()
            .into_iter()
            .map(|row| row.provider_id.clone())
            .collect();
        cx.emit(ConnectedProvidersUpdated(connected_provider_ids));

        self.emit_available_models(cx);

        let Some(actions) = self.actions.clone() else {
            return;
        };
        let revision = self.revision;
        for connection_id in connected_ids {
            if self.models_by_connection.contains_key(&connection_id)
                || !self.loading_model_ids.insert(connection_id.clone())
            {
                continue;
            }
            let receiver = actions.models(connection_id.clone(), false);
            cx.spawn(async move |this, cx| {
                let result = receiver.await;
                let _ = this.update(cx, |this, cx| {
                    this.loading_model_ids.remove(&connection_id);
                    if this.revision != revision {
                        return;
                    }
                    if let Ok(Ok(catalog)) = result
                        && !catalog.stale
                    {
                        this.models_by_connection
                            .insert(connection_id, catalog.models);
                        this.emit_available_models(cx);
                    }
                });
            })
            .detach();
        }
    }

    fn emit_available_models(&self, cx: &mut Context<Self>) {
        let mut options = Vec::new();
        for row in self.state.connected() {
            let display_name = self.display_name_for(&row.provider_id, &row.display_name);
            if let Some(models) = self.models_by_connection.get(&row.id) {
                for model in models {
                    options.push(ModelOption {
                        connection_id: row.id.clone(),
                        provider_id: row.provider_id.clone(),
                        provider_name: display_name.clone(),
                        model_id: model.id.clone(),
                    });
                }
            } else {
                for model_id in &row.model_ids {
                    options.push(ModelOption {
                        connection_id: row.id.clone(),
                        provider_id: row.provider_id.clone(),
                        provider_name: display_name.clone(),
                        model_id: model_id.clone(),
                    });
                }
            }
        }
        cx.emit(AvailableModelsUpdated(options));
    }

    /// Runs one write under the in-flight lock, then reloads the list.
    fn run_write<F>(&mut self, busy_key: String, cx: &mut Context<Self>, start: F)
    where
        F: FnOnce(
                Arc<dyn ConnectionActions>,
            ) -> tokio::sync::oneshot::Receiver<
                Result<ProviderConnection, crate::transport::TransportError>,
            > + 'static,
    {
        let Some(actions) = self.actions.clone() else {
            self.state.error = Some("The background host is not running".to_owned());
            cx.notify();
            return;
        };
        self.state.busy = Some(busy_key);
        self.state.error = None;
        cx.notify();

        let receiver = start(actions);
        cx.spawn(async move |this, cx| {
            let result = receiver.await;
            let _ = this.update(cx, |this, cx| {
                this.state.busy = None;
                match result {
                    Ok(Ok(_)) => {
                        cx.emit(CatalogRefreshRequested);
                    }
                    Ok(Err(error)) => {
                        this.state.error = Some(describe_connection_error(&error));
                    }
                    Err(_) => {
                        this.state.error = Some(
                            "The connection request was cancelled before it finished".to_owned(),
                        );
                    }
                }
                cx.notify();
            });
            // Reload after every write so the list reflects confirmed state.
            let _ = this.update(cx, |this, cx| this.start_load(cx));
        })
        .detach();
    }
}

impl Render for ConnectionsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .id("connections-section")
            .test_support()
            .gap_3()
            .child(
                h_flex()
                    .flex_wrap()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Connections"),
                    )
                    .child(
                        h_flex()
                            .flex_wrap()
                            .gap_2()
                            .child(
                                Button::new("connections-add-custom")
                                    .label("Add custom provider…")
                                    .icon(IconName::Plus)
                                    .ghost()
                                    .disabled(self.state.is_busy())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_custom_connect(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("connections-refresh")
                                    .label("Refresh")
                                    .icon(IconName::RefreshCw)
                                    .ghost()
                                    .on_click(cx.listener(|this, _, _, cx| this.load(cx))),
                            ),
                    ),
            )
            .when_some(self.state.error.clone(), |this, message| {
                this.child(
                    div()
                        .id("connections-error-message")
                        .test_support()
                        .w_full()
                        .child(Alert::error(
                            "connections-error-message-alert",
                            SharedString::from(message),
                        )),
                )
            })
            .child(self.render_form(cx))
            .child(self.render_body(cx))
            .child(self.render_models(cx))
    }
}

impl ConnectionsView {
    fn render_body(&self, cx: &mut Context<Self>) -> AnyElement {
        match &self.state.load {
            ConnectionsLoad::Idle => div()
                .id("connections-idle")
                .test_support()
                .w_full()
                .child(
                    Empty::new()
                        .header(
                            EmptyHeader::new()
                                .title(EmptyTitle::new().child("No connections loaded"))
                                .description(
                                    EmptyDescription::new()
                                        .child("Load the configured connections."),
                                ),
                        )
                        .content(
                            EmptyContent::new().child(
                                Button::new("connections-load")
                                    .label("Load connections")
                                    .on_click(cx.listener(|this, _, _, cx| this.load(cx))),
                            ),
                        ),
                )
                .into_any_element(),
            ConnectionsLoad::Loading => div()
                .id("connections-loading")
                .test_support()
                .w_full()
                .child(
                    v_flex()
                        .w_full()
                        .gap_2()
                        .child(Skeleton::new().h_8().w_full())
                        .child(Skeleton::new().h_8().w_full()),
                )
                .into_any_element(),
            ConnectionsLoad::Failed(message) => div()
                .id("connections-error")
                .test_support()
                .w_full()
                .child(
                    v_flex()
                        .w_full()
                        .gap_2()
                        .child(Alert::error(
                            "connections-error-alert",
                            SharedString::from(message.clone()),
                        ))
                        .child(
                            Button::new("connections-retry")
                                .label("Retry")
                                .on_click(cx.listener(|this, _, _, cx| this.load(cx))),
                        ),
                )
                .into_any_element(),
            ConnectionsLoad::Loaded(rows) => self.render_rows(rows, cx),
        }
    }

    fn render_rows(&self, rows: &[ProviderConnection], cx: &mut Context<Self>) -> AnyElement {
        if rows.is_empty() {
            return div()
                .id("connections-empty")
                .test_support()
                .w_full()
                .child(
                    Empty::new().header(
                        EmptyHeader::new()
                            .title(EmptyTitle::new().child("No connections yet"))
                            .description(EmptyDescription::new().child(
                                "Choose a provider in Providers to add your first connection.",
                            )),
                    ),
                )
                .into_any_element();
        }

        v_flex()
            .id("connections-list")
            .role(gpui_kit::Role::List)
            .aria_label("Connections")
            .test_support()
            .gap_2()
            .children(rows.iter().map(|row| self.render_row(row, cx)))
            .into_any_element()
    }

    fn render_row(&self, row: &ProviderConnection, cx: &mut Context<Self>) -> AnyElement {
        let busy = self.state.is_busy();
        let connection_id = row.id.clone();
        let display_name = self.display_name_for(&row.provider_id, &row.display_name);

        let actions = h_flex()
            .flex_wrap()
            .gap_1()
            .child(
                Button::new(SharedString::from(format!("rename:{}", row.id)))
                    .label("Rename…")
                    .ghost()
                    .disabled(busy)
                    .on_click(cx.listener({
                        let provider_id = row.provider_id.clone();
                        let display_name = display_name.clone();
                        move |this, _, window, cx| {
                            this.open_rename_alias(
                                provider_id.clone(),
                                display_name.clone(),
                                window,
                                cx,
                            )
                        }
                    })),
            )
            .when(row.status == "connected", |this| {
                this.child(
                    Button::new(SharedString::from(format!("rotate:{}", row.id)))
                        .label("Rotate key…")
                        .ghost()
                        .disabled(busy)
                        .on_click(cx.listener({
                            let connection_id = connection_id.clone();
                            let display_name = display_name.clone();
                            move |this, _, _, cx| {
                                this.open_rotate(connection_id.clone(), display_name.clone(), cx)
                            }
                        })),
                )
            })
            .when(row.status == "connected", |this| {
                this.child(
                    Button::new(SharedString::from(format!("models:{}", row.id)))
                        .label("Models")
                        .ghost()
                        .disabled(busy)
                        .on_click(cx.listener({
                            let connection_id = connection_id.clone();
                            move |this, _, _, cx| this.load_models(connection_id.clone(), false, cx)
                        })),
                )
            })
            .when(row.status == "recovery-required", |this| {
                this.child(
                    Button::new(SharedString::from(format!("recover:{}", row.id)))
                        .label("Recover")
                        .ghost()
                        .disabled(busy)
                        .on_click(cx.listener({
                            let connection_id = connection_id.clone();
                            move |this, _, _, cx| this.recover(connection_id.clone(), cx)
                        })),
                )
            })
            .when(row.status == "disconnected", |this| {
                this.child(
                    Button::new(SharedString::from(format!("reconnect:{}", row.id)))
                        .label("Reconnect…")
                        .ghost()
                        .disabled(busy)
                        .on_click(cx.listener({
                            let provider_id = row.provider_id.clone();
                            let display_name = display_name.clone();
                            let is_custom = row.kind == "custom";
                            move |this, _, window, cx| {
                                if is_custom {
                                    this.open_custom_connect_for(
                                        provider_id.clone(),
                                        display_name.clone(),
                                        window,
                                        cx,
                                    );
                                } else {
                                    this.open_connect(
                                        provider_id.clone(),
                                        display_name.clone(),
                                        window,
                                        cx,
                                    );
                                }
                            }
                        })),
                )
            })
            .when(row.status != "disconnected", |this| {
                this.child(
                    Button::new(SharedString::from(format!("disconnect:{}", row.id)))
                        .label("Disconnect")
                        .ghost()
                        .disabled(busy)
                        .on_click(cx.listener({
                            let connection_id = connection_id.clone();
                            move |this, _, _, cx| this.disconnect(connection_id.clone(), cx)
                        })),
                )
            })
            .child(
                Button::new(SharedString::from(format!("delete:{}", row.id)))
                    .label("Delete…")
                    .ghost()
                    .disabled(busy)
                    .on_click(cx.listener({
                        let connection_id = connection_id.clone();
                        let display_name = display_name.clone();
                        let is_custom = row.kind == "custom";
                        move |this, _, _, cx| {
                            this.open_delete_confirm(
                                connection_id.clone(),
                                display_name.clone(),
                                is_custom,
                                cx,
                            )
                        }
                    })),
            );

        h_flex()
            .id(SharedString::from(format!("connection:{}", row.id)))
            .role(gpui_kit::Role::ListItem)
            .aria_label(format!("{display_name}: {}", row.status))
            .flex_wrap()
            .test_support()
            .justify_between()
            .gap_2()
            .px_3()
            .py_2()
            .rounded(cx.theme().radius)
            .bg(cx.theme().muted)
            .child(
                h_flex()
                    .min_w_0()
                    .gap_2()
                    .child(render_provider_badge(&row.provider_id, &display_name, cx))
                    .child(
                        div()
                            .min_w_0()
                            .text_sm()
                            .text_color(cx.theme().foreground)
                            .child(SharedString::from(display_name.clone())),
                    ),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        Tag::new()
                            .with_variant(if row.status == "connected" {
                                TagVariant::Success
                            } else if row.status == "recovery-required" {
                                TagVariant::Warning
                            } else {
                                TagVariant::Secondary
                            })
                            .child(SharedString::from(row.status.clone())),
                    )
                    .child(actions),
            )
            .into_any_element()
    }

    fn render_form(&self, cx: &mut Context<Self>) -> AnyElement {
        let (title, submit_label) = match &self.mode {
            FormMode::Closed => return div().into_any_element(),
            FormMode::Connect { display_name, .. } => {
                (format!("Connect {display_name}"), "Connect".to_owned())
            }
            FormMode::ConnectCustom { .. } => {
                ("Add custom provider".to_owned(), "Connect".to_owned())
            }
            FormMode::Rotate { display_name, .. } => (
                format!("Rotate key for {display_name}"),
                "Save key".to_owned(),
            ),
            FormMode::RenameAlias { display_name, .. } => {
                (format!("Rename {display_name}"), "Save name".to_owned())
            }
            FormMode::DeleteConfirm { display_name, .. } => {
                (format!("Delete \"{display_name}\"?"), "Delete".to_owned())
            }
        };

        let is_rename = matches!(self.mode, FormMode::RenameAlias { .. });
        let is_custom = matches!(self.mode, FormMode::ConnectCustom { .. });
        let is_connect = matches!(self.mode, FormMode::Connect { .. });
        let is_delete = matches!(self.mode, FormMode::DeleteConfirm { .. });
        let delete_is_custom = matches!(
            self.mode,
            FormMode::DeleteConfirm {
                is_custom: true,
                ..
            }
        );
        let submit_disabled = self.state.is_busy();
        let protocol = match &self.mode {
            FormMode::ConnectCustom {
                custom_base_provider,
            } => Some(custom_base_provider.clone()),
            _ => None,
        };
        let body = if is_delete {
            Alert::warning(
                "connection-delete-warning",
                if delete_is_custom {
                    "This revokes its credentials and permanently removes the provider from OpenAgent and the gateway."
                } else {
                    "This revokes its credentials and removes the saved connection from OpenAgent."
                },
            )
            .into_any_element()
        } else if is_rename {
            Form::vertical()
                .child(
                    Field::new().label("Display name").child(
                        Input::new(&self.alias_input)
                            .id("connection-alias")
                            .aria_label("Display name"),
                    ),
                )
                .into_any_element()
        } else if is_custom {
            Form::vertical()
                .child(
                    Field::new().label("Protocol").child(
                        RadioGroup::horizontal("custom-provider-protocol-choices")
                            .selected_index(Some(if protocol.as_deref() == Some("anthropic") {
                                1
                            } else {
                                0
                            }))
                            .gap_4()
                            .child(
                                Radio::new("custom-protocol:openai")
                                    .label("OpenAI-compatible")
                                    .small(),
                            )
                            .child(
                                Radio::new("custom-protocol:anthropic")
                                    .label("Anthropic-compatible")
                                    .small(),
                            )
                            .on_change(cx.listener(|this, index, _, cx| {
                                if let FormMode::ConnectCustom {
                                    custom_base_provider,
                                } = &mut this.mode
                                {
                                    *custom_base_provider = if *index == 1 {
                                        "anthropic".to_owned()
                                    } else {
                                        "openai".to_owned()
                                    };
                                    cx.notify();
                                }
                            })),
                    ),
                )
                .child(
                    Field::new().label("Provider ID").child(
                        Input::new(&self.custom_id)
                            .id("custom-provider-id")
                            .aria_label("Provider ID"),
                    ),
                )
                .child(
                    Field::new().label("Display name").child(
                        Input::new(&self.custom_name)
                            .id("custom-provider-name")
                            .aria_label("Display name"),
                    ),
                )
                .child(
                    Field::new()
                        .label("Base URL (provider origin)")
                        .description("Use the provider origin, for example https://api.tokenrouter.com. Do not append /v1 unless your provider documents it.")
                        .child(
                            Input::new(&self.custom_base_url)
                                .id("custom-provider-base-url")
                                .aria_label("Base URL (provider origin)"),
                        ),
                )
                .child(
                    Field::new().label("API key").child(
                        Input::new(&self.api_key)
                            .id("connection-api-key")
                            .aria_label("API key"),
                    ),
                )
                .into_any_element()
        } else if is_connect {
            Form::vertical()
                .child(
                    Field::new().label("API key").child(
                        Input::new(&self.api_key)
                            .id("connection-api-key")
                            .aria_label("API key"),
                    ),
                )
                .child(
                    Field::new()
                        .label("Base URL (provider origin, optional)")
                        .description("Leave empty to use the provider default. Overrides use the provider origin, not /v1.")
                        .child(
                            Input::new(&self.custom_base_url)
                                .id("connection-base-url")
                                .aria_label("Base URL (provider origin, optional)"),
                        ),
                )
                .into_any_element()
        } else {
            Form::vertical()
                .child(
                    Field::new().label("API key").child(
                        Input::new(&self.api_key)
                            .id("connection-api-key")
                            .aria_label("API key"),
                    ),
                )
                .into_any_element()
        };

        v_flex()
            .id("connection-form")
            .test_support()
            .gap_2()
            .px_3()
            .py_2()
            .rounded(cx.theme().radius)
            .bg(cx.theme().muted)
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(SharedString::from(title)),
            )
            .child(body)
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("connection-submit")
                            .when(is_delete, |button| button.danger())
                            .when(!is_delete, |button| button.primary())
                            .label(submit_label)
                            .disabled(submit_disabled)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.submit_form(window, cx)),
                            ),
                    )
                    .child(
                        Button::new("connection-cancel")
                            .label("Cancel")
                            .ghost()
                            .on_click(
                                cx.listener(|this, _, window, cx| this.cancel_form(window, cx)),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn render_models(&self, cx: &mut Context<Self>) -> AnyElement {
        match &self.state.models {
            ModelsState::Idle => div().into_any_element(),
            ModelsState::Loading => div()
                .id("models-loading")
                .test_support()
                .w_full()
                .child(
                    Marker::new()
                        .loading(true)
                        .content(MarkerContent::new().text("Loading models…")),
                )
                .into_any_element(),
            ModelsState::Failed(message) => div()
                .id("models-error")
                .test_support()
                .w_full()
                .child(Alert::error(
                    "models-error-alert",
                    SharedString::from(message.clone()),
                ))
                .into_any_element(),
            ModelsState::Loaded {
                connection_id,
                models,
                source,
            } => {
                v_flex()
                    .id("models-list")
                    .role(gpui_kit::Role::List)
                    .aria_label("Models")
                    .test_support()
                    .gap_2()
                    .child(
                        h_flex()
                            .justify_between()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(format!("Models ({})", models.len())),
                            )
                            .child(
                                Button::new("models-refresh")
                                    .label("Refresh")
                                    .ghost()
                                    .on_click(cx.listener({
                                        let connection_id = connection_id.clone();
                                        move |this, _, _, cx| {
                                            this.load_models(connection_id.clone(), true, cx)
                                        }
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(SharedString::from(format!("Source: {source}"))),
                    )
                    .children(models.iter().map(|model| {
                        let matched_row = self
                            .state
                            .rows()
                            .iter()
                            .find(|row| row.id == *connection_id);
                        let provider_id = matched_row
                            .map(|row| row.provider_id.clone())
                            .unwrap_or_else(|| model.provider.clone());
                        let display_name = matched_row
                            .map(|row| row.display_name.clone())
                            .unwrap_or_else(|| model.provider.clone());
                        let is_connected = self
                            .state
                            .connected()
                            .iter()
                            .any(|row| row.id == *connection_id);
                        let conn_id = connection_id.clone();
                        let model_id = model.id.clone();

                        h_flex()
                            .id(SharedString::from(format!("model:{}", model.id)))
                            .role(gpui_kit::Role::ListItem)
                            .aria_label(model.id.clone())
                            .test_support()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .min_w_0()
                                    .text_sm()
                                    .text_color(cx.theme().foreground)
                                    .child(SharedString::from(model.id.clone())),
                            )
                            .when(is_connected, |this| {
                                this.child(
                                    Button::new(SharedString::from(format!(
                                        "use-model:{conn_id}:{model_id}"
                                    )))
                                    .label("Use in chat")
                                    .ghost()
                                    .small()
                                    .on_click(cx.listener(move |_this, _, _, cx| {
                                        cx.emit(ModelSelected {
                                            connection_id: conn_id.clone(),
                                            provider_id: provider_id.clone(),
                                            display_name: display_name.clone(),
                                            model_id: model_id.clone(),
                                        });
                                        cx.notify();
                                    })),
                                )
                            })
                    }))
                    .into_any_element()
            }
        }
    }
}
