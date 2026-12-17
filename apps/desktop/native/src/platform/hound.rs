//! Local Hound MCP runtime supervision.
//!
//! Hound is provisioned out-of-band into an isolated Python venv with a pinned
//! manifest (`bun run provision:hound`). This module resolves only that
//! manifest under the managed data root, validates the pinned provenance and
//! relative executable paths, spawns Hound on an ephemeral loopback port with a
//! minimal sanitized environment, and kills its full process tree on shutdown.

use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde::Deserialize;
use tokio::net::TcpStream;
use tokio::process::{Child, Command};
use tokio::sync::Mutex;
use tokio::time::{sleep, timeout};

use crate::contracts::{TypedError, TypedErrorCode, sanitize_detail};
use crate::platform::gateway::state::resolve_managed_data_root;

pub const ENV_HOUND_HOME: &str = "OPENAGENT_HOUND_HOME";
pub const ENV_HOUND_URL: &str = "OPENAGENT_HOUND_URL";
pub const ENV_HOUND_GATEWAY_URL: &str = "OPENAGENT_HOUND_GATEWAY_URL";
pub const ENV_HOUND_PROFILES: &str = "OPENAGENT_HOUND_PROFILES";

/// Capability profiles the provisioner can install into the Hound venv.
pub const HOUND_PROFILES: [&str; 4] = ["core", "browser", "documents", "intelligence"];

pub const HOUND_VERSION: &str = "12.4.1";
pub const HOUND_MCP_VERSION: &str = "1.30.0";
pub const HOUND_WHEEL_SHA256: &str =
    "d3991ef05187671183aed1e8c5092a92258c42d0616b19d6652752b78f062f36";
pub const HOUND_LOCKFILE_SHA256: &str =
    "a1bcf44b166182e7f55783514c685d05702c8f0cde100047cffaeaa6d93b17dd";
pub const HOUND_SOURCE_REPOSITORY: &str = "https://github.com/dondai1234/master-fetch";
pub const HOUND_SOURCE_TAG: &str = "v12.4.1";
pub const HOUND_SOURCE_COMMIT: &str = "1dab81b7fc03721688cfb7775fc1222c7f9805ba";

