//! Supervision of the app-owned internal connection gateway.
//!
//! The host launches one child process per managed gateway, verifies its
//! loopback HTTP health, version, and management authentication, and restarts
//! only the child it spawned. External gateway deployments stay operator-owned.

use std::fmt;
use std::future::Future;
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::pin::Pin;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::process::Command;
use tokio::sync::{Mutex, RwLock, oneshot, watch};

use crate::contracts::{
    GatewayLifecycleState, GatewayMode, GatewayStatus, TypedError, TypedErrorCode, sanitize_detail,
};
use crate::platform::supervisor::compute_backoff_duration;

const ENV_BIFROST_MANAGEMENT_URL: &str = "BIFROST_MANAGEMENT_URL";
const ENV_BIFROST_MANAGEMENT_USERNAME: &str = "BIFROST_MANAGEMENT_USERNAME";
const ENV_BIFROST_MANAGEMENT_PASSWORD: &str = "BIFROST_MANAGEMENT_PASSWORD";
const ENV_BIFROST_BASE_URL: &str = "BIFROST_BASE_URL";
const MAX_GATEWAY_RESPONSE_BYTES: usize = 64 * 1024;
const READY_POLL_INTERVAL: Duration = Duration::from_millis(50);
const CHILD_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(3);

/// Secret string whose `Debug` output never exposes the value.
#[derive(Clone, PartialEq, Eq)]
pub struct GatewaySecret(String);

impl GatewaySecret {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub(crate) fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for GatewaySecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[redacted]")
    }
}

/// Launch description for a host-owned gateway child process.
#[derive(Clone)]
pub struct GatewayLaunchConfig {
    pub program: String,
    pub args: Vec<String>,
    pub working_dir: Option<PathBuf>,
    pub env: Vec<(String, GatewaySecret)>,
    pub port: u16,
    pub expected_version: String,
    pub management_username: GatewaySecret,
    pub management_password: GatewaySecret,
    pub startup_timeout: Duration,
    pub health_timeout: Duration,
    pub max_restarts: u32,
    pub base_backoff: Duration,
}

impl fmt::Debug for GatewayLaunchConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GatewayLaunchConfig")
            .field("program", &self.program)
            .field("args", &self.args)
            .field("working_dir", &self.working_dir)
            .field(
                "env_keys",
                &self.env.iter().map(|(key, _)| key).collect::<Vec<_>>(),
            )
            .field("port", &self.port)
            .field("expected_version", &self.expected_version)
            .field("management_username", &self.management_username)
            .field("management_password", &self.management_password)
            .field("startup_timeout", &self.startup_timeout)
            .field("health_timeout", &self.health_timeout)
            .field("max_restarts", &self.max_restarts)
            .field("base_backoff", &self.base_backoff)
            .finish()
    }
}

impl GatewayLaunchConfig {
    pub(crate) fn sidecar_env(&self) -> Vec<(String, String)> {
        vec![
            (
                ENV_BIFROST_MANAGEMENT_URL.to_owned(),
                format!("http://127.0.0.1:{}", self.port),
            ),
            (
                ENV_BIFROST_MANAGEMENT_USERNAME.to_owned(),
                self.management_username.expose().to_owned(),
            ),
            (
                ENV_BIFROST_MANAGEMENT_PASSWORD.to_owned(),
                self.management_password.expose().to_owned(),
            ),
            (
                ENV_BIFROST_BASE_URL.to_owned(),
                format!("http://127.0.0.1:{}/v1", self.port),
            ),
        ]
    }

