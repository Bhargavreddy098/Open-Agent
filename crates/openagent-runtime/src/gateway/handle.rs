//! Public runtime handle, read-only cancellation observer, and policy-epoch gate.
//!
//! Total lock order (strictly outermost to innermost):
//! `OpenAgentShell` (UI) -> `RunBudgetLedger` -> `RunRecoveryBudget` ->
//! `RunEventBridge` -> `SqliteWriterHandle` -> `StoreWriter` ->
//! `GatewayRuntime::stopped_mu` -> `GatewayRuntime::inner` ->
//! `McpConnectionPool::slots` -> per-server `McpSlot` ->
//! `PolicyEpochGate` (pure-memory leaf lock) -> `CancelToken::waiters`.

use super::client::{CancelToken, GatewayClient, GatewayError, GatewayLimits, GatewayRuntime};
use openagent_protocol::policy::PolicyGeneration;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

/// Selects which execution stack a turn uses (snapshotted once per run).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionMode {
    /// Legacy execution stack (default until Phase 4 cutover gates pass).
    #[default]
    Legacy,
    /// Unified async gateway execution stack.
    Unified,
}

/// Validated public subset of internal gateway resource and timeout limits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GatewayRuntimeLimits {
    /// Maximum number of concurrent in-flight HTTP requests.
    pub max_concurrent_requests: usize,
    /// Maximum number of requests waiting for an admission permit.
    pub max_queued_requests: usize,
    /// Maximum wait for an admission permit.
    pub admission_timeout: Duration,
    /// TCP/TLS connect timeout (clamped internally to `5s..=30s`).
    pub connect_timeout: Duration,
    /// Maximum wait for the first response byte.
    pub first_byte_timeout: Duration,
    /// Maximum silence between streaming response chunks.
    pub idle_timeout: Duration,
    /// Default grace period for draining active work during shutdown.
    pub shutdown_timeout: Duration,
}
impl Default for GatewayRuntimeLimits {
    fn default() -> Self {
        let d = GatewayLimits::default();
        Self {
            max_concurrent_requests: d.max_concurrent_requests,
            max_queued_requests: d.max_queued_requests,
            admission_timeout: d.admission_timeout,
            connect_timeout: d.connect_timeout,
            first_byte_timeout: d.first_byte_timeout,
            idle_timeout: d.idle_timeout,
            shutdown_timeout: d.shutdown_timeout,
        }
    }
}
impl GatewayRuntimeLimits {
    fn to_gateway_limits(&self) -> Result<GatewayLimits, GatewayPublicError> {
        let limits = GatewayLimits {
            max_concurrent_requests: self.max_concurrent_requests,
            max_queued_requests: self.max_queued_requests,
            admission_timeout: self.admission_timeout,
            connect_timeout: self.connect_timeout,
            first_byte_timeout: self.first_byte_timeout,
            idle_timeout: self.idle_timeout,
            shutdown_timeout: self.shutdown_timeout,
            ..GatewayLimits::default()
        };
        limits
            .validate()
            .map_err(|e| GatewayPublicError::InvalidConfig {
                message: e.to_string(),
            })?;
        Ok(limits)
    }
}

/// Public, transport-agnostic error returned by gateway facade operations.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GatewayPublicError {
    /// Validation failure detail.
    InvalidConfig {
        /// Validation failure message.
        message: String,
    },
    /// Admission queue rejected the request due to saturation.
    Overloaded {
        /// Overload detail.
        message: String,
    },
    /// Upstream rejected credentials or authorization.
    Unauthorized {
        /// Redacted authorization failure detail.
        message: String,
    },
    /// Caller cancelled the operation.
    Cancelled,
    /// Runtime is shutting down or already stopped.
    Shutdown,
    /// Operation was invoked reentrantly from the gateway runtime thread.
    ReentrantCall,
    /// Request exceeded a stage deadline.
    Timeout {
        /// Lifecycle stage that timed out.
        stage: String,
    },
    /// Upstream returned an error status or inline failure.
    Upstream {
        /// Optional HTTP status code.
        status: Option<u16>,
        /// Redacted upstream error detail.
        message: String,
        /// Optional parsed server `Retry-After` delay.
        retry_after: Option<Duration>,
    },
    /// Wire protocol or framing violation.
    Protocol {
        /// Redacted protocol error detail.
        message: String,
    },
    /// Network or streaming transport failure.
    Transport {
        /// Redacted transport error detail.
        message: String,
    },
}

