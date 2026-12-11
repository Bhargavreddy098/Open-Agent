use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::process::Command;
use tokio::sync::{oneshot, Mutex, RwLock};

use crate::error::{TypedError, TypedErrorCode};
use crate::state::{
    validate_ready_handshake, HealthResponse, SidecarConnection, SidecarLifecycleState,
    SidecarStatus,
};
use crate::token::generate_session_token;
use crate::vault::VaultServer;

const MAX_BACKOFF_MS: u64 = 2000;

#[derive(Debug, Clone)]
pub struct SidecarLaunchConfig {
    pub program: String,
    pub args: Vec<String>,
    pub working_dir: Option<PathBuf>,
    pub startup_timeout: Duration,
    pub health_timeout: Duration,
    pub max_restarts: u32,
    pub base_backoff: Duration,
}

impl SidecarLaunchConfig {
    pub fn default_workspace() -> Self {
        let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let root = manifest_dir
            .parent()
            .and_then(|p| p.parent())
            .and_then(|p| p.parent())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));

        let entry = std::env::var("OPENAGENT_SIDECAR_ENTRY")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| {
                root.join("apps")
                    .join("sidecar")
                    .join("src")
                    .join("main.ts")
                    .to_string_lossy()
                    .into_owned()
            });

        Self {
            program: "bun".to_string(),
            args: vec!["run".to_string(), entry],
            working_dir: Some(root),
            startup_timeout: Duration::from_secs(10),
            health_timeout: Duration::from_secs(5),
            max_restarts: 3,
            base_backoff: Duration::from_millis(250),
        }
    }
}

/// Computes bounded exponential backoff (`base * 2^(attempt-1)`), capped at 2000ms.
pub fn compute_backoff_duration(attempt: u32, base_backoff: Duration) -> Duration {
    let shift = attempt.saturating_sub(1).min(16);
    let factor = 1_u64.checked_shl(shift).unwrap_or(u64::MAX);
    let base_ms = u64::try_from(base_backoff.as_millis()).unwrap_or(MAX_BACKOFF_MS);
    let scaled = base_ms.saturating_mul(factor).min(MAX_BACKOFF_MS);
    Duration::from_millis(scaled)
}

/// Sends an authenticated HTTP/1.1 GET /health request directly over loopback TCP.
pub async fn probe_health(
    host: &str,
    port: u16,
    token: &str,
    timeout_duration: Duration,
) -> Result<HealthResponse, TypedError> {
    let addr = format!("{host}:{port}");
    let request_bytes = format!(
        "GET /health HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {token}\r\nConnection: close\r\n\r\n"
    );

    let raw_response = tokio::time::timeout(timeout_duration, async {
        let mut stream = TcpStream::connect(&addr).await.map_err(|err| {
            TypedError::new(
                TypedErrorCode::HealthCheckFailed,
                format!("Failed to connect to sidecar health endpoint {addr}: {err}"),
            )
        })?;

        stream
            .write_all(request_bytes.as_bytes())
            .await
            .map_err(|err| {
                TypedError::new(
                    TypedErrorCode::HealthCheckFailed,
                    format!("Failed to write /health probe request: {err}"),
                )
            })?;

        let mut buf = Vec::with_capacity(1024);
        stream.read_to_end(&mut buf).await.map_err(|err| {
            TypedError::new(
                TypedErrorCode::HealthCheckFailed,
                format!("Failed to read /health probe response: {err}"),
            )
        })?;
        Ok::<Vec<u8>, TypedError>(buf)
    })
    .await
    .map_err(|_| {
        TypedError::new(
            TypedErrorCode::HealthCheckFailed,
            "Timed out waiting for sidecar /health response",
        )
    })??;

    let response_text = String::from_utf8(raw_response).map_err(|err| {
        TypedError::new(
            TypedErrorCode::HealthCheckFailed,
            format!("Non-UTF8 /health response: {err}"),
        )
    })?;

    let (head, body) = response_text
        .split_once("\r\n\r\n")
        .or_else(|| response_text.split_once("\n\n"))
        .ok_or_else(|| {
            TypedError::new(
                TypedErrorCode::HealthCheckFailed,
                "Malformed HTTP response from sidecar /health",
            )
        })?;

    let status_line = head.lines().next().unwrap_or("");
    if !status_line.contains("200") {
        return Err(TypedError::new(
            TypedErrorCode::HealthCheckFailed,
            format!("Sidecar /health probe returned unexpected status: {status_line}"),
        ));
    }

    let decoded: HealthResponse = serde_json::from_str(body.trim()).map_err(|err| {
        TypedError::new(
            TypedErrorCode::HealthCheckFailed,
            format!("Invalid /health JSON payload: {err}"),
        )
    })?;

    if decoded.status != "ok" || decoded.port != port {
        return Err(TypedError::new(
            TypedErrorCode::HealthCheckFailed,
            format!(
                "Unexpected /health payload: status='{}', port={}",
                decoded.status, decoded.port
            ),
        ));
    }

    Ok(decoded)
}

