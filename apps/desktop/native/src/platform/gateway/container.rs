//! Managed Bifrost container lifecycle, ownership verification, and cleanup.
//!
//! Docker CLI processes are short-lived clients. Ownership is always derived
//! from the container identity returned by Docker and verified through labels,
//! mounts, port mappings, and hardening flags before any stop or remove call.

use std::collections::BTreeMap;
use std::fmt;
use std::future::Future;
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use serde::Deserialize;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;
use tokio::sync::{Mutex, RwLock, oneshot, watch};

use crate::contracts::{
    GatewayLifecycleState, GatewayMode, GatewayStatus, TypedError, TypedErrorCode, sanitize_detail,
};
use crate::platform::gateway::artifact::{
    ArtifactLocations, GatewayArtifactManifest, parse_semver, resolve_artifact_locations,
    sha256_hex, target_platform,
};
use crate::platform::gateway::http::probe_gateway_ready;
use crate::platform::gateway::state::{
    GatewayIdentity, GatewaySecretStore, ManagedGatewayPaths, ensure_gateway_directories,
    load_or_create_credentials, load_or_create_identity, remove_bifrost_config,
    resolve_managed_data_root, write_bifrost_config,
};
use crate::platform::supervisor::compute_backoff_duration;

const LABEL_MANAGED: &str = "openagent.managed";
const LABEL_GATEWAY_ID: &str = "openagent.gateway.id";
const LABEL_GATEWAY_PORT: &str = "openagent.gateway.port";
const LABEL_DATA_PATH: &str = "openagent.data.path.sha256";
const LABEL_ARTIFACT_DIGEST: &str = "openagent.artifact.digest";
const LABEL_ARTIFACT_VERSION: &str = "openagent.artifact.version";
const LABEL_ARTIFACT_REFERENCE: &str = "openagent.artifact.reference";

const DOCKER_STOP_GRACE_SECONDS: u64 = 5;
const DOCKER_COMMAND_OUTPUT_BYTES: usize = 8 * 1024 * 1024;
const DOCKER_PULL_TIMEOUT: Duration = Duration::from_secs(300);
const CONTAINER_POLL_INTERVAL: Duration = Duration::from_millis(400);
const MONITOR_STOP_TIMEOUT: Duration = Duration::from_secs(2);

/// Launch and supervision description for the app-owned Bifrost container.
#[derive(Clone)]
pub struct ContainerGatewayConfig {
    pub artifact: GatewayArtifactManifest,
    pub artifact_locations: ArtifactLocations,
    pub docker_executable: PathBuf,
    pub paths: ManagedGatewayPaths,
    pub port: u16,
    pub secret_store: Arc<dyn GatewaySecretStore>,
    pub startup_timeout: Duration,
    pub health_timeout: Duration,
    pub stop_timeout: Duration,
    pub cleanup_timeout: Duration,
    pub max_restarts: u32,
    pub base_backoff: Duration,
}

impl fmt::Debug for ContainerGatewayConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ContainerGatewayConfig")
            .field("artifact", &self.artifact)
            .field("artifact_locations", &self.artifact_locations)
            .field("docker_executable", &self.docker_executable)
            .field("paths", &self.paths)
            .field("port", &self.port)
            .field("startup_timeout", &self.startup_timeout)
            .field("health_timeout", &self.health_timeout)
            .field("stop_timeout", &self.stop_timeout)
            .field("cleanup_timeout", &self.cleanup_timeout)
            .field("max_restarts", &self.max_restarts)
            .field("base_backoff", &self.base_backoff)
            .finish()
    }
}

impl ContainerGatewayConfig {
    /// Resolves a production managed-gateway configuration from the environment.
    pub fn resolve_default(
        exe: &Path,
        read_env: &dyn Fn(&str) -> Option<String>,
        search_paths: &[PathBuf],
        secret_store: Arc<dyn GatewaySecretStore>,
    ) -> Result<Self, TypedError> {
        let artifact_locations = resolve_artifact_locations(exe, read_env)?;
        let artifact =
            GatewayArtifactManifest::load_verified(&artifact_locations, target_platform())?;
        let base_root = resolve_managed_data_root(read_env)?;
        let paths = ManagedGatewayPaths::from_base(&base_root, &artifact);
        let docker_executable = resolve_docker_executable(read_env, search_paths)?;
        let port = select_loopback_port()?;
        Ok(Self {
            artifact,
            artifact_locations,
            docker_executable,
            paths,
            port,
            secret_store,
            startup_timeout: Duration::from_secs(60),
            health_timeout: Duration::from_secs(3),
            stop_timeout: Duration::from_secs(10),
            cleanup_timeout: Duration::from_secs(10),
            max_restarts: 3,
            base_backoff: Duration::from_millis(250),
        })
    }

    pub fn with_port(mut self, port: u16) -> Self {
        self.port = port;
        self
    }

    fn validate(&self) -> Result<(), TypedError> {
        self.artifact.validate(target_platform())?;
        if self.port == 0 {
            return Err(TypedError::new(
                TypedErrorCode::GatewayStartupFailed,
                "Managed gateway port must be non-zero",
            ));
        }
        if self.docker_executable.as_os_str().is_empty() || !self.docker_executable.is_file() {
            return Err(TypedError::new(
                TypedErrorCode::GatewayDockerUnavailable,
                "Docker CLI executable is missing; install Docker Desktop or Kiri and restart OpenAgent",
            ));
        }
        if self.paths.data_dir.to_string_lossy().contains(',') {
            return Err(TypedError::new(
                TypedErrorCode::GatewayStartupFailed,
                "Managed gateway data path cannot contain a comma because Docker mount syntax reserves it",
            ));
        }
        Ok(())
    }
}

/// Resolves a trusted Docker CLI executable without accepting relative PATH entries.
pub fn resolve_docker_executable(
    read_env: &dyn Fn(&str) -> Option<String>,
    search_paths: &[PathBuf],
) -> Result<PathBuf, TypedError> {
    if let Some(explicit) = read_env("OPENAGENT_DOCKER_PATH")
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
    {
        let path = PathBuf::from(explicit);
        if !path.is_absolute() || !path.is_file() {
            return Err(TypedError::new(
                TypedErrorCode::GatewayDockerUnavailable,
                "OPENAGENT_DOCKER_PATH must point to an existing absolute Docker CLI path",
            ));
        }
        return Ok(path);
    }

    let mut candidates: Vec<PathBuf> = Vec::new();
    if cfg!(windows) {
        for (env_name, relative) in [
            ("ProgramFiles", r"Docker\Docker\resources\bin\docker.exe"),
            (
                "LOCALAPPDATA",
                r"Programs\Docker\Docker\resources\bin\docker.exe",
            ),
            ("LOCALAPPDATA", r"Kiri\bin\docker.exe"),
            ("ProgramFiles", r"Docker\Docker\resources\bin\docker.exe"),
        ] {
            if let Some(base) = read_env(env_name).filter(|value| !value.trim().is_empty()) {
                candidates.push(PathBuf::from(base).join(relative));
            }
        }
    } else {
        candidates.push(PathBuf::from("/usr/bin/docker"));
        candidates.push(PathBuf::from("/usr/local/bin/docker"));
        candidates.push(PathBuf::from("/opt/homebrew/bin/docker"));
    }
    for directory in search_paths {
        if !directory.is_absolute() {
            continue;
        }
        if cfg!(windows) {
            candidates.push(directory.join("docker.exe"));
        } else {
            candidates.push(directory.join("docker"));
        }
    }

    for candidate in candidates {
        if candidate.is_file() {
            return Ok(candidate);
        }
    }
    Err(TypedError::new(
        TypedErrorCode::GatewayDockerUnavailable,
        "Docker CLI not found. Install Docker Desktop or Kiri, or set OPENAGENT_DOCKER_PATH to docker.exe",
    ))
}

fn select_loopback_port() -> Result<u16, TypedError> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(|error| {
        TypedError::new(
            TypedErrorCode::GatewayStartupFailed,
            format!("Failed to select a loopback port for the managed gateway: {error}"),
        )
    })?;
    listener
        .local_addr()
        .map(|address| address.port())
        .map_err(|error| {
            TypedError::new(
                TypedErrorCode::GatewayStartupFailed,
                format!("Failed to read managed gateway loopback port: {error}"),
            )
        })
}

struct DockerCommandResult {
    exit_code: Option<i32>,
    stdout: String,
    stderr: String,
    timed_out: bool,
    spawn_error: Option<String>,
}

impl DockerCommandResult {
    fn success(&self) -> bool {
        !self.timed_out && self.spawn_error.is_none() && self.exit_code == Some(0)
    }
}

async fn run_docker(
    executable: &Path,
    args: &[String],
    timeout_duration: Duration,
) -> DockerCommandResult {
    let mut command = Command::new(executable);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .env_clear();
    const ALLOWED_ENV: &[&str] = &[
        "SystemRoot",
        "windir",
        "SystemDrive",
        "ComSpec",
        "PATHEXT",
        "PATH",
        "HOME",
        "USERPROFILE",
        "HOMEDRIVE",
        "HOMEPATH",
        "LOCALAPPDATA",
        "APPDATA",
        "ProgramFiles",
        "ProgramFiles(x86)",
        "ProgramData",
        "XDG_RUNTIME_DIR",
        "TMPDIR",
        "TEMP",
        "TMP",
    ];
    for key in ALLOWED_ENV {
        if let Some(value) = std::env::var_os(key) {
            command.env(key, value);
        }
    }

    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            return DockerCommandResult {
                exit_code: None,
                stdout: String::new(),
                stderr: String::new(),
                timed_out: false,
                spawn_error: Some(error.to_string()),
            };
        }
    };
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let io = async {
        let (out, err, status) = tokio::join!(
            read_bounded(stdout, DOCKER_COMMAND_OUTPUT_BYTES),
            read_bounded(stderr, DOCKER_COMMAND_OUTPUT_BYTES),
            child.wait()
        );
        (out, err, status)
    };
    match tokio::time::timeout(timeout_duration, io).await {
        Ok((out, err, status)) => DockerCommandResult {
            exit_code: status.ok().and_then(|value| value.code()),
            stdout: String::from_utf8_lossy(&out).into_owned(),
            stderr: String::from_utf8_lossy(&err).into_owned(),
            timed_out: false,
            spawn_error: None,
        },
        Err(_) => DockerCommandResult {
            exit_code: None,
            stdout: String::new(),
            stderr: String::new(),
            timed_out: true,
            spawn_error: None,
        },
    }
}

