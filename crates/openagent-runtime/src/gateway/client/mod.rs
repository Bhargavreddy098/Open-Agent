//! Isolated async gateway client foundation (Phase 2).
//!
//! Defines crate-internal limits, redacted error contracts, request and
//! credential wrappers, and completion/probe outcome types. All items remain
//! `pub(crate)` until Phase 4 migrates production callers.

pub(crate) mod admission;
pub(crate) mod cancel;
pub(crate) mod decode;
pub(crate) mod error;
pub(crate) mod http;
pub(crate) mod limits;
pub(crate) mod request;
mod runner;
pub(crate) mod runtime;

pub(crate) use admission::{Admission, ByteBudget, CompositeEventTicket};
#[cfg(test)]
pub(crate) use admission::{EventTicket, Permit, estimate_event_bytes};
pub(crate) use cancel::CancelToken;
#[cfg(test)]
pub(crate) use cancel::Cancelled;
#[cfg(test)]
pub(crate) use decode::{BoundedSse, DecodeLoopError, Utf8Carryover, bounded_body};
#[cfg(test)]
pub(crate) use error::TimeoutStage;
pub(crate) use error::{GatewayCallFailure, GatewayError};
pub(crate) use limits::GatewayLimits;
#[cfg(test)]
pub(crate) use limits::MAX_ERROR_EXCERPT_CHARS;
#[cfg(not(test))]
use request::DecodeMode;
pub(crate) use request::{Credential, DiscoveryRequest, GatewayRequest};
#[cfg(test)]
pub(crate) use request::{DeadlineConfig, DecodeMode};
#[cfg(test)]
pub(crate) use runner::sanitize_origin_label;
pub(crate) use runtime::GatewayRuntime;

use crate::gateway::{FinishReason, NormalizedStreamEvent, NormalizedUsage};
use openagent_protocol::messages::OmittedBlock;
use openagent_protocol::{AuthHeaderMode, ModelConfig, ProviderSourceKind};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use tokio::sync::{mpsc, oneshot};

/// Type alias for the raw bounded stream event receiver returned by
/// [`GatewayClient::spawn_stream_raw`].
pub(crate) type StreamEventReceiver = mpsc::Receiver<(GatewayEvent, CompositeEventTicket)>;

/// Type alias for the terminal stream outcome receiver returned by
/// [`GatewayClient::spawn_stream_raw`].
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) type StreamTerminalReceiver = oneshot::Receiver<Result<GatewayOutcome, GatewayError>>;

/// Type alias for the terminal stream outcome receiver carrying a bounded
/// [`error::PartialStreamSnapshot`] on failure.
pub(crate) type StreamTerminalPartialReceiver =
    oneshot::Receiver<Result<GatewayOutcome, GatewayCallFailure>>;

enum StreamTerminalSender {
    #[cfg_attr(not(test), allow(dead_code))]
    Plain(oneshot::Sender<Result<GatewayOutcome, GatewayError>>),
    Partial(oneshot::Sender<Result<GatewayOutcome, GatewayCallFailure>>),
}

impl StreamTerminalSender {
    fn send(self, result: Result<GatewayOutcome, GatewayCallFailure>) {
        match self {
            Self::Plain(tx) => {
                let _ = tx.send(result.map_err(|f| f.error));
            }
            Self::Partial(tx) => {
                let _ = tx.send(result);
            }
        }
    }
}

/// Isolated pooled gateway client exposing synchronous worker-thread facades.
///
/// The single pooled `reqwest::Client` is built eagerly in [`Self::new`] and
/// stored as a `Result` so construction never panics while preserving the
/// `Arc<Self>` constructor contract. Invalid [`GatewayLimits`] are recorded in
/// `init_error` and returned cleanly as [`GatewayError::Protocol`] from every
/// facade method without allocating channels or panicking.
///
/// Admission reserves a queue ticket synchronously **before** spawning a Tokio
/// task or allocating per-stream channels, so at most
/// `max_concurrent_requests + max_queued_requests` gateway tasks, channels, and
/// request bodies can exist concurrently through this client.
pub(crate) struct GatewayClient {
    runtime: Arc<GatewayRuntime>,
    limits: GatewayLimits,
    admission: Arc<Admission>,
    aggregate_budget: Arc<ByteBudget>,
    init_error: Option<GatewayError>,
    http: Result<reqwest::Client, GatewayError>,
}

