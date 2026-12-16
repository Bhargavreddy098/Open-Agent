//! Supervision of the app-owned internal connection gateway.
//!
//! Managed production deployments run a digest-pinned Bifrost container owned
//! by `container.rs`; the legacy child-process supervisor remains for tests and
//! development fixtures. External gateway deployments stay operator-owned.

pub mod artifact;
pub mod container;
pub mod http;
pub mod state;

use std::fmt;
use std::future::Future;
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::pin::Pin;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::net::TcpListener;
use tokio::process::Command;
use tokio::sync::{Mutex, RwLock, oneshot, watch};

use crate::contracts::{
    GatewayLifecycleState, GatewayMode, GatewayStatus, TypedError, TypedErrorCode, sanitize_detail,
};
use crate::platform::gateway::container::ContainerGatewayConfig;
use crate::platform::gateway::http::probe_gateway_ready;
use crate::platform::gateway::state::OsKeyringGatewaySecretStore;
use crate::platform::supervisor::compute_backoff_duration;

const ENV_BIFROST_MANAGEMENT_URL: &str = "BIFROST_MANAGEMENT_URL";
const ENV_BIFROST_MANAGEMENT_USERNAME: &str = "BIFROST_MANAGEMENT_USERNAME";
const ENV_BIFROST_MANAGEMENT_PASSWORD: &str = "BIFROST_MANAGEMENT_PASSWORD";
const ENV_BIFROST_BASE_URL: &str = "BIFROST_BASE_URL";
const ENV_GATEWAY_MODE: &str = "OPENAGENT_GATEWAY_MODE";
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
    ManagedContainer(Box<ContainerGatewayConfig>),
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
        let read_env = |name: &str| std::env::var(name).ok();
        let exe = match std::env::current_exe() {
            Ok(exe) => exe,
            Err(error) => {
                return Self::Unavailable(TypedError::new(
                    TypedErrorCode::GatewayStartupFailed,
                    format!("Failed to resolve the current executable for gateway setup: {error}"),
                ));
            }
        };
        let search_paths: Vec<PathBuf> = std::env::var_os("PATH")
            .map(|value| std::env::split_paths(&value).collect())
            .unwrap_or_default();
        Self::resolve_for(
            &exe,
            &read_env,
            &search_paths,
            Arc::new(OsKeyringGatewaySecretStore::new()),
        )
    }

    /// Resolves the gateway mode with injected environment and executable paths.
    ///
    /// Managed deployment is the default and ignores inherited `BIFROST_*`
    /// development variables. External mode requires explicit opt-in through
    /// `OPENAGENT_GATEWAY_MODE=external` plus complete management credentials.
    pub fn resolve_for(
        exe: &std::path::Path,
        read_env: &dyn Fn(&str) -> Option<String>,
        search_paths: &[PathBuf],
        secret_store: Arc<dyn crate::platform::gateway::state::GatewaySecretStore>,
    ) -> Self {
        let mode = read_env(ENV_GATEWAY_MODE)
            .map(|value| value.trim().to_ascii_lowercase())
            .filter(|value| !value.is_empty());
        match mode.as_deref() {
            Some("external") => Self::resolve_from_env(read_env),
            Some("managed") | None => match ContainerGatewayConfig::resolve_default(
                exe,
                read_env,
                search_paths,
                secret_store,
            ) {
                Ok(config) => Self::ManagedContainer(Box::new(config)),
                Err(error) => Self::Unavailable(error),
            },
            Some(other) => Self::Unavailable(TypedError::new(
                TypedErrorCode::GatewayNotConfigured,
                format!("{ENV_GATEWAY_MODE} must be 'managed' or 'external'; received '{other}'"),
            )),
        }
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
struct ProcessSupervisor {
    inner: Arc<SupervisorInner>,
}

impl ProcessSupervisor {
    fn new(config: GatewayLaunchConfig) -> Self {
        let initial = GatewayStatus {
            mode: GatewayMode::Managed,
            state: GatewayLifecycleState::Stopped,
            port: None,
            version: None,
            inference_ready: false,
            gateway_id: None,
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

        if !self.stop_active_child_locked().await {
            let error = TypedError::new(
                TypedErrorCode::GatewayCleanupPending,
                "Timed out waiting for the managed gateway child to exit during restart",
            );
            self.record_error(&error).await;
            return Err(error);
        }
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

        let confirmed = self.stop_active_child_locked().await;
        if !confirmed {
            let error = TypedError::new(
                TypedErrorCode::GatewayCleanupPending,
                "Timed out waiting for the managed gateway child to exit",
            );
            self.record_error(&error).await;
            return Err(error);
        }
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
        if guard.status.state != GatewayLifecycleState::Running {
            guard.status.inference_ready = false;
        }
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
        let state = if error.code == TypedErrorCode::GatewayCleanupPending {
            GatewayLifecycleState::CleanupPending
        } else {
            GatewayLifecycleState::Error
        };
        self.update_view(|view| {
            view.status.state = state;
            view.status.port = None;
            view.status.version = None;
            view.status.last_error = Some(message);
        })
        .await;
    }

    async fn stop_active_child_locked(&self) -> bool {
        let handle = {
            let mut guard = self.inner.active_child.lock().await;
            guard.take()
        };
        if let Some(child_handle) = handle {
            let _ = child_handle.stop_tx.send(());
            return tokio::time::timeout(CHILD_SHUTDOWN_TIMEOUT, child_handle.exited_rx)
                .await
                .is_ok();
        }
        true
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

            match probe_gateway_ready(
                config.port,
                &config.management_username,
                &config.management_password,
                &config.expected_version,
                config.health_timeout,
            )
            .await
            {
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
            view.status.inference_ready = true;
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

                let _ = supervisor.stop_active_child_locked().await;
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

#[derive(Clone)]
enum GatewaySupervisorInner {
    Process(ProcessSupervisor),
    Container(Arc<container::ContainerSupervisor>),
}

/// Public facade over the process and container managed gateway supervisors.
#[derive(Clone)]
pub struct GatewaySupervisor {
    inner: GatewaySupervisorInner,
}

impl GatewaySupervisor {
    pub fn new(config: GatewayLaunchConfig) -> Self {
        Self {
            inner: GatewaySupervisorInner::Process(ProcessSupervisor::new(config)),
        }
    }

    pub fn new_container(config: ContainerGatewayConfig) -> Self {
        Self {
            inner: GatewaySupervisorInner::Container(Arc::new(
                container::ContainerSupervisor::new(config),
            )),
        }
    }

    pub fn subscribe(&self) -> watch::Receiver<GatewayStatus> {
        match &self.inner {
            GatewaySupervisorInner::Process(supervisor) => supervisor.subscribe(),
            GatewaySupervisorInner::Container(supervisor) => supervisor.subscribe(),
        }
    }

    pub fn status(&self) -> GatewayStatus {
        match &self.inner {
            GatewaySupervisorInner::Process(supervisor) => supervisor.status(),
            GatewaySupervisorInner::Container(supervisor) => supervisor.status(),
        }
    }

    pub async fn start(&self) -> Result<(), TypedError> {
        match &self.inner {
            GatewaySupervisorInner::Process(supervisor) => supervisor.start().await,
            GatewaySupervisorInner::Container(supervisor) => supervisor.start().await,
        }
    }

    pub async fn restart(&self) -> Result<(), TypedError> {
        match &self.inner {
            GatewaySupervisorInner::Process(supervisor) => supervisor.restart().await,
            GatewaySupervisorInner::Container(supervisor) => supervisor.restart().await,
        }
    }

    pub async fn shutdown(&self) -> Result<(), TypedError> {
        match &self.inner {
            GatewaySupervisorInner::Process(supervisor) => supervisor.shutdown().await,
            GatewaySupervisorInner::Container(supervisor) => supervisor.shutdown().await,
        }
    }

    pub async fn sidecar_env(&self) -> Result<Vec<(String, String)>, TypedError> {
        match &self.inner {
            GatewaySupervisorInner::Process(supervisor) => {
                Ok(supervisor.inner.config.sidecar_env())
            }
            GatewaySupervisorInner::Container(supervisor) => supervisor.sidecar_env().await,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::redact_line;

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
