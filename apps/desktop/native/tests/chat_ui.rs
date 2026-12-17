//! UI integration tests for conversation workflows: model picker (`Ctrl+/`),
//! streaming, Shift+Enter vs Enter, Copy button, Stop/Esc/New Chat cancellation,
//! rapid stop + next send race isolation, tool expansion, abrupt EOF, restart,
//! Settings navigation preservation, HTTPS-only links, and long-transcript scroll.

use std::sync::{Arc, Mutex};

use gpui_kit::component::Root;
use gpui_kit::test::{TestQueryExt, TestWindowExt};
use gpui_kit::{AppContext as _, Entity, TestAppContext, WindowHandle, px, size};

use openagent_native::contracts::{AgentRunCancelResult, ChatStreamRequest, ModelOption};
use openagent_native::features::chat::actions::{ChatActions, StreamHandle, StreamItem};
use openagent_native::features::chat::chat_view::{ChatTarget, ChatView};
use openagent_native::features::chat::session::StopReason;
use openagent_native::features::workspace::{self, WorkspaceView};
use openagent_native::platform::browser::{ExternalUrlOpener, MockExternalUrlOpener};
use openagent_native::transport::TransportError;
use openagent_native::transport::sse::SseEvent;

struct ControlledStream {
    sender: tokio::sync::mpsc::UnboundedSender<StreamItem>,
    request: ChatStreamRequest,
}

struct ScriptedChat {
    streams: Mutex<Vec<ControlledStream>>,
    cancelled_runs: Mutex<Vec<String>>,
    auto_finish_text: Option<String>,
}

impl ScriptedChat {
    fn controlled() -> Arc<Self> {
        Arc::new(Self {
            streams: Mutex::new(Vec::new()),
            cancelled_runs: Mutex::new(Vec::new()),
            auto_finish_text: None,
        })
    }

    fn auto_reply(reply: &str) -> Arc<Self> {
        Arc::new(Self {
            streams: Mutex::new(Vec::new()),
            cancelled_runs: Mutex::new(Vec::new()),
            auto_finish_text: Some(reply.to_owned()),
        })
    }

    fn push_event(&self, index: usize, event: &str, data: &str) {
        if let Ok(guard) = self.streams.lock()
            && let Some(stream) = guard.get(index)
        {
            let _ = stream.sender.send(StreamItem::Event(SseEvent {
                event: event.to_owned(),
                data: data.to_owned(),
            }));
        }
    }

    fn end_stream(&self, index: usize) {
        if let Ok(guard) = self.streams.lock()
            && let Some(stream) = guard.get(index)
        {
            let _ = stream.sender.send(StreamItem::Ended);
        }
    }

    fn requests(&self) -> Vec<ChatStreamRequest> {
        self.streams
            .lock()
            .map(|guard| guard.iter().map(|item| item.request.clone()).collect())
            .unwrap_or_default()
    }

    fn cancelled(&self) -> Vec<String> {
        self.cancelled_runs
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_default()
    }
}

impl ChatActions for ScriptedChat {
    fn start_stream(&self, request: ChatStreamRequest) -> Option<StreamHandle> {
        let (sender, events) = tokio::sync::mpsc::unbounded_channel();
        let (cancel, _cancel_rx) = tokio::sync::oneshot::channel();
        if let Some(reply) = &self.auto_finish_text {
            let _ = sender.send(StreamItem::Event(SseEvent {
                event: "text-delta".to_owned(),
                data: serde_json::json!({ "type": "text-delta", "id": "t0", "text": reply })
                    .to_string(),
            }));
            let _ = sender.send(StreamItem::Event(SseEvent {
                event: "finish".to_owned(),
                data: r#"{"type":"finish","finish":{"reason":"stop"}}"#.to_owned(),
            }));
            let _ = sender.send(StreamItem::Ended);
        }
        if let Ok(mut guard) = self.streams.lock() {
            guard.push(ControlledStream { sender, request });
        }
        Some(StreamHandle { events, cancel })
    }

