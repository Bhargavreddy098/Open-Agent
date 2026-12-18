//! UI integration tests for the host approval dialog.
//!
//! The `approval-requested` run event opens a dialog with the tool, risk and
//! exact action preview. Approving once, approving for the session and denying
//! each reach the approval route through the injected actions seam, and a run
//! that ends while the request is pending closes the dialog without a decision.

use std::sync::{Arc, Mutex};

use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{AppContext as _, Entity, TestAppContext, WindowHandle, px, size};

use openagent_native::contracts::{
    AgentRunCancelResult, ApprovalChoice, ApprovalRecord, ChatStreamRequest,
};
use openagent_native::features::chat::actions::{ChatActions, StreamHandle, StreamItem};
use openagent_native::features::chat::chat_view::ChatTarget;
use openagent_native::features::workspace::{self, WorkspaceView};
use openagent_native::transport::TransportError;
use openagent_native::transport::sse::SseEvent;

struct ControlledStream {
    sender: tokio::sync::mpsc::UnboundedSender<StreamItem>,
    request: ChatStreamRequest,
}

#[derive(Default)]
struct ScriptedApprovals {
    streams: Mutex<Vec<ControlledStream>>,
    decisions: Mutex<Vec<(String, ApprovalChoice)>>,
}

impl ScriptedApprovals {
    fn new() -> Arc<Self> {
        Arc::new(Self::default())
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

    fn decisions(&self) -> Vec<(String, ApprovalChoice)> {
        self.decisions
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_default()
    }
}

impl ChatActions for ScriptedApprovals {
    fn start_stream(&self, request: ChatStreamRequest) -> Option<StreamHandle> {
        let (sender, events) = tokio::sync::mpsc::unbounded_channel();
        let (cancel, _cancel_rx) = tokio::sync::oneshot::channel();
        if let Ok(mut guard) = self.streams.lock() {
            guard.push(ControlledStream { sender, request });
        }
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

    fn decide_approval(
        &self,
        approval_id: String,
        choice: ApprovalChoice,
    ) -> tokio::sync::oneshot::Receiver<Result<ApprovalRecord, TransportError>> {
        if let Ok(mut guard) = self.decisions.lock() {
            guard.push((approval_id.clone(), choice));
        }
        let status = if choice.decision() == "approved" {
            "approved"
        } else {
            "denied"
        };
        let (sender, receiver) = tokio::sync::oneshot::channel();
        let _ = sender.send(Ok(ApprovalRecord {
            id: approval_id,
            status: status.to_owned(),
            tool_name: "tool_bash".to_owned(),
            run_id: "run-approval-1".to_owned(),
        }));
        receiver
    }
}

const APPROVAL_EVENT: &str = r#"{"type":"approval-requested","runId":"run-approval-1","approvalId":"approval-1","toolCallId":"call-1","toolName":"tool_bash","riskLevel":"high","requestedAt":1,"expiresAt":999,"actionPreview":"tool_bash {\"command\":\"rm -rf build\"}"}"#;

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

fn start_approval_turn(cx: &mut TestAppContext, handle: WindowHandle<Root>) {
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("chat-input", cx);
        window.input("Run the script", cx);
        window.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
}

fn push_approval_event(actions: &ScriptedApprovals, stream_index: usize, approval_id: &str) {
    actions.push_event(
        stream_index,
        "run-start",
        r#"{"type":"run-start","runId":"run-approval-1","maxTurns":24,"startedAt":1}"#,
    );
    let data = APPROVAL_EVENT.replace("approval-1", approval_id);
    actions.push_event(stream_index, "approval-requested", &data);
}

#[gpui_kit::test]
fn approval_event_opens_dialog_and_approve_once_sends_the_decision(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        workspace::bind_keys(cx);
        cx.set_reduce_motion(true);
    });
    let actions = ScriptedApprovals::new();
    let target = ChatTarget::new("conn-1", "gpt-4o").with_provider_name("OpenAI");
    let (handle, _view) = open_workspace_with(cx, actions.clone(), Some(target));
    start_approval_turn(cx, handle);
    assert_eq!(actions.requests().len(), 1);

    push_approval_event(&actions, 0, "approval-1");
    cx.run_until_parked();

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("approval-request").is_some());
        assert!(window.try_find("approval-approve-once").is_some());
        assert!(window.try_find("approval-approve-session").is_some());
        assert!(window.try_find("approval-deny").is_some());

        window.click("approval-approve-once", cx);
        window.render_frame(cx);
        assert!(window.try_find("approval-request").is_none());
    })
    .unwrap();
    cx.run_until_parked();

    assert_eq!(
        actions.decisions(),
        vec![("approval-1".to_owned(), ApprovalChoice::ApproveOnce)]
    );
}

#[gpui_kit::test]
fn scoped_approval_and_deny_reach_the_decision_route_with_their_choice(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let actions = ScriptedApprovals::new();
    let target = ChatTarget::new("conn-1", "gpt-4o").with_provider_name("OpenAI");
    let (handle, _view) = open_workspace_with(cx, actions.clone(), Some(target));

    start_approval_turn(cx, handle);
    push_approval_event(&actions, 0, "approval-scoped");
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("approval-request").is_some());
        window.click("approval-approve-session", cx);
        window.render_frame(cx);
        assert!(window.try_find("approval-request").is_none());
    })
    .unwrap();
    cx.run_until_parked();

    actions.push_event(
        0,
        "run-finish",
        r#"{"type":"run-finish","runId":"run-approval-1","status":"completed","turns":1,"durationMs":12}"#,
    );
    actions.end_stream(0);
    cx.run_until_parked();

    start_approval_turn(cx, handle);
    assert_eq!(actions.requests().len(), 2);
    push_approval_event(&actions, 1, "approval-denied");
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("approval-request").is_some());
        window.click("approval-deny", cx);
        window.render_frame(cx);
        assert!(window.try_find("approval-request").is_none());
    })
    .unwrap();
    cx.run_until_parked();

    assert_eq!(
        actions.decisions(),
        vec![
            ("approval-scoped".to_owned(), ApprovalChoice::ApproveScoped),
            ("approval-denied".to_owned(), ApprovalChoice::Deny),
        ]
    );
}

#[gpui_kit::test]
fn run_finish_while_approval_is_pending_closes_the_dialog_without_a_decision(
    cx: &mut TestAppContext,
) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let actions = ScriptedApprovals::new();
    let target = ChatTarget::new("conn-1", "gpt-4o").with_provider_name("OpenAI");
    let (handle, _view) = open_workspace_with(cx, actions.clone(), Some(target));

    start_approval_turn(cx, handle);
    actions.push_event(
        0,
        "run-start",
        r#"{"type":"run-start","runId":"run-approval-1","maxTurns":24,"startedAt":1}"#,
    );
    actions.push_event(0, "approval-requested", APPROVAL_EVENT);
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("approval-request").is_some());
    })
    .unwrap();

    actions.push_event(
        0,
        "run-finish",
        r#"{"type":"run-finish","runId":"run-approval-1","status":"cancelled","turns":1,"durationMs":4}"#,
    );
    actions.end_stream(0);
    cx.run_until_parked();

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("approval-request").is_none());
    })
    .unwrap();
    assert!(actions.decisions().is_empty());
}