const HOUND_PACKAGE: &str = "hound-mcp";
const MANIFEST_SCHEMA_VERSION: u32 = 1;
const HOUND_STARTUP_TIMEOUT: Duration = Duration::from_secs(20);
const HOUND_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(5);
const READINESS_POLL_INTERVAL: Duration = Duration::from_millis(100);
const READINESS_PROBE_TIMEOUT: Duration = Duration::from_millis(400);
const HOUND_HEALTH_INTERVAL: Duration = Duration::from_secs(10);
/// At most this many automatic restarts inside [`HOUND_RESTART_WINDOW`];
/// a crash loop past the budget stays down and is reported once per check.
const HOUND_MAX_RESTARTS: usize = 3;
const HOUND_RESTART_WINDOW: Duration = Duration::from_secs(300);
const HOUND_RESTART_BACKOFF: [Duration; HOUND_MAX_RESTARTS] = [
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(4),
];
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn hound_error(message: impl Into<String>) -> TypedError {
    TypedError::new(TypedErrorCode::StartupFailed, message.into())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct HoundManifest {
    schema_version: u32,
    package: String,
    version: String,
    wheel_sha256: String,
    #[serde(default)]
    profiles: Vec<String>,
    #[serde(default)]
    patches: Vec<String>,
    source_repository: String,
    source_tag: String,
    source_commit: String,
    lockfile_sha256: String,
    python_version: String,
    python_executable: String,
    executable: String,
    mcp_version: String,
    installed_at: String,
}

/// Validated launch plan for the provisioned Hound runtime.
#[derive(Debug, Clone)]
pub struct HoundLaunchConfig {
    pub port: u16,
    pub home: PathBuf,
    pub profiles: Vec<String>,
    pub runtime_home: PathBuf,
    pub temp_dir: PathBuf,
    pub python_executable: PathBuf,
    pub venv_bin: PathBuf,
    pub log_path: PathBuf,
}

impl HoundLaunchConfig {
    /// Resolves the manifest from `OPENAGENT_HOUND_HOME` or the managed data
    /// root. Missing or mismatched provisioning is an actionable error; the
    /// host treats it as an unavailable optional capability.
    pub fn resolve_optional(read_env: &dyn Fn(&str) -> Option<String>) -> Result<Self, TypedError> {
        let base_root = resolve_managed_data_root(read_env).map_err(|error| {
            hound_error(format!("Unable to resolve Hound home: {}", error.message))
        })?;
        let home = match read_env(ENV_HOUND_HOME)
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
        {
            Some(explicit) => {
                let path = PathBuf::from(explicit);
                if !path.is_absolute() {
                    return Err(hound_error("OPENAGENT_HOUND_HOME must be an absolute path"));
                }
                path
            }
            None => base_root.join("tools").join("hound").join(HOUND_VERSION),
        };

        let manifest_path = home.join("manifest.json");
        if !manifest_path.is_file() {
            return Err(hound_error(format!(
                "Hound MCP is not provisioned at {}; run `bun run provision:hound`",
                home.display()
            )));
        }
        let raw = fs::read_to_string(&manifest_path).map_err(|error| {
            hound_error(format!(
                "Failed reading Hound manifest {}: {error}",
                manifest_path.display()
            ))
        })?;
        let manifest: HoundManifest = serde_json::from_str(&raw)
            .map_err(|_| hound_error("Hound manifest is not valid JSON for schema version 1"))?;
        validate_manifest(&manifest)?;

        let canonical_home = fs::canonicalize(&home)
            .map_err(|error| hound_error(format!("Failed to resolve Hound home: {error}")))?;
        let python_executable = verify_relative_file(
            &canonical_home,
            &manifest.python_executable,
            "Python executable",
        )?;
        verify_relative_file(&canonical_home, &manifest.executable, "Hound executable")?;
        let venv_bin = python_executable
            .parent()
            .map(Path::to_path_buf)
            .ok_or_else(|| hound_error("Hound Python executable has no parent directory"))?;

        let runtime_home = canonical_home.join("runtime-home");
        let temp_dir = canonical_home.join("temp");
        let logs_dir = canonical_home.join("logs");
        let app_data_local = runtime_home.join("AppData").join("Local");
        let app_data_roaming = runtime_home.join("AppData").join("Roaming");
        for directory in [
            &runtime_home,
            &temp_dir,
            &logs_dir,
            &app_data_local,
            &app_data_roaming,
        ] {
            fs::create_dir_all(directory).map_err(|error| {
                hound_error(format!(
                    "Failed to create Hound runtime directory {}: {error}",
                    directory.display()
                ))
            })?;
        }

        let port = select_loopback_port()?;
        Ok(Self {
            port,
            home: canonical_home.clone(),
            profiles: resolved_profiles(&manifest.profiles),
            runtime_home,
            temp_dir,
            python_executable,
            venv_bin,
            log_path: logs_dir.join("hound.log"),
        })
    }
}

fn validate_manifest(manifest: &HoundManifest) -> Result<(), TypedError> {
    if manifest.schema_version != MANIFEST_SCHEMA_VERSION {
        return Err(hound_error("Unsupported Hound manifest schema version"));
    }
    if manifest.package != HOUND_PACKAGE
        || manifest.version != HOUND_VERSION
        || manifest.mcp_version != HOUND_MCP_VERSION
        || manifest.wheel_sha256 != HOUND_WHEEL_SHA256
        || manifest.lockfile_sha256 != HOUND_LOCKFILE_SHA256
        || manifest.source_repository != HOUND_SOURCE_REPOSITORY
        || manifest.source_tag != HOUND_SOURCE_TAG
        || manifest.source_commit != HOUND_SOURCE_COMMIT
    {
        return Err(hound_error(
            "Provisioned Hound manifest does not match the pinned release and dependency lock",
        ));
    }
    if manifest.installed_at.trim().is_empty() {
        return Err(hound_error("Hound manifest is missing install metadata"));
    }
    if manifest
        .patches
        .iter()
        .any(|patch| patch != "proxy-auto-session-v3")
    {
        return Err(hound_error("Unknown Hound source patch"));
    }
    validate_profiles(&manifest.profiles)?;
    validate_python_version(&manifest.python_version)
}

fn validate_profiles(profiles: &[String]) -> Result<(), TypedError> {
    if profiles
        .iter()
        .any(|profile| !HOUND_PROFILES.contains(&profile.as_str()))
    {
        return Err(hound_error(
            "Hound manifest lists an unknown capability profile",
        ));
    }
    Ok(())
}

/// Installed capability profiles, always including `core`.
fn resolved_profiles(profiles: &[String]) -> Vec<String> {
    let mut resolved = vec!["core".to_owned()];
    for profile in profiles {
        if !resolved.contains(profile) {
            resolved.push(profile.clone());
        }
    }
    resolved
}

fn validate_python_version(version: &str) -> Result<(), TypedError> {
    let mut parts = version.split('.');
    let major = parts.next().and_then(|part| part.parse::<u32>().ok());
    let minor = parts.next().and_then(|part| part.parse::<u32>().ok());
    match (major, minor) {
        (Some(3), Some(minor)) if minor >= 11 => Ok(()),
        _ => Err(hound_error(
            "Provisioned Hound manifest requires Python 3.11 or newer",
        )),
    }
}

fn verify_relative_file(
    canonical_home: &Path,
    relative_text: &str,
    label: &str,
) -> Result<PathBuf, TypedError> {
    let relative = Path::new(relative_text);
    if relative.as_os_str().is_empty() || relative.is_absolute() {
        return Err(hound_error(format!(
            "{label} path in Hound manifest is invalid"
        )));
    }
    for component in relative.components() {
        if !matches!(component, Component::Normal(_)) {
            return Err(hound_error(format!(
                "{label} path in Hound manifest must stay inside the Hound home"
            )));
        }
    }
    let candidate = canonical_home.join(relative);
    let parent = candidate
        .parent()
        .ok_or_else(|| hound_error(format!("{label} path in Hound manifest has no parent")))?;
    let canonical_parent = fs::canonicalize(parent)
        .map_err(|error| hound_error(format!("Failed to resolve {label} directory: {error}")))?;
    if !canonical_parent.starts_with(canonical_home) {
        return Err(hound_error(format!(
            "{label} path in Hound manifest escapes the Hound home"
        )));
    }
    let metadata = fs::metadata(&candidate)
        .map_err(|error| hound_error(format!("Failed to inspect {label}: {error}")))?;
    if !metadata.is_file() {
        return Err(hound_error(format!("{label} is not a file")));
    }
    Ok(candidate)
}

fn select_loopback_port() -> Result<u16, TypedError> {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).map_err(|error| {
        hound_error(format!("Failed to reserve a Hound loopback port: {error}"))
    })?;
    let port = listener
        .local_addr()
        .map_err(|error| hound_error(format!("Failed to read Hound loopback port: {error}")))?
        .port();
    Ok(port)
}

