//! UI integration tests for the native shell.
//!
//! These render the production `WorkspaceView` in a headless GPUI window,
//! dispatch real pointer and keyboard events, and assert the resulting state,
//! focus, and accessibility properties.

use std::sync::Arc;

use gpui_kit::component::Root;
use gpui_kit::test::{TestQueryExt, TestWindowExt};
use gpui_kit::{AppContext as _, Entity, TestAppContext, WindowHandle, px, size};

use openagent_native::contracts::{AgentRunCancelResult, ChatStreamRequest};
use openagent_native::features::chat::actions::{ChatActions, StreamHandle, StreamItem};
use openagent_native::features::chat::chat_view::ChatTarget;
use openagent_native::features::workspace::WorkspaceView;
use openagent_native::transport::TransportError;
use openagent_native::transport::sse::SseEvent;

struct ScriptedChatActions;

impl ChatActions for ScriptedChatActions {
    fn start_stream(&self, _request: ChatStreamRequest) -> Option<StreamHandle> {
        let (tx, events) = tokio::sync::mpsc::unbounded_channel();
        let (cancel, _cancel_rx) = tokio::sync::oneshot::channel();
        let _ = tx.send(StreamItem::Event(SseEvent {
            event: "text-delta".to_owned(),
            data: r#"{"type":"text-delta","id":"t0","text":"Reply"}"#.to_owned(),
        }));
        let _ = tx.send(StreamItem::Event(SseEvent {
            event: "finish".to_owned(),
            data: r#"{"type":"finish","finish":{"reason":"stop"}}"#.to_owned(),
        }));
        let _ = tx.send(StreamItem::Ended);
        Some(StreamHandle { events, cancel })
    }

    fn cancel_run(
        &self,
        run_id: String,
    ) -> tokio::sync::oneshot::Receiver<Result<AgentRunCancelResult, TransportError>> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let _ = tx.send(Ok(AgentRunCancelResult {
            run_id,
            cancelled: true,
            status: "cancelled".to_owned(),
            already_terminal: false,
        }));
        rx
    }
}

/// Opens a headless window of the given size with the production view wrapped
/// in the Base `Root`, matching how `gpui_kit::open_window` mounts it.
fn open_shell(
    cx: &mut TestAppContext,
    width: f32,
    height: f32,
) -> (WindowHandle<Root>, Entity<WorkspaceView>) {
    let mut content = None;
    let window = cx.open_window(size(px(width), px(height)), |window, cx| {
        let actions: Arc<dyn ChatActions> = Arc::new(ScriptedChatActions);
        let target = ChatTarget::new("conn-1", "gpt-4o").with_provider_name("OpenAI");
        let view = cx.new(|cx| {
            WorkspaceView::with_chat_actions(Some(actions), Some(target), None, window, cx)
        });
        content = Some(view.clone());
        Root::new(view, window, cx)
    });
    (window, content.expect("the window ran its builder"))
}

#[gpui_kit::test]
fn sends_a_message_and_clears_the_draft(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (handle, view) = open_shell(cx, 900., 640.);

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("status").label(), Some("No messages yet"));

        window.click("chat-input", cx);
        window.input("Hello native", cx);
        window.click("send", cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("status").label(), Some("2 message(s) sent"));
        assert!(window.try_find("transcript-empty").is_none());
        assert!(window.try_find("transcript").is_some());
    })
    .unwrap();

    cx.update(|cx| {
        assert_eq!(view.read(cx).message_count(cx), 2);
        assert_eq!(view.read(cx).messages(cx), ["Hello native", "Reply"]);
        assert!(view.read(cx).draft_value(cx).is_empty());
    });
}

#[gpui_kit::test]
fn ignores_empty_and_whitespace_submissions(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (handle, view) = open_shell(cx, 900., 640.);

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);

        // Empty submit via the button.
        window.click("send", cx);
        assert_eq!(window.find("status").label(), Some("No messages yet"));

        // Whitespace-only submit via Enter.
        window.click("chat-input", cx);
        window.input("   ", cx);
        window.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("status").label(), Some("No messages yet"));
    })
    .unwrap();

    cx.update(|cx| assert_eq!(view.read(cx).message_count(cx), 0));
}

#[gpui_kit::test]
fn enter_submits_and_keeps_prior_messages(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (handle, view) = open_shell(cx, 900., 640.);

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);

        window.click("chat-input", cx);
        window.input("first", cx);
        window.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("status").label(), Some("2 message(s) sent"));

        window.click("chat-input", cx);
        window.input("second", cx);
        window.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("status").label(), Some("4 message(s) sent"));
    })
    .unwrap();

    cx.update(|cx| {
        let messages = view.read(cx).messages(cx);
        assert_eq!(messages, ["first", "Reply", "second", "Reply"]);
    });
}