    fn validate(&self) -> Result<(), TypedError> {
        if self.program.trim().is_empty() {
            return Err(TypedError::new(
                TypedErrorCode::GatewayStartupFailed,
                "Managed gateway program is not configured",
            ));
        }
        if self.port == 0 {
            return Err(TypedError::new(
                TypedErrorCode::GatewayStartupFailed,
                "Managed gateway port must be non-zero",
            ));
        }
        if self.expected_version.trim().is_empty() {
            return Err(TypedError::new(
                TypedErrorCode::GatewayStartupFailed,
                "Managed gateway expected version is not configured",
            ));
        }
        if self.management_username.expose().is_empty()
            || self.management_password.expose().is_empty()
        {
            return Err(TypedError::new(
                TypedErrorCode::GatewayStartupFailed,
                "Managed gateway management credentials are not configured",
            ));
        }
        Ok(())
    }

    fn sensitive_values(&self) -> Vec<String> {
        let mut values: Vec<String> = self
            .env
            .iter()
            .map(|(_, value)| value.expose().to_owned())
            .chain([
                self.management_username.expose().to_owned(),
                self.management_password.expose().to_owned(),
            ])
            .filter(|value| !value.is_empty())
            .collect();
        values.sort_by_key(|value| std::cmp::Reverse(value.len()));
        values.dedup();
        values
    }
}

/// Startup ownership decision for the gateway.
#[derive(Debug)]
pub enum GatewayStartupPlan {
    Managed(GatewayLaunchConfig),
    External,
    Disabled,
    Unavailable(TypedError),
}

impl GatewayStartupPlan {
    /// Resolves whether the app owns the gateway or uses operator-provided settings.
    ///
    /// Slice 1 keeps the no-environment path disabled so the existing external
    /// development flow keeps working until managed artifact resolution lands.
    pub fn resolve_default() -> Self {
        Self::resolve_from_env(&|name| std::env::var(name).ok())
    }

    pub fn resolve_from_env(read_env: &dyn Fn(&str) -> Option<String>) -> Self {
        let read = |name: &str| {
            read_env(name)
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty())
        };
        let base_url = read(ENV_BIFROST_MANAGEMENT_URL);
        let username = read(ENV_BIFROST_MANAGEMENT_USERNAME);
        let password = read(ENV_BIFROST_MANAGEMENT_PASSWORD);
        let present = [base_url.is_some(), username.is_some(), password.is_some()];

        if present.iter().all(|value| *value) {
            return Self::External;
        }
        if present.iter().any(|value| *value) {
            return Self::Unavailable(TypedError::new(
                TypedErrorCode::GatewayNotConfigured,
                format!(
                    "Gateway management environment is incomplete; set {ENV_BIFROST_MANAGEMENT_URL}, {ENV_BIFROST_MANAGEMENT_USERNAME} and {ENV_BIFROST_MANAGEMENT_PASSWORD} together."
                ),
            ));
        }
        Self::Disabled
    }
}

struct ActiveChildHandle {
    stop_tx: oneshot::Sender<()>,
    exited_rx: oneshot::Receiver<()>,
}

struct SupervisorView {
    status: GatewayStatus,
}

struct SupervisorInner {
    config: GatewayLaunchConfig,
    lifecycle_lock: Mutex<()>,
    active_child: Mutex<Option<ActiveChildHandle>>,
    view: RwLock<SupervisorView>,
    status: watch::Sender<GatewayStatus>,
    generation: AtomicU64,
    shutting_down: AtomicBool,
}

/// Owns the managed gateway child and its lifecycle snapshot.
#[derive(Clone)]
pub struct GatewaySupervisor {
    inner: Arc<SupervisorInner>,
}

impl GatewaySupervisor {
    pub fn new(config: GatewayLaunchConfig) -> Self {
        let initial = GatewayStatus {
            mode: GatewayMode::Managed,
            state: GatewayLifecycleState::Stopped,
            port: None,
            version: None,
            restart_count: 0,
            last_error: None,
        };
        let (status, _receiver) = watch::channel(initial.clone());
        Self {
            inner: Arc::new(SupervisorInner {
                config,
                lifecycle_lock: Mutex::new(()),
                active_child: Mutex::new(None),
                view: RwLock::new(SupervisorView { status: initial }),
                status,
                generation: AtomicU64::new(0),
                shutting_down: AtomicBool::new(false),
            }),
        }
    }

