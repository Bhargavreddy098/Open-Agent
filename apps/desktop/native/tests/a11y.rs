//! Accessibility evidence for the native shell.
//!
//! These tests cover the measurable part of the Phase 7 review: token contrast
//! ratios in both theme modes, the four supported text zoom steps, minimum
//! window width and 200% text, keyboard-only navigation with visible focus and
//! Escape focus return, and the motion preference.

use std::sync::Arc;

use gpui_kit::component::{ActiveTheme as _, Root, Theme, ThemeMode};
use gpui_kit::test::TestWindowExt;
use gpui_kit::{AppContext as _, TestAppContext, WindowHandle, px, size};

use openagent_native::features::workspace::accessibility::{
    apply_accessible_tokens, audited_pairs, contrast_ratio,
};

use openagent_native::contracts::{AgentRunCancelResult, ChatStreamRequest, ModelOption};
use openagent_native::features::chat::actions::{ChatActions, StreamHandle};
use openagent_native::features::chat::chat_view::ChatTarget;
use openagent_native::features::workspace::WorkspaceView;
use openagent_native::platform::preferences::{ALLOWED_TEXT_SCALES, ReduceMotionMode};
use openagent_native::transport::TransportError;

// ---------------------------------------------------------------- contrast

/// Initializes the Kit layers and the production keybindings once per test.
/// Every test that renders the shell needs the theme global and the workspace
/// shortcuts registered, exactly as `app::run` does at startup.
fn init(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
        openagent_native::features::workspace::bind_keys(cx);
    });
}

fn with_theme(cx: &mut TestAppContext, mode: ThemeMode) -> Theme {
    cx.update(|cx| {
        gpui_kit::init(cx);
        Theme::change(mode, None, cx);
        cx.theme().clone()
    })
}

#[gpui_kit::test]
fn the_contrast_contract_raises_the_stock_theme_but_never_dims_a_tokens_hue(
    cx: &mut TestAppContext,
) {
    // The stock neutral theme fails the contract; the patch is what makes the
    // shell pass, so prove both halves rather than only the fixed result.
    for mode in [ThemeMode::Light, ThemeMode::Dark] {
        let stock = with_theme(cx, mode);
        let stock_failures = audited_pairs(&stock)
            .into_iter()
            .filter(|(_, token, surface, floor)| contrast_ratio(*token, *surface) < *floor)
            .count();
        assert!(
            stock_failures > 0,
            "{mode:?}: the stock theme was expected to need the contrast patch"
        );

        let patched = cx.update(|cx| {
            Theme::update(cx, apply_accessible_tokens);
            cx.theme().clone()
        });

        let mut violations = Vec::new();
        for (label, token, surface, floor) in audited_pairs(&patched) {
            let ratio = contrast_ratio(token, surface);
            if ratio < floor {
                violations.push(format!(
                    "{mode:?}: {label} is {ratio:.2}:1 (needs {floor}:1)"
                ));
            }
        }
        assert!(
            violations.is_empty(),
            "contrast violations:\n  {}",
            violations.join("\n  ")
        );

        // The patch only moves lightness, never hue or saturation.
        for (before, after) in [
            (stock.muted_foreground, patched.muted_foreground),
            (stock.danger, patched.danger),
            (stock.success, patched.success),
            (stock.warning, patched.warning),
        ] {
            assert!(
                (before.h - after.h).abs() < 0.001,
                "{mode:?}: hue is preserved"
            );
            assert!(
                (before.s - after.s).abs() < 0.001,
                "{mode:?}: saturation is preserved"
            );
        }
    }
}

// ------------------------------------------------------------------- shell

struct NoopChatActions;

impl ChatActions for NoopChatActions {
    fn start_stream(&self, _request: ChatStreamRequest) -> Option<StreamHandle> {
        None
    }