impl GatewayClient {
    /// Creates a new pooled gateway client bound to `runtime` and `limits`.
    pub(crate) fn new(runtime: Arc<GatewayRuntime>, limits: GatewayLimits) -> Arc<Self> {
        let init_error = limits.validate().err();
        let admission = Arc::new(Admission::new(&limits));
        let aggregate_budget = ByteBudget::new(limits.aggregate_event_byte_budget);
        let http = match &init_error {
            Some(err) => Err(err.clone()),
            None => http::build_async_client(&limits),
        };
        Arc::new(Self {
            runtime,
            limits,
            admission,
            aggregate_budget,
            init_error,
            http,
        })
    }

    /// Returns the configured resource and deadline limits.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn limits(&self) -> &GatewayLimits {
        &self.limits
    }

    /// Returns any initialization error from limit validation or HTTP client construction.
    pub(crate) fn init_status(&self) -> Result<(), GatewayError> {
        if let Some(err) = &self.init_error {
            return Err(err.clone());
        }
        match &self.http {
            Ok(_) => Ok(()),
            Err(err) => Err(err.clone()),
        }
    }

    /// Returns the shared bounded admission controller.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn admission(&self) -> &Admission {
        &self.admission
    }

    /// Returns the client-wide aggregate event byte budget shared across all
    /// active streams.
    #[cfg(test)]
    pub(crate) fn aggregate_budget(&self) -> &ByteBudget {
        &self.aggregate_budget
    }

    /// Probes a provider D7 liveness endpoint without sending credentials.
    ///
    /// Must be called from a dedicated worker thread — never from the GPUI UI
    /// thread or any Tokio runtime context.
    // Matches the owned `probe(self, req: DiscoveryRequest, ...)` signature in spec §5.2.
    #[allow(clippy::needless_pass_by_value)]
    pub(crate) fn probe(
        &self,
        req: DiscoveryRequest,
        cancel: &CancelToken,
    ) -> Result<ProbeOutcome, GatewayError> {
        self.check_entry()?;
        http::validate_request_endpoint(&req.base_url, req.source_kind, AuthHeaderMode::None)?;
        let client = self.http.clone()?;
        let Some(url) =
            crate::gateway::discovery::liveness_endpoint(req.source_kind, &req.base_url)
        else {
            return Ok(ProbeOutcome::Unsupported { status: 0 });
        };
        http::validate_matching_origin(&req.base_url, &url)?;

        let queue_ticket = self.admission.try_reserve_queue()?;
        let ctx = self.task_context(client, cancel.clone(), Arc::new(AtomicBool::new(false)));
        let (tx, rx) = oneshot::channel();
        let _jh = self.runtime.handle().spawn(async move {
            let _ = tx.send(runner::run_probe(ctx, queue_ticket, url).await);
        });
        rx.blocking_recv()
            .unwrap_or_else(|_| Err(self.map_lost_terminal()))
    }

    /// Probes a `ManagedBackend` D7 readiness endpoint (`/v1/health`) with optional Bearer auth.
    ///
    /// Must be called from a dedicated worker thread — never from the GPUI UI
    /// thread or any Tokio runtime context.
    pub(crate) fn probe_readiness(
        &self,
        source_kind: ProviderSourceKind,
        base_url: &str,
        auth_mode: AuthHeaderMode,
        credential: Credential,
        cancel: &CancelToken,
    ) -> Result<crate::gateway::handle::ProbeStatus, GatewayError> {
        self.check_entry()?;
        let url = crate::gateway::discovery::readiness_endpoint(source_kind, base_url)
            .map_err(|err| GatewayError::endpoint(&err.to_string()))?;
        http::validate_request_endpoint(base_url, source_kind, auth_mode)?;
        http::validate_matching_origin(base_url, &url)?;
        let client = self.http.clone()?;

        let queue_ticket = self.admission.try_reserve_queue()?;
        let ctx = self.task_context(client, cancel.clone(), Arc::new(AtomicBool::new(false)));
        let base_owned = base_url.to_owned();
        let (tx, rx) = oneshot::channel();
        let _jh = self.runtime.handle().spawn(async move {
            let _ = tx.send(
                runner::run_readiness_probe(
                    ctx,
                    queue_ticket,
                    url,
                    base_owned,
                    auth_mode,
                    credential,
                )
                .await,
            );
        });
        rx.blocking_recv()
            .unwrap_or_else(|_| Err(self.map_lost_terminal()))
    }

    /// Fetches and parses models from a provider's native discovery endpoint.
    ///
    /// Must be called from a dedicated worker thread — never from the GPUI UI
    /// thread or any Tokio runtime context.
    pub(crate) fn discover(
        &self,
        req: DiscoveryRequest,
        cancel: &CancelToken,
    ) -> Result<Vec<ModelConfig>, GatewayError> {
        self.check_entry()?;
        http::validate_request_endpoint(&req.base_url, req.source_kind, req.auth_mode)?;
        http::require_credential(&req.credential, req.auth_mode)?;
        let client = self.http.clone()?;
        let (url, extra_headers) =
            crate::gateway::discovery::discovery_endpoint(&req.base_url, req.api_kind);
        http::validate_matching_origin(&req.base_url, &url)?;

        let queue_ticket = self.admission.try_reserve_queue()?;
        let ctx = self.task_context(client, cancel.clone(), Arc::new(AtomicBool::new(false)));
        let (tx, rx) = oneshot::channel();
        let _jh = self.runtime.handle().spawn(async move {
            let _ = tx.send(runner::run_discover(ctx, queue_ticket, req, url, extra_headers).await);
        });
        rx.blocking_recv()
            .unwrap_or_else(|_| Err(self.map_lost_terminal()))
    }

    /// Executes a non-streaming completion call sharing the streaming transport path,
    /// preserving any bounded [`error::PartialStreamSnapshot`] on failure and signaling
    /// `dispatched` strictly before outbound bytes enter `send_with_deadlines`.
    ///
    /// Must be called from a dedicated worker thread — never from the GPUI UI
    /// thread or any Tokio runtime context.
    pub(crate) fn complete_with_partial(
        &self,
        req: GatewayRequest,
        cancel: &CancelToken,
        dispatched: Arc<AtomicBool>,
    ) -> Result<CompletionOutcome, GatewayCallFailure> {
        self.check_entry()
            .map_err(GatewayCallFailure::without_partial)?;
        Self::validate_inference_request(&req, DecodeMode::Complete)
            .map_err(GatewayCallFailure::without_partial)?;
        let client = self
            .http
            .clone()
            .map_err(GatewayCallFailure::without_partial)?;

        let queue_ticket = self
            .admission
            .try_reserve_queue()
            .map_err(GatewayCallFailure::without_partial)?;
        let ctx = self.task_context(client, cancel.clone(), dispatched);
        let (tx, rx) = oneshot::channel();
        let _jh = self.runtime.handle().spawn(async move {
            let _ = tx.send(runner::run_complete(ctx, queue_ticket, req).await);
        });
        rx.blocking_recv().unwrap_or_else(|_| {
            Err(GatewayCallFailure::without_partial(
                self.map_lost_terminal(),
            ))
        })
    }

    /// Executes a non-streaming completion call sharing the streaming transport path.
    ///
    /// When `req.retain_raw_body` is `true`, raw bytes are stored solely in
    /// [`CompletionOutcome::raw_body`] to avoid duplicating large responses in
    /// memory.
    ///
    /// Returns [`GatewayError::Protocol`] before admission or I/O if `req.mode`
    /// is not [`DecodeMode::Complete`].
    ///
    /// Must be called from a dedicated worker thread — never from the GPUI UI
    /// thread or any Tokio runtime context.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn complete(
        &self,
        req: GatewayRequest,
        cancel: &CancelToken,
    ) -> Result<CompletionOutcome, GatewayError> {
        self.complete_with_partial(req, cancel, Arc::new(AtomicBool::new(false)))
            .map_err(|f| f.error)
    }

    /// Executes a streaming inference request, delivering all buffered events to
    /// `sink` on the calling thread, preserving any bounded
    /// [`error::PartialStreamSnapshot`] on failure, and signaling `dispatched` strictly
    /// before outbound bytes enter `send_with_deadlines`.
    ///
    /// Must be called from a dedicated worker thread — never from the GPUI UI
    /// thread or any Tokio runtime context.
    pub(crate) fn stream_with_partial<F>(
        &self,
        req: GatewayRequest,
        cancel: &CancelToken,
        dispatched: Arc<AtomicBool>,
        mut sink: F,
    ) -> Result<GatewayOutcome, GatewayCallFailure>
    where
        F: FnMut(&GatewayEvent),
    {
        let (mut event_rx, terminal_rx) =
            self.spawn_stream_raw_with_partial(req, cancel, dispatched)?;
        while let Some((event, ticket)) = event_rx.blocking_recv() {
            sink(&event);
            // Explicitly drop ticket after sink returns (and during unwind on panic).
            drop(ticket);
        }
        drop(event_rx);
        terminal_rx.blocking_recv().unwrap_or_else(|_| {
            Err(GatewayCallFailure::without_partial(
                self.map_lost_terminal(),
            ))
        })
    }

    /// Executes a streaming inference request, delivering all buffered events to
    /// `sink` on the calling thread before returning the terminal outcome.
    ///
    /// Must be called from a dedicated worker thread — never from the GPUI UI
    /// thread or any Tokio runtime context.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn stream<F>(
        &self,
        req: GatewayRequest,
        cancel: &CancelToken,
        sink: F,
    ) -> Result<GatewayOutcome, GatewayError>
    where
        F: FnMut(&GatewayEvent),
    {
        self.stream_with_partial(req, cancel, Arc::new(AtomicBool::new(false)), sink)
            .map_err(|f| f.error)
    }

    /// Spawns a streaming request returning raw bounded event and terminal
    /// receivers carrying a [`error::PartialStreamSnapshot`] on failure.
    ///
    /// Must be called from a dedicated worker thread — never from the GPUI UI
    /// thread or any Tokio runtime context.
    pub(crate) fn spawn_stream_raw_with_partial(
        &self,
        req: GatewayRequest,
        cancel: &CancelToken,
        dispatched: Arc<AtomicBool>,
    ) -> Result<(StreamEventReceiver, StreamTerminalPartialReceiver), GatewayCallFailure> {
        let (terminal_tx, terminal_rx) = oneshot::channel();
        let event_rx = self.spawn_stream_raw_inner(
            req,
            cancel,
            dispatched,
            StreamTerminalSender::Partial(terminal_tx),
        )?;
        Ok((event_rx, terminal_rx))
    }

    /// Spawns a streaming request and returns the raw bounded event and terminal
    /// receivers so callers (and disconnect tests) can drop the event receiver.
    ///
    /// Contracts:
    /// 1. If the runtime shuts down or the task aborts unexpectedly, `terminal_rx`
    ///    resolves to `Err(_)`; callers must map that via [`Self::map_lost_terminal`].
    /// 2. The spawned task does not retain `Arc<GatewayRuntime>`.
    /// 3. Callers must drop each received [`CompositeEventTicket`] promptly as
    ///    events are drained; holding tickets while awaiting further events on
    ///    a saturated stream or aggregate budget will self-deadlock.
    ///
    /// Returns [`GatewayError::Protocol`] before admission or I/O if `req.mode`
    /// is not [`DecodeMode::Stream`].
    ///
    /// Must be called from a dedicated worker thread — never from the GPUI UI
    /// thread or any Tokio runtime context.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn spawn_stream_raw(
        &self,
        req: GatewayRequest,
        cancel: &CancelToken,
    ) -> Result<(StreamEventReceiver, StreamTerminalReceiver), GatewayError> {
        let (terminal_tx, terminal_rx) = oneshot::channel();
        let event_rx = self
            .spawn_stream_raw_inner(
                req,
                cancel,
                Arc::new(AtomicBool::new(false)),
                StreamTerminalSender::Plain(terminal_tx),
            )
            .map_err(|f| f.error)?;
        Ok((event_rx, terminal_rx))
    }

    fn spawn_stream_raw_inner(
        &self,
        req: GatewayRequest,
        cancel: &CancelToken,
        dispatched: Arc<AtomicBool>,
        terminal_tx: StreamTerminalSender,
    ) -> Result<StreamEventReceiver, GatewayCallFailure> {
        self.check_entry()
            .map_err(GatewayCallFailure::without_partial)?;
        Self::validate_inference_request(&req, DecodeMode::Stream)
            .map_err(GatewayCallFailure::without_partial)?;
        let client = self
            .http
            .clone()
            .map_err(GatewayCallFailure::without_partial)?;

        // Reserve queue admission BEFORE allocating the per-stream budget,
        // channels, or spawning a Tokio task.
        let queue_ticket = self
            .admission
            .try_reserve_queue()
            .map_err(GatewayCallFailure::without_partial)?;
        let stream_budget = ByteBudget::new(self.limits.event_byte_budget);
        let (event_tx, event_rx) = mpsc::channel(self.limits.event_channel_capacity);
        let ctx = self.task_context(client, cancel.clone(), dispatched);

        let _jh = self.runtime.handle().spawn(async move {
            let result = runner::run_stream(ctx, queue_ticket, req, stream_budget, &event_tx).await;
            // Ordering invariant (spec §8.2): close the event channel BEFORE
            // sending the terminal result so consumers always drain every event.
            drop(event_tx);
            terminal_tx.send(result);
        });

        Ok(event_rx)
    }

    fn check_entry(&self) -> Result<(), GatewayError> {
        if tokio::runtime::Handle::try_current().is_ok() {
            return Err(GatewayError::ReentrantCall);
        }
        if self.runtime.is_shutdown() {
            return Err(GatewayError::Shutdown);
        }
        if let Some(err) = &self.init_error {
            return Err(err.clone());
        }
        Ok(())
    }

    fn validate_inference_request(
        req: &GatewayRequest,
        expected_mode: DecodeMode,
    ) -> Result<(), GatewayError> {
        if req.mode != expected_mode {
            return Err(match expected_mode {
                DecodeMode::Complete => {
                    GatewayError::protocol("complete() requires DecodeMode::Complete")
                }
                DecodeMode::Stream => {
                    GatewayError::protocol("stream() requires DecodeMode::Stream")
                }
            });
        }
        http::validate_request_endpoint(
            &req.target.base_url,
            req.source_kind,
            req.target.auth_mode,
        )?;
        http::validate_request_endpoint(&req.compiled.url, req.source_kind, req.target.auth_mode)?;
        http::validate_matching_origin(&req.target.base_url, &req.compiled.url)?;
        http::validate_compiled_headers(&req.compiled.headers)?;
        if let Some(d) = req.deadlines.first_byte_timeout {
            limits::validate_timeout("deadlines.first_byte_timeout", d)?;
        }
        if let Some(d) = req.deadlines.idle_timeout {
            limits::validate_timeout("deadlines.idle_timeout", d)?;
        }
        if let Some(d) = req.deadlines.overall_deadline {
            limits::validate_timeout("deadlines.overall_deadline", d)?;
        }
        if expected_mode == DecodeMode::Stream && !req.target.capabilities.streaming {
            return Err(GatewayError::protocol(
                "target model does not support streaming",
            ));
        }
        http::require_credential(&req.credential, req.target.auth_mode)
    }

    /// Distinguishes an unexpected task abort/panic on a healthy runtime from
    /// an actual [`GatewayRuntime`] shutdown.
    pub(crate) fn map_lost_terminal(&self) -> GatewayError {
        if self.runtime.is_shutdown() {
            GatewayError::Shutdown
        } else {
            tracing::error!("gateway task terminated unexpectedly while runtime is still running");
            GatewayError::protocol("gateway task aborted unexpectedly")
        }
    }

    fn task_context(
        &self,
        http: reqwest::Client,
        req_cancel: CancelToken,
        dispatched: Arc<AtomicBool>,
    ) -> runner::TaskContext {
        runner::TaskContext {
            http,
            limits: self.limits.clone(),
            admission: Arc::clone(&self.admission),
            aggregate_budget: Arc::clone(&self.aggregate_budget),
            req_cancel,
            rt_cancel: self.runtime.cancellation_token(),
            dispatched,
        }
    }
}

