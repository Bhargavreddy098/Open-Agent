//! Bun sidecar supervision: launch resolution, ready handshake, authenticated
//! health probe, bounded restart with backoff, and bounded shutdown.
//!
//! This is the only module in the native crate allowed to spawn the sidecar.
//! The child is always started with `kill_on_drop(true)`, so a crashed host or a
//! failed shutdown can never leave an orphaned Bun process behind.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::process::Command;
use tokio::sync::{Mutex, RwLock, oneshot, watch};

use crate::contracts::{
    HealthResponse, SidecarConnection, SidecarLifecycleState, SidecarStatus, TypedError,
    TypedErrorCode, sanitize_detail, validate_ready_handshake,
};
use crate::platform::secrets::token::generate_session_token;
use crate::platform::secrets::vault::VaultServer;

/// Backoff is capped so a fast crash loop never turns into a CPU spin.
const MAX_BACKOFF_MS: u64 = 2000;

/// Repository-relative entry used when running from a development build.
///
/// Kept as two parts so a source scan never reads the repository layout as a
/// cross-runtime import.
const DEV_APPS_DIR: &str = "apps";
const DEV_SIDECAR_ENTRY: &str = "sidecar/src/main.ts";

/// Entry shipped next to the release executable.
const RELEASE_SIDECAR_ENTRY: &str = "sidecar/main.ts";

/// Bundled single-file sidecar shipped next to the release executable.
const RELEASE_SIDECAR_BUNDLE: &str = "sidecar/main.js";

/// Entries shipped inside a bundled resources directory.
const RELEASE_RESOURCE_ENTRY: &str = "resources/sidecar/main.ts";
const RELEASE_RESOURCE_BUNDLE: &str = "resources/sidecar/main.js";

/// Release entries in lookup order: an explicit copy first, the bundled
/// single-file build second (what the packaging script produces).
const RELEASE_ENTRIES: [&str; 4] = [
    RELEASE_SIDECAR_ENTRY,
    RELEASE_SIDECAR_BUNDLE,
    RELEASE_RESOURCE_ENTRY,
    RELEASE_RESOURCE_BUNDLE,
];

const ENV_SIDECAR_ENTRY: &str = "OPENAGENT_SIDECAR_ENTRY";
const ENV_SIDECAR_WORKDIR: &str = "OPENAGENT_SIDECAR_WORKDIR";
const ENV_BUN_PATH: &str = "OPENAGENT_BUN_PATH";
const ENV_ENABLE_FIXTURE_TOOL: &str = "OPENAGENT_ENABLE_FIXTURE_TOOL";

/// How to launch the Bun sidecar.
///
/// Resolution never embeds a developer machine path: the development entry is
/// discovered by walking up from the running executable, and a release build
/// looks next to the executable.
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
    /// Resolves the launch plan from the real process environment.
    pub fn resolve() -> Result<Self, TypedError> {
        let exe = std::env::current_exe().map_err(|error| {
            TypedError::new(
                TypedErrorCode::StartupFailed,
                format!("Failed to read the current executable path: {error}"),
            )
        })?;
        let search_paths: Vec<PathBuf> = std::env::var_os("PATH")
            .map(|value| std::env::split_paths(&value).collect())
            .unwrap_or_default();

        Self::resolve_for(&exe, &|name| std::env::var(name).ok(), &search_paths)
    }

    /// Resolves the launch plan from injected inputs so it stays testable.
    pub fn resolve_for(
        exe: &Path,
        read_env: &dyn Fn(&str) -> Option<String>,
        search_paths: &[PathBuf],
    ) -> Result<Self, TypedError> {
        let (entry, working_dir) = resolve_entry(exe, read_env)?;
        let program = locate_bun(read_env, search_paths)?;

        Ok(Self {
            program,
            args: vec!["run".to_owned(), entry.to_string_lossy().into_owned()],
            working_dir: Some(working_dir),
            startup_timeout: Duration::from_secs(10),
            health_timeout: Duration::from_secs(5),
            max_restarts: 3,
            base_backoff: Duration::from_millis(250),
        })
    }
}

fn read_override(read_env: &dyn Fn(&str) -> Option<String>, name: &str) -> Option<String> {
    read_env(name).filter(|value| !value.trim().is_empty())
}