/// Builds the minimal environment for the Hound child. Secrets from the host
/// process are never inherited because the command clears its environment
/// before applying only these entries.
fn build_child_env(
    runtime_home: &Path,
    temp_dir: &Path,
    venv_bin: &Path,
    system_root: Option<&OsString>,
    comspec: Option<&OsString>,
    pathext: Option<&OsString>,
) -> Vec<(OsString, OsString)> {
    let mut env: Vec<(OsString, OsString)> = Vec::new();
    let app_data_local = runtime_home.join("AppData").join("Local");
    let app_data_roaming = runtime_home.join("AppData").join("Roaming");
    for (key, value) in [
        ("HOME", runtime_home),
        ("USERPROFILE", runtime_home),
        ("APPDATA", app_data_roaming.as_path()),
        ("LOCALAPPDATA", app_data_local.as_path()),
        ("TEMP", temp_dir),
        ("TMP", temp_dir),
    ] {
        env.push((OsString::from(key), value.as_os_str().to_os_string()));
    }

    let mut path_parts: Vec<OsString> = vec![venv_bin.as_os_str().to_os_string()];
    if let Some(system_root) = system_root {
        #[cfg(windows)]
        {
            path_parts.push(PathBuf::from(system_root).join("System32").into_os_string());
            path_parts.push(system_root.clone());
        }
    }
    let path_value =
        std::env::join_paths(path_parts).unwrap_or_else(|_| venv_bin.as_os_str().to_os_string());
    env.push((OsString::from("PATH"), path_value));

    #[cfg(windows)]
    {
        if let Some(system_root) = system_root {
            env.push((OsString::from("SystemRoot"), system_root.clone()));
            env.push((OsString::from("WINDIR"), system_root.clone()));
        }
        if let Some(comspec) = comspec {
            env.push((OsString::from("ComSpec"), comspec.clone()));
        }
        if let Some(pathext) = pathext {
            env.push((OsString::from("PATHEXT"), pathext.clone()));
        }
    }
    #[cfg(not(windows))]
    let _ = (system_root, comspec, pathext);

    for (key, value) in [
        ("PYTHONNOUSERSITE", "1"),
        ("PYTHONIOENCODING", "utf-8"),
        ("PYTHONUTF8", "1"),
        ("PYTHONDONTWRITEBYTECODE", "1"),
        ("PIP_DISABLE_PIP_VERSION_CHECK", "1"),
        ("PIP_NO_INPUT", "1"),
    ] {
        env.push((OsString::from(key), OsString::from(value)));
    }
    env
}

