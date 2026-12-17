//! UI integration tests for the redesigned conversation surface: chronological
//! web research activity, sources, response details, streamed Markdown, and
//! failure and cancellation states.

use std::sync::{Arc, Mutex};

use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{AppContext as _, Entity, SharedString, TestAppContext, WindowHandle, px, size};

use openagent_native::contracts::{AgentRunCancelResult, ChatStreamRequest};
use openagent_native::features::chat::actions::{ChatActions, StreamHandle, StreamItem};
use openagent_native::features::chat::chat_view::{ChatTarget, ChatView};
use openagent_native::platform::browser::{ExternalUrlOpener, MockExternalUrlOpener};
use openagent_native::transport::TransportError;
use openagent_native::transport::sse::SseEvent;

struct ScriptedChat {
    sender: Mutex<Option<tokio::sync::mpsc::UnboundedSender<StreamItem>>>,
    cancelled_runs: Mutex<Vec<String>>,
}

impl ScriptedChat {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            sender: Mutex::new(None),
            cancelled_runs: Mutex::new(Vec::new()),
        })
    }

    fn push_event(&self, event: &str, payload: &str) {
        if let Ok(guard) = self.sender.lock()
            && let Some(sender) = guard.as_ref()
        {
            let _ = sender.send(StreamItem::Event(SseEvent {
                event: event.to_owned(),
                data: payload.to_owned(),
            }));
        }
    }

    fn end_stream(&self) {
        if let Ok(guard) = self.sender.lock()
            && let Some(sender) = guard.as_ref()
        {
            let _ = sender.send(StreamItem::Ended);
        }
    }

    fn cancelled(&self) -> Vec<String> {
        self.cancelled_runs
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_default()
    }
}

