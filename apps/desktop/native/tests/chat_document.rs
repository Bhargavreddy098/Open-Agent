//! Local PDF attachment tests: session history carries the document block into
//! follow-up turns, the composer extracts a picked path through the action
//! seam, and the transcript shows the attachment chip the user sees.

use std::sync::{Arc, Mutex};

use gpui_kit::component::Root;
use gpui_kit::test::{TestQueryExt, TestWindowExt};
use gpui_kit::{AppContext as _, Entity, TestAppContext, WindowHandle, px, size};

use openagent_native::contracts::{
    AgentRunCancelResult, ChatStreamRequest, ExtractedDocument, ModelOption,
};
use openagent_native::features::chat::actions::{ChatActions, StreamHandle, StreamItem};
use openagent_native::features::chat::chat_view::ChatTarget;
use openagent_native::features::chat::session::{ChatSession, StopReason};
use openagent_native::features::workspace::{self, WorkspaceView};
use openagent_native::transport::sse::SseEvent;
use openagent_native::transport::{TransportError, validate_extracted_document};

const SAMPLE_CONTENT: &str = "Quarterly revenue grew.";

fn sample_document() -> ExtractedDocument {
    let characters = SAMPLE_CONTENT.chars().count() as u32;
    ExtractedDocument {
        name: "report.pdf".to_owned(),
        pages: 3,
        ocr_used: false,
        quality_score: 1.0,
        characters,
        total_characters: characters,
        truncated: false,
        content: SAMPLE_CONTENT.to_owned(),
    }
}

struct ScriptedDocuments {
    requests: Mutex<Vec<ChatStreamRequest>>,
    extraction: Result<ExtractedDocument, String>,
}

impl ScriptedDocuments {
    fn new(extraction: Result<ExtractedDocument, String>) -> Arc<Self> {
        Arc::new(Self {
            requests: Mutex::new(Vec::new()),
            extraction,
        })
    }

    fn requests(&self) -> Vec<ChatStreamRequest> {
        self.requests
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_default()
    }
}

impl ChatActions for ScriptedDocuments {
    fn start_stream(&self, request: ChatStreamRequest) -> Option<StreamHandle> {
        if let Ok(mut guard) = self.requests.lock() {
            guard.push(request);
        }
        let (sender, events) = tokio::sync::mpsc::unbounded_channel();
        let (cancel, _cancel_rx) = tokio::sync::oneshot::channel();
        let _ = sender.send(StreamItem::Event(SseEvent {
            event: "text-delta".to_owned(),
            data: r#"{"type":"text-delta","id":"t0","text":"Done."}"#.to_owned(),
        }));
        let _ = sender.send(StreamItem::Event(SseEvent {
            event: "finish".to_owned(),
            data: r#"{"type":"finish","finish":{"reason":"stop"}}"#.to_owned(),
        }));
        let _ = sender.send(StreamItem::Ended);
        Some(StreamHandle { events, cancel })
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

    fn extract_document(
        &self,
        _path: String,
    ) -> tokio::sync::oneshot::Receiver<Result<ExtractedDocument, TransportError>> {
        let (sender, receiver) = tokio::sync::oneshot::channel();
        let _ = sender.send(match &self.extraction {
            Ok(document) => Ok(document.clone()),
            Err(message) => Err(TransportError {
                code: openagent_native::transport::TransportErrorCode::Http,
                status: Some(422),
                message: message.clone(),
            }),
        });
        receiver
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

#[test]
fn session_keeps_document_block_in_history_and_chip_in_transcript() {
    let mut session = ChatSession::new();
    let document = sample_document();
    let request_id = session
        .begin_send_with_document("Summarise", Some(&document), "conn-1", "gpt-4o", 1)
        .expect("document-only or text turns start");
    assert!(request_id.starts_with("req-"));

    let messages = session.messages();
    assert_eq!(messages[0].content, "Summarise");
    assert_eq!(messages[0].attachments.len(), 1);
    assert_eq!(messages[0].attachments[0].name, "report.pdf");
    assert_eq!(messages[0].attachments[0].pages, 3);

    // A finished turn's history carries the document block for the next turn.
    session.stop(StopReason::User);
    let history = session.history();
    assert_eq!(history.len(), 1);
    assert!(history[0].content.contains("Summarise"));
    assert!(
        history[0]
            .content
            .contains("<document name=\"report.pdf\" pages=\"3\">")
    );
    assert!(history[0].content.contains("Quarterly revenue grew."));

    // A document-only turn keeps the block as the message content.
    let mut empty_prompt = ChatSession::new();
    empty_prompt
        .begin_send_with_document("", Some(&document), "conn-1", "gpt-4o", 1)
        .expect("a document alone can start a turn");
    assert_eq!(empty_prompt.messages()[0].attachments.len(), 1);
    assert!(
        empty_prompt.history()[0]
            .content
            .contains("Quarterly revenue grew.")
    );
}

#[test]
fn transport_rejects_impossible_document_payloads() {
    assert!(validate_extracted_document(sample_document()).is_ok());

    let mut bad_count = sample_document();
    bad_count.characters = 3;
    bad_count.total_characters = 3;
    assert!(validate_extracted_document(bad_count).is_err());

    let mut bad_truncation = sample_document();
    bad_truncation.truncated = true;
    assert!(validate_extracted_document(bad_truncation).is_err());

    let mut empty_name = sample_document();
    empty_name.name = "  ".to_owned();
    assert!(validate_extracted_document(empty_name).is_err());
}

#[gpui_kit::test]
fn composer_attaches_pdf_and_sends_it_with_the_turn(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        workspace::bind_keys(cx);
        cx.set_reduce_motion(true);
    });
    let actions = ScriptedDocuments::new(Ok(sample_document()));
    let target = ChatTarget::new("conn-1", "gpt-4o");
    let (handle, view) = open_workspace_with(cx, actions.clone(), Some(target));

    cx.update(|cx| {
        view.update(cx, |workspace, cx| {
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
                chat.attach_document_path("C:\\docs\\report.pdf".into(), cx);
            });
        });
    });
    cx.run_until_parked();

    cx.update(|cx| {
        let chat = view.read(cx).chat().read(cx);
        let attached = chat.attached_document().expect("document ready");
        assert_eq!(attached.name, "report.pdf");
        assert_eq!(attached.pages, 3);
    });

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("composer-attachment").is_some());
        let chip = window.find_by_label("report.pdf, 3 pages");
        assert_eq!(chip.label(), Some("report.pdf, 3 pages"));
    })
    .unwrap();

    // Send with an empty composer: the attached PDF alone carries the turn.
    cx.update_window(handle.into(), |_, window, cx| {
        view.update(cx, |workspace, cx| {
            workspace
                .chat()
                .update(cx, |chat, cx| chat.send("".into(), window, cx));
        });
    })
    .unwrap();
    cx.run_until_parked();

    let requests = actions.requests();
    assert_eq!(requests.len(), 1);
    let prompt = requests[0].prompt.clone().unwrap_or_default();
    assert!(prompt.contains("<document name=\"report.pdf\" pages=\"3\">"));
    assert!(prompt.contains("Quarterly revenue grew."));

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        // The composer chip clears once the turn is accepted.
        assert!(window.try_find("composer-attachment").is_none());
    })
    .unwrap();

    cx.update(|cx| {
        let chat = view.read(cx).chat().read(cx);
        let messages = chat.session().messages();
        assert_eq!(messages[0].attachments.len(), 1);
        assert_eq!(messages[0].attachments[0].name, "report.pdf");
        assert_eq!(messages[0].content, "");
        assert!(chat.attached_document().is_none());
    });
}