#[gpui_kit::test]
fn tab_moves_focus_between_controls(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (handle, _) = open_shell(cx, 900., 640.);

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("chat-input", cx);
        assert_eq!(window.find_by_label("Message").focused(), Some(true));

        window.press("tab", cx);
        window.render_frame(cx);
        assert_eq!(window.find_by_label("Message").focused(), Some(false));
    })
    .unwrap();
}

#[gpui_kit::test]
fn settings_appearance_choices_switch_the_theme(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (handle, view) = open_shell(cx, 900., 640.);

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("nav-settings", cx);
        window.render_frame(cx);
        assert!(window.try_find("settings-section").is_some());
        assert!(window.try_find("chat-section").is_some());
        assert!(window.try_find("dialog").is_some());

        window.click("appearance-dark", cx);
        window.render_frame(cx);
    })
    .unwrap();

    cx.update(|cx| {
        assert!(view.read(cx).is_dark_mode());
        assert_eq!(
            gpui_kit::component::Theme::global(cx).mode,
            gpui_kit::component::ThemeMode::Dark
        );
    });
}

#[gpui_kit::test]
fn appearance_preference_persists_across_a_restart(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let dir = tempfile::tempdir().expect("temp dir");
    let store = openagent_native::platform::preferences::PreferencesStore::at(
        dir.path().join("preferences.json"),
    );

    // First session: choose Dark.
    let mut first = None;
    let handle = cx.open_window(size(px(900.), px(640.)), |window, cx| {
        let view = cx
            .new(|cx| WorkspaceView::with_preferences(None, None, None, store.clone(), window, cx));
        first = Some(view.clone());
        Root::new(view, window, cx)
    });
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("nav-settings", cx);
        window.render_frame(cx);
        window.click("appearance-dark", cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.update(|cx| {
        let view = first.expect("view");
        assert_eq!(
            view.read(cx).appearance(),
            openagent_native::platform::preferences::AppearanceMode::Dark
        );
    });

    // Second session: a fresh view over the same store starts Dark.
    let mut second = None;
    let handle2 = cx.open_window(size(px(900.), px(640.)), |window, cx| {
        let view = cx
            .new(|cx| WorkspaceView::with_preferences(None, None, None, store.clone(), window, cx));
        second = Some(view.clone());
        Root::new(view, window, cx)
    });
    cx.update_window(handle2.into(), |_, window, cx| {
        window.render_frame(cx);
    })
    .unwrap();
    cx.update(|cx| {
        let view = second.expect("view");
        assert_eq!(
            view.read(cx).appearance(),
            openagent_native::platform::preferences::AppearanceMode::Dark
        );
        assert!(view.read(cx).is_dark_mode());
    });
}

#[gpui_kit::test]
fn about_dialog_opens_and_escape_dismisses_it(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (handle, _) = open_shell(cx, 900., 640.);

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("nav-settings", cx);
        window.render_frame(cx);
        window.scroll(
            "runtime-host",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-2000.))),
            cx,
        );
        window.render_frame(cx);
        window.click("about", cx);
    })
    .unwrap();

    cx.run_until_parked();
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("about-content").is_some());

        window.press("escape", cx);
    })
    .unwrap();

    cx.run_until_parked();
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find("about-content").is_none(),
            "escape should dismiss About"
        );
        assert!(window.try_find("settings-section").is_some());
        window.press("escape", cx);
        window.render_frame(cx);
        assert!(window.try_find("dialog").is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn narrow_window_keeps_the_primary_controls_present(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (handle, _) = open_shell(cx, 720., 520.);

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("chat-input").is_some());
        assert!(window.try_find("send").is_some());
        assert!(window.try_find("nav-settings").is_some());

        // Controls stay inside the viewport at the documented minimum size.
        let viewport = window.viewport_size();
        for id in ["chat-input", "send", "nav-settings"] {
            let bounds = window.find(id).bounds();
            assert!(
                bounds.right() <= viewport.width && bounds.bottom() <= viewport.height,
                "{id} should remain inside the viewport"
            );
        }
    })
    .unwrap();
}