    pub fn subscribe(&self) -> watch::Receiver<GatewayStatus> {
        self.inner.status.subscribe()
    }

    pub fn status(&self) -> GatewayStatus {
        self.inner.status.borrow().clone()
    }

    pub async fn start(&self) -> Result<(), TypedError> {
        self.inner.shutting_down.store(false, Ordering::SeqCst);
        let _lock = self.inner.lifecycle_lock.lock().await;
        if self.status().state == GatewayLifecycleState::Running {
            return Ok(());
        }

        let generation = self.inner.generation.fetch_add(1, Ordering::SeqCst) + 1;
        self.update_view(|view| {
            view.status.state = GatewayLifecycleState::Starting;
            view.status.port = None;
            view.status.version = None;
            view.status.restart_count = 0;
            view.status.last_error = None;
        })
        .await;

        let result = self.spawn_and_verify_locked(generation, true).await;
        if let Err(error) = &result {
            self.record_error(error).await;
        }
        result
    }

    pub async fn restart(&self) -> Result<(), TypedError> {
        self.inner.shutting_down.store(false, Ordering::SeqCst);
        let _lock = self.inner.lifecycle_lock.lock().await;
        let generation = self.inner.generation.fetch_add(1, Ordering::SeqCst) + 1;

        self.update_view(|view| {
            view.status.state = GatewayLifecycleState::Restarting;
            view.status.port = None;
            view.status.version = None;
            view.status.last_error = None;
        })
        .await;

        self.stop_active_child_locked().await;
        let result = self.spawn_and_verify_locked(generation, true).await;
        if let Err(error) = &result {
            self.record_error(error).await;
        }
        result
    }

    pub async fn shutdown(&self) -> Result<(), TypedError> {
        self.inner.shutting_down.store(true, Ordering::SeqCst);
        self.inner.generation.fetch_add(1, Ordering::SeqCst);
        let _lock = self.inner.lifecycle_lock.lock().await;

        self.stop_active_child_locked().await;

        self.update_view(|view| {
            view.status.state = GatewayLifecycleState::Stopped;
            view.status.port = None;
            view.status.version = None;
            view.status.last_error = None;
        })
        .await;
        Ok(())
    }

    async fn update_view(&self, apply: impl FnOnce(&mut SupervisorView)) -> GatewayStatus {
        let mut guard = self.inner.view.write().await;
        apply(&mut guard);
        if let Some(error) = guard.status.last_error.as_mut() {
            *error = sanitize_detail(error);
        }
        let snapshot = guard.status.clone();
        drop(guard);
        self.inner.status.send_replace(snapshot.clone());
        snapshot
    }

    async fn record_error(&self, error: &TypedError) {
        let message = error.to_string();
        self.update_view(|view| {
            view.status.state = GatewayLifecycleState::Error;
            view.status.port = None;
            view.status.version = None;
            view.status.last_error = Some(message);
        })
        .await;
    }

    async fn stop_active_child_locked(&self) {
        let handle = {
            let mut guard = self.inner.active_child.lock().await;
            guard.take()
        };
        if let Some(child_handle) = handle {
            let _ = child_handle.stop_tx.send(());
            let _ = tokio::time::timeout(CHILD_SHUTDOWN_TIMEOUT, child_handle.exited_rx).await;
        }
    }

