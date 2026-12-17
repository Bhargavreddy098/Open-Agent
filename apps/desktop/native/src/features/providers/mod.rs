//! Provider catalog feature: the first end-to-end read from the sidecar.
//!
//! Owns the catalog load state (idle, loading, loaded, failed) and the retry
//! path. Every request carries a revision so a late answer from an earlier
//! request can never overwrite the current list.

pub mod brand;
pub mod connections;
pub mod connections_view;
pub mod panel;

pub use brand::{render_openagent_mark, render_provider_badge};
pub use connections_view::{AliasUpdated, AvailableModelsUpdated, ModelSelected};
pub use panel::ProviderPanel;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use gpui_kit::component::{
    ActiveTheme as _, IconName, Sizable as _,
    alert::Alert,
    button::{Button, ButtonVariants as _},
    collapsible::Collapsible,
    empty::{Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyTitle},
    h_flex,
    input::{Input, InputEvent, InputState},
    scroll::ScrollableElement as _,
    skeleton::Skeleton,
    tag::Tag,
    v_flex,
};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Context, Entity, EventEmitter, FontWeight, IntoElement, Render, SharedString,
    Subscription, TestSupportExt as _, Window, div,
};

use crate::contracts::{ProviderCatalogEntry, supports_api_key_connect};
use crate::platform::host::HostRuntime;
use crate::transport::TransportError;

/// Supplies one provider-catalog request.
///
/// The host implements this over its Tokio runtime; tests implement it with a
/// deterministic answer so the loading, empty, failure, and retry states can be
/// driven without spawning a child process.
pub trait CatalogSource: Send + Sync {
    fn fetch(
        &self,
    ) -> tokio::sync::oneshot::Receiver<Result<Vec<ProviderCatalogEntry>, TransportError>>;
}

impl CatalogSource for Arc<HostRuntime> {
    fn fetch(
        &self,
    ) -> tokio::sync::oneshot::Receiver<Result<Vec<ProviderCatalogEntry>, TransportError>> {
        let host = self.clone();
        self.spawn_task(
            async move { crate::transport::fetch_provider_catalog(host.as_ref()).await },
        )
    }
}

/// Emitted when the user asks to connect a provider from the catalog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectRequested {
    pub provider_id: String,
    pub display_name: String,
    pub kind: String,
}

/// Emitted when the user opens the custom OpenAI/Anthropic-compatible provider form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomConnectRequested;

impl EventEmitter<ConnectRequested> for ProvidersView {}
impl EventEmitter<CustomConnectRequested> for ProvidersView {}

/// What the provider list currently shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CatalogState {
    /// Nothing has been requested yet.
    Idle,
    /// A request is in flight.
    Loading,
    /// A validated list arrived. May be empty.
    Loaded(Vec<ProviderCatalogEntry>),
    /// The last request failed; the message is safe to display.
    Failed(String),
}

/// Owns the provider catalog state, search query, and load lifecycle.
pub struct ProvidersView {
    source: Option<Arc<dyn CatalogSource>>,
    state: CatalogState,
    search: Entity<InputState>,
    show_additional_setup: bool,
    /// Provider id → user-chosen display alias, replacing the catalog name.
    aliases: BTreeMap<String, String>,
    /// Provider ids with an active OpenAgent connection, when synced by `ProviderPanel`.
    connected_providers: Option<BTreeSet<String>>,
    /// Monotonic request revision; a response with a stale revision is dropped.
    revision: u64,
    _subscriptions: Vec<Subscription>,
}

impl ProvidersView {
    /// Builds the view over the real host, or with no source when the host
    /// failed to start.
    pub fn new(
        host: Option<Arc<HostRuntime>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let source = host.map(|host| Arc::new(host) as Arc<dyn CatalogSource>);
        Self::with_source(source, window, cx)
    }