#[gpui_kit::test]
fn status_exposes_an_accessible_name(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (handle, _) = open_shell(cx, 900., 640.);

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        let status = window.find("status");
        assert_eq!(status.role(), Some(gpui_kit::Role::Status));
        assert_eq!(status.label(), Some("No messages yet"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn settings_runtime_panel_shows_distinct_readiness_and_diagnostics_at_minimum_window(
    cx: &mut TestAppContext,
) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let mut content = None;
    let handle = cx.open_window(size(px(720.), px(520.)), |window, cx| {
        let view = cx.new(|cx| {
            WorkspaceView::with_host_and_panel(
                None,
                Some("Bun runtime not found on PATH".to_owned()),
                None,
                window,
                cx,
            )
        });
        content = Some(view.clone());
        Root::new(view, window, cx)
    });
    let _ = content.expect("view created");

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("nav-settings", cx);
        window.render_frame(cx);

        let runtime = window.find("runtime-status");
        assert_eq!(runtime.role(), Some(gpui_kit::Role::Status));
        let label = runtime.label().expect("runtime status label");
        assert!(label.contains("Host Failed: Bun runtime not found on PATH"));
        assert!(label.contains("Vault bridge Stopped"));
        assert!(label.contains("Sidecar Failed: Bun runtime not found on PATH"));
        assert!(label.contains("Gateway management Not configured"));
        assert!(label.contains("Gateway inference Not configured"));
        assert!(label.contains("Provider connections Unavailable"));

        assert_eq!(
            window.find("runtime-host").label(),
            Some("Host Failed: Bun runtime not found on PATH")
        );
        assert_eq!(
            window.find("runtime-vault").label(),
            Some("Vault bridge Stopped")
        );
        assert_eq!(
            window.find("runtime-gateway-management").label(),
            Some("Gateway management Not configured")
        );
        assert_eq!(
            window.find("runtime-gateway-inference").label(),
            Some("Gateway inference Not configured")
        );
        assert_eq!(
            window.find("runtime-provider-connections").label(),
            Some("Provider connections Unavailable")
        );
        assert_eq!(
            window.find("runtime-gateway-id").label(),
            Some("Gateway ID Not assigned")
        );
        assert_eq!(
            window.find("runtime-gateway-port").label(),
            Some("Port Not bound")
        );
        assert_eq!(
            window.find("runtime-gateway-version").label(),
            Some("Version Unknown")
        );
        assert_eq!(
            window.find("runtime-gateway-restarts").label(),
            Some("Gateway restarts 0")
        );
        assert_eq!(
            window.find("runtime-gateway-last-error").label(),
            Some("Gateway last error None")
        );
        assert_eq!(
            window.find("runtime-sidecar-last-error").label(),
            Some("Sidecar last error Bun runtime not found on PATH")
        );

        let viewport = window.viewport_size();
        for id in [
            "runtime-status",
            "runtime-gateway-management",
            "runtime-gateway-inference",
            "runtime-provider-connections",
        ] {
            let bounds = window.find(id).bounds();
            assert!(
                bounds.right() <= viewport.width,
                "{id} should stay inside the 720x520 settings width"
            );
        }

        window.scroll(
            "runtime-host",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-2000.))),
            cx,
        );
        window.render_frame(cx);
        let about = window.find("about").bounds();
        assert!(
            about.top() >= px(0.) && about.bottom() <= viewport.height,
            "scrolling the settings content reaches the About action"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn sidebar_opens_settings_pages_without_replacing_the_draft(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (handle, view) = open_shell(cx, 1000., 700.);
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.find("nav-settings").bounds().right()
                < window.find("chat-input").bounds().left()
        );
        window.click("chat-input", cx);
        window.input("Keep this draft", cx);
        let expanded = window.find("nav-settings").bounds().size.width;
        window.click("collapse", cx);
        window.render_frame(cx);
        assert!(window.find("nav-settings").bounds().size.width < expanded);
        window.click("collapse", cx);
        window.render_frame(cx);
        assert_eq!(window.find("nav-settings").bounds().size.width, expanded);
        window.click("nav-shortcuts", cx);
        window.render_frame(cx);
        assert!(window.try_find("shortcuts-setting").is_some());
        assert!(window.try_find("appearance-dark").is_none());
        window.click("settings-general", cx);
        window.render_frame(cx);
        assert!(window.try_find("appearance-dark").is_some());
        assert!(window.try_find("shortcuts-setting").is_none());
        window.press("escape", cx);
        window.render_frame(cx);
        assert!(window.try_find("dialog").is_none());
        assert_eq!(view.read(cx).draft_value(cx).as_ref(), "Keep this draft");
    })
    .unwrap();
}

#[gpui_kit::test]
fn setup_opens_providers_and_custom_connect_shows_the_form_immediately(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let handle = cx.open_window(size(px(1000.), px(700.)), |window, cx| {
        let providers = cx
            .new(|cx| openagent_native::features::providers::ProviderPanel::new(None, window, cx));
        let view = cx
            .new(|cx| WorkspaceView::with_host_and_panel(None, None, Some(providers), window, cx));
        Root::new(view, window, cx)
    });
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("setup-provider", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("providers-section").is_some());
        window.click("providers-add-custom", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("connections-section").is_some());
        assert!(window.try_find("connection-api-key").is_some());
        window.click("settings-general", cx);
        window.render_frame(cx);
        window.click("settings-connections", cx);
        window.render_frame(cx);
        assert!(window.try_find("connection-api-key").is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn web_research_settings_page_renders_without_a_host(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (handle, _view) = open_shell(cx, 900., 640.);

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("nav-settings", cx);
        window.render_frame(cx);
        assert!(window.try_find("settings-web").is_some());

        window.click("settings-web", cx);
        window.render_frame(cx);
        assert!(window.try_find("web-research-page").is_some());
        assert!(window.try_find("web-failed").is_some());
        assert!(
            window.try_find("web-status").is_none(),
            "no capability rows render without a host snapshot"
        );
    })
    .unwrap();
}