impl ChatActions for ScriptedChat {
    fn start_stream(&self, _request: ChatStreamRequest) -> Option<StreamHandle> {
        let (sender, events) = tokio::sync::mpsc::unbounded_channel();
        let (cancel, _cancel_rx) = tokio::sync::oneshot::channel();
        if let Ok(mut guard) = self.sender.lock() {
            *guard = Some(sender);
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

struct Harness {
    handle: WindowHandle<Root>,
    chat: Entity<ChatView>,
    actions: Arc<ScriptedChat>,
    opener: Arc<MockExternalUrlOpener>,
}

fn open_harness(cx: &mut TestAppContext) -> Harness {
    open_harness_with_target(cx, true)
}

fn open_harness_with_target(cx: &mut TestAppContext, with_target: bool) -> Harness {
    cx.update(|cx| {
        gpui_kit::init(cx);
        openagent_native::features::workspace::bind_keys(cx);
        cx.set_reduce_motion(true);
    });
    let actions = ScriptedChat::new();
    let opener = Arc::new(MockExternalUrlOpener::new());
    let opener_trait: Arc<dyn ExternalUrlOpener> = opener.clone();
    let actions_trait: Arc<dyn ChatActions> = actions.clone();
    let target =
        with_target.then(|| ChatTarget::new("conn-1", "gpt-4o").with_provider_name("OpenAI"));
    let mut chat_slot = None;
    let window = cx.open_window(size(px(1000.), px(720.)), |window, cx| {
        let chat: Entity<ChatView> = cx.new(|cx| {
            ChatView::with_dependencies(Some(actions_trait), opener_trait, target, window, cx)
        });
        chat_slot = Some(chat.clone());
        Root::new(chat, window, cx)
    });
    let chat = chat_slot.expect("chat view");
    Harness {
        handle: window,
        chat,
        actions,
        opener,
    }
}

fn send(harness: &Harness, cx: &mut TestAppContext, prompt: &str) {
    let prompt = prompt.to_owned();
    cx.update_window(harness.handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("chat-input", cx);
        window.input(&prompt, cx);
        window.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
}

#[gpui_kit::test]
fn web_research_turn_shows_ordered_activity_sources_and_details(cx: &mut TestAppContext) {
    let harness = open_harness(cx);
    send(&harness, cx, "Find Vercel AI Gateway docs");

    // Search starts: reasoning and search appear chronologically inside the tree.
    harness.actions.push_event(
        "run-start",
        r#"{"type":"run-start","runId":"run-1","maxTurns":8,"startedAt":10}"#,
    );
    harness.actions.push_event(
        "reasoning-start",
        r#"{"type":"reasoning-start","runId":"run-1","turn":1,"id":"r1"}"#,
    );
    harness.actions.push_event(
        "reasoning-delta",
        r#"{"type":"reasoning-delta","runId":"run-1","turn":1,"id":"r1","text":"Planning web search"}"#,
    );
    harness.actions.push_event(
        "reasoning-end",
        r#"{"type":"reasoning-end","runId":"run-1","turn":1,"id":"r1"}"#,
    );
    harness.actions.push_event(
        "tool-call",
        r#"{"type":"tool-call","runId":"run-1","turn":1,"id":"c1","name":"web_search","input":{"query":"vercel ai gateway docs"}}"#,
    );
    cx.run_until_parked();
    cx.update_window(harness.handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("activity-toggle:group:c1:1").label(),
            Some("Researching the web")
        );
        assert_eq!(
            window.find("chat-status").label(),
            Some("Searching the web")
        );
        assert!(window.try_find("reasoning:r1:1").is_some());
        assert_eq!(window.find("tool:c1:1").label(), Some("Searching the web"));
    })
    .unwrap();

    harness.actions.push_event(
        "tool-result",
        r#"{"type":"tool-result","runId":"run-1","turn":1,"id":"c1","name":"web_search","isError":false,"output":{"query":"vercel ai gateway docs","partial":false,"results":[{"title":"AI Gateway","url":"https://vercel.com/docs/ai-gateway","domain":"vercel.com","snippet":"Unified endpoint"},{"title":"Pricing","url":"https://vercel.com/pricing","domain":"vercel.com","snippet":"Plans"}]}}"#,
    );
    harness.actions.push_event(
        "tool-call",
        r#"{"type":"tool-call","runId":"run-1","turn":1,"id":"c2","name":"web_fetch","input":{"url":"https://vercel.com/docs/ai-gateway"}}"#,
    );
    cx.run_until_parked();
    cx.update_window(harness.handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("chat-status").label(),
            Some("Reading vercel.com")
        );
        assert_eq!(
            window.find("tool:c1:1").label(),
            Some("Searched the web · 2 results")
        );
    })
    .unwrap();

    harness.actions.push_event(
        "tool-result",
        r#"{"type":"tool-result","runId":"run-1","turn":1,"id":"c2","name":"web_fetch","isError":false,"output":{"url":"https://vercel.com/docs/ai-gateway","title":"AI Gateway documentation","content":"AI Gateway","truncated":false}}"#,
    );
    harness.actions.push_event(
        "text-delta",
        r#"{"type":"text-delta","id":"t1","text":"Vercel AI Gateway provides a unified endpoint."}"#,
    );
    harness.actions.push_event(
        "run-finish",
        r#"{"type":"run-finish","runId":"run-1","status":"completed","turns":2,"durationMs":1250,"usage":{"inputTokens":600,"outputTokens":300,"totalTokens":900}}"#,
    );
    harness.actions.end_stream();
    cx.run_until_parked();

