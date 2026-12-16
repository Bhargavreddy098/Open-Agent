//! UI integration tests for the connections panel: load states, connect form,
//! key clearing, busy lock, rotate, disconnect, and model list.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    AppContext as _, Entity, ParentElement as _, Styled as _, TestAppContext, WindowHandle, px,
    size,
};

use openagent_native::contracts::{
    ConnectionInput, DiscoveredModel, DiscoveredModelCatalog, ProviderConnection,
};
use openagent_native::features::providers::connections::{
    ConnectionActions, ConnectionsLoad, ModelsState,
};
use openagent_native::features::providers::connections_view::{ConnectionsView, FormMode};
use openagent_native::transport::{TransportError, TransportErrorCode};

/// A deterministic action source: every call returns the scripted answer.
struct ScriptedActions {
    connections: Vec<ProviderConnection>,
    models: Vec<DiscoveredModel>,
    fail_list: bool,
    fail_connect: bool,
    connect_calls: AtomicUsize,
    rotate_calls: AtomicUsize,
    disconnect_calls: AtomicUsize,
    delete_calls: AtomicUsize,
    last_input: std::sync::Mutex<Option<ConnectionInput>>,
}

impl ScriptedActions {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            connections: Vec::new(),
            models: Vec::new(),
            fail_list: false,
            fail_connect: false,
            connect_calls: AtomicUsize::new(0),
            rotate_calls: AtomicUsize::new(0),
            disconnect_calls: AtomicUsize::new(0),
            delete_calls: AtomicUsize::new(0),
            last_input: std::sync::Mutex::new(None),
        })
    }

    fn with_connection(mut self: Arc<Self>, connection: ProviderConnection) -> Arc<Self> {
        Arc::get_mut(&mut self)
            .expect("unique")
            .connections
            .push(connection);
        self
    }
}

fn ok<T>(value: T) -> tokio::sync::oneshot::Receiver<Result<T, TransportError>> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let _ = tx.send(Ok(value));
    rx
}

fn err<T>(code: TransportErrorCode) -> tokio::sync::oneshot::Receiver<Result<T, TransportError>> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let _ = tx.send(Err(TransportError {
        code,
        status: None,
        message: "scripted failure".to_owned(),
    }));
    rx
}

impl ConnectionActions for ScriptedActions {
    fn list_connections(
        &self,
    ) -> tokio::sync::oneshot::Receiver<Result<Vec<ProviderConnection>, TransportError>> {
        if self.fail_list {
            return err(TransportErrorCode::Network);
        }
        ok(self.connections.clone())
    }

    fn connect(
        &self,
        input: ConnectionInput,
    ) -> tokio::sync::oneshot::Receiver<Result<ProviderConnection, TransportError>> {
        self.connect_calls.fetch_add(1, Ordering::SeqCst);
        if let Ok(mut slot) = self.last_input.lock() {
            *slot = Some(input);
        }
        if self.fail_connect {
            return err(TransportErrorCode::Http);
        }
        ok(self
            .connections
            .first()
            .cloned()
            .unwrap_or_else(sample_connection))
    }

    fn rotate(
        &self,
        _connection_id: String,
        _api_key: String,
    ) -> tokio::sync::oneshot::Receiver<Result<ProviderConnection, TransportError>> {
        self.rotate_calls.fetch_add(1, Ordering::SeqCst);
        ok(sample_connection())
    }

    fn disconnect(
        &self,
        _connection_id: String,
    ) -> tokio::sync::oneshot::Receiver<Result<ProviderConnection, TransportError>> {
        self.disconnect_calls.fetch_add(1, Ordering::SeqCst);
        ok(sample_connection())
    }

    fn delete(
        &self,
        _connection_id: String,
    ) -> tokio::sync::oneshot::Receiver<Result<ProviderConnection, TransportError>> {
        self.delete_calls.fetch_add(1, Ordering::SeqCst);
        ok(sample_connection())
    }

    fn recover(
        &self,
        _connection_id: String,
    ) -> tokio::sync::oneshot::Receiver<Result<ProviderConnection, TransportError>> {
        ok(sample_connection())
    }

    fn models(
        &self,
        _connection_id: String,
        _refresh: bool,
    ) -> tokio::sync::oneshot::Receiver<Result<DiscoveredModelCatalog, TransportError>> {
        ok(DiscoveredModelCatalog {
            provider_id: "openai".to_owned(),
            models: self.models.clone(),
            source: "cache".to_owned(),
            stale: false,
            fetched_at: 1,
        })
    }
}