#[cfg(windows)]
fn windows_system_binary(name: &str) -> PathBuf {
    let root = std::env::var_os("SYSTEMROOT")
        .or_else(|| std::env::var_os("SystemRoot"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    root.join("System32").join(name)
}

async fn kill_child_tree(child: &mut Child) {
    #[cfg(windows)]
    {
        if let Some(pid) = child.id() {
            let taskkill = windows_system_binary("taskkill.exe");
            let _ = timeout(
                Duration::from_secs(3),
                Command::new(taskkill)
                    .arg("/PID")
                    .arg(pid.to_string())
                    .arg("/T")
                    .arg("/F")
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status(),
            )
            .await;
        }
        if timeout(Duration::from_secs(2), child.wait()).await.is_err() {
            let _ = child.kill().await;
            let _ = timeout(Duration::from_secs(1), child.wait()).await;
        }
    }
    #[cfg(not(windows))]
    {
        let _ = child.kill().await;
        let _ = timeout(Duration::from_secs(2), child.wait()).await;
    }
}

/// Spawns Hound on the configured port and waits until it accepts TCP.
///
/// `append` keeps the existing log (a restart) instead of truncating it.
async fn spawn_hound_process(
    config: &HoundLaunchConfig,
    append: bool,
) -> Result<Child, TypedError> {
    let log = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(!append)
        .open(&config.log_path)
        .map_err(|error| {
            hound_error(format!(
                "Failed to open Hound log {}: {error}",
                config.log_path.display()
            ))
        })?;
    let stderr_log = log
        .try_clone()
        .map_err(|error| hound_error(format!("Failed to duplicate Hound log handle: {error}")))?;

    let system_root = std::env::var_os("SYSTEMROOT").or_else(|| std::env::var_os("SystemRoot"));
    let comspec = std::env::var_os("COMSPEC").or_else(|| std::env::var_os("ComSpec"));
    let pathext = std::env::var_os("PATHEXT");
    let child_env = build_child_env(
        &config.runtime_home,
        &config.temp_dir,
        &config.venv_bin,
        system_root.as_ref(),
        comspec.as_ref(),
        pathext.as_ref(),
    );

    let mut command = Command::new(&config.python_executable);
    command
        .arg("-m")
        .arg("master_fetch")
        .arg("--http")
        .arg("--host")
        .arg("127.0.0.1")
        .arg("--port")
        .arg(config.port.to_string())
        .env_clear();
    for (key, value) in child_env {
        command.env(key, value);
    }
    command
        .current_dir(&config.runtime_home)
        .stdin(Stdio::null())
        .stdout(Stdio::from(log))
        .stderr(Stdio::from(stderr_log))
        .kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(CREATE_NO_WINDOW);

    let mut child = command.spawn().map_err(|error| {
        hound_error(format!(
            "Failed to spawn Hound at {}: {error}",
            config.python_executable.display()
        ))
    })?;

    let deadline = Instant::now() + HOUND_STARTUP_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                return Err(hound_error(format!(
                    "Hound exited before becoming ready ({status}); see {}",
                    config.log_path.display()
                )));
            }
            Ok(None) => {}
            Err(error) => {
                kill_child_tree(&mut child).await;
                return Err(hound_error(format!(
                    "Failed checking Hound startup state: {error}"
                )));
            }
        }
        if timeout(
            READINESS_PROBE_TIMEOUT,
            TcpStream::connect(("127.0.0.1", config.port)),
        )
        .await
        .is_ok_and(|result| result.is_ok())
        {
            break;
        }
        if Instant::now() >= deadline {
            kill_child_tree(&mut child).await;
            return Err(hound_error(format!(
                "Timed out waiting for Hound on 127.0.0.1:{}; see {}",
                config.port,
                config.log_path.display()
            )));
        }
        sleep(READINESS_POLL_INTERVAL).await;
    }
    Ok(child)
}