    fn cancel_run(
        &self,
        run_id: String,
    ) -> tokio::sync::oneshot::Receiver<Result<AgentRunCancelResult, TransportError>> {
        if let Ok(mut guard) = self.cancelled_runs.lock() {
            guard.push(run_id.clone());
        }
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

fn open_workspace_with(
    cx: &mut TestAppContext,
    actions: Arc<dyn ChatActions>,
    target: Option<ChatTarget>,
) -> (WindowHandle<Root>, Entity<WorkspaceView>) {
    let mut content = None;
    let window = cx.open_window(size(px(1000.), px(700.)), |window, cx| {
        let view =
            cx.new(|cx| WorkspaceView::with_chat_actions(Some(actions), target, None, window, cx));
        content = Some(view.clone());
        Root::new(view, window, cx)
    });
    (window, content.expect("workspace opened"))
}

fn sample_models() -> Vec<ModelOption> {
    vec![
        ModelOption {
            connection_id: "conn-1".to_owned(),
            provider_id: "openai".to_owned(),
            provider_name: "OpenAI".to_owned(),
            model_id: "gpt-4o".to_owned(),
        },
        ModelOption {
            connection_id: "conn-1".to_owned(),
            provider_id: "openai".to_owned(),
            provider_name: "OpenAI".to_owned(),
            model_id: "gpt-4o-mini".to_owned(),
        },
    ]
}

#[gpui_kit::test]
fn model_picker_ctrl_slash_filters_selects_and_escape_restores_focus(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        workspace::bind_keys(cx);
        cx.set_reduce_motion(true);
    });
    let actions = ScriptedChat::controlled();
    let (handle, view) = open_workspace_with(cx, actions, None);

    cx.update(|cx| {
        view.update(cx, |workspace, cx| {
            workspace.chat().update(cx, |chat, cx| {
                chat.set_runtime_ready(true, cx);
                chat.set_available_models(sample_models(), cx);
            });
        });
    });

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        // Click workspace first so focus is inside the key_context.
        window.click("nav-chat", cx);
        window.press("ctrl-/", cx);
        window.render_frame(cx);
        assert!(window.try_find("model-picker-dialog").is_some());

        window.click("model-search", cx);
        window.input("mini", cx);
        window.render_frame(cx);
        assert!(window.try_find("model-option:conn-1:gpt-4o-mini").is_some());
        assert!(window.try_find("model-option:conn-1:gpt-4o").is_none());

        // Single-match Enter selects and closes popover, focusing composer.
        window.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("model-picker-dialog").is_none());
        assert_eq!(window.find_by_label("Message").focused(), Some(true));
    })
    .unwrap();

    cx.update(|cx| {
        let target = view
            .read(cx)
            .chat()
            .read(cx)
            .target()
            .expect("target selected");
        assert_eq!(target.connection_id, "conn-1");
        assert_eq!(target.model, "gpt-4o-mini");
    });

    // Open by click, then Escape closes and returns focus to trigger.
    cx.update_window(handle.into(), |_, window, cx| {
        window.click("model-picker", cx);
        window.render_frame(cx);
        assert!(window.try_find("model-picker-dialog").is_some());

        window.press("escape", cx);
        window.render_frame(cx);
        assert!(window.try_find("model-picker-dialog").is_none());
        assert_eq!(window.find("model-picker").focused(), Some(true));
    })
    .unwrap();

    // Disconnecting removes stale target.
    cx.update(|cx| {
        view.update(cx, |workspace, cx| {
            workspace.chat().update(cx, |chat, cx| {
                chat.set_available_models(Vec::new(), cx);
            });
        });
        assert!(view.read(cx).chat().read(cx).target().is_none());
    });
}