struct ActiveChildHandle {
    stop_tx: oneshot::Sender<()>,
    exited_rx: oneshot::Receiver<()>,
}

struct SupervisorView {
    connection: Option<SidecarConnection>,
    status: SidecarStatus,
}

struct SupervisorInner {
    config: SidecarLaunchConfig,
    vault: Option<Arc<VaultServer>>,
    lifecycle_lock: Mutex<()>,
    active_child: Mutex<Option<ActiveChildHandle>>,
    view: RwLock<SupervisorView>,
    generation: AtomicU64,
    shutting_down: AtomicBool,
}

#[derive(Clone)]
pub struct SidecarSupervisor {
    inner: Arc<SupervisorInner>,
}

impl SidecarSupervisor {
    pub fn new(config: SidecarLaunchConfig) -> Self {
        Self::new_with_vault(config, None)
    }

    pub fn new_with_vault(config: SidecarLaunchConfig, vault: Option<Arc<VaultServer>>) -> Self {
        Self {
            inner: Arc::new(SupervisorInner {
                config,
                vault,
                lifecycle_lock: Mutex::new(()),
                active_child: Mutex::new(None),
                view: RwLock::new(SupervisorView {
                    connection: None,
                    status: SidecarStatus::default(),
                }),
                generation: AtomicU64::new(0),
                shutting_down: AtomicBool::new(false),
            }),
        }
    }

    pub async fn connection(&self) -> Result<SidecarConnection, TypedError> {
        let guard = self.inner.view.read().await;
        match (&guard.connection, guard.status.state) {
            (Some(conn), SidecarLifecycleState::Running) => Ok(conn.clone()),
            _ => Err(TypedError::new(
                TypedErrorCode::NotRunning,
                guard
                    .status
                    .last_error
                    .clone()
                    .unwrap_or_else(|| "Sidecar is not currently running".to_string()),
            )),
        }
    }

    pub async fn status(&self) -> SidecarStatus {
        self.inner.view.read().await.status.clone()
    }

    pub async fn start(&self) -> Result<SidecarConnection, TypedError> {
        self.inner.shutting_down.store(false, Ordering::SeqCst);
        let _lock = self.inner.lifecycle_lock.lock().await;
        if let Some(existing) = self.existing_running_connection().await {
            return Ok(existing);
        }

        let new_gen = self.inner.generation.fetch_add(1, Ordering::SeqCst) + 1;
        {
            let mut view = self.inner.view.write().await;
            view.status.state = SidecarLifecycleState::Starting;
            view.status.port = None;
            view.status.last_error = None;
            view.connection = None;
        }

        self.spawn_and_verify_locked(new_gen, false).await
    }

    pub async fn restart(&self) -> Result<SidecarConnection, TypedError> {
        self.inner.shutting_down.store(false, Ordering::SeqCst);
        let _lock = self.inner.lifecycle_lock.lock().await;
        let new_gen = self.inner.generation.fetch_add(1, Ordering::SeqCst) + 1;

        {
            let mut view = self.inner.view.write().await;
            view.status.state = SidecarLifecycleState::Restarting;
            view.status.port = None;
            view.status.last_error = None;
            view.connection = None;
        }

        self.stop_active_child_locked().await;
        self.spawn_and_verify_locked(new_gen, true).await
    }

    pub async fn shutdown(&self) -> Result<(), TypedError> {
        self.inner.shutting_down.store(true, Ordering::SeqCst);
        self.inner.generation.fetch_add(1, Ordering::SeqCst);
        let _lock = self.inner.lifecycle_lock.lock().await;

        self.stop_active_child_locked().await;

        let mut view = self.inner.view.write().await;
        view.connection = None;
        view.status.state = SidecarLifecycleState::Stopped;
        view.status.port = None;
        view.status.last_error = None;
        Ok(())
    }