/// Owns one Hound HTTP MCP server process and guarantees bounded shutdown.
pub struct HoundSupervisor {
    runtime_url: String,
    gateway_url: String,
    port: u16,
    home: PathBuf,
    profiles: Vec<String>,
    /// Launch plan kept so a crashed child restarts on the same port.
    config: HoundLaunchConfig,
    child: Mutex<Option<Child>>,
    /// Automatic restart times inside the current budget window.
    restarts: Mutex<Vec<Instant>>,
    closing: AtomicBool,
}

impl HoundSupervisor {
    /// Resolves the pinned manifest from the real environment and starts Hound
    /// for the given Bifrost reachability host (`127.0.0.1` or
    /// `host.docker.internal`).
    pub async fn start_managed(gateway_host: &str) -> Result<Self, TypedError> {
        let read_env = |name: &str| std::env::var(name).ok();
        let config = HoundLaunchConfig::resolve_optional(&read_env)?;
        Self::start(&config, gateway_host).await
    }

    pub async fn start(config: &HoundLaunchConfig, gateway_host: &str) -> Result<Self, TypedError> {
        if gateway_host != "127.0.0.1" && gateway_host != "host.docker.internal" {
            return Err(hound_error("Invalid Hound gateway bridge host"));
        }
        let child = spawn_hound_process(config, false).await?;
        Ok(Self {
            runtime_url: format!("http://127.0.0.1:{}", config.port),
            gateway_url: format!("http://{gateway_host}:{}/mcp", config.port),
            port: config.port,
            home: config.home.clone(),
            profiles: config.profiles.clone(),
            config: config.clone(),
            child: Mutex::new(Some(child)),
            restarts: Mutex::new(Vec::new()),
            closing: AtomicBool::new(false),
        })
    }

    /// Watches the child and restarts it on the same loopback port while the
    /// restart budget lasts. The fixed port is what keeps the sidecar's MCP
    /// registration valid across a restart.
    pub fn start_supervision(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        tokio::spawn(async move {
            loop {
                sleep(HOUND_HEALTH_INTERVAL).await;
                let Some(supervisor) = weak.upgrade() else {
                    return;
                };
                if supervisor.closing.load(Ordering::SeqCst) {
                    return;
                }
                if supervisor.is_child_running().await {
                    continue;
                }
                if let Err(error) = supervisor.restart_child().await {
                    eprintln!(
                        "[hound] automatic restart paused: {}",
                        sanitize_detail(&error.message)
                    );
                }
            }
        });
    }

    /// Whether the managed child is alive and accepting connections.
    async fn is_child_running(&self) -> bool {
        let alive = {
            let mut guard = self.child.lock().await;
            match guard.as_mut() {
                Some(child) => matches!(child.try_wait(), Ok(None)),
                None => return true,
            }
        };
        if !alive {
            return false;
        }
        timeout(
            READINESS_PROBE_TIMEOUT,
            TcpStream::connect(("127.0.0.1", self.port)),
        )
        .await
        .is_ok_and(|result| result.is_ok())
    }

    async fn restart_child(&self) -> Result<(), TypedError> {
        let delay = {
            let mut restarts = self.restarts.lock().await;
            match next_restart_backoff(&mut restarts, Instant::now()) {
                Some(delay) => delay,
                None => {
                    return Err(hound_error(
                        "Hound keeps exiting; automatic restarts are paused",
                    ));
                }
            }
        };
        sleep(delay).await;
        let previous = {
            let mut guard = self.child.lock().await;
            guard.take()
        };
        if let Some(mut child) = previous {
            let _ = timeout(HOUND_SHUTDOWN_TIMEOUT, kill_child_tree(&mut child)).await;
        }
        // Append so the exit that triggered this restart stays in the log.
        let child = spawn_hound_process(&self.config, true).await?;
        let mut guard = self.child.lock().await;
        if self.closing.load(Ordering::SeqCst) {
            drop(guard);
            let mut child = child;
            kill_child_tree(&mut child).await;
            return Ok(());
        }
        *guard = Some(child);
        Ok(())
    }