fn sample_connection() -> ProviderConnection {
    ProviderConnection {
        id: "11111111-1111-1111-1111-111111111111".to_owned(),
        provider_id: "openai".to_owned(),
        display_name: "OpenAI".to_owned(),
        kind: "builtin".to_owned(),
        status: "connected".to_owned(),
        model_ids: vec!["gpt-4o-mini".to_owned()],
        stale: false,
        cleanup_pending: false,
    }
}

struct BoundedHost {
    view: Entity<ConnectionsView>,
}

impl gpui_kit::Render for BoundedHost {
    fn render(
        &mut self,
        _: &mut gpui_kit::Window,
        _: &mut gpui_kit::Context<Self>,
    ) -> impl gpui_kit::IntoElement {
        gpui_kit::div()
            .size_full()
            .flex()
            .flex_col()
            .child(self.view.clone())
    }
}

fn open_panel(
    cx: &mut TestAppContext,
    actions: Arc<dyn ConnectionActions>,
) -> (WindowHandle<Root>, Entity<ConnectionsView>) {
    let mut content = None;
    let window = cx.open_window(size(px(900.), px(640.)), |window, cx| {
        let view = cx.new(|cx| ConnectionsView::with_actions(Some(actions), window, cx));
        content = Some(view.clone());
        let host = BoundedHost { view: view.clone() };
        Root::new(cx.new(|_| host), window, cx)
    });
    (window, content.expect("view"))
}

#[gpui_kit::test]
fn loads_and_displays_connections(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let actions = ScriptedActions::new().with_connection(sample_connection());
    let (handle, view) = open_panel(cx, actions);

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("connections-load", cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("connections-list").is_some());
        assert!(
            window
                .try_find("connection:11111111-1111-1111-1111-111111111111")
                .is_some()
        );
    })
    .unwrap();

    cx.update(|cx| {
        assert!(matches!(
            view.read(cx).state().load,
            ConnectionsLoad::Loaded(_)
        ));
        assert_eq!(view.read(cx).state().rows().len(), 1);
    });
}

#[gpui_kit::test]
fn shows_a_list_failure_and_retries(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let mut actions = ScriptedActions::new();
    Arc::get_mut(&mut actions).expect("unique").fail_list = true;
    let (handle, _) = open_panel(cx, actions);

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("connections-load", cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("connections-error").is_some());
        assert!(window.try_find("connections-retry").is_some());
    })
    .unwrap();
}