    async fn spawn_and_verify_locked(
        &self,
        child_generation: u64,
        reset_restart_count: bool,
    ) -> Result<(), TypedError> {
        let config = &self.inner.config;
        config.validate()?;

        let probe_listener = TcpListener::bind((Ipv4Addr::LOCALHOST, config.port))
            .await
            .map_err(|_| {
                TypedError::new(
                    TypedErrorCode::GatewayStartupFailed,
                    format!(
                        "Managed gateway port 127.0.0.1:{} is already in use",
                        config.port
                    ),
                )
            })?;
        drop(probe_listener);

        let mut command = Command::new(&config.program);
        command
            .args(&config.args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        // Never inherit the operator's external gateway credentials into an
        // app-owned gateway process; only this launch config supplies them.
        for (key, _) in std::env::vars_os() {
            if let Some(name) = key.to_str()
                && (name.starts_with("BIFROST_") || name.starts_with("OPENAGENT_"))
            {
                command.env_remove(&key);
            }
        }
        for (key, value) in &config.env {
            command.env(key, value.expose());
        }
        if let Some(working_dir) = &config.working_dir {
            command.current_dir(working_dir);
        }

        let mut child = command.spawn().map_err(|error| {
            TypedError::new(
                TypedErrorCode::GatewayStartupFailed,
                format!(
                    "Failed to spawn the managed gateway ({}): {error}",
                    config.program
                ),
            )
        })?;

        let stderr_secrets = config.sensitive_values();
        if let Some(stderr) = child.stderr.take() {
            tokio::spawn(async move {
                let mut reader = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = reader.next_line().await {
                    eprintln!("[gateway] {}", redact_line(&line, &stderr_secrets));
                }
            });
        }

        let deadline = Instant::now() + config.startup_timeout;
        let version = loop {
            if self.inner.shutting_down.load(Ordering::SeqCst)
                || self.inner.generation.load(Ordering::SeqCst) != child_generation
            {
                let _ = child.kill().await;
                let _ = child.wait().await;
                return Err(TypedError::new(
                    TypedErrorCode::GatewayStartupFailed,
                    "Managed gateway startup was cancelled",
                ));
            }

            match child.try_wait() {
                Ok(Some(status)) => {
                    return Err(TypedError::new(
                        TypedErrorCode::GatewayStartupFailed,
                        format!("Managed gateway exited before becoming ready ({status})"),
                    ));
                }
                Ok(None) => {}
                Err(error) => {
                    let _ = child.kill().await;
                    let _ = child.wait().await;
                    return Err(TypedError::new(
                        TypedErrorCode::GatewayStartupFailed,
                        format!("Failed to check managed gateway process state: {error}"),
                    ));
                }
            }

            match probe_gateway(config).await {
                Ok(version) => break version,
                Err(error)
                    if matches!(
                        error.code,
                        TypedErrorCode::GatewayVersionMismatch | TypedErrorCode::GatewayAuthFailed
                    ) =>
                {
                    let _ = child.kill().await;
                    let _ = child.wait().await;
                    return Err(error);
                }
                Err(error) => {
                    if Instant::now() >= deadline {
                        let _ = child.kill().await;
                        let _ = child.wait().await;
                        return Err(TypedError::new(
                            TypedErrorCode::GatewayStartupFailed,
                            format!(
                                "Managed gateway did not become ready within {} ms: {}",
                                config.startup_timeout.as_millis(),
                                error.message
                            ),
                        ));
                    }
                }
            }
            tokio::time::sleep(READY_POLL_INTERVAL).await;
        };

        if self.inner.shutting_down.load(Ordering::SeqCst)
            || self.inner.generation.load(Ordering::SeqCst) != child_generation
        {
            let _ = child.kill().await;
            let _ = child.wait().await;
            return Err(TypedError::new(
                TypedErrorCode::GatewayStartupFailed,
                "Managed gateway startup was cancelled",
            ));
        }

        self.update_view(|view| {
            view.status.state = GatewayLifecycleState::Running;
            view.status.port = Some(config.port);
            view.status.version = Some(version);
            view.status.last_error = None;
            if reset_restart_count {
                view.status.restart_count = 0;
            }
        })
        .await;

        let (stop_tx, mut stop_rx) = oneshot::channel::<()>();
        let (exited_tx, exited_rx) = oneshot::channel::<()>();
        {
            let mut active = self.inner.active_child.lock().await;
            *active = Some(ActiveChildHandle { stop_tx, exited_rx });
        }

        let supervisor = self.clone();
        tokio::spawn(async move {
            let unexpected_exit = tokio::select! {
                status = child.wait() => match status {
                    Ok(status) => Some(format!("Managed gateway exited unexpectedly ({status})")),
                    Err(error) => Some(format!("Managed gateway wait failed: {error}")),
                },
                _ = &mut stop_rx => {
                    let _ = child.kill().await;
                    let _ = child.wait().await;
                    None
                }
            };
            let _ = exited_tx.send(());

            if let Some(reason) = unexpected_exit
                && !supervisor.inner.shutting_down.load(Ordering::SeqCst)
                && supervisor.inner.generation.load(Ordering::SeqCst) == child_generation
            {
                supervisor
                    .recover_from_crash(child_generation, reason)
                    .await;
            }
        });

        Ok(())
    }

    fn recover_from_crash(
        &self,
        mut expected_generation: u64,
        initial_reason: String,
    ) -> Pin<Box<dyn Future<Output = ()> + Send>> {
        let supervisor = self.clone();
        Box::pin(async move {
            let mut last_reason = initial_reason;
            supervisor
                .update_view(|view| {
                    view.status.state = GatewayLifecycleState::Restarting;
                    view.status.port = None;
                    view.status.version = None;
                    view.status.last_error = Some(last_reason.clone());
                })
                .await;

            loop {
                if supervisor.inner.shutting_down.load(Ordering::SeqCst)
                    || supervisor.inner.generation.load(Ordering::SeqCst) != expected_generation
                {
                    return;
                }

                let next_count = supervisor
                    .inner
                    .status
                    .borrow()
                    .restart_count
                    .saturating_add(1);
                if next_count > supervisor.inner.config.max_restarts {
                    break;
                }

                let delay =
                    compute_backoff_duration(next_count, supervisor.inner.config.base_backoff);
                tokio::time::sleep(delay).await;

                let _lock = supervisor.inner.lifecycle_lock.lock().await;
                if supervisor.inner.shutting_down.load(Ordering::SeqCst)
                    || supervisor.inner.generation.load(Ordering::SeqCst) != expected_generation
                {
                    return;
                }

                expected_generation =
                    supervisor.inner.generation.fetch_add(1, Ordering::SeqCst) + 1;

                supervisor
                    .update_view(|view| {
                        view.status.state = GatewayLifecycleState::Restarting;
                        view.status.restart_count = next_count;
                        view.status.port = None;
                        view.status.version = None;
                        view.status.last_error = Some(last_reason.clone());
                    })
                    .await;

                supervisor.stop_active_child_locked().await;
                match supervisor
                    .spawn_and_verify_locked(expected_generation, false)
                    .await
                {
                    Ok(()) => return,
                    Err(error) => last_reason = error.to_string(),
                }
            }

            supervisor
                .update_view(|view| {
                    view.status.state = GatewayLifecycleState::Error;
                    view.status.port = None;
                    view.status.version = None;
                    view.status.last_error = Some(format!("MaxRestartsExceeded: {last_reason}"));
                })
                .await;
        })
    }
}

fn redact_line(line: &str, secrets: &[String]) -> String {
    let mut redacted = line.to_owned();
    for secret in secrets {
        if !secret.is_empty() {
            redacted = redacted.replace(secret, "[redacted]");
        }
    }
    sanitize_detail(&redacted)
}

fn base64_encode(input: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut encoded = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let first = chunk[0];
        let second = chunk.get(1).copied();
        let third = chunk.get(2).copied();
        let first_index = (first >> 2) as usize;
        if let Some(symbol) = ALPHABET.get(first_index) {
            encoded.push(*symbol as char);
        }
        let second_index = (((first & 0x03) << 4) | (second.unwrap_or(0) >> 4)) as usize;
        if let Some(symbol) = ALPHABET.get(second_index) {
            encoded.push(*symbol as char);
        }
        if let Some(second) = second {
            let third_index = (((second & 0x0f) << 2) | (third.unwrap_or(0) >> 6)) as usize;
            if let Some(symbol) = ALPHABET.get(third_index) {
                encoded.push(*symbol as char);
            }
        } else {
            encoded.push('=');
        }
        if let Some(third) = third {
            let fourth_index = (third & 0x3f) as usize;
            if let Some(symbol) = ALPHABET.get(fourth_index) {
                encoded.push(*symbol as char);
            }
        } else {
            encoded.push('=');
        }
    }
    encoded
}

