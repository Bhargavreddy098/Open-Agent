//! Public runtime handle, read-only cancellation observer, and policy-epoch gate.
//!
//! Total lock order (strictly outermost to innermost):
//! `OpenAgentShell` (UI) -> `RunBudgetLedger` -> `RunRecoveryBudget` ->
//! `RunEventBridge` -> `SqliteWriterHandle` -> `StoreWriter` ->
//! `GatewayRuntime::stopped_mu` -> `GatewayRuntime::inner` ->
//! `McpConnectionPool::slots` -> per-server `McpSlot` ->
//! `PolicyEpochGate` (pure-memory leaf lock) -> `CancelToken::waiters`.

use super::client::{
    CancelToken, Credential, DiscoveryRequest, GatewayClient, GatewayError, GatewayLimits,
    GatewayRuntime, ProbeOutcome,
};
use super::discovery::{discovery_endpoint, readiness_endpoint};
use super::router::parse_retry_after;
use openagent_protocol::messages::ApiKind;
use openagent_protocol::policy::PolicyGeneration;
use openagent_protocol::{
    AuthHeaderMode, BearerToken, ModelConfig, ProviderId, ProviderSourceKind,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

/// Environment variable used to override [`ExecutionMode`] (set to `"legacy"`
/// for explicit rollback; unset or `"unified"` selects [`ExecutionMode::Unified`]).
pub const EXECUTION_MODE_ENV: &str = "OPENAGENT_EXECUTION_MODE";

/// Selects which execution stack a turn uses (snapshotted once per run).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionMode {
    /// Legacy execution stack (retained for explicit rollback until Phase 6).
    Legacy,
    /// Unified async gateway execution stack (default after Phase 4 cutover).
    #[default]
    Unified,
}

impl ExecutionMode {
    /// Parses an optional environment-variable value into [`ExecutionMode`].
    ///
    /// Returns [`Self::Legacy`] only when `raw` matches `"legacy"` (ASCII
    /// case-insensitive after trimming) for explicit rollback; unset,
    /// `"unified"`, and unrecognized values select [`Self::default()`] (`Unified`).
    #[must_use]
    pub fn from_env_value(raw: Option<&str>) -> Self {
        match raw.map(str::trim) {
            Some(val) if val.eq_ignore_ascii_case("legacy") => Self::Legacy,
            Some(val) if val.eq_ignore_ascii_case("unified") => Self::Unified,
            _ => Self::default(),
        }
    }

    /// Reads [`EXECUTION_MODE_ENV`] from the current process environment.
    #[must_use]
    pub fn from_env() -> Self {
        let val = std::env::var(EXECUTION_MODE_ENV).ok();
        Self::from_env_value(val.as_deref())
    }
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

/// Result of probing a provider liveness or readiness endpoint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProbeStatus {
    /// Whether the probed endpoint reported availability/health.
    pub available: bool,
    /// HTTP status code observed, if a response was received.
    pub status_code: Option<u16>,
    /// Optional secret-free diagnostic or availability message.
    pub message: Option<String>,
}

/// Request parameters for probing a provider's unauthenticated D7 liveness endpoint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LivenessRequest {
    /// Provider ownership/source classification.
    pub source_kind: ProviderSourceKind,
    /// Provider base URL before normalization.
    pub base_url: String,
}

/// Request parameters for probing a `ManagedBackend` D7 readiness endpoint.
#[derive(Clone, PartialEq, Eq)]
pub struct ReadinessRequest {
    /// Provider ownership/source classification.
    pub source_kind: ProviderSourceKind,
    /// Provider base URL before normalization.
    pub base_url: String,
    /// Authentication header mode (`Bearer` for `ManagedBackend`).
    pub auth_mode: AuthHeaderMode,
    /// Optional Bearer token for `/v1/health`.
    pub api_key: Option<BearerToken>,
}

impl fmt::Debug for ReadinessRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ReadinessRequest")
            .field("source_kind", &self.source_kind)
            .field("base_url", &self.base_url)
            .field("auth_mode", &self.auth_mode)
            .field("api_key", &self.api_key.as_ref().map(|_| "***"))
            .finish()
    }
}

/// Request parameters for discovering models through [`GatewayRuntimeHandle`].
#[derive(Clone, PartialEq, Eq)]
pub struct DiscoverModelsRequest {
    /// Stable provider identifier threaded onto discovered [`ModelConfig`] rows.
    pub provider_id: ProviderId,
    /// Provider display name threaded onto discovered [`ModelConfig`] rows and spans.
    pub provider_name: String,
    /// Provider ownership/source classification.
    pub source_kind: ProviderSourceKind,
    /// Wire API family used to select the discovery endpoint and decoder.
    pub api_kind: ApiKind,
    /// Provider base URL before normalization.
    pub base_url: String,
    /// Authentication header mode for discovery.
    pub auth_mode: AuthHeaderMode,
    /// Optional Bearer/API token (`None` for keyless local providers).
    pub api_key: Option<BearerToken>,
}