impl fmt::Display for GatewayPublicError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidConfig { message } => write!(f, "invalid gateway config: {message}"),
            Self::Overloaded { message } => write!(f, "gateway overloaded: {message}"),
            Self::Unauthorized { message } => write!(f, "gateway unauthorized: {message}"),
            Self::Cancelled => f.write_str("gateway operation cancelled"),
            Self::Shutdown => f.write_str("gateway runtime shutting down"),
            Self::ReentrantCall => f.write_str("reentrant call on gateway runtime thread"),
            Self::Timeout { stage } => write!(f, "gateway timeout at stage {stage}"),
            Self::Upstream {
                status, message, ..
            } => match status {
                Some(code) => write!(f, "gateway upstream HTTP {code}: {message}"),
                None => write!(f, "gateway upstream error: {message}"),
            },
            Self::Protocol { message } => write!(f, "gateway protocol error: {message}"),
            Self::Transport { message } => write!(f, "gateway transport error: {message}"),
        }
    }
}

impl std::error::Error for GatewayPublicError {}

/// Startup configuration for [`GatewayRuntimeHandle`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GatewayRuntimeConfig {
    /// Resource and timeout limits for the managed runtime.
    pub limits: GatewayRuntimeLimits,
    /// Execution mode snapshot for runs hosted on this runtime handle.
    pub execution_mode: ExecutionMode,
}

pub(crate) struct GatewayRuntimeInner {
    pub(crate) runtime: Arc<GatewayRuntime>,
    #[allow(dead_code)] // Consumed by unified execution slices starting in Task 4.8.
    pub(crate) client: Arc<GatewayClient>,
    pub(crate) execution_mode: ExecutionMode,
}

/// Public handle owning the isolated async gateway runtime and pooled client.
#[derive(Clone)]
pub struct GatewayRuntimeHandle {
    pub(crate) inner: Arc<GatewayRuntimeInner>,
}

impl fmt::Debug for GatewayRuntimeHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GatewayRuntimeHandle")
            .field("execution_mode", &self.inner.execution_mode)
            .field("shutdown", &self.inner.runtime.is_shutdown())
            .finish()
    }
}

impl GatewayRuntimeHandle {
    /// Starts the isolated gateway runtime and constructs its pooled client.
    ///
    /// # Errors
    /// Returns [`GatewayPublicError::InvalidConfig`] when `config.limits` is invalid,
    /// or [`GatewayPublicError::Protocol`] if runtime startup fails.
    #[allow(clippy::needless_pass_by_value)] // Matches spec §3 `start(config: GatewayRuntimeConfig)` signature.
    pub fn start(config: GatewayRuntimeConfig) -> Result<Self, GatewayPublicError> {
        let limits = config.limits.to_gateway_limits()?;
        let runtime = GatewayRuntime::new().map_err(|err| match err {
            GatewayError::Protocol(msg) => GatewayPublicError::Protocol {
                message: msg.to_string(),
            },
            other => GatewayPublicError::Transport {
                message: other.to_string(),
            },
        })?;
        let client = GatewayClient::new(Arc::clone(&runtime), limits);
        if let Err(err) = client.init_status() {
            let _ = runtime.shutdown(Duration::from_secs(1));
            return Err(map_gateway_error(err));
        }
        Ok(Self {
            inner: Arc::new(GatewayRuntimeInner {
                runtime,
                client,
                execution_mode: config.execution_mode,
            }),
        })
    }

    /// Returns the execution mode configured on this runtime handle.
    #[must_use]
    pub fn execution_mode(&self) -> ExecutionMode {
        self.inner.execution_mode
    }

    /// Allocates a fresh per-request cancellation handle.
    #[must_use]
    pub fn new_cancel_handle(&self) -> CancelHandle {
        CancelHandle::new()
    }

    /// Signals runtime shutdown using non-unwinding cancel and joins up to `timeout`.
    /// Idempotent; returns `false` on timeout or when called from the runtime thread.
    #[must_use]
    pub fn shutdown(&self, timeout: Duration) -> bool {
        self.inner.runtime.shutdown(timeout)
    }
}