    cx.update_window(harness.handle.into(), |_, window, cx| {
        window.render_frame(cx);
        // The completed group collapses to one factual summary.
        assert_eq!(
            window.find("activity-toggle:group:c1:1").label(),
            Some("Researched 1 source")
        );
        assert!(window.try_find("tool:c1:1").is_none());
        assert_eq!(window.find("copy:req-2").label(), Some("Copy response"));

        // Expanding the group lists reasoning and both calls in execution order.
        window.click("activity-toggle:group:c1:1", cx);
        window.render_frame(cx);
        assert!(window.try_find("reasoning:r1:1").is_some());
        window.click("reasoning-toggle:r1:1", cx);
        window.render_frame(cx);
        assert!(window.try_find("reasoning-detail:r1:1").is_some());
        assert_eq!(
            window.find("tool:c1:1").label(),
            Some("Searched the web · 2 results")
        );
        assert_eq!(
            window.find("tool:c2:1").label(),
            Some("Read AI Gateway documentation")
        );
        window.click("tool-toggle:c1:1", cx);
        window.render_frame(cx);
        assert!(window.try_find("tool-detail:c1:1").is_some());
        assert!(
            window
                .try_find("result-open:https://vercel.com/pricing")
                .is_some()
        );

        // Sources: the fetched page once, and the search hit not fetched.
        assert_eq!(
            window.find("sources-toggle:req-2").label(),
            Some("Sources, 2 sources")
        );
        window.click("sources-toggle:req-2", cx);
        window.render_frame(cx);
        assert!(window.try_find("sources:req-2").is_some());
        assert!(
            window
                .try_find("source:req-2:read:https://vercel.com/docs/ai-gateway")
                .is_some()
        );
        assert!(
            window
                .try_find("source:req-2:found:https://vercel.com/pricing")
                .is_some()
        );
        window.click(
            "source-open:req-2:read:https://vercel.com/docs/ai-gateway",
            cx,
        );
        window.render_frame(cx);

        // Response details carry the recorded metadata.
        window.click("details-toggle:req-2", cx);
        window.render_frame(cx);
        assert_eq!(
            window.find("detail:model").label(),
            Some("Model conn-1 / gpt-4o")
        );
        assert_eq!(
            window.find("detail:total-tokens").label(),
            Some("Total tokens 900")
        );
        assert_eq!(
            window.find("detail:duration").label(),
            Some("Execution duration 1.2 s")
        );
        assert_eq!(window.find("detail:turns").label(), Some("Agent turns 2"));
        assert_eq!(
            window.find("detail:tool-calls").label(),
            Some("Tool calls 2")
        );
    })
    .unwrap();

    assert_eq!(
        harness.opener.opened_urls(),
        vec!["https://vercel.com/docs/ai-gateway"]
    );
}