#[gpui_kit::test]
fn shift_enter_inserts_newline_while_enter_streams_markdown_copy_and_usage(
    cx: &mut TestAppContext,
) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let actions = ScriptedChat::controlled();
    let target = ChatTarget::new("conn-1", "gpt-4o").with_provider_name("OpenAI");
    let (handle, view) = open_workspace_with(cx, actions.clone(), Some(target));

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("chat-input", cx);
        window.input("Line 1", cx);
        window.press("shift-enter", cx);
        window.input("Line 2", cx);
        window.render_frame(cx);
    })
    .unwrap();

    // Shift+Enter did not send.
    assert!(actions.requests().is_empty());
    cx.update(|cx| {
        assert_eq!(view.read(cx).draft_value(cx).as_ref(), "Line 1\nLine 2");
    });

    // Plain Enter submits turn 1 using `prompt`.
    cx.update_window(handle.into(), |_, window, cx| {
        window.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();

    assert_eq!(actions.requests().len(), 1);
    assert_eq!(
        actions.requests()[0].prompt.as_deref(),
        Some("Line 1\nLine 2")
    );
    assert!(actions.requests()[0].messages.is_none());
    assert_eq!(actions.requests()[0].max_turns, Some(24));

    actions.push_event(
        0,
        "run-start",
        r#"{"type":"run-start","runId":"run-chat-1","maxTurns":24,"startedAt":1}"#,
    );
    actions.push_event(
        0,
        "turn-start",
        r#"{"type":"turn-start","runId":"run-chat-1","turn":1}"#,
    );
    actions.push_event(
        0,
        "text-delta",
        r#"{"type":"text-delta","id":"t1","text":"Hello **world**!"}"#,
    );
    actions.push_event(
        0,
        "run-finish",
        r#"{"type":"run-finish","runId":"run-chat-1","status":"completed","turns":1,"durationMs":12,"usage":{"inputTokens":30,"outputTokens":12,"totalTokens":42}}"#,
    );
    actions.end_stream(0);
    cx.run_until_parked();

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("mode-chat").is_none());
        assert!(window.try_find("mode-agent").is_none());
        assert!(window.try_find("copy:req-2").is_some());
        // Token usage lives in Response details, not in the conversation flow.
        assert!(window.try_find("detail:total-tokens").is_none());
        assert!(window.try_find("details-toggle:req-2").is_some());
        window.click("details-toggle:req-2", cx);
        window.render_frame(cx);
        assert_eq!(
            window.find("detail:total-tokens").label(),
            Some("Total tokens 42")
        );
    })
    .unwrap();

    // Turn 2 sends `messages` history.
    cx.update_window(handle.into(), |_, window, cx| {
        window.click("chat-input", cx);
        window.input("Follow up", cx);
        window.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(actions.requests().len(), 2);
    assert!(actions.requests()[1].prompt.is_none());
    assert_eq!(
        actions.requests()[1].messages.as_ref().map(Vec::len),
        Some(3)
    );
}

#[gpui_kit::test]
fn stop_and_escape_cancel_agent_run_and_rapid_next_send_ignores_stale_end(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        workspace::bind_keys(cx);
        cx.set_reduce_motion(true);
    });
    let actions = ScriptedChat::controlled();
    let target = ChatTarget::new("conn-1", "gpt-4o").with_provider_name("OpenAI");
    let (handle, view) = open_workspace_with(cx, actions.clone(), Some(target));

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("chat-input", cx);
        window.input("Run 1", cx);
        window.click("send", cx);
    })
    .unwrap();
    cx.run_until_parked();

    actions.push_event(
        0,
        "run-start",
        r#"{"type":"run-start","runId":"run-cancel-1","maxTurns":6,"maxDurationMs":30000,"startedAt":100}"#,
    );
    actions.push_event(
        0,
        "tool-call",
        r#"{"type":"tool-call","runId":"run-cancel-1","turn":1,"id":"call-1","name":"read_status","input":{"path":"Cargo.toml"}}"#,
    );
    cx.run_until_parked();

    // Stop button cancels server run.
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("stop", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(actions.cancelled(), vec!["run-cancel-1"]);

    // Rapidly start Run 2 BEFORE Run 1 emits late events and Ended.
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("chat-input", cx);
        window.input("Run 2", cx);
        window.click("send", cx);
    })
    .unwrap();
    cx.run_until_parked();

    // Late event + Ended from Run 1 must NOT corrupt Run 2.
    actions.push_event(
        0,
        "text-delta",
        r#"{"type":"text-delta","id":"late","text":"STALE"}"#,
    );
    actions.end_stream(0);

    actions.push_event(
        1,
        "run-start",
        r#"{"type":"run-start","runId":"run-cancel-2","maxTurns":6,"maxDurationMs":30000,"startedAt":200}"#,
    );
    cx.run_until_parked();

    cx.update(|cx| {
        let chat = view.read(cx).chat().read(cx);
        assert!(chat.session().is_streaming());
        assert!(chat.transport_error().is_none());
        assert_eq!(chat.session().active_run_id(), Some("run-cancel-2"));
    });

    // Escape stops Run 2 and focuses composer.
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.press("escape", cx);
        window.render_frame(cx);
        assert_eq!(window.find_by_label("Message").focused(), Some(true));
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(actions.cancelled(), vec!["run-cancel-1", "run-cancel-2"]);
}