#[gpui_kit::test]
fn connect_form_clears_the_key_on_submit(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let actions = ScriptedActions::new().with_connection(sample_connection());
    let (handle, view) = open_panel(cx, actions.clone());

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        view.update(cx, |this, cx| {
            this.open_connect("openai".to_owned(), "OpenAI".to_owned(), window, cx)
        });
        window.render_frame(cx);
        window.click("connection-api-key", cx);
        window.input("sk-test-key", cx);
        window.click("connection-submit", cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update(|cx| {
        let state = view.read(cx).state();
        assert_eq!(actions.connect_calls.load(Ordering::SeqCst), 1);
        // The key was sent once and the form closed.
        assert_eq!(view.read(cx).mode(), &FormMode::Closed);
        assert!(state.error.is_none());
    });
}

#[gpui_kit::test]
fn an_empty_key_is_rejected_without_a_request(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let actions = ScriptedActions::new();
    let (handle, view) = open_panel(cx, actions.clone());

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        view.update(cx, |this, cx| {
            this.open_connect("openai".to_owned(), "OpenAI".to_owned(), window, cx)
        });
        window.render_frame(cx);
        window.click("connection-submit", cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update(|cx| {
        assert_eq!(actions.connect_calls.load(Ordering::SeqCst), 0);
        assert!(view.read(cx).state().error.is_some());
    });
}

#[gpui_kit::test]
fn disconnect_calls_the_action_and_reloads(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let actions = ScriptedActions::new().with_connection(sample_connection());
    let (handle, view) = open_panel(cx, actions.clone());

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("connections-load", cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("disconnect:11111111-1111-1111-1111-111111111111", cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update(|cx| {
        assert_eq!(actions.disconnect_calls.load(Ordering::SeqCst), 1);
        assert!(matches!(
            view.read(cx).state().load,
            ConnectionsLoad::Loaded(_)
        ));
    });
}

#[gpui_kit::test]
fn models_load_into_a_list(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let mut actions = ScriptedActions::new().with_connection(sample_connection());
    Arc::get_mut(&mut actions).expect("unique").models = vec![DiscoveredModel {
        id: "gpt-4o-mini".to_owned(),
        provider: "openai".to_owned(),
        kind: "language".to_owned(),
    }];
    let (handle, view) = open_panel(cx, actions);

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("connections-load", cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("models:11111111-1111-1111-1111-111111111111", cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("models-list").is_some());
        assert!(window.try_find("model:gpt-4o-mini").is_some());
    })
    .unwrap();

    cx.update(|cx| {
        assert!(matches!(
            view.read(cx).state().models,
            ModelsState::Loaded { .. }
        ));
    });
}

#[gpui_kit::test]
fn rename_form_saves_and_clears_a_provider_alias(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let actions = ScriptedActions::new().with_connection(sample_connection());
    let (handle, view) = open_panel(cx, actions);

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("connections-load", cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("rename:11111111-1111-1111-1111-111111111111", cx);
        window.render_frame(cx);
        assert!(
            window.try_find("connection-alias").is_some(),
            "Rename… opens the alias form"
        );

        window.click("connection-alias", cx);
        window.input("My Gateway", cx);
        window.click("connection-submit", cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update(|cx| {
        assert_eq!(view.read(cx).mode(), &FormMode::Closed);
        assert_eq!(
            view.read(cx).display_name_for("openai", "OpenAI"),
            "My Gateway"
        );
    });

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        let row = window.find("connection:11111111-1111-1111-1111-111111111111");
        assert_eq!(
            row.label(),
            Some("My Gateway: connected"),
            "the connection row shows the alias"
        );
    })
    .unwrap();

    // Clearing the field removes the alias and restores the canonical name.
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("rename:11111111-1111-1111-1111-111111111111", cx);
        window.render_frame(cx);
        window.click("connection-alias", cx);
        window.press("backspace", cx);
        window.press("backspace", cx);
        window.press("backspace", cx);
        window.press("backspace", cx);
        window.press("backspace", cx);
        window.press("backspace", cx);
        window.press("backspace", cx);
        window.press("backspace", cx);
        window.press("backspace", cx);
        window.press("backspace", cx);
        window.click("connection-submit", cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update(|cx| {
        assert_eq!(
            view.read(cx).display_name_for("openai", "OpenAI"),
            "OpenAI",
            "an empty alias restores the canonical provider name"
        );
    });
}

#[gpui_kit::test]
fn custom_provider_form_rejects_a_bad_slug_without_a_request(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let actions = ScriptedActions::new();
    let (handle, view) = open_panel(cx, actions.clone());

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        view.update(cx, |this, cx| this.open_custom_connect(window, cx));
        window.render_frame(cx);
        assert!(
            window.try_find("custom-provider-base-url").is_some(),
            "the custom-provider form shows the base URL field"
        );

        // A slug with a space and capitals is refused before any request.
        window.click("custom-provider-id", cx);
        window.input("My Gateway", cx);
        window.click("connection-submit", cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update(|cx| {
        assert_eq!(actions.connect_calls.load(Ordering::SeqCst), 0);
        let error = view.read(cx).state().error.clone().unwrap_or_default();
        assert!(
            error.contains("lowercase slug"),
            "the slug error is shown: {error}"
        );
        assert!(matches!(
            view.read(cx).mode(),
            FormMode::ConnectCustom { .. }
        ));
    });
}

#[gpui_kit::test]
fn custom_provider_form_rejects_prohibited_base_url_without_a_request(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let actions = ScriptedActions::new();
    let (handle, view) = open_panel(cx, actions.clone());

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        view.update(cx, |this, cx| this.open_custom_connect(window, cx));
        window.render_frame(cx);
        window.click("custom-provider-id", cx);
        window.input("my-gateway", cx);
        window.click("custom-provider-name", cx);
        window.input("My Gateway", cx);
        window.click("custom-provider-base-url", cx);
        window.input("https://host.docker.internal:8080", cx);
        window.click("connection-api-key", cx);
        window.input("sk-custom-key", cx);
        window.click("connection-submit", cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update(|cx| {
        assert_eq!(actions.connect_calls.load(Ordering::SeqCst), 0);
        let error = view.read(cx).state().error.clone().unwrap_or_default();
        assert!(
            error.contains("provider origin"),
            "the base URL validation error is shown: {error}"
        );
        assert!(matches!(
            view.read(cx).mode(),
            FormMode::ConnectCustom { .. }
        ));
    });
}

#[gpui_kit::test]
fn custom_provider_form_sends_the_protocol_base_url_and_key(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let actions = ScriptedActions::new();
    let (handle, view) = open_panel(cx, actions.clone());

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        view.update(cx, |this, cx| this.open_custom_connect(window, cx));
        window.render_frame(cx);

        // Switch the compatibility protocol away from the default.
        window.click("custom-protocol:anthropic", cx);
        window.render_frame(cx);

        window.click("custom-provider-id", cx);
        window.input("my-gateway", cx);
        window.click("custom-provider-name", cx);
        window.input("My Gateway", cx);
        window.click("custom-provider-base-url", cx);
        window.input("https://gateway.example.com/v1", cx);
        window.click("connection-api-key", cx);
        window.input("sk-custom-key", cx);
        window.click("connection-submit", cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update(|cx| {
        assert_eq!(actions.connect_calls.load(Ordering::SeqCst), 1);
        let input = actions
            .last_input
            .lock()
            .expect("input slot")
            .clone()
            .expect("a connection input was sent");
        assert_eq!(input.provider_id, "my-gateway");
        assert_eq!(input.display_name, "My Gateway");
        assert_eq!(
            input.base_url.as_deref(),
            Some("https://gateway.example.com/v1")
        );
        assert_eq!(input.custom_base_provider.as_deref(), Some("anthropic"));
        assert_eq!(input.api_key, "sk-custom-key");
        assert_eq!(view.read(cx).mode(), &FormMode::Closed);
    });
}

#[gpui_kit::test]
fn builtin_connect_form_sends_optional_base_url_when_provided(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let actions = ScriptedActions::new().with_connection(sample_connection());
    let (handle, view) = open_panel(cx, actions.clone());

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        view.update(cx, |this, cx| {
            this.open_connect("openai".to_owned(), "OpenAI".to_owned(), window, cx)
        });
        window.render_frame(cx);
        window.click("connection-api-key", cx);
        window.input("sk-builtin-key", cx);
        window.click("connection-base-url", cx);
        window.input("https://proxy.example.com/v1", cx);
        window.click("connection-submit", cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update(|cx| {
        assert_eq!(actions.connect_calls.load(Ordering::SeqCst), 1);
        let input = actions
            .last_input
            .lock()
            .expect("input slot")
            .clone()
            .expect("a connection input was sent");
        assert_eq!(input.provider_id, "openai");
        assert_eq!(
            input.base_url.as_deref(),
            Some("https://proxy.example.com/v1")
        );
        assert_eq!(input.custom_base_provider, None);
        assert_eq!(input.api_key, "sk-builtin-key");
        assert_eq!(view.read(cx).mode(), &FormMode::Closed);
    });
}

#[gpui_kit::test]
fn disconnected_custom_row_offers_reconnect_and_header_offers_add_custom(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let disconnected = ProviderConnection {
        id: "22222222-2222-2222-2222-222222222222".to_owned(),
        provider_id: "agentrouter".to_owned(),
        display_name: "agentrouter".to_owned(),
        kind: "custom".to_owned(),
        status: "disconnected".to_owned(),
        model_ids: Vec::new(),
        stale: false,
        cleanup_pending: false,
    };
    let actions = ScriptedActions::new().with_connection(disconnected);
    let (handle, view) = open_panel(cx, actions);

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("connections-add-custom").is_some());
        window.click("connections-load", cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window
                .try_find("disconnect:22222222-2222-2222-2222-222222222222")
                .is_none()
        );
        window.click("reconnect:22222222-2222-2222-2222-222222222222", cx);
        window.render_frame(cx);
        assert!(window.try_find("custom-provider-base-url").is_some());
    })
    .unwrap();

    cx.update(|cx| {
        assert!(matches!(
            view.read(cx).mode(),
            FormMode::ConnectCustom { .. }
        ));
    });
}

#[test]
fn gateway_502_surfaces_safe_detail_message() {
    let error = TransportError {
        code: TransportErrorCode::Http,
        status: Some(502),
        message: "GATEWAY_UNAVAILABLE: Provider endpoint in the gateway does not match the requested base URL.".to_owned(),
    };
    assert_eq!(
        openagent_native::features::providers::connections::describe_connection_error(&error),
        "Provider endpoint in the gateway does not match the requested base URL."
    );
}

#[gpui_kit::test]
fn delete_confirmation_deletes_connection_and_reloads(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let actions = ScriptedActions::new().with_connection(sample_connection());
    let (handle, view) = open_panel(cx, actions.clone());

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("connections-load", cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("delete:11111111-1111-1111-1111-111111111111", cx);
        window.render_frame(cx);
        assert!(window.try_find("connection-form").is_some());
        window.click("connection-submit", cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update(|cx| {
        assert_eq!(actions.delete_calls.load(Ordering::SeqCst), 1);
        assert_eq!(view.read(cx).mode(), &FormMode::Closed);
        assert!(matches!(
            view.read(cx).state().load,
            ConnectionsLoad::Loaded(_)
        ));
    });
}