#[gpui_kit::test]
fn failed_fetch_is_readable_and_cancellation_preserves_partial_answer(cx: &mut TestAppContext) {
    let harness = open_harness(cx);
    send(&harness, cx, "Read a missing page");

    harness.actions.push_event(
        "run-start",
        r#"{"type":"run-start","runId":"run-9","maxTurns":8,"startedAt":10}"#,
    );
    harness.actions.push_event(
        "tool-call",
        r#"{"type":"tool-call","runId":"run-9","turn":1,"id":"f1","name":"web_fetch","input":{"url":"https://example.com/missing"}}"#,
    );
    harness.actions.push_event(
        "tool-result",
        r#"{"type":"tool-result","runId":"run-9","turn":1,"id":"f1","name":"web_fetch","isError":true,"output":{"error":"The website did not return readable content."}}"#,
    );
    cx.run_until_parked();

    cx.update_window(harness.handle.into(), |_, window, cx| {
        window.render_frame(cx);
        // A failed call stays expanded and explains itself in one sentence.
        assert_eq!(
            window.find("activity-toggle:group:f1:1").label(),
            Some("Research failed")
        );
        assert_eq!(
            window.find("tool:f1:1").label(),
            Some("Couldn't read example.com")
        );
        assert!(window.try_find("sources-toggle:req-2").is_none());
    })
    .unwrap();

    harness.actions.push_event(
        "text-delta",
        r#"{"type":"text-delta","id":"t1","text":"Partial answer"}"#,
    );
    cx.run_until_parked();

    cx.update_window(harness.handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("stop", cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();

    assert_eq!(harness.actions.cancelled(), vec!["run-9"]);
    cx.update(|cx| {
        let messages = harness.chat.read(cx).session().messages();
        assert_eq!(messages[1].content, "Partial answer");
        assert!(!messages[1].is_streaming);
        assert!(messages[1].error.is_none());
    });
    cx.update_window(harness.handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("copy:req-2").label(), Some("Copy response"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn streamed_markdown_accumulates_exactly_and_completed_text_is_readable(cx: &mut TestAppContext) {
    let harness = open_harness(cx);
    send(&harness, cx, "Write a table and code");

    let chunks = [
        "## Summary\n\nHere is **bo",
        "ld** text with `code` and a [link](https://example.com/docs).\n\n```ts\nconst a = 1;\n",
        "```\n\n| Column | Value |\n| --- | --- |\n| One | 1 |\n\n- first\n- second\n",
    ];
    let mut expected = String::new();
    for (index, chunk) in chunks.iter().enumerate() {
        let payload = serde_json::json!({ "type": "text-delta", "id": "t1", "text": chunk });
        harness
            .actions
            .push_event("text-delta", &payload.to_string());
        expected.push_str(chunk);
        cx.run_until_parked();
        cx.update_window(harness.handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(
                window
                    .try_find(SharedString::from("message:req-2"))
                    .is_some()
            );
            // A streaming response offers no copy action yet.
            assert!(window.try_find("copy:req-2").is_none());
            if index == 0 {
                assert_eq!(window.find("chat-status").label(), Some("Writing"));
            }
        })
        .unwrap();
    }

    harness.actions.push_event(
        "finish",
        r#"{"type":"finish","finish":{"reason":"stop"},"usage":{"totalTokens":120}}"#,
    );
    harness.actions.end_stream();
    cx.run_until_parked();

    cx.update(|cx| {
        let messages = harness.chat.read(cx).session().messages();
        assert_eq!(messages[1].content, expected);
        assert!(!messages[1].is_streaming);
    });
    cx.update_window(harness.handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("copy:req-2").is_some());
        assert!(window.try_find("chat-status").is_none());
        assert!(window.try_find("message:req-2").is_some());
    })
    .unwrap();
}

#[gpui_kit::test]
fn refused_send_keeps_the_draft_and_explains_the_missing_model(cx: &mut TestAppContext) {
    let harness = open_harness_with_target(cx, false);
    cx.update_window(harness.handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("chat-input", cx);
        window.input("Hello there", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(harness.handle.into(), |_, window, cx| {
        window.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(harness.handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("chat-error").label(),
            Some("Connect a provider and pick a model first.")
        );
        assert!(window.try_find("transcript-empty").is_some());
    })
    .unwrap();
    cx.update(|cx| {
        assert_eq!(
            harness.chat.read(cx).draft_value(cx).as_ref(),
            "Hello there"
        );
        assert!(harness.chat.read(cx).session().messages().is_empty());
    });
}

#[gpui_kit::test]
fn user_bubble_is_trailing_aligned_and_composer_stays_inside_the_window(cx: &mut TestAppContext) {
    let harness = open_harness(cx);
    send(&harness, cx, "A short question");
    harness.actions.push_event(
        "text-delta",
        r#"{"type":"text-delta","id":"t1","text":"A longer assistant reply that demonstrates the centered reading column."}"#,
    );
    harness
        .actions
        .push_event("finish", r#"{"type":"finish","finish":{"reason":"stop"}}"#);
    harness.actions.end_stream();
    cx.run_until_parked();

    cx.update_window(harness.handle.into(), |_, window, cx| {
        window.render_frame(cx);
        let bubble = window.find("bubble:msg-1").bounds();
        let column = window.find("message:req-2").bounds();
        assert!(
            bubble.origin.x > column.origin.x,
            "the user bubble sits toward the trailing edge: {bubble:?} vs {column:?}"
        );
        assert!(
            bubble.right() <= column.right() + px(1.),
            "the user bubble stays inside the reading column"
        );
        assert!(
            bubble.size.width <= px(34.) * 16.,
            "the user bubble keeps a compact maximum width"
        );
        let composer = window.find("composer").bounds();
        let input = window.find("chat-input").bounds();
        assert!(composer.origin.y > column.origin.y);
        assert!(input.bottom() <= composer.bottom());
        assert!(composer.bottom() <= px(720.));
    })
    .unwrap();
}