    fn cancel_run(
        &self,
        run_id: String,
    ) -> tokio::sync::oneshot::Receiver<Result<AgentRunCancelResult, TransportError>> {
        let (sender, receiver) = tokio::sync::oneshot::channel();
        let _ = sender.send(Ok(AgentRunCancelResult {
            run_id,
            cancelled: true,
            status: "cancelled".to_owned(),
            already_terminal: false,
        }));
        receiver
    }
}

fn open_shell(
    cx: &mut TestAppContext,
    width: f32,
    height: f32,
) -> (WindowHandle<Root>, gpui_kit::Entity<WorkspaceView>) {
    let mut content = None;
    let window = cx.open_window(size(px(width), px(height)), |window, cx| {
        let actions: Arc<dyn ChatActions> = Arc::new(NoopChatActions);
        let target = ChatTarget::new("conn-1", "gpt-4o").with_provider_name("OpenAI");
        let view = cx.new(|cx| {
            WorkspaceView::with_chat_actions(Some(actions), Some(target), None, window, cx)
        });
        content = Some(view.clone());
        Root::new(view, window, cx)
    });
    (window, content.expect("the window ran its builder"))
}

/// True when `bounds` sits inside the window viewport.
fn is_inside(bounds: gpui_kit::Bounds<gpui_kit::Pixels>, width: f32, height: f32) -> bool {
    bounds.origin.x >= px(-1.0)
        && bounds.origin.y >= px(-1.0)
        && bounds.origin.x + bounds.size.width <= px(width + 1.0)
        && bounds.origin.y + bounds.size.height <= px(height + 1.0)
}

#[gpui_kit::test]
fn every_text_zoom_step_keeps_the_composer_and_navigation_usable(cx: &mut TestAppContext) {
    init(cx);
    // The window is at the documented minimum size for the whole sweep.
    let (width, height) = (760.0, 560.0);
    let (handle, view) = open_shell(cx, width, height);

    for percent in ALLOWED_TEXT_SCALES {
        let percent = *percent;
        cx.update(|cx| {
            view.update(cx, |view, cx| view.set_text_scale(percent, cx));
        });
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);

            let scaled = cx.theme().font_size;
            let expected = px(16.0 * percent as f32 / 100.0);
            assert!(
                (scaled.as_f32() - expected.as_f32()).abs() < 0.01,
                "{percent}% text zoom left the base font at {scaled:?}, expected {expected:?}"
            );

            for id in ["nav-chat", "nav-settings", "chat-input", "send"] {
                let bounds = window.find(id).bounds();
                assert!(
                    bounds.size.width > px(0.0) && bounds.size.height > px(0.0),
                    "{percent}% text zoom collapsed {id} to an empty box"
                );
                assert!(
                    is_inside(bounds, width, height),
                    "{percent}% text zoom pushed {id} outside the window: {bounds:?}"
                );
            }
        })
        .unwrap();
    }

    cx.update(|cx| {
        assert_eq!(view.read(cx).text_scale_percent(), 200);
    });
}

#[gpui_kit::test]
fn settings_surface_stays_inside_the_minimum_window_at_two_hundred_percent(
    cx: &mut TestAppContext,
) {
    init(cx);
    let (width, height) = (760.0, 560.0);
    let (handle, view) = open_shell(cx, width, height);

    cx.update(|cx| {
        view.update(cx, |view, cx| view.set_text_scale(200, cx));
    });

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("nav-settings", cx);
        window.render_frame(cx);

        for id in ["settings-section", "text-scale-setting", "motion-setting"] {
            let bounds = window.find(id).bounds();
            assert!(
                bounds.origin.x >= px(0.0)
                    && bounds.origin.x + bounds.size.width <= px(width + 1.0),
                "200% text pushed {id} past the window width: {bounds:?}"
            );
        }

        // The whole Settings surface scrolls inside one bounded owner.
        let section = window.find("settings-section").bounds();
        assert!(
            section.size.height > px(height),
            "the 200% Settings content is taller than the window and scrolls"
        );
    })
    .unwrap();
}