impl fmt::Debug for DiscoverModelsRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DiscoverModelsRequest")
            .field("provider_id", &self.provider_id)
            .field("provider_name", &self.provider_name)
            .field("source_kind", &self.source_kind)
            .field("api_kind", &self.api_kind)
            .field("base_url", &self.base_url)
            .field("auth_mode", &self.auth_mode)
            .field("api_key", &self.api_key.as_ref().map(|_| "***"))
            .finish()
    }
}

pub(crate) struct GatewayRuntimeInner {
    pub(crate) runtime: Arc<GatewayRuntime>,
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

    /// Probes the unauthenticated D7 liveness endpoint (`{root}/health` or `{origin}/healthz`).
    ///
    /// # Errors
    /// Returns a redacted [`GatewayPublicError`] on invalid configuration, redirects, or transport failure.
    pub fn probe_provider_liveness(
        &self,
        req: LivenessRequest,
        cancel: &CancelHandle,
    ) -> Result<ProbeStatus, GatewayPublicError> {
        let probe_req = DiscoveryRequest {
            provider_id: ProviderId::new("liveness"),
            provider_name: "liveness".to_owned(),
            source_kind: req.source_kind,
            api_kind: ApiKind::OpenAiChatCompletions,
            base_url: req.base_url,
            auth_mode: AuthHeaderMode::None,
            credential: Credential::None,
            max_body_bytes: None,
        };
        match self.inner.client.probe(probe_req, cancel.token()) {
            Ok(ProbeOutcome::Healthy { status }) => Ok(ProbeStatus {
                available: true,
                status_code: Some(status),
                message: None,
            }),
            Ok(ProbeOutcome::Unsupported { status }) => Ok(ProbeStatus {
                available: status == 0,
                status_code: (status != 0).then_some(status),
                message: (status != 0).then(|| format!("HTTP {status}")),
            }),
            Err(err) => Err(map_gateway_error(err)),
        }
    }

    /// Probes the D7 readiness endpoint (`{origin}/v1/health` on `ManagedBackend`).
    ///
    /// # Errors
    /// Rejects `SelfHostedGateway` with [`GatewayPublicError::InvalidConfig`], and returns redacted
    /// errors on unauthorized, redirect, or transport failure.
    pub fn probe_provider_readiness(
        &self,
        req: ReadinessRequest,
        cancel: &CancelHandle,
    ) -> Result<ProbeStatus, GatewayPublicError> {
        if let Err(err) = readiness_endpoint(req.source_kind, &req.base_url) {
            return Err(GatewayPublicError::InvalidConfig {
                message: err.to_string(),
            });
        }
        let credential = match req.api_key {
            Some(token) if !token.expose_secret().trim().is_empty() => Credential::Key(token),
            _ => Credential::None,
        };
        self.inner
            .client
            .probe_readiness(
                req.source_kind,
                &req.base_url,
                req.auth_mode,
                credential,
                cancel.token(),
            )
            .map_err(map_gateway_error)
    }

    /// Discovers models from a provider using its native endpoint and optional credentials.
    ///
    /// # Errors
    /// Returns a redacted [`GatewayPublicError`] on validation, auth, HTTP, or decode failures.
    pub fn discover_models(
        &self,
        req: DiscoverModelsRequest,
        cancel: &CancelHandle,
    ) -> Result<Vec<ModelConfig>, GatewayPublicError> {
        let credential = match req.api_key {
            Some(token) if !token.expose_secret().trim().is_empty() => Credential::Key(token),
            _ => Credential::None,
        };
        let auth_mode = if matches!(credential, Credential::None)
            && req.auth_mode == AuthHeaderMode::Bearer
            && crate::agent::is_loopback_endpoint(&req.base_url)
        {
            AuthHeaderMode::None
        } else {
            req.auth_mode
        };
        let (endpoint_url, _) = discovery_endpoint(&req.base_url, req.api_kind);
        let span = tracing::info_span!(
            "provider_discovery",
            provider_id = %req.provider_id.as_str(),
            provider = %req.provider_name,
            api_kind = %req.api_kind.as_str(),
            endpoint = %endpoint_url
        );
        let _guard = span.enter();
        let disc_req = DiscoveryRequest {
            provider_id: req.provider_id,
            provider_name: req.provider_name,
            source_kind: req.source_kind,
            api_kind: req.api_kind,
            base_url: req.base_url,
            auth_mode,
            credential,
            max_body_bytes: None,
        };
        self.inner
            .client
            .discover(disc_req, cancel.token())
            .map_err(map_gateway_error)
    }
}