/// Event emitted over the bounded stream channel during a streaming request.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum GatewayEvent {
    /// Normalized provider stream event decoded from an SSE frame or JSON reply.
    Provider(NormalizedStreamEvent),
}

/// Terminal summary produced by a decoded gateway inference call.
///
/// Streaming callers using `GatewayClient::stream()` MUST buffer any emitted
/// `ToolCallDelta` / `ToolCallComplete` events and verify
/// `outcome.execution_eligibility == ToolExecutionEligibility::Eligible`
/// before dispatching any tool.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct GatewayOutcome {
    /// Normalized terminal finish reason.
    pub(crate) finish_reason: FinishReason,
    /// Merged token usage accounting reported by the provider.
    pub(crate) usage: NormalizedUsage,
    /// Optional provider continuation/response identifier.
    pub(crate) response_id: Option<String>,
    /// Opaque blocks omitted during compilation for cross-provider safety.
    pub(crate) omitted_blocks: Vec<OmittedBlock>,
    /// Total response body bytes received from the transport.
    pub(crate) bytes_received: u64,
    /// Whether tool calls emitted during this response are safe to execute.
    pub(crate) execution_eligibility: crate::gateway::decoder::ToolExecutionEligibility,
}

/// Full normalized result returned by non-streaming `GatewayClient::complete()`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CompletionResult {
    /// Shared terminal metadata (finish reason, usage, response ID, omitted blocks, eligibility).
    pub(crate) outcome: GatewayOutcome,
    /// Authoritative ordered content blocks preserving exact signature ownership.
    pub(crate) blocks: Vec<crate::gateway::accumulate::OutputBlock>,
    /// Concatenated assistant text convenience view.
    pub(crate) text: String,
    /// Concatenated reasoning convenience view.
    pub(crate) reasoning: String,
    /// Completed tool calls in deterministic index order.
    pub(crate) tool_calls: Vec<crate::gateway::accumulate::CompletedToolCall>,
    /// Opaque provider blocks preserved verbatim.
    pub(crate) opaque_blocks: Vec<openagent_protocol::messages::OpaqueBlock>,
    /// Optional refusal text.
    pub(crate) refusal: Option<String>,
}

/// Result of decoding a non-streaming completion body.
#[derive(Clone, Debug, PartialEq)]
#[allow(clippy::large_enum_variant)] // Matches spec signature `DecodedCompletion::Normalized(CompletionResult)`.
pub(crate) enum DecodedCompletion {
    /// Body matched the target wire format and normalized cleanly.
    Normalized(CompletionResult),
    /// Body was valid HTTP 2xx but did not match a recognized completion shape.
    Unrecognized {
        /// Static diagnostic label describing the unrecognized payload shape.
        detail: &'static str,
    },
}

/// Combined outcome of a non-streaming completion call.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CompletionOutcome {
    /// Decoded completion payload (or unrecognized shape marker).
    pub(crate) decoded: DecodedCompletion,
    /// Raw response body retained only when `retain_raw_body` was requested.
    pub(crate) raw_body: Option<Vec<u8>>,
}

/// Result of probing a provider endpoint for reachability and compatibility.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProbeOutcome {
    /// Endpoint responded with a healthy status code.
    Healthy {
        /// HTTP status code observed from the endpoint.
        status: u16,
    },
    /// Endpoint was reachable but reported that the probe is unsupported.
    Unsupported {
        /// HTTP status code observed from the endpoint.
        status: u16,
    },
}