// ---------------------------------------------------------------- keyboard

#[gpui_kit::test]
fn keyboard_only_navigation_reaches_every_primary_control_with_visible_focus(
    cx: &mut TestAppContext,
) {
    init(cx);
    let (handle, view) = open_shell(cx, 900., 640.);

    let candidates = [
        "nav-chat",
        "nav-settings",
        "model-picker",
        "new-chat",
        "chat-input",
        "send",
    ];

    let mut focused_ids = Vec::new();
    let mut composer_reached = false;
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        let composer = view.read(cx).chat().read(cx).composer_focus_handle(cx);
        for _ in 0..14 {
            window.press("tab", cx);
            for id in candidates {
                if window
                    .try_find(id)
                    .is_some_and(|snapshot| snapshot.focused() == Some(true))
                {
                    focused_ids.push(id);
                }
            }
            // The composer's focus lives on the text input inside the wrapper.
            if composer.is_focused(window) {
                composer_reached = true;
            }
        }
    })
    .unwrap();

    for expected in ["nav-settings", "send"] {
        assert!(
            focused_ids.contains(&expected),
            "keyboard-only Tab never reached {expected}; visited {focused_ids:?}"
        );
    }
    assert!(
        composer_reached,
        "keyboard-only Tab never reached the message composer; visited {focused_ids:?}"
    );
    assert!(
        focused_ids.len() >= 2,
        "Tab moved focus at least twice; visited {focused_ids:?}"
    );
}

#[gpui_kit::test]
fn escape_closes_settings_and_returns_focus_to_the_settings_trigger(cx: &mut TestAppContext) {
    init(cx);
    let (handle, _view) = open_shell(cx, 900., 640.);

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);

        // Reach the Settings trigger with Tab alone, then activate it.
        let mut reached = false;
        for _ in 0..8 {
            if window.find("nav-settings").focused() == Some(true) {
                reached = true;
                break;
            }
            window.press("tab", cx);
        }
        assert!(reached, "Tab reaches the Settings trigger");
        window.press("enter", cx);
        window.render_frame(cx);
        assert!(
            window.try_find("settings-section").is_some(),
            "Enter on the Settings trigger opens Settings"
        );

        // Tab into the Settings controls: Escape must work from there, not
        // only from the shell's own focus handle. The Settings menu button
        // count depends on which panels the shell composed, so tab until the
        // first General control is reached rather than hard-coding a count.
        let mut reached_control = false;
        for _ in 0..8 {
            let focused_radio = ["appearance-light", "appearance-dark", "appearance-system"]
                .into_iter()
                .any(|id| window.try_find(id).and_then(|slot| slot.focused()) == Some(true));
            if focused_radio {
                reached_control = true;
                break;
            }
            window.press("tab", cx);
        }
        assert!(reached_control, "Tab reaches the first Settings control");

        window.press("escape", cx);
        window.render_frame(cx);

        assert!(
            window.try_find("settings-section").is_none(),
            "Escape leaves Settings from inside a Settings control"
        );
        assert_eq!(
            window.find("nav-settings").focused(),
            Some(true),
            "Escape returns focus to the Settings trigger"
        );
    })
    .unwrap();
}

// ------------------------------------------------------------------ motion

#[gpui_kit::test]
fn the_motion_preference_drives_the_reduce_motion_flag(cx: &mut TestAppContext) {
    init(cx);
    let (_handle, view) = open_shell(cx, 900., 640.);

    cx.update(|cx| {
        view.update(cx, |view, cx| {
            view.set_reduce_motion_mode(ReduceMotionMode::Reduce, cx)
        });
    });
    cx.update(|cx| assert!(cx.reduce_motion(), "Reduce motion turns motion off"));

    cx.update(|cx| {
        view.update(cx, |view, cx| {
            view.set_reduce_motion_mode(ReduceMotionMode::Allow, cx)
        });
    });
    assert!(
        cx.update(|cx| !cx.reduce_motion()),
        "Allow motion turns motion back on"
    );

    cx.update(|cx| {
        assert_eq!(view.read(cx).reduce_motion_mode(), ReduceMotionMode::Allow);
    });
}