#[gpui_kit::test]
fn failed_extraction_keeps_the_error_visible_and_blocks_empty_send(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        workspace::bind_keys(cx);
        cx.set_reduce_motion(true);
    });
    let actions = ScriptedDocuments::new(Err(
        "UNSUPPORTED_CONTENT: No readable text was found".to_owned()
    ));
    let target = ChatTarget::new("conn-1", "gpt-4o");
    let (handle, view) = open_workspace_with(cx, actions.clone(), Some(target));

    cx.update(|cx| {
        view.update(cx, |workspace, cx| {
            workspace.chat().update(cx, |chat, cx| {
                chat.set_runtime_ready(true, cx);
                chat.attach_document_path("C:\\docs\\scan.pdf".into(), cx);
            });
        });
    });
    cx.run_until_parked();

    cx.update(|cx| {
        let chat = view.read(cx).chat().read(cx);
        assert!(chat.attached_document().is_none());
    });

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.find_by_label("File not attached, No readable text was found");
        view.update(cx, |workspace, cx| {
            workspace
                .chat()
                .update(cx, |chat, cx| chat.send("".into(), window, cx));
        });
    })
    .unwrap();
    cx.run_until_parked();
    assert!(actions.requests().is_empty());

    // Removing the failed attachment clears the chip.
    cx.update(|cx| {
        view.update(cx, |workspace, cx| {
            workspace
                .chat()
                .update(cx, |chat, cx| chat.remove_document(cx));
        });
    });
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("composer-attachment").is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn new_chat_discards_pending_attachment(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let actions = ScriptedDocuments::new(Ok(sample_document()));
    let (_handle, view) = open_workspace_with(cx, actions, Some(ChatTarget::new("conn", "model")));
    cx.update(|cx| {
        view.read(cx).chat().clone().update(cx, |chat, cx| {
            chat.set_runtime_ready(true, cx);
            chat.attach_document_path("report.pdf".into(), cx);
            chat.new_chat(cx);
        });
    });
    cx.run_until_parked();
    cx.update(|cx| assert!(view.read(cx).chat().read(cx).attached_document().is_none()));
}