fn map_gateway_error(err: GatewayError) -> GatewayPublicError {
    match err {
        GatewayError::Protocol(msg) => GatewayPublicError::Protocol {
            message: msg.to_string(),
        },
        GatewayError::Overloaded { .. } => GatewayPublicError::Overloaded {
            message: err.to_string(),
        },
        GatewayError::Cancelled => GatewayPublicError::Cancelled,
        GatewayError::Shutdown => GatewayPublicError::Shutdown,
        GatewayError::ReentrantCall => GatewayPublicError::ReentrantCall,
        other => GatewayPublicError::Transport {
            message: other.to_string(),
        },
    }
}

/// Read-only cancellation observer with zero mutation capability.
#[derive(Clone)]
pub struct CancelObserver {
    flag: Arc<AtomicBool>,
}

impl CancelObserver {
    /// Returns `true` if cancellation has been requested on the paired handle.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::Acquire)
    }
}

/// Public single-token cancellation handle backing a request or turn.
#[derive(Clone, Default)]
pub struct CancelHandle {
    token: CancelToken,
}

impl CancelHandle {
    /// Creates an uncancelled handle.
    #[must_use]
    pub fn new() -> Self {
        Self {
            token: CancelToken::new(),
        }
    }

    /// Marks the handle cancelled and wakes all registered waiters.
    pub fn cancel(&self) {
        self.token.cancel();
    }

    /// Marks the handle cancelled, waking all waiters without unwinding on waker panic.
    pub fn cancel_no_unwind(&self) {
        self.token.cancel_no_unwind();
    }

    /// Returns `true` if cancellation has been requested.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.token.is_cancelled()
    }

    /// Returns a read-only observer sharing this handle's cancellation state.
    #[must_use]
    pub fn observer(&self) -> CancelObserver {
        CancelObserver {
            flag: self.token.observer_flag(),
        }
    }

    #[allow(dead_code)] // Legacy bridge for ProcessService::run until Phase 6.
    pub(crate) fn legacy_flag_ref(&self) -> &AtomicBool {
        self.token.raw_flag_ref()
    }

    #[allow(dead_code)] // Consumed by unified execution slices starting in Task 4.8.
    pub(crate) fn token(&self) -> &CancelToken {
        &self.token
    }
}

struct PolicyEpochState {
    live_generation: PolicyGeneration,
    next_id: u64,
    tokens: HashMap<u64, CancelToken>,
}

/// Pure-memory policy-epoch gate coordinating generation bumps with in-flight cancel.
#[derive(Clone)]
pub struct PolicyEpochHandle {
    gate: Arc<Mutex<PolicyEpochState>>,
}

impl PolicyEpochHandle {
    /// Creates a policy-epoch gate initialized at `initial`.
    #[must_use]
    pub fn new(initial: PolicyGeneration) -> Self {
        Self {
            gate: Arc::new(Mutex::new(PolicyEpochState {
                live_generation: initial,
                next_id: 0,
                tokens: HashMap::new(),
            })),
        }
    }

    /// Returns the currently live policy generation.
    #[must_use]
    pub fn live_generation(&self) -> PolicyGeneration {
        self.gate
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .live_generation
    }

    /// Atomically advances the generation, drains registered tokens, releases
    /// the gate lock, and calls `cancel_no_unwind` on each drained token.
    #[must_use]
    pub fn bump_and_cancel_all(&self) -> PolicyGeneration {
        let (next, drained): (PolicyGeneration, Vec<CancelToken>) = {
            let mut state = self.gate.lock().unwrap_or_else(PoisonError::into_inner);
            state.live_generation = state.live_generation.next();
            let tokens = state.tokens.drain().map(|(_, tok)| tok).collect();
            (state.live_generation, tokens)
        };
        for token in drained {
            token.cancel_no_unwind();
        }
        next
    }

    #[allow(dead_code)] // Consumed by policy-revocation dispatch checks in later Phase 4 slices.
    pub(crate) fn register_if_current(
        &self,
        pinned: PolicyGeneration,
        token: CancelToken,
    ) -> Result<u64, PolicyGeneration> {
        let mut state = self.gate.lock().unwrap_or_else(PoisonError::into_inner);
        if state.live_generation != pinned || token.is_cancelled() {
            return Err(state.live_generation);
        }
        let id = state.next_id;
        state.next_id = state.next_id.wrapping_add(1);
        state.tokens.insert(id, token);
        Ok(id)
    }

    #[allow(dead_code)] // Paired with `register_if_current`.
    pub(crate) fn unregister(&self, id: u64) {
        self.gate
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .tokens
            .remove(&id);
    }
}

#[cfg(test)]
#[path = "handle_tests.rs"]
mod tests;