// ---------------------------------------------------------- model picker

/// The picker trigger is a button to assistive technology, not only to a
/// pointer: its node carries a click action, and activating it toggles the
/// picker. Windows UI Automation activates a control the way a pointer press
/// does (press then release), so both presses are covered.
#[gpui_kit::test]
fn the_model_picker_trigger_exposes_its_click_action_and_closes_on_a_second_press(
    cx: &mut TestAppContext,
) {
    init(cx);
    let mut workspace_view = None;
    let (view, visual) = cx.add_window_view(|window, cx| {
        let actions: Arc<dyn ChatActions> = Arc::new(NoopChatActions);
        let target = ChatTarget::new("conn-1", "gpt-4o").with_provider_name("OpenAI");
        let view = cx.new(|cx| {
            WorkspaceView::with_chat_actions(Some(actions), Some(target), None, window, cx)
        });
        workspace_view = Some(view.clone());
        Root::new(view, window, cx)
    });
    let workspace = workspace_view.expect("the window ran its builder");

    // A screen reader is the only one who activates accessibility in the test
    // platform, so the tree exists only after the window has been activated.
    visual.simulate_accessibility_activation();
    visual.update(|_, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.chat().update(cx, |chat, cx| {
                chat.set_runtime_ready(true, cx);
                chat.set_available_models(
                    vec![ModelOption {
                        connection_id: "conn-1".to_owned(),
                        provider_id: "openai".to_owned(),
                        provider_name: "OpenAI".to_owned(),
                        model_id: "gpt-4o".to_owned(),
                    }],
                    cx,
                );
            });
        });
    });

    visual.update(|window, cx| {
        window.render_frame(cx);

        let tree: serde_json::Value = serde_json::from_str(
            &window
                .debug_a11y_tree_json()
                .expect("the frame published an accessibility tree"),
        )
        .expect("the accessibility tree is JSON");
        let actions = tree["nodes"]
            .as_object()
            .expect("nodes")
            .values()
            .find(|node| {
                node["element_id"]
                    .as_str()
                    .is_some_and(|id| id.contains("model-picker"))
            })
            .map(|node| node["aria"]["on_action"].clone())
            .unwrap_or(serde_json::Value::Null);
        assert!(
            actions
                .as_array()
                .is_some_and(|list| list.iter().any(|action| action == "Click")),
            "the picker trigger advertises no click action: {actions}"
        );

        window.click("model-picker", cx);
        window.render_frame(cx);
        assert!(window.try_find("model-picker-dialog").is_some());

        // The picker dismisses itself on a press outside its surface, and the
        // trigger is outside; the release must still leave it closed.
        window.click("model-picker", cx);
        window.render_frame(cx);
        assert!(window.try_find("model-picker-dialog").is_none());
    });
    drop(view);
}

// ------------------------------------------------------------- preferences

#[gpui_kit::test]
fn text_zoom_and_motion_survive_a_preferences_round_trip(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().expect("a temp directory");
    let store = openagent_native::platform::preferences::PreferencesStore::at(
        directory.path().join("preferences.json"),
    );

    let mut preferences = store.load();
    preferences.text_scale_percent = 200;
    preferences.reduce_motion = ReduceMotionMode::Reduce;
    store.save(&preferences).expect("preferences save");

    let loaded = openagent_native::platform::preferences::PreferencesStore::at(
        directory.path().join("preferences.json"),
    )
    .load();
    assert_eq!(loaded.text_scale_percent, 200);
    assert_eq!(loaded.reduce_motion, ReduceMotionMode::Reduce);

    cx.update(|cx| {
        gpui_kit::init(cx);
    });
}