    /// Builds the view over an injected source. Used by tests.
    pub fn with_source(
        source: Option<Arc<dyn CatalogSource>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search providers"));
        let search_sub = cx.subscribe(&search, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        Self {
            source,
            state: CatalogState::Idle,
            search,
            show_additional_setup: false,
            aliases: BTreeMap::new(),
            connected_providers: None,
            revision: 0,
            _subscriptions: vec![search_sub],
        }
    }

    /// Updates the set of provider IDs with active OpenAgent connections.
    pub fn set_connected_providers(&mut self, connected: BTreeSet<String>, cx: &mut Context<Self>) {
        if self.connected_providers.as_ref() == Some(&connected) {
            return;
        }
        self.connected_providers = Some(connected);
        cx.notify();
    }

    fn is_provider_connected(&self, provider: &ProviderCatalogEntry) -> bool {
        match &self.connected_providers {
            Some(connected) => connected.contains(&provider.id),
            None => provider.configured,
        }
    }

    /// Replaces user-chosen provider display aliases loaded from preferences.
    pub fn set_aliases(&mut self, aliases: BTreeMap<String, String>, cx: &mut Context<Self>) {
        if self.aliases == aliases {
            return;
        }
        self.aliases = aliases;
        cx.notify();
    }

    /// The name shown for a catalog entry, honouring a user alias.
    fn display_name_for(&self, provider: &ProviderCatalogEntry) -> String {
        self.aliases
            .get(&provider.id)
            .cloned()
            .unwrap_or_else(|| provider.display_name.clone())
    }

    /// Current catalog state, for tests and the render path.
    pub fn state(&self) -> &CatalogState {
        &self.state
    }

    /// Number of providers in the loaded list, or `0` when not loaded.
    pub fn provider_count(&self) -> usize {
        match &self.state {
            CatalogState::Loaded(providers) => providers.len(),
            _ => 0,
        }
    }

    /// Starts a catalog load. Ignored while a request is already in flight.
    pub fn load(&mut self, cx: &mut Context<Self>) {
        if matches!(self.state, CatalogState::Loading) {
            return;
        }
        self.start_request(cx);
    }

    /// Retries after a failure. Same path as `load`, kept separate for intent.
    pub fn retry(&mut self, cx: &mut Context<Self>) {
        self.start_request(cx);
    }

    fn start_request(&mut self, cx: &mut Context<Self>) {
        let Some(source) = self.source.clone() else {
            self.state = CatalogState::Failed("The background host is not running".to_owned());
            cx.notify();
            return;
        };

        self.revision = self.revision.wrapping_add(1);
        let revision = self.revision;
        self.state = CatalogState::Loading;
        cx.notify();

        let receiver = source.fetch();
        cx.spawn(async move |this, cx| {
            let result = receiver.await;
            let _ = this.update(cx, |this, cx| {
                // A newer request superseded this one; drop the stale answer.
                if this.revision != revision {
                    return;
                }
                this.state = match result {
                    Ok(Ok(providers)) => CatalogState::Loaded(providers),
                    Ok(Err(error)) => CatalogState::Failed(describe_error(&error)),
                    Err(_) => CatalogState::Failed(
                        "The provider request was cancelled before it finished".to_owned(),
                    ),
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn render_loaded(
        &self,
        providers: &[ProviderCatalogEntry],
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        if providers.is_empty() {
            return div()
                .id("providers-empty")
                .test_support()
                .w_full()
                .child(
                    Empty::new()
                        .header(
                            EmptyHeader::new()
                                .title(EmptyTitle::new().child("No providers available"))
                                .description(EmptyDescription::new().child(
                                    "The sidecar reported no providers. Retry or check the runtime.",
                                )),
                        )
                        .content(
                            EmptyContent::new().child(
                                Button::new("providers-retry")
                                    .label("Retry")
                                    .on_click(cx.listener(|this, _, _, cx| this.retry(cx))),
                            ),
                        ),
                )
                .into_any_element();
        }

        let query = self.search.read(cx).value().trim().to_ascii_lowercase();
        let filtered: Vec<&ProviderCatalogEntry> = providers
            .iter()
            .filter(|provider| {
                query.is_empty()
                    || self
                        .display_name_for(provider)
                        .to_ascii_lowercase()
                        .contains(&query)
                    || provider.id.to_ascii_lowercase().contains(&query)
            })
            .collect();

        if filtered.is_empty() {
            return div()
                .id("providers-search-empty")
                .test_support()
                .w_full()
                .child(
                    Empty::new().header(
                        EmptyHeader::new()
                            .title(EmptyTitle::new().child("No matching providers"))
                            .description(
                                EmptyDescription::new().child("No providers match that filter."),
                            ),
                    ),
                )
                .into_any_element();
        }

        let (primary, additional): (Vec<&ProviderCatalogEntry>, Vec<&ProviderCatalogEntry>) =
            filtered.into_iter().partition(|provider| {
                self.is_provider_connected(provider) || supports_api_key_connect(provider)
            });
        let expand_additional = self.show_additional_setup || !query.is_empty();
        let additional_count = additional.len();

        // Rows are built eagerly so no borrow of `cx` escapes a `map` closure.
        let primary_rows: Vec<AnyElement> = primary
            .iter()
            .map(|provider| {
                let display_name = self.display_name_for(provider);
                let connected = self.is_provider_connected(provider);
                render_catalog_row(provider, &display_name, true, connected, cx).into_any_element()
            })
            .collect();
        let additional_rows: Vec<AnyElement> = additional
            .iter()
            .map(|provider| {
                let display_name = self.display_name_for(provider);
                let connected = self.is_provider_connected(provider);
                render_catalog_row(provider, &display_name, false, connected, cx).into_any_element()
            })
            .collect();

        // The scroll owner wraps the list: `overflow_y_scrollbar` assigns its
        // own element id, so the list identity lives on the child inside it.
        // The list is capped so the connections panel below stays reachable.
        v_flex()
            .max_h_96()
            .min_h_0()
            .overflow_y_scrollbar()
            .id("providers-scroll")
            .child(
                v_flex()
                    .id("providers-list")
                    .role(gpui_kit::Role::List)
                    .aria_label("Providers")
                    .test_support()
                    .w_full()
                    .gap_2()
                    .children(primary_rows)
                    .when(additional_count > 0, |this| {
                        this.child(
                            h_flex().pt_1().child(
                                Button::new("providers-additional-toggle")
                                    .label(format!(
                                        "Additional setup required ({additional_count})"
                                    ))
                                    .icon(if expand_additional {
                                        IconName::ChevronDown
                                    } else {
                                        IconName::ChevronRight
                                    })
                                    .ghost()
                                    .small()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.show_additional_setup = !this.show_additional_setup;
                                        cx.notify();
                                    })),
                            ),
                        )
                    })
                    .when(additional_count > 0, |this| {
                        this.child(
                            Collapsible::new().open(expand_additional).content(
                                v_flex()
                                    .id("providers-additional-list")
                                    .test_support()
                                    .w_full()
                                    .gap_2()
                                    .children(additional_rows),
                            ),
                        )
                    }),
            )
            .into_any_element()
    }
}

fn render_catalog_row(
    provider: &ProviderCatalogEntry,
    display_name: &str,
    can_api_key_connect: bool,
    is_connected: bool,
    cx: &mut Context<ProvidersView>,
) -> impl IntoElement {
    let status_label = if is_connected {
        "Configured"
    } else if can_api_key_connect {
        "Not configured"
    } else {
        "Additional setup required"
    };

    h_flex()
        .id(SharedString::from(format!("provider:{}", provider.id)))
        .role(gpui_kit::Role::ListItem)
        .aria_label(format!("{display_name}: {status_label}"))
        .flex_wrap()
        .test_support()
        .w_full()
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
                .child(render_provider_badge(&provider.id, display_name, cx))
                .child(
                    div()
                        .min_w_0()
                        .text_sm()
                        .text_color(cx.theme().foreground)
                        .child(SharedString::from(display_name.to_owned())),
                ),
        )
        .child(
            h_flex()
                .flex_wrap()
                .gap_2()
                .items_center()
                .child(
                    Tag::new()
                        .with_variant(if is_connected {
                            gpui_kit::component::tag::TagVariant::Success
                        } else if can_api_key_connect {
                            gpui_kit::component::tag::TagVariant::Secondary
                        } else {
                            gpui_kit::component::tag::TagVariant::Warning
                        })
                        .child(status_label),
                )
                .when(!is_connected && can_api_key_connect, |this| {
                    this.child(
                        Button::new(SharedString::from(format!("connect:{}", provider.id)))
                            .label("Connect…")
                            .ghost()
                            .on_click(cx.listener({
                                let provider_id = provider.id.clone();
                                let connect_name = display_name.to_owned();
                                let kind = provider.kind.clone();
                                move |_this, _, _, cx| {
                                    cx.emit(ConnectRequested {
                                        provider_id: provider_id.clone(),
                                        display_name: connect_name.clone(),
                                        kind: kind.clone(),
                                    });
                                    cx.notify();
                                }
                            })),
                    )
                }),
        )
}

/// Renders a transport failure as one short, secret-free sentence.
fn describe_error(error: &TransportError) -> String {
    match error.code {
        crate::transport::TransportErrorCode::NotRunning => {
            "The sidecar is not running yet.".to_owned()
        }
        crate::transport::TransportErrorCode::Timeout => {
            "The sidecar did not answer in time.".to_owned()
        }
        crate::transport::TransportErrorCode::Network => "Could not reach the sidecar.".to_owned(),
        crate::transport::TransportErrorCode::Http => match error.status {
            Some(401) => "The sidecar rejected the session token.".to_owned(),
            Some(status) => format!("The sidecar answered with HTTP {status}."),
            None => "The sidecar rejected the request.".to_owned(),
        },
        crate::transport::TransportErrorCode::InvalidPayload => {
            "The sidecar returned an unexpected payload.".to_owned()
        }
        crate::transport::TransportErrorCode::UnknownOutcome => {
            "The connection dropped before the result was confirmed. Reload providers before retrying."
                .to_owned()
        }
    }
}

impl Render for ProvidersView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = match &self.state {
            CatalogState::Idle => div()
                .id("providers-idle")
                .test_support()
                .w_full()
                .child(
                    Empty::new()
                        .header(
                            EmptyHeader::new()
                                .title(EmptyTitle::new().child("No providers loaded"))
                                .description(
                                    EmptyDescription::new()
                                        .child("Load the providers available from the sidecar."),
                                ),
                        )
                        .content(
                            EmptyContent::new().child(
                                Button::new("providers-load")
                                    .label("Load providers")
                                    .on_click(cx.listener(|this, _, _, cx| this.load(cx))),
                            ),
                        ),
                )
                .into_any_element(),
            CatalogState::Loading => div()
                .id("providers-loading")
                .test_support()
                .w_full()
                .child(
                    v_flex()
                        .w_full()
                        .gap_2()
                        .child(Skeleton::new().h_8().w_full())
                        .child(Skeleton::new().h_8().w_full())
                        .child(Skeleton::new().h_8().w_full()),
                )
                .into_any_element(),
            CatalogState::Loaded(providers) => self.render_loaded(providers, cx).into_any_element(),
            CatalogState::Failed(message) => div()
                .id("providers-error")
                .test_support()
                .w_full()
                .child(
                    v_flex()
                        .w_full()
                        .gap_2()
                        .child(Alert::error(
                            "providers-error-alert",
                            SharedString::from(message.clone()),
                        ))
                        .child(
                            Button::new("providers-retry")
                                .label("Retry")
                                .on_click(cx.listener(|this, _, _, cx| this.retry(cx))),
                        ),
                )
                .into_any_element(),
        };

        v_flex()
            .id("providers-section")
            .test_support()
            .flex_1()
            .min_h_0()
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
                            .child("Providers"),
                    )
                    .child(
                        h_flex()
                            .flex_wrap()
                            .gap_2()
                            .child(
                                Button::new("providers-add-custom")
                                    .label("Add custom provider…")
                                    .icon(IconName::Plus)
                                    .ghost()
                                    .on_click(cx.listener(|_this, _, _, cx| {
                                        cx.emit(CustomConnectRequested);
                                    })),
                            )
                            .child(
                                Button::new("providers-refresh")
                                    .label("Refresh")
                                    .icon(IconName::RefreshCw)
                                    .ghost()
                                    .on_click(cx.listener(|this, _, _, cx| this.load(cx))),
                            ),
                    ),
            )
            .when(
                matches!(self.state, CatalogState::Loaded(ref p) if !p.is_empty()),
                |this| {
                    this.child(
                        Input::new(&self.search)
                            .id("provider-search")
                            .aria_label("Search providers"),
                    )
                },
            )
            .child(body)
    }
}

/// Convenience constructor so the shell can build the view as an entity.
pub fn new_view(
    host: Option<Arc<HostRuntime>>,
    window: &mut Window,
    cx: &mut Context<ProvidersView>,
) -> Entity<ProvidersView> {
    cx.new(|cx| ProvidersView::new(host, window, cx))
}