    /// Environment entries supplied to the sidecar child only.
    pub fn sidecar_env(&self) -> Vec<(String, String)> {
        vec![
            (ENV_HOUND_URL.to_owned(), self.runtime_url.clone()),
            (ENV_HOUND_GATEWAY_URL.to_owned(), self.gateway_url.clone()),
            (
                ENV_HOUND_HOME.to_owned(),
                self.home.to_string_lossy().into_owned(),
            ),
            (ENV_HOUND_PROFILES.to_owned(), self.profiles.join(",")),
        ]
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// Kills the Hound process tree and waits briefly for it to exit.
    pub async fn shutdown(&self) {
        self.closing.store(true, Ordering::SeqCst);
        let child = {
            let mut guard = self.child.lock().await;
            guard.take()
        };
        if let Some(mut child) = child {
            let _ = timeout(HOUND_SHUTDOWN_TIMEOUT, kill_child_tree(&mut child)).await;
        }
    }
}

/// Records one restart at `now` and returns its backoff delay, or `None` when
/// the window already holds [`HOUND_MAX_RESTARTS`] restarts.
fn next_restart_backoff(restarts: &mut Vec<Instant>, now: Instant) -> Option<Duration> {
    restarts.retain(|started| now.duration_since(*started) < HOUND_RESTART_WINDOW);
    if restarts.len() >= HOUND_MAX_RESTARTS {
        return None;
    }
    restarts.push(now);
    Some(HOUND_RESTART_BACKOFF[restarts.len() - 1])
}

impl Drop for HoundSupervisor {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.child.try_lock()
            && let Some(mut child) = guard.take()
        {
            #[cfg(windows)]
            if let Some(pid) = child.id() {
                let _ = std::process::Command::new(windows_system_binary("taskkill.exe"))
                    .arg("/PID")
                    .arg(pid.to_string())
                    .arg("/T")
                    .arg("/F")
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
            }
            let _ = child.start_kill();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

    type ManifestMutation = Box<dyn Fn(&mut serde_json::Value)>;

    fn temp_home() -> PathBuf {
        let counter = TEMP_COUNTER.fetch_add(1, Ordering::SeqCst);
        let path = std::env::temp_dir().join(format!(
            "openagent-hound-unit-{}-{counter}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        path
    }

    fn write_manifest(home: &Path, mutate: impl FnOnce(&mut serde_json::Value)) {
        fs::create_dir_all(home.join("venv/bin")).unwrap();
        fs::write(home.join("venv/bin/python"), b"python").unwrap();
        fs::write(home.join("venv/bin/hound"), b"hound").unwrap();
        let mut manifest = serde_json::json!({
            "schemaVersion": 1,
            "package": "hound-mcp",
            "version": HOUND_VERSION,
            "wheelSha256": HOUND_WHEEL_SHA256,
            "sourceRepository": HOUND_SOURCE_REPOSITORY,
            "sourceTag": HOUND_SOURCE_TAG,
            "sourceCommit": HOUND_SOURCE_COMMIT,
            "lockfileSha256": HOUND_LOCKFILE_SHA256,
            "pythonVersion": "3.14.11",
            "pythonExecutable": "venv/bin/python",
            "executable": "venv/bin/hound",
            "mcpVersion": HOUND_MCP_VERSION,
            "installedAt": "2026-01-01T00:00:00.000Z",
        });
        mutate(&mut manifest);
        fs::write(
            home.join("manifest.json"),
            serde_json::to_string_pretty(&manifest).unwrap(),
        )
        .unwrap();
    }

    fn env_with_home(home: &Path) -> impl Fn(&str) -> Option<String> {
        let home = home.to_string_lossy().into_owned();
        move |name| match name {
            ENV_HOUND_HOME => Some(home.clone()),
            "USERPROFILE" => Some(home.clone()),
            _ => None,
        }
    }

    #[test]
    fn resolves_verified_manifest_and_creates_runtime_directories() {
        let home = temp_home();
        write_manifest(&home, |_| {});
        let config = HoundLaunchConfig::resolve_optional(&env_with_home(&home)).unwrap();
        assert_ne!(config.port, 0);
        assert_eq!(config.home, fs::canonicalize(&home).unwrap());
        assert!(config.runtime_home.is_dir());
        assert!(config.temp_dir.is_dir());
        assert!(config.log_path.parent().unwrap().is_dir());
        assert!(config.python_executable.ends_with("venv/bin/python"));
        assert!(config.venv_bin.ends_with("venv/bin"));
        let _ = fs::remove_dir_all(home);
    }

    #[test]
    fn records_installed_profiles_and_always_includes_core() {
        let home = temp_home();
        write_manifest(&home, |manifest| {
            manifest["patches"] = serde_json::json!(["proxy-auto-session-v3"]);
            manifest["profiles"] = serde_json::json!(["documents", "browser", "documents"]);
        });
        let config = HoundLaunchConfig::resolve_optional(&env_with_home(&home)).unwrap();
        assert_eq!(config.profiles, vec!["core", "documents", "browser"]);
        let _ = fs::remove_dir_all(home);
    }

    #[test]
    fn resolves_default_location_under_managed_data_root() {
        let root = temp_home();
        let home = root.join("tools").join("hound").join(HOUND_VERSION);
        write_manifest(&home, |_| {});
        let root_text = root.to_string_lossy().into_owned();
        let read_env = move |name: &str| match name {
            "OPENAGENT_DATA_DIR" => Some(root_text.clone()),
            "USERPROFILE" => Some(root_text.clone()),
            _ => None,
        };
        let config = HoundLaunchConfig::resolve_optional(&read_env).unwrap();
        assert_eq!(config.home, fs::canonicalize(&home).unwrap());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn rejects_tampered_manifest_and_unprovisioned_home() {
        let cases: Vec<ManifestMutation> = vec![
            Box::new(|manifest| manifest["version"] = serde_json::json!("13.2.0")),
            Box::new(|manifest| manifest["mcpVersion"] = serde_json::json!("2.3.0")),
            Box::new(|manifest| manifest["wheelSha256"] = serde_json::json!("deadbeef")),
            Box::new(|manifest| manifest["lockfileSha256"] = serde_json::json!("deadbeef")),
            Box::new(|manifest| manifest["sourceCommit"] = serde_json::json!("deadbeef")),
            Box::new(|manifest| manifest["schemaVersion"] = serde_json::json!(2)),
            Box::new(|manifest| manifest["pythonVersion"] = serde_json::json!("3.10.12")),
            Box::new(|manifest| {
                manifest["pythonExecutable"] = serde_json::json!("../outside/python")
            }),
            Box::new(|manifest| manifest["executable"] = serde_json::json!("/etc/passwd")),
            Box::new(|manifest| manifest["executable"] = serde_json::json!("venv/bin/missing")),
            Box::new(|manifest| manifest["profiles"] = serde_json::json!(["core", "shell"])),
            Box::new(|manifest| manifest["patches"] = serde_json::json!(["unknown"])),
            Box::new(|manifest| manifest["extraField"] = serde_json::json!(true)),
        ];
        for (index, mutate) in cases.into_iter().enumerate() {
            let home = temp_home();
            write_manifest(&home, mutate);
            let result = HoundLaunchConfig::resolve_optional(&env_with_home(&home));
            assert!(result.is_err(), "case {index} should fail");
            let _ = fs::remove_dir_all(home);
        }

        let empty = temp_home();
        let error = HoundLaunchConfig::resolve_optional(&env_with_home(&empty))
            .err()
            .unwrap();
        assert!(error.message.contains("provision:hound"));
        let _ = fs::remove_dir_all(empty);
    }

    #[test]
    fn rejects_relative_hound_home_override() {
        let read_env = |name: &str| match name {
            ENV_HOUND_HOME => Some("relative/hound".to_owned()),
            "USERPROFILE" => Some("C:/Users/test".to_owned()),
            _ => None,
        };
        let error = HoundLaunchConfig::resolve_optional(&read_env)
            .err()
            .unwrap();
        assert!(error.message.contains("absolute path"));
    }

    #[test]
    fn child_environment_is_allowlisted_and_isolated() {
        let root = temp_home();
        let runtime_home = root.join("runtime-home");
        let temp_dir = root.join("temp");
        let venv_bin = root.join("venv/bin");
        let system_root = OsString::from(r"C:\Windows");
        let comspec = OsString::from(r"C:\Windows\System32\cmd.exe");
        let pathext = OsString::from(".EXE;.CMD");
        let env = build_child_env(
            &runtime_home,
            &temp_dir,
            &venv_bin,
            Some(&system_root),
            Some(&comspec),
            Some(&pathext),
        );
        let keys: Vec<String> = env
            .iter()
            .map(|(key, _)| key.to_string_lossy().into_owned())
            .collect();
        for required in [
            "HOME",
            "USERPROFILE",
            "APPDATA",
            "LOCALAPPDATA",
            "TEMP",
            "TMP",
            "PATH",
            "PYTHONNOUSERSITE",
            "PYTHONUTF8",
        ] {
            assert!(keys.iter().any(|key| key == required), "missing {required}");
        }
        for forbidden in [
            "BIFROST_MANAGEMENT_PASSWORD",
            "BIFROST_MANAGEMENT_USERNAME",
            "OPENAGENT_SIDECAR_TOKEN",
            "OPENAGENT_VAULT_TOKEN",
            "HOUND_SEARCH_SERPER_KEYS",
            "AWS_SECRET_ACCESS_KEY",
        ] {
            assert!(!keys.iter().any(|key| key == forbidden));
        }
        let path = env
            .iter()
            .find(|(key, _)| key == "PATH")
            .map(|(_, value)| value.to_string_lossy().into_owned())
            .unwrap();
        assert!(path.starts_with(&venv_bin.to_string_lossy().to_string()));
        let home = env
            .iter()
            .find(|(key, _)| key == "USERPROFILE")
            .map(|(_, value)| value.to_string_lossy().into_owned())
            .unwrap();
        assert_eq!(home, runtime_home.to_string_lossy());
        let _ = fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn live_hound_starts_and_stops_without_leaving_a_listener() {
        if std::env::var("OPENAGENT_RUN_HOUND_LIVE_TESTS")
            .ok()
            .as_deref()
            != Some("1")
        {
            return;
        }
        let supervisor = HoundSupervisor::start_managed("127.0.0.1")
            .await
            .expect("provisioned Hound should start");
        let port = supervisor.port();
        assert!(TcpStream::connect(("127.0.0.1", port)).await.is_ok());
        let env = supervisor.sidecar_env();
        assert!(env.iter().any(|(key, value)| key == ENV_HOUND_GATEWAY_URL
            && value == &format!("http://127.0.0.1:{port}/mcp")));
        assert!(env.iter().any(|(key, value)| key == ENV_HOUND_PROFILES
            && value.split(',').any(|profile| profile == "core")));
        supervisor.shutdown().await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(TcpStream::connect(("127.0.0.1", port)).await.is_err());
    }

    #[test]
    fn restart_budget_allows_three_then_pauses_until_the_window_resets() {
        let start = Instant::now();
        let mut restarts = Vec::new();
        assert_eq!(
            next_restart_backoff(&mut restarts, start),
            Some(Duration::from_secs(1))
        );
        assert_eq!(
            next_restart_backoff(&mut restarts, start + Duration::from_secs(5)),
            Some(Duration::from_secs(2))
        );
        assert_eq!(
            next_restart_backoff(&mut restarts, start + Duration::from_secs(10)),
            Some(Duration::from_secs(4))
        );
        assert_eq!(
            next_restart_backoff(&mut restarts, start + Duration::from_secs(20)),
            None
        );
        // The oldest entry leaves the window first, so one more restart is
        // allowed; its delay reflects the two entries still inside the window.
        assert_eq!(
            next_restart_backoff(&mut restarts, start + HOUND_RESTART_WINDOW),
            Some(Duration::from_secs(4))
        );
        // Once every entry has left the window, the backoff returns to step one.
        assert_eq!(
            next_restart_backoff(&mut restarts, start + HOUND_RESTART_WINDOW * 2),
            Some(Duration::from_secs(1))
        );
    }
}