struct GatewayHttpResponse {
    status: u16,
    body: String,
}

async fn http_get(
    port: u16,
    path: &str,
    authorization: Option<&str>,
    timeout_duration: Duration,
) -> Result<GatewayHttpResponse, TypedError> {
    let address = format!("127.0.0.1:{port}");
    let authorization_header = authorization
        .map(|value| format!("Authorization: {value}\r\n"))
        .unwrap_or_default();
    let request = format!(
        "GET {path} HTTP/1.1\r\nHost: {address}\r\n{authorization_header}Accept: application/json\r\nConnection: close\r\n\r\n"
    );

    let raw_response = tokio::time::timeout(timeout_duration, async {
        let mut stream = TcpStream::connect(&address).await.map_err(|error| {
            TypedError::new(
                TypedErrorCode::GatewayUnavailable,
                format!("Failed to connect to managed gateway at {address}: {error}"),
            )
        })?;
        stream
            .write_all(request.as_bytes())
            .await
            .map_err(|error| {
                TypedError::new(
                    TypedErrorCode::GatewayUnavailable,
                    format!("Failed to send managed gateway probe for {path}: {error}"),
                )
            })?;

        let mut buffer = Vec::with_capacity(2048);
        let mut chunk = [0_u8; 4096];
        loop {
            let read = stream.read(&mut chunk).await.map_err(|error| {
                TypedError::new(
                    TypedErrorCode::GatewayUnavailable,
                    format!("Failed to read managed gateway probe for {path}: {error}"),
                )
            })?;
            if read == 0 {
                break;
            }
            if buffer.len().saturating_add(read) > MAX_GATEWAY_RESPONSE_BYTES {
                return Err(TypedError::new(
                    TypedErrorCode::GatewayUnavailable,
                    "Managed gateway response exceeded the probe size limit",
                ));
            }
            buffer.extend_from_slice(chunk.get(..read).unwrap_or(&[]));
        }
        Ok::<Vec<u8>, TypedError>(buffer)
    })
    .await
    .map_err(|_| {
        TypedError::new(
            TypedErrorCode::GatewayUnavailable,
            format!("Timed out waiting for managed gateway probe {path}"),
        )
    })??;

    let response_text = String::from_utf8(raw_response).map_err(|error| {
        TypedError::new(
            TypedErrorCode::GatewayUnavailable,
            format!("Managed gateway returned non-UTF8 response: {error}"),
        )
    })?;
    let (head, body) = response_text
        .split_once("\r\n\r\n")
        .or_else(|| response_text.split_once("\n\n"))
        .ok_or_else(|| {
            TypedError::new(
                TypedErrorCode::GatewayUnavailable,
                "Malformed HTTP response from managed gateway",
            )
        })?;
    let status_line = head.lines().next().unwrap_or("");
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse::<u16>().ok())
        .ok_or_else(|| {
            TypedError::new(
                TypedErrorCode::GatewayUnavailable,
                "Managed gateway response was missing an HTTP status code",
            )
        })?;

    Ok(GatewayHttpResponse {
        status,
        body: body.trim().to_owned(),
    })
}