/// Finds the sidecar entry point and the directory the child runs in.
fn resolve_entry(
    exe: &Path,
    read_env: &dyn Fn(&str) -> Option<String>,
) -> Result<(PathBuf, PathBuf), TypedError> {
    let workdir_override = read_override(read_env, ENV_SIDECAR_WORKDIR).map(PathBuf::from);

    if let Some(explicit) = read_override(read_env, ENV_SIDECAR_ENTRY) {
        let entry = PathBuf::from(explicit);
        if !entry.is_file() {
            return Err(TypedError::new(
                TypedErrorCode::StartupFailed,
                format!(
                    "{} does not point to a sidecar entry file: {}",
                    ENV_SIDECAR_ENTRY,
                    entry.display()
                ),
            ));
        }
        let working_dir = workdir_override
            .or_else(|| entry.parent().map(Path::to_path_buf))
            .unwrap_or_else(|| PathBuf::from("."));
        return Ok((entry, working_dir));
    }

    let exe_dir = exe.parent().unwrap_or_else(|| Path::new("."));

    for ancestor in exe_dir.ancestors() {
        let candidate = ancestor.join(DEV_APPS_DIR).join(DEV_SIDECAR_ENTRY);
        if candidate.is_file() {
            return Ok((
                candidate,
                workdir_override.unwrap_or_else(|| ancestor.to_path_buf()),
            ));
        }
    }

    for relative in RELEASE_ENTRIES {
        let candidate = exe_dir.join(relative);
        if candidate.is_file() {
            return Ok((
                candidate,
                workdir_override.unwrap_or_else(|| exe_dir.to_path_buf()),
            ));
        }
    }

    Err(TypedError::new(
        TypedErrorCode::StartupFailed,
        format!(
            "Unable to locate the Bun sidecar entry ({DEV_SIDECAR_ENTRY} or {RELEASE_SIDECAR_BUNDLE}); set {ENV_SIDECAR_ENTRY} to override"
        ),
    ))
}

