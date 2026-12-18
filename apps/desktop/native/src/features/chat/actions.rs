//! The I/O seam for agent runs.
//!
//! The view depends on this trait, not on the host, so tests drive the session
//! with deterministic events. Each operation returns a oneshot receiver, and a
//! stream is cancelled through a second channel, keeping the GPUI thread free.

use std::sync::Arc;

use crate::contracts::{
    AgentRunCancelResult, ApprovalChoice, ApprovalRecord, ChatStreamRequest, ExtractedDocument,
};
use crate::platform::host::HostRuntime;
use crate::transport::{self, TransportError, TransportErrorCode};

/// One startable stream: the request plus the channel that stops it.
pub struct StreamHandle {
    pub events: tokio::sync::mpsc::UnboundedReceiver<StreamItem>,
    pub cancel: tokio::sync::oneshot::Sender<()>,
}

/// One item yielded by a running stream.
#[derive(Debug, Clone, PartialEq)]
pub enum StreamItem {
    Event(crate::transport::sse::SseEvent),
    Failed(TransportError),
    Ended,
}

/// The sidecar endpoint every conversation turn runs through.
pub const AGENT_RUN_PATH: &str = "/v1/agent/run";

/// Supplies agent streaming and run cancellation.
pub trait ChatActions: Send + Sync {
    /// Starts a stream. `None` when no sidecar connection is available.
    fn start_stream(&self, request: ChatStreamRequest) -> Option<StreamHandle>;

    /// Cancels a server-side agent run.
    fn cancel_run(
        &self,
        run_id: String,
    ) -> tokio::sync::oneshot::Receiver<Result<AgentRunCancelResult, TransportError>>;

    /// Answers a pending tool approval. The default reports the seam as
    /// unavailable so scripted doubles only implement what they exercise.
    fn decide_approval(
        &self,
        _approval_id: String,
        _choice: ApprovalChoice,
    ) -> tokio::sync::oneshot::Receiver<Result<ApprovalRecord, TransportError>> {
        let (sender, receiver) = tokio::sync::oneshot::channel();
        let _ = sender.send(Err(TransportError {
            code: TransportErrorCode::NotRunning,
            status: None,
            message: "Approval decisions are unavailable here.".to_owned(),
        }));
        receiver
    }

    /// Extracts one user-picked local document. The default reports the seam as
    /// unavailable so scripted doubles only implement what they exercise.
    fn extract_document(
        &self,
        _path: String,
    ) -> tokio::sync::oneshot::Receiver<Result<ExtractedDocument, TransportError>> {
        let (sender, receiver) = tokio::sync::oneshot::channel();
        let _ = sender.send(Err(TransportError {
            code: TransportErrorCode::NotRunning,
            status: None,
            message: "Document reading is unavailable here.".to_owned(),
        }));
        receiver
    }
}

impl ChatActions for Arc<HostRuntime> {
    fn start_stream(&self, request: ChatStreamRequest) -> Option<StreamHandle> {
        let body = serde_json::to_string(&request).ok()?;
        let host = self.clone();
        let (event_sender, events) = tokio::sync::mpsc::unbounded_channel();
        let (cancel, cancel_receiver) = tokio::sync::oneshot::channel();

        self.spawn_task(async move {
            let result = transport::stream::stream_sse(
                host.as_ref(),
                "POST",
                AGENT_RUN_PATH,
                Some(&body),
                cancel_receiver,
                |event| {
                    // The unbounded channel never blocks, so a mid-stream send
                    // from a sync callback is safe; a dropped receiver ends it.
                    let _ = event_sender.send(StreamItem::Event(event));
                },
            )
            .await;

            if let Err(error) = result {
                let _ = event_sender.send(StreamItem::Failed(error));
            }
            let _ = event_sender.send(StreamItem::Ended);
        });

        Some(StreamHandle { events, cancel })
    }

    fn cancel_run(
        &self,
        run_id: String,
    ) -> tokio::sync::oneshot::Receiver<Result<AgentRunCancelResult, TransportError>> {
        let host = self.clone();
        self.spawn_task(async move { transport::cancel_agent_run(host.as_ref(), &run_id).await })
    }

    fn decide_approval(
        &self,
        approval_id: String,
        choice: ApprovalChoice,
    ) -> tokio::sync::oneshot::Receiver<Result<ApprovalRecord, TransportError>> {
        let host = self.clone();
        let (sender, receiver) = tokio::sync::oneshot::channel();
        self.spawn_task(async move {
            let result = transport::decide_approval(host.as_ref(), &approval_id, choice).await;
            let _ = sender.send(result);
        });
        receiver
    }

    fn extract_document(
        &self,
        path: String,
    ) -> tokio::sync::oneshot::Receiver<Result<ExtractedDocument, TransportError>> {
        let host = self.clone();
        let (sender, receiver) = tokio::sync::oneshot::channel();
        self.spawn_task(async move {
            let result = transport::extract_document(host.as_ref(), &path).await;
            let _ = sender.send(result);
        });
        receiver
    }
}