async fn read_bounded<R: AsyncRead + Unpin>(reader: Option<R>, limit: usize) -> Vec<u8> {
    let mut buffer = Vec::new();
    let Some(mut reader) = reader else {
        return buffer;
    };
    let mut chunk = [0_u8; 8192];
    loop {
        match reader.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            Ok(read) => {
                let remaining = limit.saturating_sub(buffer.len());
                if remaining == 0 {
                    break;
                }
                buffer.extend_from_slice(&chunk[..read.min(remaining)]);
            }
        }
    }
    buffer
}

fn docker_failure(action: &str, result: &DockerCommandResult) -> TypedError {
    if let Some(error) = &result.spawn_error {
        return TypedError::new(
            TypedErrorCode::GatewayDockerUnavailable,
            format!("Failed to launch Docker CLI while {action}: {error}"),
        );
    }
    if result.timed_out {
        return TypedError::new(
            TypedErrorCode::GatewayDockerUnavailable,
            format!("Docker CLI timed out while {action}"),
        );
    }
    let stderr = result.stderr.trim();
    let summary = if stderr.is_empty() {
        format!("exit code {:?}", result.exit_code)
    } else {
        let first_line = stderr.lines().next().unwrap_or("").trim();
        sanitize_detail(first_line).chars().take(240).collect()
    };
    TypedError::new(
        TypedErrorCode::GatewayDockerUnavailable,
        format!("Docker CLI failed while {action}: {summary}"),
    )
}