/// Validates compiled outbound HTTP headers against the credential and framing
/// header denylists (`I5` / `D5` pre-I/O security boundary).
///
/// # Errors
/// Returns [`GatewayPublicError::Unauthorized`] for credential headers or
/// [`GatewayPublicError::Protocol`] for malformed names or framing headers.
pub fn validate_compiled_headers(headers: &[(String, String)]) -> Result<(), GatewayPublicError> {
    super::client::http::validate_compiled_headers(headers).map_err(map_gateway_error)
}

/// Resolves an authentication header fail-closed from a raw wire mode string.
///
/// Never downgrades unknown or future `#[non_exhaustive]` modes to `Bearer`.
///
/// # Errors
/// Returns [`GatewayPublicError::InvalidConfig`] when `raw_mode` is unsupported.
pub fn resolve_auth_header_for_mode(
    raw_mode: &str,
    key: &str,
) -> Result<Option<(&'static str, String)>, GatewayPublicError> {
    crate::agent::auth_header_for_mode_str(raw_mode, key).map_err(|err| {
        GatewayPublicError::InvalidConfig {
            message: err.to_string(),
        }
    })
}

fn map_gateway_error(err: GatewayError) -> GatewayPublicError {
    match err {
        GatewayError::Endpoint(msg) => GatewayPublicError::InvalidConfig {
            message: msg.to_string(),
        },
        GatewayError::Credential(msg) => GatewayPublicError::Unauthorized {
            message: msg.to_string(),
        },
        GatewayError::Protocol(msg) | GatewayError::SecretBlocked(msg) => {
            GatewayPublicError::Protocol {
                message: msg.to_string(),
            }
        }
        GatewayError::Redirect(code) => GatewayPublicError::Protocol {
            message: format!("HTTP redirect {code} rejected"),
        },
        GatewayError::Overloaded { .. } => GatewayPublicError::Overloaded {
            message: err.to_string(),
        },
        GatewayError::Timeout(stage) => GatewayPublicError::Timeout {
            stage: stage.to_string(),
        },
        GatewayError::Status {
            code,
            excerpt,
            retry_after_raw,
        } => {
            let status = code.as_u16();
            if status == 401 || status == 403 {
                GatewayPublicError::Unauthorized {
                    message: excerpt.to_string(),
                }
            } else {
                let retry_after = retry_after_raw
                    .as_deref()
                    .and_then(|raw| parse_retry_after(Some(raw)));
                GatewayPublicError::Upstream {
                    status: Some(status),
                    message: excerpt.to_string(),
                    retry_after,
                }
            }
        }
        GatewayError::Cancelled => GatewayPublicError::Cancelled,
        GatewayError::Shutdown => GatewayPublicError::Shutdown,
        GatewayError::ReentrantCall => GatewayPublicError::ReentrantCall,
        GatewayError::Connect(msg) | GatewayError::Stream(msg) => GatewayPublicError::Transport {
            message: msg.to_string(),
        },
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

    pub(crate) fn unregister(&self, id: u64) {
        self.gate
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .tokens
            .remove(&id);
    }
}

/// Cancellation-safe RAII guard keeping a [`CancelToken`] registered in a
/// [`PolicyEpochHandle`] for the duration of an in-flight dispatch.
pub(crate) struct PolicyEpochRegistrationGuard {
    epoch: PolicyEpochHandle,
    id: u64,
}

impl PolicyEpochRegistrationGuard {
    /// Atomically verifies `epoch.live_generation() == pinned && !token.is_cancelled()`
    /// and registers `token`. Returns `Err(live_gen)` when revoked or already cancelled.
    pub(crate) fn try_register(
        epoch: &PolicyEpochHandle,
        pinned: PolicyGeneration,
        token: CancelToken,
    ) -> Result<Self, PolicyGeneration> {
        let id = epoch.register_if_current(pinned, token)?;
        Ok(Self {
            epoch: epoch.clone(),
            id,
        })
    }
}

impl Drop for PolicyEpochRegistrationGuard {
    fn drop(&mut self) {
        self.epoch.unregister(self.id);
    }
}

#[cfg(test)]
#[path = "handle_tests.rs"]
mod tests;