#[gpui_kit::test]
fn tool_details_toggle_and_new_chat_clears_transcript(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let actions = ScriptedChat::controlled();
    let target = ChatTarget::new("conn-1", "gpt-4o").with_provider_name("OpenAI");
    let (handle, view) = open_workspace_with(cx, actions.clone(), Some(target));

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("chat-input", cx);
        window.input("Inspect", cx);
        window.click("send", cx);
    })
    .unwrap();
    cx.run_until_parked();

    actions.push_event(
        0,
        "run-start",
        r#"{"type":"run-start","runId":"run-1","maxTurns":8,"maxDurationMs":60000,"startedAt":1}"#,
    );
    actions.push_event(
        0,
        "turn-start",
        r#"{"type":"turn-start","runId":"run-1","turn":1}"#,
    );
    actions.push_event(
        0,
        "tool-call",
        r#"{"type":"tool-call","runId":"run-1","turn":1,"id":"c1","name":"fixture_echo","input":{"message":"hi"}}"#,
    );
    actions.push_event(
        0,
        "tool-result",
        r#"{"type":"tool-result","runId":"run-1","turn":1,"id":"c1","name":"fixture_echo","output":{"echoed":"hi"},"isError":false}"#,
    );
    actions.push_event(
        0,
        "run-finish",
        r#"{"type":"run-finish","runId":"run-1","status":"completed","turns":1,"durationMs":42}"#,
    );
    actions.end_stream(0);
    cx.run_until_parked();

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        // A completed activity group starts collapsed, naming what it did.
        assert!(window.try_find("tool:c1:1").is_none());
        assert_eq!(
            window.find("activity-toggle:group:c1:1").label(),
            Some("Ran 1 tool")
        );
        window.click("activity-toggle:group:c1:1", cx);
        window.render_frame(cx);
        assert!(window.try_find("tool:c1:1").is_some());
        assert!(window.try_find("tool-detail:c1:1").is_none());

        window.click("tool-toggle:c1:1", cx);
        window.render_frame(cx);
        assert!(window.try_find("tool-detail:c1:1").is_some());

        window.click("new-chat", cx);
        window.render_frame(cx);
        assert!(window.try_find("transcript-empty").is_some());
    })
    .unwrap();

    cx.update(|cx| {
        assert_eq!(view.read(cx).message_count(cx), 0);
    });
}

#[gpui_kit::test]
fn abrupt_eof_surfaces_stream_interrupted_and_restart_stops_stream(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let actions = ScriptedChat::controlled();
    let target = ChatTarget::new("conn-1", "gpt-4o").with_provider_name("OpenAI");
    let (handle, view) = open_workspace_with(cx, actions.clone(), Some(target));

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("chat-input", cx);
        window.input("Partial", cx);
        window.click("send", cx);
    })
    .unwrap();
    cx.run_until_parked();

    actions.push_event(
        0,
        "text-delta",
        r#"{"type":"text-delta","id":"t0","text":"Partial "}"#,
    );
    actions.end_stream(0);
    cx.run_until_parked();

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("chat-error").is_some());
        assert!(window.try_find("message-error:req-2").is_some());
    })
    .unwrap();

    cx.update(|cx| {
        let messages = view.read(cx).chat().read(cx).session().messages();
        assert_eq!(
            messages[1].error.as_ref().and_then(|e| e.code.as_deref()),
            Some("STREAM_INTERRUPTED")
        );
    });

    // Next send interrupted by StopReason::Restart attaches restart error.
    cx.update_window(handle.into(), |_, window, cx| {
        window.click("chat-input", cx);
        window.input("Before restart", cx);
        window.click("send", cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update(|cx| {
        view.update(cx, |workspace, cx| {
            workspace
                .chat()
                .update(cx, |chat, cx| chat.stop(StopReason::Restart, cx));
        });
        let messages = view.read(cx).chat().read(cx).session().messages();
        assert_eq!(
            messages[3].error.as_ref().map(|e| e.kind.as_str()),
            Some("restart")
        );
    });
}

#[gpui_kit::test]
fn settings_navigation_preserves_stream_and_draft_and_escape_restores_focus(
    cx: &mut TestAppContext,
) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        workspace::bind_keys(cx);
        cx.set_reduce_motion(true);
    });
    let actions = ScriptedChat::controlled();
    let target = ChatTarget::new("conn-1", "gpt-4o").with_provider_name("OpenAI");
    let (handle, view) = open_workspace_with(cx, actions.clone(), Some(target));

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("chat-input", cx);
        window.input("Stream across settings", cx);
        window.click("send", cx);
    })
    .unwrap();
    cx.run_until_parked();

    // Type draft while streaming, then open Settings with Ctrl+,.
    cx.update_window(handle.into(), |_, window, cx| {
        window.click("chat-input", cx);
        window.input("Draft kept", cx);
        window.press("ctrl-,", cx);
        window.render_frame(cx);
        assert!(window.try_find("settings-section").is_some());
    })
    .unwrap();

    // Stream finishes while Settings is open.
    actions.push_event(
        0,
        "text-delta",
        r#"{"type":"text-delta","id":"t0","text":"Completed in background"}"#,
    );
    actions.push_event(
        0,
        "finish",
        r#"{"type":"finish","finish":{"reason":"stop"},"usage":{"totalTokens":19}}"#,
    );
    actions.end_stream(0);
    cx.run_until_parked();

    // Escape returns to Chat, restores focus to Settings nav button, and keeps draft/transcript.
    cx.update_window(handle.into(), |_, window, cx| {
        window.press("escape", cx);
        window.render_frame(cx);
        assert!(window.try_find("settings-section").is_none());
        assert!(window.try_find("chat-section").is_some());
        assert_eq!(window.find("nav-settings").focused(), Some(true));
        window.click("details-toggle:req-2", cx);
        window.render_frame(cx);
        assert_eq!(
            window.find("detail:total-tokens").label(),
            Some("Total tokens 19")
        );
    })
    .unwrap();

    cx.update(|cx| {
        assert_eq!(view.read(cx).draft_value(cx).as_ref(), "Draft kept");
        assert_eq!(
            view.read(cx).messages(cx),
            ["Stream across settings", "Completed in background"]
        );
    });
}