    async fn existing_running_connection(&self) -> Option<SidecarConnection> {
        let guard = self.inner.view.read().await;
        if guard.status.state == SidecarLifecycleState::Running {
            guard.connection.clone()
        } else {
            None
        }
    }

    async fn stop_active_child_locked(&self) {
        let handle = {
            let mut guard = self.inner.active_child.lock().await;
            guard.take()
        };
        if let Some(child_handle) = handle {
            let _ = child_handle.stop_tx.send(());
            let _ = tokio::time::timeout(Duration::from_secs(3), child_handle.exited_rx).await;
        }
    }

    async fn spawn_and_verify_locked(
        &self,
        child_gen: u64,
        reset_restart_count: bool,
    ) -> Result<SidecarConnection, TypedError> {
        let token = generate_session_token()?;
        let mut cmd = Command::new(&self.inner.config.program);
        cmd.args(&self.inner.config.args)
            .env("OPENAGENT_SIDECAR_TOKEN", &token)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        if let Some(vault) = &self.inner.vault {
            let vault_token = vault.rotate_token().await?;
            cmd.env("OPENAGENT_VAULT_URL", vault.base_url())
                .env("OPENAGENT_VAULT_TOKEN", &vault_token);
        }

        // Enable fixture tools in test mode (controlled by OPENAGENT_ENABLE_FIXTURE_TOOL env var)
        if std::env::var("OPENAGENT_ENABLE_FIXTURE_TOOL")
            .ok()
            .as_deref()
            == Some("1")
        {
            cmd.env("OPENAGENT_ENABLE_FIXTURE_TOOL", "1");
        }

        if let Some(dir) = &self.inner.config.working_dir {
            cmd.current_dir(dir);
        }

        let mut child = cmd.spawn().map_err(|err| {
            TypedError::new(
                TypedErrorCode::ProcessSpawnFailed,
                format!("Failed to spawn sidecar process: {err}"),
            )
        })?;

        let stdout = match child.stdout.take() {
            Some(s) => s,
            None => {
                let _ = child.kill().await;
                return Err(TypedError::new(
                    TypedErrorCode::ProcessSpawnFailed,
                    "Sidecar child stdout pipe unavailable",
                ));
            }
        };

        if let Some(stderr) = child.stderr.take() {
            tokio::spawn(async move {
                let mut reader = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = reader.next_line().await {
                    eprintln!("[sidecar] {line}");
                }
            });
        }

        let mut stdout_reader = BufReader::new(stdout).lines();
        let handshake_result = tokio::time::timeout(self.inner.config.startup_timeout, async {
            loop {
                match stdout_reader.next_line().await {
                    Ok(Some(line)) => {
                        let trimmed = line.trim();
                        if trimmed.is_empty() {
                            continue;
                        }
                        return validate_ready_handshake(trimmed);
                    }
                    Ok(None) => {
                        return Err(TypedError::new(
                            TypedErrorCode::StartupFailed,
                            "Sidecar exited before emitting ready handshake",
                        ));
                    }
                    Err(err) => {
                        return Err(TypedError::new(
                            TypedErrorCode::StartupFailed,
                            format!("Failed reading sidecar stdout handshake: {err}"),
                        ));
                    }
                }
            }
        })
        .await;

        let handshake = match handshake_result {
            Ok(Ok(hs)) => hs,
            Ok(Err(err)) => {
                let _ = child.kill().await;
                let _ = child.wait().await;
                self.record_error(&err.message).await;
                return Err(err);
            }
            Err(_) => {
                let _ = child.kill().await;
                let _ = child.wait().await;
                let err = TypedError::new(
                    TypedErrorCode::StartupFailed,
                    "Timed out waiting for sidecar ready handshake",
                );
                self.record_error(&err.message).await;
                return Err(err);
            }
        };

        // Keep draining stdout so child never blocks on pipe buffers.
        tokio::spawn(async move { while let Ok(Some(_)) = stdout_reader.next_line().await {} });

        if let Err(err) = probe_health(
            &handshake.host,
            handshake.port,
            &token,
            self.inner.config.health_timeout,
        )
        .await
        {
            let _ = child.kill().await;
            let _ = child.wait().await;
            self.record_error(&err.message).await;
            return Err(err);
        }

        let connection = SidecarConnection {
            base_url: format!("http://{}:{}", handshake.host, handshake.port),
            token,
        };

        {
            let mut view = self.inner.view.write().await;
            view.connection = Some(connection.clone());
            view.status.state = SidecarLifecycleState::Running;
            view.status.port = Some(handshake.port);
            view.status.last_error = None;
            if reset_restart_count {
                view.status.restart_count = 0;
            }
        }

        let (stop_tx, mut stop_rx) = oneshot::channel::<()>();
        let (exited_tx, exited_rx) = oneshot::channel::<()>();
        {
            let mut active = self.inner.active_child.lock().await;
            *active = Some(ActiveChildHandle { stop_tx, exited_rx });
        }

        let supervisor = self.clone();
        tokio::spawn(async move {
            let unexpected_exit = tokio::select! {
                status = child.wait() => {
                    match status {
                        Ok(code) => Some(format!("Sidecar exited unexpectedly ({code})")),
                        Err(err) => Some(format!("Sidecar wait failed: {err}")),
                    }
                }
                _ = &mut stop_rx => {
                    let _ = child.kill().await;
                    let _ = child.wait().await;
                    None
                }
            };
            let _ = exited_tx.send(());

            if let Some(reason) = unexpected_exit {
                if !supervisor.inner.shutting_down.load(Ordering::SeqCst)
                    && supervisor.inner.generation.load(Ordering::SeqCst) == child_gen
                {
                    supervisor.recover_from_crash(child_gen, reason).await;
                }
            }
        });

        Ok(connection)
    }