fn parse_gateway_version(body: &str) -> Result<String, TypedError> {
    let parsed: serde_json::Value = serde_json::from_str(body).map_err(|error| {
        TypedError::new(
            TypedErrorCode::GatewayUnavailable,
            format!("Managed gateway returned invalid version JSON: {error}"),
        )
    })?;
    let version = match &parsed {
        serde_json::Value::String(value) => Some(value.trim()),
        serde_json::Value::Object(map) => map
            .get("version")
            .and_then(serde_json::Value::as_str)
            .map(str::trim),
        _ => None,
    }
    .filter(|value| !value.is_empty())
    .ok_or_else(|| {
        TypedError::new(
            TypedErrorCode::GatewayUnavailable,
            "Managed gateway returned an invalid version payload",
        )
    })?;
    Ok(version.to_owned())
}

async fn probe_gateway(config: &GatewayLaunchConfig) -> Result<String, TypedError> {
    let health = http_get(config.port, "/health", None, config.health_timeout).await?;
    if health.status != 200 {
        return Err(TypedError::new(
            TypedErrorCode::GatewayUnavailable,
            format!(
                "Managed gateway health probe returned HTTP {}",
                health.status
            ),
        ));
    }
    let health_payload: serde_json::Value =
        serde_json::from_str(&health.body).map_err(|error| {
            TypedError::new(
                TypedErrorCode::GatewayUnavailable,
                format!("Managed gateway returned invalid health JSON: {error}"),
            )
        })?;
    if health_payload
        .get("status")
        .and_then(serde_json::Value::as_str)
        != Some("ok")
    {
        return Err(TypedError::new(
            TypedErrorCode::GatewayUnavailable,
            "Managed gateway health probe did not report ok",
        ));
    }

    let version_response =
        http_get(config.port, "/api/version", None, config.health_timeout).await?;
    if version_response.status != 200 {
        return Err(TypedError::new(
            TypedErrorCode::GatewayUnavailable,
            format!(
                "Managed gateway version probe returned HTTP {}",
                version_response.status
            ),
        ));
    }
    let version = parse_gateway_version(&version_response.body)?;
    if version != config.expected_version {
        return Err(TypedError::new(
            TypedErrorCode::GatewayVersionMismatch,
            format!(
                "Managed gateway reported version '{version}', expected '{}'",
                config.expected_version
            ),
        ));
    }

    let credentials = format!(
        "{}:{}",
        config.management_username.expose(),
        config.management_password.expose()
    );
    let authorization = format!("Basic {}", base64_encode(credentials.as_bytes()));
    let providers = http_get(
        config.port,
        "/api/providers",
        Some(&authorization),
        config.health_timeout,
    )
    .await?;
    match providers.status {
        200 => Ok(version),
        401 | 403 => Err(TypedError::new(
            TypedErrorCode::GatewayAuthFailed,
            "Managed gateway rejected the configured management credentials",
        )),
        status => Err(TypedError::new(
            TypedErrorCode::GatewayUnavailable,
            format!("Managed gateway management probe returned HTTP {status}"),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::{base64_encode, parse_gateway_version, redact_line};

    #[test]
    fn base64_encodes_basic_credentials() {
        assert_eq!(base64_encode(b"admin:secret"), "YWRtaW46c2VjcmV0");
        assert_eq!(base64_encode(b"a"), "YQ==");
        assert_eq!(base64_encode(b"ab"), "YWI=");
    }

    #[test]
    fn parses_supported_version_payload_shapes() {
        assert_eq!(
            parse_gateway_version(r#""v2.6.0""#).expect("string version"),
            "v2.6.0"
        );
        assert_eq!(
            parse_gateway_version(r#"{"version":"v2.6.0"}"#).expect("object version"),
            "v2.6.0"
        );
    }

    #[test]
    fn redacts_known_secret_values() {
        let line = "startup password=super-secret-value token=other-secret-value";
        let redacted = redact_line(
            line,
            &[
                "super-secret-value".to_owned(),
                "other-secret-value".to_owned(),
            ],
        );
        assert!(!redacted.contains("super-secret-value"));
        assert!(!redacted.contains("other-secret-value"));
    }
}