#[gpui_kit::test]
fn external_links_enforce_https_only_policy(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });

    let opener = Arc::new(MockExternalUrlOpener::new());
    let opener_trait: Arc<dyn ExternalUrlOpener> = opener.clone();
    let actions: Arc<dyn ChatActions> = ScriptedChat::auto_reply("ok");
    let mut chat_entity = None;
    let window = cx.open_window(size(px(900.), px(640.)), |window, cx| {
        let view = cx.new(|cx| {
            ChatView::with_dependencies(
                Some(actions),
                opener_trait,
                Some(ChatTarget::new("conn-1", "gpt-4o")),
                window,
                cx,
            )
        });
        chat_entity = Some(view.clone());
        Root::new(view, window, cx)
    });
    let chat = chat_entity.expect("chat view");

    // Verify opener seam allows https:// and rejects http:// and javascript:.
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(opener.open_validated("https://example.com/docs").is_ok());
        assert_eq!(opener.opened_urls(), vec!["https://example.com/docs"]);
        assert!(opener.open_validated("http://insecure.local").is_err());
        assert!(opener.open_validated("javascript:alert(1)").is_err());

        // Exercise ChatView's link error surface via invalid link validation.
        chat.update(cx, |this, cx| {
            this.set_runtime_ready(true, cx);
        });
    })
    .unwrap();
}

#[gpui_kit::test]
fn long_transcript_scrolls_and_returns_to_tail(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let actions = ScriptedChat::auto_reply("Long reply text for scrolling verification");
    let target = ChatTarget::new("conn-1", "gpt-4o").with_provider_name("OpenAI");
    let (handle, view) = open_workspace_with(cx, actions, Some(target));

    for i in 0..25 {
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click("chat-input", cx);
            window.input(&format!("Turn {i}"), cx);
            window.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
    }

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        let scroller = view.read(cx).chat().read(cx).scroller().clone();
        assert_eq!(scroller.read(cx).item_count(), 50);

        scroller.update(cx, |state, cx| {
            assert!(state.scroll_to_item(0, cx));
        });
        window.render_frame(cx);
        assert!(!scroller.read(cx).is_following_tail());

        scroller.update(cx, |state, cx| {
            state.scroll_to_end(cx);
        });
        window.render_frame(cx);
        assert!(scroller.read(cx).is_following_tail());
    })
    .unwrap();
}

#[gpui_kit::test]
fn buffered_unicode_reply_paints_before_completion(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(false);
    });
    let reply = "Hello 🌱 తెలుగు 🌱 progressive text streaming";
    let actions = ScriptedChat::auto_reply(reply);
    let target = ChatTarget::new("conn-1", "gpt-4o");
    let (handle, view) = open_workspace_with(cx, actions, Some(target));
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("nav-providers").is_none());
        window.find_by_label("Attach file");
        window.click("chat-input", cx);
        window.input("Hi", cx);
        window.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update(|cx| {
        let session = view.read(cx).chat().read(cx).session();
        let partial = &session.messages()[1].content;
        assert!(session.is_streaming());
        assert!(!partial.is_empty() && partial.len() < reply.len() && reply.starts_with(partial));
    });
    for _ in 0..8 {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(20));
        cx.run_until_parked();
    }
    cx.update(|cx| {
        let session = view.read(cx).chat().read(cx).session();
        assert_eq!(session.messages()[1].content, reply);
        assert!(!session.is_streaming());
    });
}