    async fn record_error(&self, message: &str) {
        let mut view = self.inner.view.write().await;
        view.connection = None;
        view.status.state = SidecarLifecycleState::Error;
        view.status.port = None;
        view.status.last_error = Some(message.to_string());
    }

    fn recover_from_crash(
        &self,
        mut expected_gen: u64,
        initial_reason: String,
    ) -> Pin<Box<dyn Future<Output = ()> + Send>> {
        let supervisor = self.clone();
        Box::pin(async move {
            let mut last_reason = initial_reason;
            {
                let mut view = supervisor.inner.view.write().await;
                view.connection = None;
                view.status.state = SidecarLifecycleState::Restarting;
                view.status.port = None;
                view.status.last_error = Some(last_reason.clone());
            }

            for attempt in 1..=supervisor.inner.config.max_restarts {
                if supervisor.inner.shutting_down.load(Ordering::SeqCst)
                    || supervisor.inner.generation.load(Ordering::SeqCst) != expected_gen
                {
                    return;
                }

                let delay = compute_backoff_duration(attempt, supervisor.inner.config.base_backoff);
                tokio::time::sleep(delay).await;

                let _lock = supervisor.inner.lifecycle_lock.lock().await;
                if supervisor.inner.shutting_down.load(Ordering::SeqCst)
                    || supervisor.inner.generation.load(Ordering::SeqCst) != expected_gen
                {
                    return;
                }

                let next_gen = supervisor.inner.generation.fetch_add(1, Ordering::SeqCst) + 1;
                expected_gen = next_gen;

                {
                    let mut view = supervisor.inner.view.write().await;
                    view.status.state = SidecarLifecycleState::Restarting;
                    view.status.restart_count = view.status.restart_count.saturating_add(1);
                    view.status.last_error = Some(last_reason.clone());
                }

                supervisor.stop_active_child_locked().await;
                match supervisor.spawn_and_verify_locked(next_gen, false).await {
                    Ok(_) => return,
                    Err(err) => {
                        last_reason = err.message;
                    }
                }
            }

            let mut view = supervisor.inner.view.write().await;
            view.connection = None;
            view.status.state = SidecarLifecycleState::Error;
            view.status.port = None;
            view.status.last_error = Some(format!("MaxRestartsExceeded: {last_reason}"));
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_respects_cap() {
        let base = Duration::from_millis(250);
        assert_eq!(
            compute_backoff_duration(1, base),
            Duration::from_millis(250)
        );
        assert_eq!(
            compute_backoff_duration(2, base),
            Duration::from_millis(500)
        );
        assert_eq!(
            compute_backoff_duration(3, base),
            Duration::from_millis(1000)
        );
        assert_eq!(
            compute_backoff_duration(4, base),
            Duration::from_millis(2000)
        );
        assert_eq!(
            compute_backoff_duration(8, base),
            Duration::from_millis(2000)
        );
    }
}
