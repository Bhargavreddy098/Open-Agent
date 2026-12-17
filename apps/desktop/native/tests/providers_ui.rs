//! UI integration tests for the provider list: loading, loaded, empty, failure,
//! and retry states, driven through the production `ProvidersView` with an
//! injected catalog source.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    AppContext as _, Entity, ParentElement as _, Styled as _, TestAppContext, WindowHandle, px,
    size,
};

use openagent_native::contracts::ProviderCatalogEntry;
use openagent_native::features::providers::{CatalogSource, CatalogState, ProvidersView};
use openagent_native::transport::{TransportError, TransportErrorCode};

/// A deterministic source that answers with a scripted sequence of results.
struct ScriptedSource {
    answers: Vec<Result<Vec<ProviderCatalogEntry>, TransportError>>,
    calls: AtomicUsize,
}

impl ScriptedSource {
    fn new(answers: Vec<Result<Vec<ProviderCatalogEntry>, TransportError>>) -> Arc<Self> {
        Arc::new(Self {
            answers,
            calls: AtomicUsize::new(0),
        })
    }
}

impl CatalogSource for ScriptedSource {
    fn fetch(
        &self,
    ) -> tokio::sync::oneshot::Receiver<Result<Vec<ProviderCatalogEntry>, TransportError>> {
        let index = self.calls.fetch_add(1, Ordering::SeqCst);
        let answer = self.answers.get(index).cloned().unwrap_or_else(|| {
            Err(TransportError {
                code: TransportErrorCode::Network,
                status: None,
                message: "no scripted answer".to_owned(),
            })
        });
        let (sender, receiver) = tokio::sync::oneshot::channel();
        let _ = sender.send(answer);
        receiver
    }
}

/// Mounts the view inside a full-height column, matching how the shell bounds
/// it: the provider list must shrink into the window, not grow past it.
struct BoundedHost {
    providers: Entity<ProvidersView>,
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
            .child(self.providers.clone())
    }
}

fn open_providers(
    cx: &mut TestAppContext,
    source: Arc<dyn CatalogSource>,
) -> (WindowHandle<Root>, Entity<ProvidersView>) {
    let mut content = None;
    let window = cx.open_window(size(px(900.), px(640.)), |window, cx| {
        let view = cx.new(|cx| ProvidersView::with_source(Some(source), window, cx));
        content = Some(view.clone());
        let host = BoundedHost {
            providers: view.clone(),
        };
        Root::new(cx.new(|_| host), window, cx)
    });
    (window, content.expect("the window ran its builder"))
}

fn sample_providers() -> Vec<ProviderCatalogEntry> {
    vec![
        ProviderCatalogEntry {
            id: "openai".to_owned(),
            display_name: "OpenAI".to_owned(),
            kind: "builtin".to_owned(),
            configured: true,
        },
        ProviderCatalogEntry {
            id: "custom-1".to_owned(),
            display_name: "My Gateway".to_owned(),
            kind: "custom".to_owned(),
            configured: false,
        },
    ]
}

#[gpui_kit::test]
fn shows_an_idle_state_before_loading(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let source = ScriptedSource::new(vec![Ok(sample_providers())]);
    let (handle, view) = open_providers(cx, source);

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("providers-idle").is_some());
        assert!(window.try_find("providers-list").is_none());
    })
    .unwrap();

    cx.update(|cx| assert_eq!(view.read(cx).state(), &CatalogState::Idle));
}

#[gpui_kit::test]
fn loads_and_displays_the_provider_list(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let source = ScriptedSource::new(vec![Ok(sample_providers())]);
    let (handle, view) = open_providers(cx, source);

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("providers-load", cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("providers-list").is_some());
        assert!(window.try_find("providers-idle").is_none());
    })
    .unwrap();

    cx.update(|cx| assert_eq!(view.read(cx).provider_count(), 2));
}

#[gpui_kit::test]
fn shows_an_empty_state_when_no_providers_exist(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let source = ScriptedSource::new(vec![Ok(Vec::new())]);
    let (handle, _) = open_providers(cx, source);

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("providers-load", cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("providers-empty").is_some());
        assert!(window.try_find("providers-list").is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn shows_a_failure_and_recovers_on_retry(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let source = ScriptedSource::new(vec![
        Err(TransportError {
            code: TransportErrorCode::Network,
            status: None,
            message: "connection refused".to_owned(),
        }),
        Ok(sample_providers()),
    ]);
    let (handle, view) = open_providers(cx, source);

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("providers-load", cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("providers-error").is_some());
        window.click("providers-retry", cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("providers-list").is_some());
        assert!(window.try_find("providers-error").is_none());
    })
    .unwrap();

    cx.update(|cx| assert_eq!(view.read(cx).provider_count(), 2));
}

