//! The Models & Providers panel: catalog list plus the connections panel.
//!
//! The shell mounts this as the Settings panel. It owns the two child views
//! and forwards the catalog's connect request to the connections form.

use std::collections::BTreeMap;
use std::sync::Arc;

use gpui_kit::component::v_flex;
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, EventEmitter, IntoElement, Render, Subscription, Window};

use crate::contracts::ProviderConnectionHealth;
use crate::features::providers::connections_view::{
    AliasUpdated, AvailableModelsUpdated, CatalogRefreshRequested, ConnectedProvidersUpdated,
    ConnectionsView, ModelSelected,
};
use crate::features::providers::{ConnectRequested, CustomConnectRequested, ProvidersView};
use crate::platform::host::HostRuntime;

impl EventEmitter<ModelSelected> for ProviderPanel {}
impl EventEmitter<AvailableModelsUpdated> for ProviderPanel {}
impl EventEmitter<AliasUpdated> for ProviderPanel {}

/// Composes the provider catalog and the connections panel.
pub struct ProviderPanel {
    catalog: Entity<ProvidersView>,
    connections: Entity<ConnectionsView>,
    _subscriptions: Vec<Subscription>,
}

impl ProviderPanel {
    pub fn new(
        host: Option<Arc<HostRuntime>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let catalog = cx.new(|cx| ProvidersView::new(host.clone(), window, cx));
        let connections = cx.new(|cx| ConnectionsView::new(host, window, cx));

        let connect_sub = cx.subscribe_in(
            &catalog,
            window,
            |this, _catalog, event: &ConnectRequested, window, cx| {
                this.connections.update(cx, |connections, cx| {
                    if event.kind == "custom" {
                        connections.open_custom_connect_for(
                            event.provider_id.clone(),
                            event.display_name.clone(),
                            window,
                            cx,
                        );
                    } else {
                        connections.open_connect(
                            event.provider_id.clone(),
                            event.display_name.clone(),
                            window,
                            cx,
                        );
                    }
                });
                cx.notify();
            },
        );
        let custom_sub = cx.subscribe_in(
            &catalog,
            window,
            |this, _catalog, _event: &CustomConnectRequested, window, cx| {
                this.connections.update(cx, |connections, cx| {
                    connections.open_custom_connect(window, cx);
                });
                cx.notify();
            },
        );
        let select_sub = cx.subscribe(&connections, |_this, _conn, event: &ModelSelected, cx| {
            cx.emit(event.clone());
        });
        let models_sub = cx.subscribe(
            &connections,
            |_this, _conn, event: &AvailableModelsUpdated, cx| {
                cx.emit(event.clone());
            },
        );
        let alias_sub = cx.subscribe(&connections, |_this, _conn, event: &AliasUpdated, cx| {
            cx.emit(event.clone());
        });
        let connected_sub = cx.subscribe(
            &connections,
            |this, _conn, event: &ConnectedProvidersUpdated, cx| {
                this.catalog.update(cx, |catalog, cx| {
                    catalog.set_connected_providers(event.0.clone(), cx);
                });
            },
        );
        let refresh_sub = cx.subscribe(
            &connections,
            |this, _conn, _: &CatalogRefreshRequested, cx| {
                this.catalog.update(cx, |catalog, cx| catalog.load(cx));
            },
        );

        Self {
            catalog,
            connections,
            _subscriptions: vec![
                connect_sub,
                custom_sub,
                select_sub,
                models_sub,
                alias_sub,
                connected_sub,
                refresh_sub,
            ],
        }
    }

    /// Replaces user-chosen provider display aliases on every provider surface.
    pub fn set_aliases(&mut self, aliases: BTreeMap<String, String>, cx: &mut Context<Self>) {
        let for_connections = aliases.clone();
        self.connections.update(cx, |connections, cx| {
            connections.set_aliases(for_connections, cx)
        });
        self.catalog
            .update(cx, |catalog, cx| catalog.set_aliases(aliases, cx));
    }

    /// Loads both the provider catalog and active connections.
    pub fn load_all(&mut self, cx: &mut Context<Self>) {
        self.catalog.update(cx, |catalog, cx| catalog.load(cx));
        self.connections
            .update(cx, |connections, cx| connections.load(cx));
    }

    /// Clears cached model catalogs after a manual sidecar restart.
    pub fn reset_on_restart(&mut self, cx: &mut Context<Self>) {
        self.connections
            .update(cx, |connections, cx| connections.reset_on_restart(cx));
    }

    /// The catalog child, for tests that drive it directly.
    pub fn catalog(&self) -> &Entity<ProvidersView> {
        &self.catalog
    }

    /// The connections child, for tests that drive it directly.
    pub fn connections(&self) -> &Entity<ConnectionsView> {
        &self.connections
    }

    /// Secret-free health summary for the workspace Runtime section.
    pub fn connection_health(&self, cx: &App) -> ProviderConnectionHealth {
        self.connections.read(cx).state().health()
    }
}

impl Render for ProviderPanel {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .id("provider-panel")
            .size_full()
            .gap_3()
            .child(self.catalog.clone())
            .child(self.connections.clone())
    }
}