#[derive(Debug, Clone, Default, Deserialize)]
struct ImageInspect {
    #[serde(rename = "RepoDigests", default)]
    repo_digests: Vec<String>,
    #[serde(rename = "Os", default)]
    os: String,
    #[serde(rename = "Architecture", default)]
    architecture: String,
    #[serde(rename = "Config", default)]
    config: ImageConfig,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct ImageConfig {
    #[serde(rename = "User", default)]
    user: String,
    #[serde(rename = "ExposedPorts", default)]
    exposed_ports: BTreeMap<String, serde_json::Value>,
    #[serde(rename = "Entrypoint", default)]
    entrypoint: Vec<String>,
    #[serde(rename = "Cmd", default)]
    command: Vec<String>,
}

fn verify_image_inspect(
    inspect: &ImageInspect,
    manifest: &GatewayArtifactManifest,
) -> Result<(), TypedError> {
    if !inspect
        .repo_digests
        .iter()
        .any(|entry| entry == &manifest.image.reference)
    {
        return Err(TypedError::new(
            TypedErrorCode::GatewayArtifactIncompatible,
            format!(
                "Local Docker image does not match pinned digest {}",
                manifest.image.reference
            ),
        ));
    }
    if inspect.os != manifest.image.platform.os
        || inspect.architecture != manifest.image.platform.architecture
    {
        return Err(TypedError::new(
            TypedErrorCode::GatewayArtifactIncompatible,
            format!(
                "Pinned gateway image platform {}/{} does not match local image {}/{}",
                manifest.image.platform.os,
                manifest.image.platform.architecture,
                inspect.os,
                inspect.architecture
            ),
        ));
    }
    if inspect.config.user != manifest.image.user {
        return Err(TypedError::new(
            TypedErrorCode::GatewayArtifactIncompatible,
            "Pinned gateway image user does not match the verified artifact manifest",
        ));
    }
    let port_key = format!("{}/tcp", manifest.image.exposed_port);
    if !inspect.config.exposed_ports.contains_key(&port_key) {
        return Err(TypedError::new(
            TypedErrorCode::GatewayArtifactIncompatible,
            "Pinned gateway image does not expose the expected container port",
        ));
    }
    if inspect.config.entrypoint != manifest.image.entrypoint
        || inspect.config.command != manifest.image.command
    {
        return Err(TypedError::new(
            TypedErrorCode::GatewayArtifactIncompatible,
            "Pinned gateway image entrypoint or command does not match the verified artifact manifest",
        ));
    }
    Ok(())
}

async fn inspect_image(
    executable: &Path,
    reference: &str,
) -> Result<Option<ImageInspect>, TypedError> {
    let args = vec![
        "image".to_owned(),
        "inspect".to_owned(),
        "--format".to_owned(),
        "{{json .}}".to_owned(),
        reference.to_owned(),
    ];
    let result = run_docker(executable, &args, Duration::from_secs(20)).await;
    if result.spawn_error.is_some() || result.timed_out {
        return Err(docker_failure(
            "inspecting the pinned gateway image",
            &result,
        ));
    }
    if !result.success() {
        return Ok(None);
    }
    let parsed: ImageInspect = serde_json::from_str(result.stdout.trim()).map_err(|error| {
        TypedError::new(
            TypedErrorCode::GatewayArtifactInvalid,
            format!("Docker image inspection returned malformed JSON: {error}"),
        )
    })?;
    Ok(Some(parsed))
}

async fn ensure_image_verified(
    executable: &Path,
    manifest: &GatewayArtifactManifest,
) -> Result<(), TypedError> {
    if let Some(inspect) = inspect_image(executable, &manifest.image.reference).await? {
        verify_image_inspect(&inspect, manifest)?;
        return Ok(());
    }
    let args = vec!["pull".to_owned(), manifest.image.reference.clone()];
    let pull = run_docker(executable, &args, DOCKER_PULL_TIMEOUT).await;
    if !pull.success() {
        return Err(TypedError::new(
            TypedErrorCode::GatewayArtifactMissing,
            format!(
                "Failed to pull pinned managed gateway image {}; verify Docker is running and the registry is reachable ({})",
                manifest.image.reference,
                docker_failure("pulling the pinned gateway image", &pull).message
            ),
        ));
    }
    let inspect = inspect_image(executable, &manifest.image.reference)
        .await?
        .ok_or_else(|| {
            TypedError::new(
                TypedErrorCode::GatewayArtifactMissing,
                "Pinned managed gateway image is unavailable after pull",
            )
        })?;
    verify_image_inspect(&inspect, manifest)
}

async fn verify_docker_environment(
    executable: &Path,
    manifest: &GatewayArtifactManifest,
) -> Result<(), TypedError> {
    let info_args = vec![
        "info".to_owned(),
        "--format".to_owned(),
        "{{.OSType}}|{{.Architecture}}".to_owned(),
    ];
    let info = run_docker(executable, &info_args, Duration::from_secs(15)).await;
    if !info.success() {
        return Err(TypedError::new(
            TypedErrorCode::GatewayDockerUnavailable,
            format!(
                "Docker daemon is unavailable; start Docker Desktop or Kiri and retry ({})",
                docker_failure("checking Docker compatibility", &info).message
            ),
        ));
    }
    let normalized_info = info.stdout.trim().to_ascii_lowercase();
    let (os_type, architecture) = normalized_info.split_once('|').ok_or_else(|| {
        TypedError::new(
            TypedErrorCode::GatewayDockerUnavailable,
            "Docker returned an invalid compatibility summary",
        )
    })?;
    let normalized_arch = match architecture.trim() {
        "x86_64" | "amd64" => "amd64",
        "aarch64" | "arm64" => "arm64",
        other => other,
    };
    if os_type.trim() != manifest.image.platform.os
        || normalized_arch != manifest.image.platform.architecture
    {
        return Err(TypedError::new(
            TypedErrorCode::GatewayArtifactIncompatible,
            format!(
                "Docker is configured for {}/{} but the managed gateway artifact requires {}/{}",
                os_type.trim(),
                normalized_arch,
                manifest.image.platform.os,
                manifest.image.platform.architecture
            ),
        ));
    }

    let version_args = vec![
        "version".to_owned(),
        "--format".to_owned(),
        "{{.Server.Version}}".to_owned(),
    ];
    let version = run_docker(executable, &version_args, Duration::from_secs(15)).await;
    if !version.success() {
        return Err(docker_failure(
            "reading the Docker server version",
            &version,
        ));
    }
    let server_version = version.stdout.trim();
    let parsed = parse_semver(server_version).ok_or_else(|| {
        TypedError::new(
            TypedErrorCode::GatewayDockerUnavailable,
            format!("Docker returned an unparseable server version '{server_version}'"),
        )
    })?;
    let minimum = parse_semver(&manifest.compatibility.min_docker_version).ok_or_else(|| {
        TypedError::new(
            TypedErrorCode::GatewayArtifactInvalid,
            "Artifact manifest has an invalid minimum Docker version",
        )
    })?;
    if parsed < minimum {
        return Err(TypedError::new(
            TypedErrorCode::GatewayArtifactIncompatible,
            format!(
                "Docker server {server_version} is older than the required minimum {}",
                manifest.compatibility.min_docker_version
            ),
        ));
    }
    Ok(())
}

#[derive(Debug, Clone, Default, Deserialize)]
struct ContainerInspect {
    #[serde(rename = "Id", default)]
    id: String,
    #[serde(rename = "Name", default)]
    name: String,
    #[serde(rename = "State", default)]
    state: ContainerState,
    #[serde(rename = "Config", default)]
    config: ContainerConfig,
    #[serde(rename = "HostConfig", default)]
    host_config: ContainerHostConfig,
    #[serde(rename = "Mounts", default)]
    mounts: Vec<ContainerMount>,
    #[serde(rename = "NetworkSettings", default)]
    network_settings: ContainerNetworkSettings,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct ContainerState {
    #[serde(rename = "Status", default)]
    status: String,
    #[serde(rename = "Running", default)]
    running: bool,
    #[serde(rename = "ExitCode", default)]
    exit_code: i64,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct ContainerConfig {
    #[serde(rename = "Image", default)]
    image: String,
    #[serde(rename = "User", default)]
    user: String,
    #[serde(rename = "Labels", default)]
    labels: BTreeMap<String, String>,
    #[serde(rename = "Entrypoint", default)]
    entrypoint: Vec<String>,
    #[serde(rename = "Cmd", default)]
    command: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct ContainerHostConfig {
    #[serde(rename = "ReadonlyRootfs", default)]
    readonly_rootfs: bool,
    #[serde(rename = "CapDrop", default)]
    cap_drop: Vec<String>,
    #[serde(rename = "CapAdd", default)]
    cap_add: Vec<String>,
    #[serde(rename = "SecurityOpt", default)]
    security_opt: Vec<String>,
    #[serde(rename = "Privileged", default)]
    privileged: bool,
    #[serde(rename = "PortBindings", default)]
    port_bindings: BTreeMap<String, Vec<ContainerPortBinding>>,
    #[serde(rename = "NetworkMode", default)]
    network_mode: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct ContainerMount {
    #[serde(rename = "Type", default)]
    kind: String,
    #[serde(rename = "Source", default)]
    source: String,
    #[serde(rename = "Destination", default)]
    destination: String,
    #[serde(rename = "RW", default)]
    writable: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct ContainerNetworkSettings {
    #[serde(rename = "Ports", default)]
    ports: BTreeMap<String, Vec<ContainerPortBinding>>,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct ContainerPortBinding {
    #[serde(rename = "HostIp", default)]
    host_ip: String,
    #[serde(rename = "HostPort", default)]
    host_port: String,
}

async fn inspect_container(
    executable: &Path,
    target: &str,
) -> Result<Option<ContainerInspect>, TypedError> {
    let args = vec![
        "container".to_owned(),
        "inspect".to_owned(),
        "--format".to_owned(),
        "{{json .}}".to_owned(),
        target.to_owned(),
    ];
    let result = run_docker(executable, &args, Duration::from_secs(20)).await;
    if result.spawn_error.is_some() || result.timed_out {
        return Err(docker_failure(
            "inspecting a managed gateway container",
            &result,
        ));
    }
    if !result.success() {
        let stderr = result.stderr.to_ascii_lowercase();
        if stderr.contains("no such") || stderr.contains("not found") {
            return Ok(None);
        }
        return Err(docker_failure(
            "inspecting a managed gateway container",
            &result,
        ));
    }
    let parsed: ContainerInspect = serde_json::from_str(result.stdout.trim()).map_err(|error| {
        TypedError::new(
            TypedErrorCode::GatewayDockerUnavailable,
            format!("Docker container inspection returned malformed JSON: {error}"),
        )
    })?;
    Ok(Some(parsed))
}

fn container_name(gateway_id: &str) -> String {
    let prefix: String = gateway_id.chars().take(16).collect();
    format!("openagent-managed-gateway-{prefix}")
}

fn normalize_host_path(path: &Path) -> String {
    let canonical = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    normalize_path_text(&canonical.to_string_lossy())
}

fn normalize_path_text(text: &str) -> String {
    let replaced = text.replace('\\', "/");
    let without_prefix = replaced
        .strip_prefix("//?/")
        .or_else(|| replaced.strip_prefix("//./"))
        .unwrap_or(&replaced);
    let mut normalized = without_prefix.to_owned();
    if cfg!(windows) {
        if let Some(rest) = normalized.strip_prefix("/mnt/") {
            let bytes = rest.as_bytes();
            if bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b'/' {
                normalized = format!(
                    "{}:/{}",
                    (bytes[0] as char).to_ascii_lowercase(),
                    &rest[2..]
                );
            }
        }
        normalized = normalized.to_ascii_lowercase();
    }
    normalized.trim_end_matches('/').to_owned()
}

fn data_path_hash(data_dir: &Path) -> String {
    sha256_hex(normalize_host_path(data_dir).as_bytes())
}

struct ExpectedContainer<'a> {
    gateway_id: &'a str,
    port: u16,
    data_dir: &'a Path,
    manifest: &'a GatewayArtifactManifest,
}

fn expected_container_labels(expected: &ExpectedContainer<'_>) -> Vec<(String, String)> {
    vec![
        (LABEL_MANAGED.to_owned(), "true".to_owned()),
        (LABEL_GATEWAY_ID.to_owned(), expected.gateway_id.to_owned()),
        (LABEL_GATEWAY_PORT.to_owned(), expected.port.to_string()),
        (
            LABEL_DATA_PATH.to_owned(),
            data_path_hash(expected.data_dir),
        ),
        (
            LABEL_ARTIFACT_DIGEST.to_owned(),
            expected.manifest.image.digest.clone(),
        ),
        (
            LABEL_ARTIFACT_VERSION.to_owned(),
            expected.manifest.version.clone(),
        ),
        (
            LABEL_ARTIFACT_REFERENCE.to_owned(),
            expected.manifest.image.reference.clone(),
        ),
    ]
}

fn verify_container_ownership(
    inspect: &ContainerInspect,
    expected: &ExpectedContainer<'_>,
    allow_artifact_mismatch: bool,
) -> Result<(), TypedError> {
    let conflict = |message: String| {
        TypedError::new(
            TypedErrorCode::GatewayOwnershipConflict,
            format!(
                "Container {} is not a verified OpenAgent managed gateway; refusing to modify it: {message}",
                inspect.id.chars().take(12).collect::<String>()
            ),
        )
    };
    if inspect.id.len() != 64 || !inspect.id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(conflict("invalid container ID".to_owned()));
    }
    let expected_name = container_name(expected.gateway_id);
    if inspect.name.trim_start_matches('/') != expected_name {
        return Err(conflict(
            "container name does not match the managed gateway identity".to_owned(),
        ));
    }
    let labels = &inspect.config.labels;
    let required = [
        (LABEL_MANAGED, "true".to_owned()),
        (LABEL_GATEWAY_ID, expected.gateway_id.to_owned()),
        (LABEL_GATEWAY_PORT, expected.port.to_string()),
        (LABEL_DATA_PATH, data_path_hash(expected.data_dir)),
    ];
    for (key, value) in &required {
        if labels.get(*key) != Some(value) {
            return Err(conflict(format!("label {key} does not match")));
        }
    }
    let artifact_digest = labels
        .get(LABEL_ARTIFACT_DIGEST)
        .ok_or_else(|| conflict("missing artifact digest label".to_owned()))?;
    let artifact_reference = labels
        .get(LABEL_ARTIFACT_REFERENCE)
        .ok_or_else(|| conflict("missing artifact reference label".to_owned()))?;
    let artifact_version = labels
        .get(LABEL_ARTIFACT_VERSION)
        .ok_or_else(|| conflict("missing artifact version label".to_owned()))?;
    let digest_hex = artifact_digest
        .strip_prefix("sha256:")
        .filter(|value| value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .ok_or_else(|| conflict("invalid artifact digest label".to_owned()))?;
    if artifact_version.trim().is_empty()
        || artifact_reference
            != &format!("{}@sha256:{digest_hex}", expected.manifest.image.repository)
    {
        return Err(conflict("artifact labels are inconsistent".to_owned()));
    }
    if !allow_artifact_mismatch
        && (artifact_digest != &expected.manifest.image.digest
            || artifact_version != &expected.manifest.version
            || artifact_reference != &expected.manifest.image.reference)
    {
        return Err(conflict(
            "container artifact does not match the pinned manifest".to_owned(),
        ));
    }
    if inspect.config.image != *artifact_reference {
        return Err(conflict(
            "container image does not match its artifact labels".to_owned(),
        ));
    }
    if !allow_artifact_mismatch
        && (inspect.config.user != expected.manifest.image.user
            || inspect.config.entrypoint != expected.manifest.image.entrypoint
            || inspect.config.command != expected.manifest.image.command)
    {
        return Err(conflict(
            "container user, entrypoint, or command does not match".to_owned(),
        ));
    }
    if allow_artifact_mismatch
        && (inspect.config.user.trim().is_empty()
            || inspect.config.entrypoint.is_empty()
            || inspect.config.command.is_empty())
    {
        return Err(conflict(
            "container user, entrypoint, or command is missing".to_owned(),
        ));
    }
    if !inspect.host_config.readonly_rootfs
        || inspect.host_config.privileged
        || !inspect
            .host_config
            .cap_drop
            .iter()
            .any(|value| value.eq_ignore_ascii_case("ALL"))
        || !inspect.host_config.cap_add.is_empty()
        || !inspect
            .host_config
            .security_opt
            .iter()
            .any(|value| value.starts_with("no-new-privileges"))
        || inspect.host_config.network_mode == "host"
        || inspect.host_config.network_mode.starts_with("container:")
    {
        return Err(conflict(
            "container hardening flags do not match".to_owned(),
        ));
    }
    let data_volume = &expected.manifest.image.data_volume;
    let bind_mounts: Vec<&ContainerMount> = inspect
        .mounts
        .iter()
        .filter(|mount| mount.kind == "bind")
        .collect();
    if bind_mounts.len() != 1 {
        return Err(conflict("expected exactly one bind mount".to_owned()));
    }
    let data_mount = bind_mounts[0];
    if data_mount.destination != *data_volume
        || !data_mount.writable
        || normalize_path_text(&data_mount.source) != normalize_host_path(expected.data_dir)
    {
        return Err(conflict(
            "data mount does not match the managed gateway data directory".to_owned(),
        ));
    }
    if inspect
        .mounts
        .iter()
        .any(|mount| mount.destination == *data_volume && mount.kind != "bind")
    {
        return Err(conflict("data volume is not a bind mount".to_owned()));
    }
    verify_published_port(inspect, expected).map_err(conflict)?;
    Ok(())
}

fn verify_published_port(
    inspect: &ContainerInspect,
    expected: &ExpectedContainer<'_>,
) -> Result<(), String> {
    let port_key = format!("{}/tcp", expected.manifest.image.exposed_port);
    verify_port_map(&inspect.host_config.port_bindings, &port_key, expected.port)?;
    if inspect.state.running {
        verify_port_map(&inspect.network_settings.ports, &port_key, expected.port)?;
    }
    Ok(())
}

fn verify_port_map(
    ports: &BTreeMap<String, Vec<ContainerPortBinding>>,
    port_key: &str,
    expected_port: u16,
) -> Result<(), String> {
    for (key, bindings) in ports {
        if key != port_key && !bindings.is_empty() {
            return Err(format!("unexpected published port {key}"));
        }
    }
    let bindings = ports
        .get(port_key)
        .ok_or_else(|| "expected loopback port mapping is missing".to_owned())?;
    if bindings.len() != 1 {
        return Err("expected exactly one loopback port binding".to_owned());
    }
    let binding = &bindings[0];
    if binding.host_ip != "127.0.0.1" || binding.host_port != expected_port.to_string() {
        return Err("port mapping is not bound to the expected loopback port".to_owned());
    }
    Ok(())
}

fn container_uses_manifest(inspect: &ContainerInspect, manifest: &GatewayArtifactManifest) -> bool {
    let labels = &inspect.config.labels;
    inspect.config.image == manifest.image.reference
        && labels.get(LABEL_ARTIFACT_DIGEST) == Some(&manifest.image.digest)
        && labels.get(LABEL_ARTIFACT_VERSION) == Some(&manifest.version)
        && labels.get(LABEL_ARTIFACT_REFERENCE) == Some(&manifest.image.reference)
}

async fn harden_path_permissions(path: &Path, directory: bool) -> Result<(), TypedError> {
    #[cfg(not(windows))]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = if directory { 0o700 } else { 0o600 };
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).map_err(|error| {
            TypedError::new(
                TypedErrorCode::GatewayPermissionsFailed,
                format!(
                    "Failed to restrict managed gateway path permissions ({}): {error}",
                    path.display()
                ),
            )
        })?;
        Ok(())
    }
    #[cfg(windows)]
    {
        let system_root = std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        let system32 = system_root.join("System32");
        let whoami = system32.join("whoami.exe");
        let icacls = system32.join("icacls.exe");
        let whoami_result = run_system_tool(
            &whoami,
            &[
                "/user".to_owned(),
                "/fo".to_owned(),
                "csv".to_owned(),
                "/nh".to_owned(),
            ],
        )
        .await?;
        let sid = parse_windows_sid(&whoami_result).ok_or_else(|| {
            TypedError::new(
                TypedErrorCode::GatewayPermissionsFailed,
                "Failed to determine the current Windows user SID for managed gateway directory permissions",
            )
        })?;
        let grant = if directory {
            format!("*{sid}:(OI)(CI)F")
        } else {
            format!("*{sid}:F")
        };
        let args = vec![
            path.to_string_lossy().into_owned(),
            "/inheritance:r".to_owned(),
            "/grant:r".to_owned(),
            grant,
        ];
        run_system_tool(&icacls, &args).await?;
        Ok(())
    }
}

#[cfg(windows)]
async fn run_system_tool(executable: &Path, args: &[String]) -> Result<String, TypedError> {
    let mut command = Command::new(executable);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let output = tokio::time::timeout(Duration::from_secs(15), command.output())
        .await
        .map_err(|_| {
            TypedError::new(
                TypedErrorCode::GatewayPermissionsFailed,
                "Timed out while restricting managed gateway permissions",
            )
        })?
        .map_err(|error| {
            TypedError::new(
                TypedErrorCode::GatewayPermissionsFailed,
                format!("Failed to run Windows permission tool: {error}"),
            )
        })?;
    if !output.status.success() {
        return Err(TypedError::new(
            TypedErrorCode::GatewayPermissionsFailed,
            format!(
                "Failed to restrict managed gateway permissions (exit {:?})",
                output.status.code()
            ),
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

#[cfg(windows)]
fn parse_windows_sid(output: &str) -> Option<String> {
    output
        .split(',')
        .map(|field| field.trim().trim_matches('"'))
        .find(|field| {
            field.starts_with("S-1-")
                && field
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || byte == b'-' || byte == b'S')
        })
        .map(str::to_owned)
}

#[derive(Clone)]
struct ContainerBinding {
    container_id: String,
    gateway_id: String,
    port: u16,
}

struct ActiveMonitor {
    stop_tx: oneshot::Sender<()>,
    exited_rx: oneshot::Receiver<()>,
}

struct ResolvedContainer {
    gateway_id: String,
    port: u16,
    credentials: crate::platform::gateway::state::GatewayCredentials,
}

struct ContainerView {
    status: GatewayStatus,
}

struct ContainerInner {
    config: ContainerGatewayConfig,
    lifecycle_lock: Mutex<()>,
    active_monitor: Mutex<Option<ActiveMonitor>>,
    binding: Mutex<Option<ContainerBinding>>,
    resolved: RwLock<Option<ResolvedContainer>>,
    view: RwLock<ContainerView>,
    status: watch::Sender<GatewayStatus>,
    generation: AtomicU64,
    shutting_down: AtomicBool,
}

/// Owns the managed Bifrost container and its lifecycle snapshot.
#[derive(Clone)]
pub struct ContainerSupervisor {
    inner: Arc<ContainerInner>,
}

impl ContainerSupervisor {
    pub fn new(config: ContainerGatewayConfig) -> Self {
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
            inner: Arc::new(ContainerInner {
                config,
                lifecycle_lock: Mutex::new(()),
                active_monitor: Mutex::new(None),
                binding: Mutex::new(None),
                resolved: RwLock::new(None),
                view: RwLock::new(ContainerView { status: initial }),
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

    /// Returns the trusted managed gateway environment for the sidecar.
    pub async fn sidecar_env(&self) -> Result<Vec<(String, String)>, TypedError> {
        let guard = self.inner.resolved.read().await;
        let resolved = guard.as_ref().ok_or_else(|| {
            TypedError::new(
                TypedErrorCode::GatewayUnavailable,
                "Managed gateway credentials are not available until the gateway is ready",
            )
        })?;
        Ok(vec![
            (
                "BIFROST_MANAGEMENT_URL".to_owned(),
                format!("http://127.0.0.1:{}", resolved.port),
            ),
            (
                "BIFROST_MANAGEMENT_USERNAME".to_owned(),
                resolved.credentials.management_username.expose().to_owned(),
            ),
            (
                "BIFROST_MANAGEMENT_PASSWORD".to_owned(),
                resolved.credentials.management_password.expose().to_owned(),
            ),
            (
                "OPENAGENT_GATEWAY_ID".to_owned(),
                resolved.gateway_id.clone(),
            ),
            (
                "BIFROST_BASE_URL".to_owned(),
                format!("http://127.0.0.1:{}/v1", resolved.port),
            ),
        ])
    }

    pub async fn start(&self) -> Result<(), TypedError> {
        self.inner.shutting_down.store(false, Ordering::SeqCst);
        let _lock = self.inner.lifecycle_lock.lock().await;
        if self.status().state == GatewayLifecycleState::Running {
            return Ok(());
        }
        let generation = self.inner.generation.fetch_add(1, Ordering::SeqCst) + 1;
        self.update_status(|status| {
            status.state = GatewayLifecycleState::Starting;
            status.port = None;
            status.version = None;
            status.restart_count = 0;
            status.last_error = None;
        })
        .await;
        let result = self.start_locked(generation, true).await;
        if let Err(error) = &result {
            self.record_error(error).await;
        }
        result
    }

    pub async fn restart(&self) -> Result<(), TypedError> {
        self.inner.shutting_down.store(false, Ordering::SeqCst);
        let _lock = self.inner.lifecycle_lock.lock().await;
        let generation = self.inner.generation.fetch_add(1, Ordering::SeqCst) + 1;
        self.update_status(|status| {
            status.state = GatewayLifecycleState::Restarting;
            status.port = None;
            status.version = None;
            status.last_error = None;
        })
        .await;
        if let Err(error) = self.stop_active_container_locked().await {
            self.record_error(&error).await;
            return Err(error);
        }
        let result = self.start_locked(generation, true).await;
        if let Err(error) = &result {
            self.record_error(error).await;
        }
        result
    }

    pub async fn shutdown(&self) -> Result<(), TypedError> {
        self.inner.shutting_down.store(true, Ordering::SeqCst);
        self.inner.generation.fetch_add(1, Ordering::SeqCst);
        let _lock = self.inner.lifecycle_lock.lock().await;
        let stop_result = self.stop_active_container_locked().await;
        match stop_result {
            Ok(()) => {
                self.clear_resolved().await;
                self.update_status(|status| {
                    status.state = GatewayLifecycleState::Stopped;
                    status.port = None;
                    status.version = None;
                    status.last_error = None;
                })
                .await;
                Ok(())
            }
            Err(error) => {
                self.record_error(&error).await;
                Err(error)
            }
        }
    }
}

impl ContainerSupervisor {
    async fn update_status(&self, apply: impl FnOnce(&mut GatewayStatus)) -> GatewayStatus {
        let mut guard = self.inner.view.write().await;
        apply(&mut guard.status);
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
        self.clear_resolved().await;
        let state = if error.code == TypedErrorCode::GatewayCleanupPending {
            GatewayLifecycleState::CleanupPending
        } else {
            GatewayLifecycleState::Error
        };
        let message = error.to_string();
        self.update_status(|status| {
            status.state = state;
            status.port = None;
            status.version = None;
            status.last_error = Some(message);
        })
        .await;
    }

    async fn clear_resolved(&self) {
        *self.inner.resolved.write().await = None;
    }

    async fn stop_monitor_locked(&self) {
        let handle = {
            let mut guard = self.inner.active_monitor.lock().await;
            guard.take()
        };
        if let Some(monitor) = handle {
            let _ = monitor.stop_tx.send(());
            let _ = tokio::time::timeout(MONITOR_STOP_TIMEOUT, monitor.exited_rx).await;
        }
    }

    async fn stop_active_container_locked(&self) -> Result<(), TypedError> {
        self.stop_monitor_locked().await;
        let binding = {
            let guard = self.inner.binding.lock().await;
            guard.clone()
        };
        let Some(binding) = binding else {
            return Ok(());
        };
        let expected = ExpectedContainer {
            gateway_id: &binding.gateway_id,
            port: binding.port,
            data_dir: &self.inner.config.paths.data_dir,
            manifest: &self.inner.config.artifact,
        };
        let result =
            stop_and_remove_owned(&self.inner.config, &binding.container_id, &expected, true).await;
        if result.is_ok() {
            let mut guard = self.inner.binding.lock().await;
            *guard = None;
        }
        result
    }
}

fn cleanup_pending(message: impl Into<String>) -> TypedError {
    TypedError::new(TypedErrorCode::GatewayCleanupPending, message)
}

async fn inspect_for_cleanup(
    executable: &Path,
    target: &str,
) -> Result<Option<ContainerInspect>, TypedError> {
    inspect_container(executable, target)
        .await
        .map_err(|error| {
            cleanup_pending(format!(
                "Could not verify managed gateway container state: {}",
                error.message
            ))
        })
}

async fn stop_and_remove_owned(
    config: &ContainerGatewayConfig,
    target: &str,
    expected: &ExpectedContainer<'_>,
    allow_artifact_mismatch: bool,
) -> Result<(), TypedError> {
    let docker = &config.docker_executable;
    let mut current = inspect_for_cleanup(docker, target).await?;
    let Some(inspect) = current.take() else {
        return Ok(());
    };
    verify_container_ownership(&inspect, expected, allow_artifact_mismatch)?;
    let id = inspect.id.clone();
    current = Some(inspect);

    if current
        .as_ref()
        .is_some_and(|container| container.state.running)
    {
        let stop_args = vec![
            "stop".to_owned(),
            "-t".to_owned(),
            DOCKER_STOP_GRACE_SECONDS.to_string(),
            id.clone(),
        ];
        let _ = run_docker(docker, &stop_args, config.stop_timeout).await;
        current = inspect_for_cleanup(docker, &id).await?;
        if current
            .as_ref()
            .is_some_and(|container| container.state.running)
        {
            let kill_args = vec!["kill".to_owned(), id.clone()];
            let _ = run_docker(docker, &kill_args, config.cleanup_timeout).await;
            let force_remove_args = vec!["rm".to_owned(), "-f".to_owned(), id.clone()];
            let _ = run_docker(docker, &force_remove_args, config.cleanup_timeout).await;
            current = inspect_for_cleanup(docker, &id).await?;
        } else if current.is_some() {
            let remove_args = vec!["rm".to_owned(), id.clone()];
            let _ = run_docker(docker, &remove_args, config.cleanup_timeout).await;
            current = inspect_for_cleanup(docker, &id).await?;
        }
    } else {
        let remove_args = vec!["rm".to_owned(), id.clone()];
        let _ = run_docker(docker, &remove_args, config.cleanup_timeout).await;
        current = inspect_for_cleanup(docker, &id).await?;
    }

    match current {
        None => Ok(()),
        Some(container) if !container.state.running => Err(cleanup_pending(
            "Managed gateway termination was confirmed, but container removal could not be confirmed",
        )),
        Some(_) => Err(cleanup_pending(
            "Managed gateway stop could not be confirmed after bounded graceful and forced cleanup",
        )),
    }
}

impl ContainerSupervisor {
    fn is_cancelled(&self, generation: u64) -> bool {
        self.inner.shutting_down.load(Ordering::SeqCst)
            || self.inner.generation.load(Ordering::SeqCst) != generation
    }

    async fn start_locked(
        &self,
        generation: u64,
        reset_restart_count: bool,
    ) -> Result<(), TypedError> {
        let config = &self.inner.config;
        config.validate()?;
        let current_manifest =
            GatewayArtifactManifest::load_verified(&config.artifact_locations, target_platform())?;
        if current_manifest != config.artifact {
            return Err(TypedError::new(
                TypedErrorCode::GatewayArtifactTampered,
                "Managed gateway artifact manifest changed while the runtime was configured; refusing to start",
            ));
        }
        verify_docker_environment(&config.docker_executable, &config.artifact).await?;
        let (identity, credentials) = prepare_gateway_state(config).await?;
        let expected = ExpectedContainer {
            gateway_id: &identity.gateway_id,
            port: config.port,
            data_dir: &config.paths.data_dir,
            manifest: &config.artifact,
        };
        let expected_name = container_name(&identity.gateway_id);
        let existing = inspect_container(&config.docker_executable, &expected_name)
            .await
            .map_err(|error| {
                TypedError::new(
                    TypedErrorCode::GatewayStartupFailed,
                    format!(
                        "Failed to inspect managed gateway container: {}",
                        error.message
                    ),
                )
            })?;

        if let Some(existing) = existing {
            verify_container_ownership(&existing, &expected, true)?;
            if existing.state.running
                && container_uses_manifest(&existing, &config.artifact)
                && !self.is_cancelled(generation)
                && let Ok(version) = probe_gateway_ready(
                    config.port,
                    &credentials.management_username,
                    &credentials.management_password,
                    &config.artifact.version,
                    config.health_timeout,
                )
                .await
            {
                let binding = ContainerBinding {
                    container_id: existing.id.clone(),
                    gateway_id: identity.gateway_id.clone(),
                    port: config.port,
                };
                if let Err(error) = remove_bifrost_config_with_retry(&config.paths).await {
                    let cleanup =
                        stop_and_remove_owned(config, &existing.id, &expected, true).await;
                    return Err(match cleanup {
                        Ok(()) => error,
                        Err(cleanup_error) => merge_cleanup_error(cleanup_error, &error),
                    });
                }
                {
                    let mut guard = self.inner.binding.lock().await;
                    *guard = Some(binding.clone());
                }
                {
                    let mut guard = self.inner.resolved.write().await;
                    *guard = Some(ResolvedContainer {
                        gateway_id: identity.gateway_id.clone(),
                        port: config.port,
                        credentials,
                    });
                }
                self.update_status(|status| {
                    status.state = GatewayLifecycleState::Running;
                    status.port = Some(config.port);
                    status.version = Some(version);
                    status.inference_ready = true;
                    status.gateway_id = Some(identity.gateway_id.clone());
                    status.last_error = None;
                    if reset_restart_count {
                        status.restart_count = 0;
                    }
                })
                .await;
                self.spawn_monitor(generation, binding).await;
                return Ok(());
            }
            stop_and_remove_owned(config, &existing.id, &expected, true).await?;
            let mut guard = self.inner.binding.lock().await;
            *guard = None;
        }

        if self.is_cancelled(generation) {
            return Err(TypedError::new(
                TypedErrorCode::GatewayStartupFailed,
                "Managed gateway startup was cancelled",
            ));
        }
        ensure_loopback_port_available(config.port)?;

        ensure_image_verified(&config.docker_executable, &config.artifact).await?;
        write_bifrost_config(
            &config.paths,
            &credentials,
            &config.artifact.image.data_volume,
        )?;
        if let Err(error) = harden_path_permissions(&config.paths.config_file, false).await {
            let _ = remove_bifrost_config(&config.paths);
            return Err(error);
        }
        let result = self
            .create_container_and_wait(
                generation,
                &identity,
                &credentials,
                &expected,
                reset_restart_count,
            )
            .await;
        if result.is_err() {
            let _ = remove_bifrost_config(&config.paths);
        }
        result
    }
}

async fn prepare_gateway_state(
    config: &ContainerGatewayConfig,
) -> Result<
    (
        GatewayIdentity,
        crate::platform::gateway::state::GatewayCredentials,
    ),
    TypedError,
> {
    ensure_gateway_directories(&config.paths)?;
    harden_path_permissions(&config.paths.gateway_root, true).await?;
    harden_path_permissions(&config.paths.data_dir, true).await?;
    let identity = load_or_create_identity(&config.paths)?;
    harden_path_permissions(&config.paths.identity_file, false).await?;
    let (credentials, _created) =
        load_or_create_credentials(&config.paths, &identity, config.secret_store.as_ref())?;
    Ok((identity, credentials))
}

fn merge_cleanup_error(cleanup: TypedError, primary: &TypedError) -> TypedError {
    if cleanup.code == TypedErrorCode::GatewayCleanupPending {
        TypedError::new(
            TypedErrorCode::GatewayCleanupPending,
            format!(
                "{}; original gateway failure: {}",
                cleanup.message, primary.message
            ),
        )
    } else {
        cleanup
    }
}

async fn remove_bifrost_config_with_retry(paths: &ManagedGatewayPaths) -> Result<(), TypedError> {
    let mut last_error = None;
    for attempt in 0..5 {
        match remove_bifrost_config(paths) {
            Ok(()) => return Ok(()),
            Err(error) => last_error = Some(error),
        }
        if attempt < 4 {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
    Err(last_error.unwrap_or_else(|| {
        TypedError::new(
            TypedErrorCode::GatewayStartupFailed,
            "Failed to remove managed gateway bootstrap config",
        )
    }))
}

fn ensure_loopback_port_available(port: u16) -> Result<(), TypedError> {
    match TcpListener::bind((Ipv4Addr::LOCALHOST, port)) {
        Ok(listener) => {
            drop(listener);
            Ok(())
        }
        Err(_) => {
            let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
            if TcpStream::connect_timeout(&address, Duration::from_millis(200)).is_ok() {
                return Err(TypedError::new(
                    TypedErrorCode::GatewayStartupFailed,
                    format!("Managed gateway port 127.0.0.1:{port} is already in use"),
                ));
            }
            // On Windows, closing connections can leave TIME_WAIT entries that block
            // bind even though no listener owns the port; Docker reports real conflicts.
            Ok(())
        }
    }
}

fn docker_bind_source(path: &Path) -> String {
    let canonical = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let text = canonical.to_string_lossy();
    #[cfg(windows)]
    {
        let without_prefix = text.strip_prefix(r"\?\").unwrap_or(&text);
        without_prefix.replace('\\', "/")
    }
    #[cfg(not(windows))]
    {
        text.into_owned()
    }
}

fn build_run_args(
    config: &ContainerGatewayConfig,
    identity: &GatewayIdentity,
    expected: &ExpectedContainer<'_>,
) -> Vec<String> {
    let mut args = vec![
        "run".to_owned(),
        "-d".to_owned(),
        "--pull=never".to_owned(),
        "--name".to_owned(),
        container_name(&identity.gateway_id),
        "--user".to_owned(),
        config.artifact.image.user.clone(),
        "--restart".to_owned(),
        "no".to_owned(),
        "--cap-drop".to_owned(),
        "ALL".to_owned(),
        "--security-opt".to_owned(),
        "no-new-privileges".to_owned(),
        "--read-only".to_owned(),
        "--tmpfs".to_owned(),
        "/tmp:rw,noexec,nosuid,nodev,size=64m".to_owned(),
        "--add-host".to_owned(),
        "host.docker.internal:host-gateway".to_owned(),
    ];
    for (key, value) in expected_container_labels(expected) {
        args.push("--label".to_owned());
        args.push(format!("{key}={value}"));
    }
    args.push("--mount".to_owned());
    args.push(format!(
        "type=bind,source={},target={}",
        docker_bind_source(&config.paths.data_dir),
        config.artifact.image.data_volume
    ));
    args.push("--publish".to_owned());
    args.push(format!(
        "127.0.0.1:{}:{}",
        config.port, config.artifact.image.exposed_port
    ));
    args.push(config.artifact.image.reference.clone());
    args
}

impl ContainerSupervisor {
    async fn cleanup_failed_start(
        &self,
        expected: &ExpectedContainer<'_>,
        binding: &ContainerBinding,
        primary: TypedError,
    ) -> TypedError {
        let cleanup =
            stop_and_remove_owned(&self.inner.config, &binding.container_id, expected, false).await;
        match cleanup {
            Ok(()) => {
                let mut guard = self.inner.binding.lock().await;
                if guard
                    .as_ref()
                    .is_some_and(|current| current.container_id == binding.container_id)
                {
                    *guard = None;
                }
                let _ = remove_bifrost_config_with_retry(&self.inner.config.paths).await;
                primary
            }
            Err(cleanup_error) => merge_cleanup_error(cleanup_error, &primary),
        }
    }

    async fn create_container_and_wait(
        &self,
        generation: u64,
        identity: &GatewayIdentity,
        credentials: &crate::platform::gateway::state::GatewayCredentials,
        expected: &ExpectedContainer<'_>,
        reset_restart_count: bool,
    ) -> Result<(), TypedError> {
        let config = &self.inner.config;
        let docker = &config.docker_executable;
        let args = build_run_args(config, identity, expected);
        let run = run_docker(docker, &args, config.startup_timeout).await;
        if !run.success() {
            return Err(TypedError::new(
                TypedErrorCode::GatewayStartupFailed,
                format!(
                    "Failed to start managed gateway container: {}",
                    docker_failure("starting the managed gateway container", &run).message
                ),
            ));
        }
        let container_id = run.stdout.trim().to_owned();
        if container_id.len() != 64 || !container_id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(TypedError::new(
                TypedErrorCode::GatewayStartupFailed,
                "Docker did not return a valid container identity when starting the managed gateway",
            ));
        }
        let binding = ContainerBinding {
            container_id: container_id.clone(),
            gateway_id: identity.gateway_id.clone(),
            port: config.port,
        };
        let inspect = inspect_container(docker, &container_id)
            .await
            .map_err(|error| {
                TypedError::new(
                    TypedErrorCode::GatewayStartupFailed,
                    format!(
                        "Failed to verify the newly started gateway container: {}",
                        error.message
                    ),
                )
            })?;
        let Some(inspect) = inspect else {
            return Err(TypedError::new(
                TypedErrorCode::GatewayStartupFailed,
                "Managed gateway container disappeared immediately after creation",
            ));
        };
        if let Err(error) = verify_container_ownership(&inspect, expected, false) {
            let labels = &inspect.config.labels;
            if labels.get(LABEL_MANAGED).map(String::as_str) == Some("true")
                && labels.get(LABEL_GATEWAY_ID) == Some(&identity.gateway_id)
            {
                let remove_args = vec!["rm".to_owned(), "-f".to_owned(), container_id];
                let _ = run_docker(docker, &remove_args, config.cleanup_timeout).await;
            }
            return Err(error);
        }
        {
            let mut guard = self.inner.binding.lock().await;
            *guard = Some(binding.clone());
        }

        let deadline = Instant::now() + config.startup_timeout;
        let version = loop {
            if self.is_cancelled(generation) {
                return Err(self
                    .cleanup_failed_start(
                        expected,
                        &binding,
                        TypedError::new(
                            TypedErrorCode::GatewayStartupFailed,
                            "Managed gateway startup was cancelled",
                        ),
                    )
                    .await);
            }
            match inspect_container(docker, &container_id).await {
                Ok(Some(current)) if current.id == container_id && !current.state.running => {
                    let primary = TypedError::new(
                        TypedErrorCode::GatewayStartupFailed,
                        format!(
                            "Managed gateway exited before becoming ready (status {}, exit code {})",
                            current.state.status, current.state.exit_code
                        ),
                    );
                    return Err(self.cleanup_failed_start(expected, &binding, primary).await);
                }
                Ok(Some(current)) if current.id == container_id => {}
                Ok(None) => {
                    let primary = TypedError::new(
                        TypedErrorCode::GatewayStartupFailed,
                        "Managed gateway container disappeared before becoming ready",
                    );
                    return Err(self.cleanup_failed_start(expected, &binding, primary).await);
                }
                Ok(Some(_)) => {
                    let primary = TypedError::new(
                        TypedErrorCode::GatewayOwnershipConflict,
                        "Managed gateway container identity changed while starting",
                    );
                    return Err(self.cleanup_failed_start(expected, &binding, primary).await);
                }
                Err(_error) => {}
            }

            match probe_gateway_ready(
                config.port,
                &credentials.management_username,
                &credentials.management_password,
                &config.artifact.version,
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
                    return Err(self.cleanup_failed_start(expected, &binding, error).await);
                }
                Err(error) => {
                    if Instant::now() >= deadline {
                        let primary = TypedError::new(
                            TypedErrorCode::GatewayStartupFailed,
                            format!(
                                "Managed gateway did not become ready within {} ms: {}",
                                config.startup_timeout.as_millis(),
                                error.message
                            ),
                        );
                        return Err(self.cleanup_failed_start(expected, &binding, primary).await);
                    }
                }
            }
            tokio::time::sleep(Duration::from_millis(150)).await;
        };

        if let Err(error) = remove_bifrost_config_with_retry(&config.paths).await {
            return Err(self.cleanup_failed_start(expected, &binding, error).await);
        }
        {
            let mut guard = self.inner.resolved.write().await;
            *guard = Some(ResolvedContainer {
                gateway_id: identity.gateway_id.clone(),
                port: config.port,
                credentials: credentials.clone(),
            });
        }
        self.update_status(|status| {
            status.state = GatewayLifecycleState::Running;
            status.port = Some(config.port);
            status.version = Some(version);
            status.inference_ready = true;
            status.gateway_id = Some(identity.gateway_id.clone());
            status.last_error = None;
            if reset_restart_count {
                status.restart_count = 0;
            }
        })
        .await;
        self.spawn_monitor(generation, binding).await;
        Ok(())
    }

    async fn spawn_monitor(&self, generation: u64, binding: ContainerBinding) {
        let (stop_tx, mut stop_rx) = oneshot::channel::<()>();
        let (exited_tx, exited_rx) = oneshot::channel::<()>();
        {
            let mut guard = self.inner.active_monitor.lock().await;
            *guard = Some(ActiveMonitor { stop_tx, exited_rx });
        }
        let supervisor = self.clone();
        let docker = self.inner.config.docker_executable.clone();
        tokio::spawn(async move {
            let mut consecutive_failures = 0_u32;
            let reason = loop {
                tokio::select! {
                    _ = &mut stop_rx => {
                        let _ = exited_tx.send(());
                        return;
                    }
                    _ = tokio::time::sleep(CONTAINER_POLL_INTERVAL) => {
                        match inspect_container(&docker, &binding.container_id).await {
                            Ok(Some(current))
                                if current.id == binding.container_id && current.state.running => {
                                consecutive_failures = 0;
                            }
                            Ok(Some(current)) if current.id == binding.container_id => {
                                break Some(format!(
                                    "Managed gateway container exited unexpectedly (status {}, exit code {})",
                                    current.state.status, current.state.exit_code
                                ));
                            }
                            Ok(None) => {
                                break Some(
                                    "Managed gateway container disappeared unexpectedly".to_owned(),
                                );
                            }
                            Ok(Some(_)) => {
                                break Some(
                                    "Managed gateway container identity changed unexpectedly".to_owned(),
                                );
                            }
                            Err(error) => {
                                consecutive_failures = consecutive_failures.saturating_add(1);
                                if consecutive_failures >= 3 {
                                    break Some(format!(
                                        "Managed gateway container state could not be verified: {}",
                                        error.message
                                    ));
                                }
                            }
                        }
                    }
                }
            };
            let _ = exited_tx.send(());
            if let Some(reason) = reason
                && !supervisor.inner.shutting_down.load(Ordering::SeqCst)
                && supervisor.inner.generation.load(Ordering::SeqCst) == generation
            {
                supervisor.recover_from_crash(generation, reason).await;
            }
        });
    }
}

impl ContainerSupervisor {
    fn recover_from_crash(
        &self,
        mut expected_generation: u64,
        initial_reason: String,
    ) -> Pin<Box<dyn Future<Output = ()> + Send>> {
        let supervisor = self.clone();
        Box::pin(async move {
            let mut last_reason = initial_reason;
            supervisor
                .update_status(|status| {
                    status.state = GatewayLifecycleState::Restarting;
                    status.port = None;
                    status.version = None;
                    status.last_error = Some(last_reason.clone());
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
                    .update_status(|status| {
                        status.state = GatewayLifecycleState::Restarting;
                        status.restart_count = next_count;
                        status.port = None;
                        status.version = None;
                        status.last_error = Some(last_reason.clone());
                    })
                    .await;
                supervisor.stop_monitor_locked().await;
                match supervisor.start_locked(expected_generation, false).await {
                    Ok(()) => return,
                    Err(error) => last_reason = error.to_string(),
                }
            }
            supervisor.clear_resolved().await;
            supervisor
                .update_status(|status| {
                    status.state = GatewayLifecycleState::Error;
                    status.port = None;
                    status.version = None;
                    status.last_error = Some(format!("MaxRestartsExceeded: {last_reason}"));
                })
                .await;
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ContainerConfig, ContainerHostConfig, ContainerInspect, ContainerMount,
        ContainerNetworkSettings, ContainerPortBinding, ContainerState, ExpectedContainer,
        ImageConfig, ImageInspect, LABEL_ARTIFACT_DIGEST, LABEL_ARTIFACT_REFERENCE,
        LABEL_ARTIFACT_VERSION, LABEL_DATA_PATH, LABEL_GATEWAY_ID, LABEL_GATEWAY_PORT,
        LABEL_MANAGED, build_run_args, harden_path_permissions, normalize_path_text,
        resolve_docker_executable, verify_container_ownership, verify_image_inspect,
    };
    use crate::contracts::TypedErrorCode;
    use crate::platform::gateway::artifact::{ArtifactLocations, GatewayArtifactManifest};
    use crate::platform::gateway::container::ContainerGatewayConfig;
    use crate::platform::gateway::state::{InMemoryGatewaySecretStore, ManagedGatewayPaths};
    use std::collections::BTreeMap;
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::time::Duration;

    fn test_manifest() -> GatewayArtifactManifest {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("gateway-artifact.json");
        GatewayArtifactManifest::load_verified(
            &ArtifactLocations {
                manifest_path: path,
                package_manifest_path: None,
            },
            "windows-x64",
        )
        .expect("manifest")
    }

    fn sample_inspect(
        manifest: &GatewayArtifactManifest,
        gateway_id: &str,
        data_dir: &std::path::Path,
        port: u16,
    ) -> ContainerInspect {
        let expected = ExpectedContainer {
            gateway_id,
            port,
            data_dir,
            manifest,
        };
        let labels: BTreeMap<String, String> = super::expected_container_labels(&expected)
            .into_iter()
            .collect();
        let port_key = format!("{}/tcp", manifest.image.exposed_port);
        let binding = ContainerPortBinding {
            host_ip: "127.0.0.1".to_owned(),
            host_port: port.to_string(),
        };
        let mut port_bindings = BTreeMap::new();
        port_bindings.insert(port_key.clone(), vec![binding.clone()]);
        let mut network_ports = BTreeMap::new();
        network_ports.insert(port_key, vec![binding]);
        ContainerInspect {
            id: "a".repeat(64),
            name: format!("/openagent-managed-gateway-{}", &gateway_id[..16]),
            state: ContainerState {
                status: "running".to_owned(),
                running: true,
                exit_code: 0,
            },
            config: ContainerConfig {
                image: manifest.image.reference.clone(),
                user: manifest.image.user.clone(),
                labels,
                entrypoint: manifest.image.entrypoint.clone(),
                command: manifest.image.command.clone(),
            },
            host_config: ContainerHostConfig {
                readonly_rootfs: true,
                cap_drop: vec!["ALL".to_owned()],
                cap_add: Vec::new(),
                security_opt: vec!["no-new-privileges".to_owned()],
                privileged: false,
                port_bindings,
                network_mode: "bridge".to_owned(),
            },
            mounts: vec![
                ContainerMount {
                    kind: "bind".to_owned(),
                    source: data_dir.to_string_lossy().into_owned(),
                    destination: manifest.image.data_volume.clone(),
                    writable: true,
                },
                ContainerMount {
                    kind: "tmpfs".to_owned(),
                    source: String::new(),
                    destination: "/tmp".to_owned(),
                    writable: true,
                },
            ],
            network_settings: ContainerNetworkSettings {
                ports: network_ports,
            },
        }
    }

    #[test]
    fn verifies_owned_container_and_rejects_mismatches() {
        let temp = tempfile::tempdir().expect("tempdir");
        let manifest = test_manifest();
        let gateway_id = "0123456789abcdef0123456789abcdef";
        let data_dir = temp.path().join("gateway").join("data");
        std::fs::create_dir_all(&data_dir).expect("data dir");
        let port = 19091_u16;
        let expected = ExpectedContainer {
            gateway_id,
            port,
            data_dir: &data_dir,
            manifest: &manifest,
        };
        let baseline = sample_inspect(&manifest, gateway_id, &data_dir, port);
        verify_container_ownership(&baseline, &expected, false).expect("valid owned container");

        let manifest_reference = manifest.image.reference.clone();
        type InspectMutation = Box<dyn Fn(&mut ContainerInspect)>;
        let mut mutations: Vec<InspectMutation> = vec![
            Box::new(|c| c.name = "/unrelated".to_owned()),
            Box::new(|c| {
                c.config.labels.remove(LABEL_MANAGED);
            }),
            Box::new(|c| {
                c.config
                    .labels
                    .insert(LABEL_GATEWAY_ID.to_owned(), "f".repeat(32));
            }),
            Box::new(|c| {
                c.config
                    .labels
                    .insert(LABEL_GATEWAY_PORT.to_owned(), "1".to_owned());
            }),
            Box::new(|c| {
                c.config
                    .labels
                    .insert(LABEL_DATA_PATH.to_owned(), "0".repeat(64));
            }),
            Box::new(move |c| c.config.image = manifest_reference.clone() + "x"),
            Box::new(|c| c.config.user = "0:0".to_owned()),
            Box::new(|c| c.host_config.readonly_rootfs = false),
            Box::new(|c| c.host_config.cap_drop.clear()),
            Box::new(|c| c.host_config.privileged = true),
            Box::new(|c| c.host_config.security_opt.clear()),
            Box::new(|c| c.host_config.network_mode = "host".to_owned()),
            Box::new(|c| c.mounts[0].destination = "/wrong".to_owned()),
            Box::new(|c| c.mounts[0].source = "/tmp/other".to_owned()),
            Box::new(|c| c.mounts[0].writable = false),
            Box::new(|c| {
                c.mounts.push(ContainerMount {
                    kind: "bind".to_owned(),
                    source: "/tmp/extra".to_owned(),
                    destination: "/extra".to_owned(),
                    writable: true,
                });
            }),
            Box::new(|c| {
                c.host_config.port_bindings.get_mut("8080/tcp").unwrap()[0].host_ip =
                    "0.0.0.0".to_owned();
            }),
            Box::new(|c| {
                c.host_config.port_bindings.get_mut("8080/tcp").unwrap()[0].host_port =
                    "18080".to_owned();
            }),
            Box::new(|c| c.network_settings.ports.clear()),
            Box::new(|c| c.id = "short".to_owned()),
        ];
        for mutate in mutations.drain(..) {
            let mut candidate = baseline.clone();
            mutate(&mut candidate);
            let error = verify_container_ownership(&candidate, &expected, false)
                .expect_err("mismatch must be rejected");
            assert_eq!(error.code, TypedErrorCode::GatewayOwnershipConflict);
        }
    }

    #[test]
    fn accepts_owned_stale_artifact_for_upgrade_but_requires_labels() {
        let temp = tempfile::tempdir().expect("tempdir");
        let manifest = test_manifest();
        let gateway_id = "fedcba9876543210fedcba9876543210";
        let data_dir = temp.path().join("gateway").join("data");
        std::fs::create_dir_all(&data_dir).expect("data dir");
        let expected = ExpectedContainer {
            gateway_id,
            port: 19092,
            data_dir: &data_dir,
            manifest: &manifest,
        };
        let mut stale = sample_inspect(&manifest, gateway_id, &data_dir, 19092);
        let other_digest = format!("sha256:{}", "b".repeat(64));
        let other_reference = format!("{}@{}", manifest.image.repository, other_digest);
        stale
            .config
            .labels
            .insert(LABEL_ARTIFACT_DIGEST.to_owned(), other_digest);
        stale
            .config
            .labels
            .insert(LABEL_ARTIFACT_VERSION.to_owned(), "v2.5.0".to_owned());
        stale
            .config
            .labels
            .insert(LABEL_ARTIFACT_REFERENCE.to_owned(), other_reference.clone());
        stale.config.image = other_reference;
        verify_container_ownership(&stale, &expected, true).expect("owned stale version");
        let error = verify_container_ownership(&stale, &expected, false)
            .expect_err("current manifest mismatch is rejected");
        assert_eq!(error.code, TypedErrorCode::GatewayOwnershipConflict);
    }

    #[test]
    fn verifies_pinned_image_configuration() {
        let manifest = test_manifest();
        let mut exposed = BTreeMap::new();
        exposed.insert("8080/tcp".to_owned(), serde_json::json!({}));
        let valid = ImageInspect {
            repo_digests: vec![manifest.image.reference.clone()],
            os: "linux".to_owned(),
            architecture: "amd64".to_owned(),
            config: ImageConfig {
                user: manifest.image.user.clone(),
                exposed_ports: exposed,
                entrypoint: manifest.image.entrypoint.clone(),
                command: manifest.image.command.clone(),
            },
        };
        verify_image_inspect(&valid, &manifest).expect("valid image");

        let mut bad_digest = valid.clone();
        bad_digest.repo_digests = vec![format!(
            "{}@sha256:{}",
            manifest.image.repository,
            "c".repeat(64)
        )];
        assert_eq!(
            verify_image_inspect(&bad_digest, &manifest)
                .unwrap_err()
                .code,
            TypedErrorCode::GatewayArtifactIncompatible
        );
        let mut bad_platform = valid.clone();
        bad_platform.architecture = "arm64".to_owned();
        assert_eq!(
            verify_image_inspect(&bad_platform, &manifest)
                .unwrap_err()
                .code,
            TypedErrorCode::GatewayArtifactIncompatible
        );
        let mut bad_user = valid;
        bad_user.config.user = "0:0".to_owned();
        assert_eq!(
            verify_image_inspect(&bad_user, &manifest).unwrap_err().code,
            TypedErrorCode::GatewayArtifactIncompatible
        );
    }

    #[test]
    fn build_args_pin_digest_loopback_port_and_hardening_labels() {
        let temp = tempfile::tempdir().expect("tempdir");
        let manifest = test_manifest();
        let paths = ManagedGatewayPaths::from_base(temp.path(), &manifest);
        std::fs::create_dir_all(&paths.data_dir).expect("data");
        let config = ContainerGatewayConfig {
            artifact: manifest.clone(),
            artifact_locations: ArtifactLocations {
                manifest_path: PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("gateway-artifact.json"),
                package_manifest_path: None,
            },
            docker_executable: PathBuf::from("docker"),
            paths: paths.clone(),
            port: 19100,
            secret_store: Arc::new(InMemoryGatewaySecretStore::new()),
            startup_timeout: Duration::from_secs(1),
            health_timeout: Duration::from_secs(1),
            stop_timeout: Duration::from_secs(1),
            cleanup_timeout: Duration::from_secs(1),
            max_restarts: 0,
            base_backoff: Duration::from_millis(10),
        };
        let identity = super::GatewayIdentity {
            schema_version: 1,
            format: "openagent-managed-gateway".to_owned(),
            gateway_id: "11112222333344445555666677778888".to_owned(),
        };
        let expected = ExpectedContainer {
            gateway_id: &identity.gateway_id,
            port: config.port,
            data_dir: &paths.data_dir,
            manifest: &config.artifact,
        };
        let args = build_run_args(&config, &identity, &expected);
        assert!(args.contains(&"--pull=never".to_owned()));
        assert!(args.contains(&"--read-only".to_owned()));
        assert!(args.contains(&"--cap-drop".to_owned()));
        assert!(args.contains(&"ALL".to_owned()));
        assert!(args.contains(&"no-new-privileges".to_owned()));
        let host_index = args.iter().position(|arg| arg == "--add-host").unwrap();
        assert_eq!(args[host_index + 1], "host.docker.internal:host-gateway");
        let publish_index = args.iter().position(|arg| arg == "--publish").unwrap();
        assert_eq!(args[publish_index + 1], "127.0.0.1:19100:8080");
        let mount_index = args.iter().position(|arg| arg == "--mount").unwrap();
        assert!(args[mount_index + 1].contains("target=/app/data"));
        assert!(args.contains(&format!("{LABEL_MANAGED}=true")));
        assert!(args.contains(&format!("{LABEL_GATEWAY_ID}={}", identity.gateway_id)));
        assert_eq!(
            args.last().map(String::as_str),
            Some(manifest.image.reference.as_str())
        );
    }

    #[test]
    fn resolves_trusted_docker_override_and_paths() {
        let temp = tempfile::tempdir().expect("tempdir");
        let docker = temp.path().join("docker.exe");
        std::fs::write(&docker, b"fixture").expect("docker fixture");
        let resolved = resolve_docker_executable(
            &|name| {
                (name == "OPENAGENT_DOCKER_PATH").then(|| docker.to_string_lossy().into_owned())
            },
            &[],
        )
        .expect("absolute override");
        assert_eq!(resolved, docker);
        let relative = resolve_docker_executable(
            &|name| (name == "OPENAGENT_DOCKER_PATH").then_some("docker.exe".to_owned()),
            &[],
        );
        assert_eq!(
            relative.unwrap_err().code,
            TypedErrorCode::GatewayDockerUnavailable
        );
        let from_path = resolve_docker_executable(
            &|_| None,
            &[
                std::path::Path::new("relative/dir").to_path_buf(),
                temp.path().to_path_buf(),
            ],
        )
        .expect("absolute PATH entry");
        assert_eq!(from_path, docker);
    }

    #[tokio::test]
    async fn hardens_directory_and_file_permissions() {
        let temp = tempfile::tempdir().expect("tempdir");
        let directory = temp.path().join("restricted");
        std::fs::create_dir_all(&directory).expect("dir");
        let file = directory.join("secret.json");
        std::fs::write(&file, b"{}").expect("file");
        harden_path_permissions(&directory, true)
            .await
            .expect("harden dir");
        harden_path_permissions(&file, false)
            .await
            .expect("harden file");
        std::fs::write(&file, b"{\"ok\":true}").expect("current user retains access");
    }

    #[test]
    fn normalizes_windows_kiri_mount_paths() {
        if cfg!(windows) {
            assert_eq!(
                normalize_path_text(r"C:\Users\Example\Data"),
                normalize_path_text("/mnt/c/Users/Example/Data")
            );
        }
    }
}

#[cfg(test)]
mod shutdown_status_tests {
    use super::{ContainerGatewayConfig, ContainerSupervisor};
    use crate::contracts::{GatewayLifecycleState, TypedError, TypedErrorCode};
    use crate::platform::gateway::artifact::{ArtifactLocations, GatewayArtifactManifest};
    use crate::platform::gateway::state::{InMemoryGatewaySecretStore, ManagedGatewayPaths};
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::time::Duration;

    #[tokio::test]
    async fn cleanup_pending_errors_are_reported_explicitly_and_not_as_stopped() {
        let temp = tempfile::tempdir().expect("tempdir");
        let manifest_path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("gateway-artifact.json");
        let artifact = GatewayArtifactManifest::load_verified(
            &ArtifactLocations {
                manifest_path: manifest_path.clone(),
                package_manifest_path: None,
            },
            "windows-x64",
        )
        .expect("manifest");
        let config = ContainerGatewayConfig {
            paths: ManagedGatewayPaths::from_base(temp.path(), &artifact),
            artifact,
            artifact_locations: ArtifactLocations {
                manifest_path,
                package_manifest_path: None,
            },
            docker_executable: PathBuf::from("docker"),
            port: 19110,
            secret_store: Arc::new(InMemoryGatewaySecretStore::new()),
            startup_timeout: Duration::from_secs(1),
            health_timeout: Duration::from_secs(1),
            stop_timeout: Duration::from_secs(1),
            cleanup_timeout: Duration::from_secs(1),
            max_restarts: 0,
            base_backoff: Duration::from_millis(10),
        };
        let supervisor = ContainerSupervisor::new(config);
        let error = TypedError::new(
            TypedErrorCode::GatewayCleanupPending,
            "Managed gateway stop could not be confirmed",
        );
        supervisor.record_error(&error).await;
        let status = supervisor.status();
        assert_eq!(status.state, GatewayLifecycleState::CleanupPending);
        assert!(
            status
                .last_error
                .as_deref()
                .is_some_and(|message| message.contains("GatewayCleanupPending"))
        );
    }
}

#[cfg(test)]
mod default_resolution_tests {
    use super::ContainerGatewayConfig;
    use crate::platform::gateway::state::InMemoryGatewaySecretStore;
    use std::path::PathBuf;
    use std::sync::Arc;

    #[test]
    fn resolves_managed_configuration_without_gateway_environment_variables() {
        let temp = tempfile::tempdir().expect("tempdir");
        let dev_manifest = temp
            .path()
            .join("apps")
            .join("desktop")
            .join("native")
            .join("gateway-artifact.json");
        std::fs::create_dir_all(dev_manifest.parent().unwrap()).expect("manifest dir");
        std::fs::copy(
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("gateway-artifact.json"),
            &dev_manifest,
        )
        .expect("copy manifest");
        let exe = temp
            .path()
            .join("apps")
            .join("desktop")
            .join("native")
            .join("target")
            .join("debug")
            .join("openagent-native.exe");
        std::fs::create_dir_all(exe.parent().unwrap()).expect("exe dir");
        let docker = temp.path().join("docker.exe");
        std::fs::write(&docker, b"fixture").expect("docker fixture");
        let data_root = temp.path().join("data-root");
        let data_root_text = data_root.to_string_lossy().into_owned();
        let docker_text = docker.to_string_lossy().into_owned();
        let config = ContainerGatewayConfig::resolve_default(
            &exe,
            &|name| match name {
                "OPENAGENT_DATA_DIR" => Some(data_root_text.clone()),
                "OPENAGENT_DOCKER_PATH" => Some(docker_text.clone()),
                _ => None,
            },
            &[],
            Arc::new(InMemoryGatewaySecretStore::new()),
        )
        .expect("managed default config");
        assert_eq!(config.artifact.version, "v2.6.0");
        assert_ne!(config.port, 0);
        assert_eq!(config.docker_executable, docker);
        assert!(config.paths.data_dir.starts_with(data_root));
    }
}
