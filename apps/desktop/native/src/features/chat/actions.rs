//! The I/O seam for chat and agent runs.
//!
//! The view depends on this trait, not on the host, so tests drive the session
//! with deterministic events. Each operation returns a oneshot receiver, and a
//! stream is cancelled through a second channel, keeping the GPUI thread free.

use std::sync::Arc;

use crate::contracts::{AgentRunCancelResult, ChatStreamRequest};
use crate::platform::host::HostRuntime;
use crate::transport::{self, TransportError};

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

/// Supplies chat/agent streaming and run cancellation.
pub trait ChatActions: Send + Sync {
    /// Starts a stream. `None` when no sidecar connection is available.
    fn start_stream(&self, request: ChatStreamRequest, path: &'static str) -> Option<StreamHandle>;

    /// Cancels a server-side agent run.
    fn cancel_run(
        &self,
        run_id: String,
    ) -> tokio::sync::oneshot::Receiver<Result<AgentRunCancelResult, TransportError>>;
}

impl ChatActions for Arc<HostRuntime> {
    fn start_stream(&self, request: ChatStreamRequest, path: &'static str) -> Option<StreamHandle> {
        let body = serde_json::to_string(&request).ok()?;
        let host = self.clone();
        let (event_sender, events) = tokio::sync::mpsc::unbounded_channel();
        let (cancel, cancel_receiver) = tokio::sync::oneshot::channel();

        self.spawn_task(async move {
            let result = transport::stream::stream_sse(
                host.as_ref(),
                "POST",
                path,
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
}