#[gpui_kit::test]
fn reports_a_failure_when_no_source_is_available(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let mut content = None;
    let window = cx.open_window(size(px(900.), px(640.)), |window, cx| {
        let view = cx.new(|cx| ProvidersView::with_source(None, window, cx));
        content = Some(view.clone());
        Root::new(view, window, cx)
    });

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("providers-load", cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("providers-error").is_some());
    })
    .unwrap();

    cx.update(|cx| {
        let view = content.expect("view");
        assert!(matches!(view.read(cx).state(), CatalogState::Failed(_)));
    });
}

#[gpui_kit::test]
fn a_long_provider_list_is_bounded_and_scrolls_to_a_later_row(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });

    // 40 connectable providers is more than fits in the window at once. They
    // are `custom` kind so they land in the primary group; non-key providers
    // stay behind the collapsed "Additional setup required" section.
    let many: Vec<ProviderCatalogEntry> = (0..40)
        .map(|index| ProviderCatalogEntry {
            id: format!("provider-{index}"),
            display_name: format!("Provider {index}"),
            kind: "custom".to_owned(),
            configured: index == 39,
        })
        .collect();
    let source = ScriptedSource::new(vec![Ok(many)]);
    let (handle, _) = open_providers(cx, source);

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("providers-load", cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);

        let viewport = window.viewport_size();

        // The content is taller than the window, so the scroll owner clips it.
        let last = window.find("provider:provider-39").bounds();
        assert!(
            last.bottom() > viewport.height,
            "the list content extends past the window and is clipped by the scroll owner"
        );

        // Wheel input over a visible row bubbles to the scroll owner.
        window.scroll(
            "provider:provider-0",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-2000.))),
            cx,
        );
        window.render_frame(cx);

        let last_after = window.find("provider:provider-39").bounds();
        assert!(
            last_after.top() < last.top(),
            "scrolling moves the list content"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn an_unconfigured_provider_offers_connect(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let source = ScriptedSource::new(vec![Ok(sample_providers())]);
    let (handle, view) = open_providers(cx, source);

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("providers-load", cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        // The configured provider has no Connect action; the unconfigured one does.
        assert!(window.try_find("connect:custom-1").is_some());
        assert!(window.try_find("connect:openai").is_none());
    })
    .unwrap();

    cx.update(|cx| {
        let _ = view.read(cx);
    });
}

#[gpui_kit::test]
fn a_provider_without_an_api_key_flow_stays_visible_but_cannot_be_connected(
    cx: &mut TestAppContext,
) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });

    // `github-copilot` is not in `SIMPLE_API_KEY_PROVIDER_IDS` and is not a
    // custom provider, which is exactly the plugin/OAuth-shaped catalog row the
    // sidecar reports today (`/provider-routes.ts` has no `/v1/plugins` route).
    let providers = vec![
        ProviderCatalogEntry {
            id: "github-copilot".to_owned(),
            display_name: "GitHub Copilot".to_owned(),
            kind: "builtin".to_owned(),
            configured: false,
        },
        ProviderCatalogEntry {
            id: "openai".to_owned(),
            display_name: "OpenAI".to_owned(),
            kind: "builtin".to_owned(),
            configured: false,
        },
    ];
    let source = ScriptedSource::new(vec![Ok(providers)]);
    let (handle, _) = open_providers(cx, source);

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("providers-load", cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);

        // The key-based provider is actionable; the plugin-shaped one is not
        // rendered at all while the group is collapsed.
        assert!(window.try_find("connect:openai").is_some());
        assert!(window.try_find("provider:github-copilot").is_none());

        let toggle = window.find("providers-additional-toggle");
        assert_eq!(
            toggle.label(),
            Some("Additional setup required (1)"),
            "unsupported providers are counted in the collapsed group"
        );

        window.click("providers-additional-toggle", cx);
        window.render_frame(cx);

        let row = window.find("provider:github-copilot");
        assert_eq!(
            row.label(),
            Some("GitHub Copilot: Additional setup required"),
            "the plugin-shaped row states why it cannot be connected"
        );
        assert!(
            window.try_find("connect:github-copilot").is_none(),
            "no dead Connect control is offered for an unsupported auth flow"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn gateway_configured_provider_without_active_connection_offers_connect(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let source = ScriptedSource::new(vec![Ok(sample_providers())]);
    let (handle, view) = open_providers(cx, source);

    cx.update_window(handle.into(), |_, window, cx| {
        view.update(cx, |this, cx| {
            this.set_connected_providers(std::collections::BTreeSet::new(), cx);
        });
        window.render_frame(cx);
        window.click("providers-load", cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("connect:openai").is_some());
        assert!(window.try_find("connect:custom-1").is_some());
    })
    .unwrap();
}