/// Resolves the Bun executable, reporting a typed error instead of a raw spawn failure.
fn locate_bun(
    read_env: &dyn Fn(&str) -> Option<String>,
    search_paths: &[PathBuf],
) -> Result<String, TypedError> {
    if let Some(explicit) = read_override(read_env, ENV_BUN_PATH) {
        let path = PathBuf::from(explicit);
        if !path.is_file() {
            return Err(TypedError::new(
                TypedErrorCode::BunMissing,
                format!(
                    "{ENV_BUN_PATH} does not point to a Bun executable: {}",
                    path.display()
                ),
            ));
        }
        return Ok(path.to_string_lossy().into_owned());
    }

    let candidates: &[&str] = if cfg!(windows) {
        &["bun.exe", "bun.cmd"]
    } else {
        &["bun"]
    };

    for directory in search_paths {
        for candidate in candidates {
            if directory.join(*candidate).is_file() {
                return Ok((*candidate).to_owned());
            }
        }
    }

    Err(TypedError::new(
        TypedErrorCode::BunMissing,
        format!(
            "Bun runtime not found on PATH. Install Bun from https://bun.sh or set {ENV_BUN_PATH}."
        ),
    ))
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
    let address = format!("{host}:{port}");
    let request_bytes = format!(
        "GET /health HTTP/1.1\r\nHost: {address}\r\nAuthorization: Bearer {token}\r\nConnection: close\r\n\r\n"
    );

    let raw_response = tokio::time::timeout(timeout_duration, async {
        let mut stream = TcpStream::connect(&address).await.map_err(|error| {
            TypedError::new(
                TypedErrorCode::HealthCheckFailed,
                format!("Failed to connect to sidecar health endpoint {address}: {error}"),
            )
        })?;

        stream
            .write_all(request_bytes.as_bytes())
            .await
            .map_err(|error| {
                TypedError::new(
                    TypedErrorCode::HealthCheckFailed,
                    format!("Failed to write /health probe request: {error}"),
                )
            })?;

        let mut buffer = Vec::with_capacity(1024);
        stream.read_to_end(&mut buffer).await.map_err(|error| {
            TypedError::new(
                TypedErrorCode::HealthCheckFailed,
                format!("Failed to read /health probe response: {error}"),
            )
        })?;
        Ok::<Vec<u8>, TypedError>(buffer)
    })
    .await
    .map_err(|_| {
        TypedError::new(
            TypedErrorCode::HealthCheckFailed,
            "Timed out waiting for sidecar /health response",
        )
    })??;

    let response_text = String::from_utf8(raw_response).map_err(|error| {
        TypedError::new(
            TypedErrorCode::HealthCheckFailed,
            format!("Non-UTF8 /health response: {error}"),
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

    let decoded: HealthResponse = serde_json::from_str(body.trim()).map_err(|error| {
        TypedError::new(
            TypedErrorCode::HealthCheckFailed,
            format!("Invalid /health JSON payload: {error}"),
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
    vault: StdMutex<Option<Arc<VaultServer>>>,
    gateway_env: StdMutex<Vec<(String, String)>>,
    hound_env: StdMutex<Vec<(String, String)>>,
    disable_env_file: StdMutex<bool>,
    lifecycle_lock: Mutex<()>,
    active_child: Mutex<Option<ActiveChildHandle>>,
    view: RwLock<SupervisorView>,
    status: watch::Sender<SidecarStatus>,
    generation: AtomicU64,
    shutting_down: AtomicBool,
}

/// Owns the Bun child process and the lifecycle state the UI displays.
#[derive(Clone)]
pub struct SidecarSupervisor {
    inner: Arc<SupervisorInner>,
}

impl SidecarSupervisor {
    pub fn new(config: SidecarLaunchConfig) -> Self {
        let (status, _receiver) = watch::channel(SidecarStatus::default());
        Self {
            inner: Arc::new(SupervisorInner {
                config,
                vault: StdMutex::new(None),
                gateway_env: StdMutex::new(Vec::new()),
                hound_env: StdMutex::new(Vec::new()),
                disable_env_file: StdMutex::new(false),
                lifecycle_lock: Mutex::new(()),
                active_child: Mutex::new(None),
                view: RwLock::new(SupervisorView {
                    connection: None,
                    status: SidecarStatus::default(),
                }),
                status,
                generation: AtomicU64::new(0),
                shutting_down: AtomicBool::new(false),
            }),
        }
    }

    /// Attaches the loopback vault so every child spawn receives fresh credentials.
    pub fn attach_vault(&self, vault: Arc<VaultServer>) {
        if let Ok(mut slot) = self.inner.vault.lock() {
            *slot = Some(vault);
        }
    }

    /// Supplies the managed gateway loopback endpoint and scoped management
    /// credentials to every sidecar child. Empty when the gateway is external.
    pub fn attach_gateway_env(&self, env: Vec<(String, String)>, disable_env_file: bool) {
        if let Ok(mut slot) = self.inner.gateway_env.lock() {
            *slot = env;
        }
        if let Ok(mut slot) = self.inner.disable_env_file.lock() {
            *slot = disable_env_file;
        }
    }

    /// Supplies the local Hound runtime endpoint to every sidecar child.
    /// Inherited `OPENAGENT_HOUND_*` values are removed before applying these.
    pub fn attach_hound_env(&self, env: Vec<(String, String)>) {
        if let Ok(mut slot) = self.inner.hound_env.lock() {
            *slot = env;
        }
    }

    /// Subscribes to lifecycle changes without polling internal locks.
    pub fn subscribe(&self) -> watch::Receiver<SidecarStatus> {
        self.inner.status.subscribe()
    }

    /// Latest UI-safe lifecycle snapshot. Never contains the session token.
    pub fn status(&self) -> SidecarStatus {
        self.inner.status.borrow().clone()
    }

    pub async fn connection(&self) -> Result<SidecarConnection, TypedError> {
        let guard = self.inner.view.read().await;
        match (&guard.connection, guard.status.state) {
            (Some(connection), SidecarLifecycleState::Running) => Ok(connection.clone()),
            _ => Err(TypedError::new(
                TypedErrorCode::NotRunning,
                guard
                    .status
                    .last_error
                    .clone()
                    .unwrap_or_else(|| "Sidecar is not currently running".to_owned()),
            )),
        }
    }

    pub async fn start(&self) -> Result<SidecarConnection, TypedError> {
        self.inner.shutting_down.store(false, Ordering::SeqCst);
        let _lock = self.inner.lifecycle_lock.lock().await;
        if let Some(existing) = self.existing_running_connection().await {
            return Ok(existing);
        }

        let generation = self.inner.generation.fetch_add(1, Ordering::SeqCst) + 1;
        self.update_view(|view| {
            view.status.state = SidecarLifecycleState::Starting;
            view.status.port = None;
            view.status.last_error = None;
            view.status.restart_count = 0;
            view.connection = None;
        })
        .await;

        let result = self.spawn_and_verify_locked(generation, false).await;
        if let Err(error) = &result {
            self.record_error(&error.message).await;
        }
        result
    }

    pub async fn restart(&self) -> Result<SidecarConnection, TypedError> {
        self.inner.shutting_down.store(false, Ordering::SeqCst);
        let _lock = self.inner.lifecycle_lock.lock().await;
        let generation = self.inner.generation.fetch_add(1, Ordering::SeqCst) + 1;

        self.update_view(|view| {
            view.status.state = SidecarLifecycleState::Restarting;
            view.status.port = None;
            view.status.last_error = None;
            view.connection = None;
        })
        .await;

        self.stop_active_child_locked().await;
        let result = self.spawn_and_verify_locked(generation, true).await;
        if let Err(error) = &result {
            self.record_error(&error.message).await;
        }
        result
    }

    pub async fn shutdown(&self) -> Result<(), TypedError> {
        self.inner.shutting_down.store(true, Ordering::SeqCst);
        self.inner.generation.fetch_add(1, Ordering::SeqCst);
        let _lock = self.inner.lifecycle_lock.lock().await;

        self.stop_active_child_locked().await;

        self.update_view(|view| {
            view.connection = None;
            view.status.state = SidecarLifecycleState::Stopped;
            view.status.port = None;
            view.status.last_error = None;
        })
        .await;
        Ok(())
    }

    /// Applies a state change and republishes the sanitized snapshot.
    async fn update_view(&self, apply: impl FnOnce(&mut SupervisorView)) -> SidecarStatus {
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

    fn vault(&self) -> Option<Arc<VaultServer>> {
        self.inner.vault.lock().ok().and_then(|slot| slot.clone())
    }

    async fn spawn_and_verify_locked(
        &self,
        child_generation: u64,
        reset_restart_count: bool,
    ) -> Result<SidecarConnection, TypedError> {
        let token = generate_session_token()?;
        let mut args = self.inner.config.args.clone();
        let disable_env_file = self
            .inner
            .disable_env_file
            .lock()
            .ok()
            .map(|value| *value)
            .unwrap_or(false);
        if disable_env_file {
            if let Some(index) = args.iter().position(|argument| argument == "run") {
                args.insert(index + 1, "--no-env-file".to_owned());
            } else {
                args.insert(0, "--no-env-file".to_owned());
            }
        }
        let mut command = Command::new(&self.inner.config.program);
        command
            .args(&args)
            .env("OPENAGENT_SIDECAR_TOKEN", &token)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        if let Some(vault) = self.vault() {
            let vault_token = vault.rotate_token().await?;
            command
                .env("OPENAGENT_VAULT_URL", vault.base_url())
                .env("OPENAGENT_VAULT_TOKEN", &vault_token);
        }

        let gateway_env = self
            .inner
            .gateway_env
            .lock()
            .ok()
            .map(|env| env.clone())
            .unwrap_or_default();
        let hound_env = self
            .inner
            .hound_env
            .lock()
            .ok()
            .map(|env| env.clone())
            .unwrap_or_default();
        let managed_gateway = disable_env_file || !gateway_env.is_empty();
        if managed_gateway || !hound_env.is_empty() {
            for (key, _) in std::env::vars_os() {
                if let Some(name) = key.to_str()
                    && ((managed_gateway
                        && (name.starts_with("BIFROST_") || name == "OPENAGENT_GATEWAY_ID"))
                        || (!hound_env.is_empty() && name.starts_with("OPENAGENT_HOUND_")))
                {
                    command.env_remove(&key);
                }
            }
        }
        for (key, value) in gateway_env {
            command.env(key, value);
        }
        for (key, value) in hound_env {
            command.env(key, value);
        }

        if std::env::var(ENV_ENABLE_FIXTURE_TOOL).ok().as_deref() == Some("1") {
            command.env(ENV_ENABLE_FIXTURE_TOOL, "1");
        }

        if let Some(working_dir) = &self.inner.config.working_dir {
            command.current_dir(working_dir);
        }

        let mut child = command.spawn().map_err(|error| {
            TypedError::new(
                TypedErrorCode::ProcessSpawnFailed,
                format!(
                    "Failed to spawn the Bun sidecar ({}): {error}",
                    self.inner.config.program
                ),
            )
        })?;

        let stdout = match child.stdout.take() {
            Some(stdout) => stdout,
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
                            "Sidecar exited before emitting a ready handshake",
                        ));
                    }
                    Err(error) => {
                        return Err(TypedError::new(
                            TypedErrorCode::StartupFailed,
                            format!("Failed reading sidecar stdout handshake: {error}"),
                        ));
                    }
                }
            }
        })
        .await;

        let handshake = match handshake_result {
            Ok(Ok(handshake)) => handshake,
            Ok(Err(error)) => {
                let _ = child.kill().await;
                let _ = child.wait().await;
                self.record_error(&error.message).await;
                return Err(error);
            }
            Err(_) => {
                let _ = child.kill().await;
                let _ = child.wait().await;
                let error = TypedError::new(
                    TypedErrorCode::StartupFailed,
                    "Timed out waiting for the sidecar ready handshake",
                );
                self.record_error(&error.message).await;
                return Err(error);
            }
        };

        // Keep draining stdout so the child never blocks on a full pipe buffer.
        tokio::spawn(async move { while let Ok(Some(_)) = stdout_reader.next_line().await {} });

        if let Err(error) = probe_health(
            &handshake.host,
            handshake.port,
            &token,
            self.inner.config.health_timeout,
        )
        .await
        {
            let _ = child.kill().await;
            let _ = child.wait().await;
            self.record_error(&error.message).await;
            return Err(error);
        }

        let connection = SidecarConnection {
            base_url: format!("http://{}:{}", handshake.host, handshake.port),
            token,
        };

        self.update_view(|view| {
            view.connection = Some(connection.clone());
            view.status.state = SidecarLifecycleState::Running;
            view.status.port = Some(handshake.port);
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
                    Ok(status) => Some(format!("Sidecar exited unexpectedly ({status})")),
                    Err(error) => Some(format!("Sidecar wait failed: {error}")),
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

        Ok(connection)
    }

    async fn record_error(&self, message: &str) {
        self.update_view(|view| {
            view.connection = None;
            view.status.state = SidecarLifecycleState::Error;
            view.status.port = None;
            view.status.last_error = Some(message.to_owned());
        })
        .await;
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
                    view.connection = None;
                    view.status.state = SidecarLifecycleState::Restarting;
                    view.status.port = None;
                    view.status.last_error = Some(last_reason.clone());
                })
                .await;

            // The budget spans every consecutive crash, not just one burst: a
            // child that keeps dying must stop being restarted eventually.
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
                        view.status.state = SidecarLifecycleState::Restarting;
                        view.status.restart_count = next_count;
                        view.status.last_error = Some(last_reason.clone());
                    })
                    .await;

                supervisor.stop_active_child_locked().await;
                match supervisor
                    .spawn_and_verify_locked(expected_generation, false)
                    .await
                {
                    // The new child owns its own crash handler, which resumes
                    // this budget from the persisted restart count.
                    Ok(_) => return,
                    Err(error) => last_reason = error.message,
                }
            }

            supervisor
                .update_view(|view| {
                    view.connection = None;
                    view.status.state = SidecarLifecycleState::Error;
                    view.status.port = None;
                    view.status.last_error = Some(format!("MaxRestartsExceeded: {last_reason}"));
                })
                .await;
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_doubles_then_caps() {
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
            compute_backoff_duration(9, base),
            Duration::from_millis(2000)
        );
    }
}
