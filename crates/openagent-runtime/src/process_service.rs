//! Policy-scoped process service and sandbox admission (refactor-plan Phase 2).
//!
//! This module centralizes child-process execution behind a single
//! [`ProcessService`] entry point carrying an [`EffectivePolicy`]. It is the
//! Phase 2 admission layer: sandbox backends only become runnable after they
//! pass the Phase 0 prototype and adversarial suite. Until a backend is
//! admitted, mandatory-sandbox work fails closed with
//! [`ProcessError::Unavailable`] and never falls back to host execution.
//!
//! Current platform admission behavior:
//!
//! - On Windows, [`current_sandbox_admission`] probes
//!   `openagent-sandbox-windows`. When the `AppContainer` profile probe
//!   succeeds and all five isolation capabilities are reported,
//!   [`SandboxAdmission::WindowsAppContainer`] is admitted and
//!   [`ProcessService::run`] executes `SandboxRequirement::Required` requests
//!   inside the `AppContainer` sandbox (ACL-scoped roots, isolated environment
//!   with sandbox-local `TEMP`/`TMP`/`LOCALAPPDATA`/`USERPROFILE`, Job Object
//!   kill-on-close, timeout and cancellation relay). If the probe fails,
//!   mandatory-sandbox work fails closed with [`ProcessError::Unavailable`].
//! - On non-Windows platforms, [`current_sandbox_admission`] reports
//!   [`SandboxAdmission::Unsupported`], so `SandboxRequirement::Required` work
//!   is denied even when host execution is otherwise allowed.
//! - [`ProcessService::spawn_piped`] always fails closed with
//!   [`ProcessError::Unavailable`] for `SandboxRequirement::Required`
//!   policies because piped stdio MCP processes are not yet wired into an
//!   admitted sandbox backend; it never downgrades them to host execution.
//! - Host execution runs only when the policy allows it and does not require
//!   a sandbox. The child receives the environment variables named by
//!   [`EnvPolicy`], built by the pure [`build_env`] function, plus any
//!   explicit request-scoped [`ProcessRequest::extra_env`] entries, which are
//!   literal caller-supplied values that override same-named allowlisted
//!   parent values.
//! - For host execution, the child's stdin is null, stdout/stderr are captured
//!   up to a combined byte cap, `CREATE_NO_WINDOW` is set on Windows, and
//!   timeout or cancellation kills the child best-effort.
//!
//! Known host-execution limitations (sandbox-backend work per
//! `docs/refactor-plan.md` Phase 2):
//!
//! - Filesystem read/write roots are not mounted or otherwise confined by the
//!   host path. The only lexical check performed here is that the requested
//!   working directory sits under an `fs_read_roots` entry when the policy
//!   declares read roots. `fs_write_roots` are not enforced on host execution.
//! - `NetworkPolicy` is not enforced for host execution; enforcement belongs
//!   to an admitted sandbox backend.
//! - Process-tree kill is best-effort on host execution: Windows runs
//!   `taskkill /PID <pid> /T /F` and Unix sends SIGTERM then SIGKILL to the
//!   direct child. Sandboxed Windows runs use a Job Object with
//!   `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`.

use openagent_protocol::policy::{
    CapabilitySet, EffectivePolicy, EnvPolicy, NetworkPolicy, SandboxBackendKind,
    SandboxCapability, WorkspaceRoot,
};
use std::collections::BTreeMap;
use std::fmt;
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};
use std::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// Poll interval used while waiting for a child to exit.
const WAIT_POLL_INTERVAL: Duration = Duration::from_millis(10);

/// Poll interval used to mirror cooperative cancellation into the Windows
/// sandbox runner.
#[cfg(target_os = "windows")]
const SANDBOX_CANCEL_POLL_INTERVAL: Duration = Duration::from_millis(15);

/// All isolation capabilities required before an OS sandbox backend is admitted.
const REQUIRED_SANDBOX_CAPABILITIES: [SandboxCapability; 5] = [
    SandboxCapability::FsReadConfinement,
    SandboxCapability::FsWriteConfinement,
    SandboxCapability::ProcessIsolation,
    SandboxCapability::NetworkControl,
    SandboxCapability::EnvControl,
];

/// Size of the stack buffer each output reader uses per read call.
const READ_BUFFER_BYTES: usize = 8 * 1024;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Sandbox backend admission decision for the current platform.
///
/// Concrete variants name the per-platform backends. On Windows,
/// [`SandboxAdmission::WindowsAppContainer`] is admitted when the
/// `openagent-sandbox-windows` probe succeeds with all required capabilities.
/// [`SandboxAdmission::Unsupported`] is the fail-closed state returned when no
/// backend is available on the current platform or build. Admission never
/// silently downgrades to host execution.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SandboxAdmission {
    /// Windows `AppContainer` leaf-crate backend.
    WindowsAppContainer,
    /// Linux unprivileged sandbox backend. Pending Phase 0 admission.
    LinuxSandbox,
    /// macOS sandbox backend. Pending Phase 0 admission.
    MacOsSandbox,
    /// No sandbox backend passed admission on this platform or build.
    Unsupported {
        /// Human-readable reason sandboxed execution is unavailable.
        reason: String,
    },
}

impl SandboxAdmission {
    /// Returns `true` when a concrete sandbox backend has been admitted.
    pub const fn is_admitted(&self) -> bool {
        !matches!(self, Self::Unsupported { .. })
    }

    /// Returns the failure reason when no backend is admitted.
    pub fn unsupported_reason(&self) -> Option<&str> {
        match self {
            Self::Unsupported { reason } => Some(reason),
            Self::WindowsAppContainer | Self::LinuxSandbox | Self::MacOsSandbox => None,
        }
    }
}

impl fmt::Display for SandboxAdmission {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::WindowsAppContainer => f.write_str("admitted sandbox: windows-app-container"),
            Self::LinuxSandbox => f.write_str("admitted sandbox: linux"),
            Self::MacOsSandbox => f.write_str("admitted sandbox: macos"),
            Self::Unsupported { reason } => write!(f, "unsupported sandbox: {reason}"),
        }
    }
}

/// Maps a sandbox capability probe to an admission decision.
///
/// This is a pure function so admission can be tested without probing a real
/// platform. On Windows, a probe reporting [`SandboxBackendKind::OsSandbox`]
/// with all five [`REQUIRED_SANDBOX_CAPABILITIES`] admits
/// [`SandboxAdmission::WindowsAppContainer`]. Every other case — including
/// `Unsupported`, `HostProcess`, incomplete capability sets, and non-Windows
/// platforms — fails closed with [`SandboxAdmission::Unsupported`].
pub fn admission_from_capability_probe(probe: &CapabilitySet) -> SandboxAdmission {
    let reason = match probe.backend {
        SandboxBackendKind::Unsupported => {
            "capability probe reported no sandbox backend; no OS sandbox backend is available \
             on this platform"
        }
        SandboxBackendKind::HostProcess => {
            "host-process execution is not a mandatory sandbox and cannot satisfy \
             SandboxRequirement::Required"
        }
        SandboxBackendKind::OsSandbox => {
            let has_all_capabilities = REQUIRED_SANDBOX_CAPABILITIES
                .iter()
                .all(|capability| probe.supports(*capability));
            if cfg!(target_os = "windows") && has_all_capabilities {
                return SandboxAdmission::WindowsAppContainer;
            }
            if has_all_capabilities {
                "OS sandbox backend has not passed the Phase 0 prototype and adversarial suite on \
                 this platform"
            } else {
                "OS sandbox capability probe is missing one or more required isolation \
                 capabilities"
            }
        }
    };
    SandboxAdmission::Unsupported {
        reason: reason.to_owned(),
    }
}

/// Returns the admission decision for the current platform.
///
/// On Windows, probes `openagent-sandbox-windows` and admits
/// [`SandboxAdmission::WindowsAppContainer`] when the `AppContainer` profile
/// is available with all required capabilities. On non-Windows platforms,
/// reports [`SandboxAdmission::Unsupported`].
pub fn current_sandbox_admission() -> SandboxAdmission {
    #[cfg(target_os = "windows")]
    {
        let probe = openagent_sandbox_windows::probe();
        let caps = if probe.available {
            CapabilitySet::os_sandbox(REQUIRED_SANDBOX_CAPABILITIES)
        } else {
            CapabilitySet::unavailable()
        };
        admission_from_capability_probe(&caps)
    }
    #[cfg(not(target_os = "windows"))]
    {
        admission_from_capability_probe(&CapabilitySet::unavailable())
    }
}

/// Builds a child environment from an [`EnvPolicy`] allowlist and parent values.
///
/// For every variable name the policy allows, the parent map value is copied
/// if it exists. Variables not named by the allowlist are never included, so
/// the full parent environment is never inherited implicitly. Name matching is
/// ASCII case-insensitive on Windows (via [`EnvPolicy`] platform semantics)
/// and exact elsewhere. The returned map is keyed by the allowlisted spelling.
pub fn build_env(
    policy: &EnvPolicy,
    parent: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    for name in policy.names() {
        if let Some(value) = lookup_parent_value(parent, name) {
            env.insert(name.clone(), value.clone());
        }
    }
    env
}

/// Builds a child environment from the current process environment, filtered
/// through the policy's [`EnvPolicy`] allowlist.
///
/// Non-Unicode parent variables are skipped rather than panicking.
pub fn build_process_env(policy: &EnvPolicy) -> BTreeMap<String, String> {
    let parent: BTreeMap<String, String> = std::env::vars_os()
        .filter_map(|(name, value)| {
            let name = name.into_string().ok()?;
            let value = value.into_string().ok()?;
            Some((name, value))
        })
        .collect();
    build_env(policy, &parent)
}

fn lookup_parent_value<'a>(parent: &'a BTreeMap<String, String>, name: &str) -> Option<&'a String> {
    if let Some(value) = parent.get(name) {
        return Some(value);
    }
    if cfg!(windows) {
        parent
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value)
    } else {
        None
    }
}

/// A process execution request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcessRequest {
    /// Program to execute. Must not be empty.
    pub program: String,
    /// Arguments passed to the program.
    pub args: Vec<String>,
    /// Absolute working directory for the child. Relative paths are rejected.
    pub cwd: PathBuf,
    /// Wall-clock timeout after which the child is killed.
    pub timeout: Duration,
    /// Combined byte cap for captured stdout and stderr.
    pub output_cap_bytes: usize,
    /// Explicit request-scoped environment variables always passed to the
    /// child in addition to policy-allowlisted parent variables. Values here
    /// override allowlisted parent values of the same name and are literal
    /// caller-supplied strings, never read from the parent environment.
    pub extra_env: BTreeMap<String, String>,
}

/// Result of a process run that was admitted and spawned, or of cancellation
/// observed before a spawn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcessOutcome {
    /// Exit code when the child exited normally with a code.
    pub exit_code: Option<i32>,
    /// Captured stdout decoded lossily as UTF-8, bounded by the output cap.
    pub stdout: String,
    /// Captured stderr decoded lossily as UTF-8, bounded by the output cap.
    pub stderr: String,
    /// `true` when captured stdout plus stderr exceeded the output cap.
    pub truncated: bool,
    /// `true` when the child was killed because the timeout elapsed.
    pub timed_out: bool,
    /// `true` when execution was cancelled via the cancellation flag.
    pub cancelled: bool,
    /// Elapsed wall-clock time for the run.
    pub elapsed: Duration,
}

/// Typed failures of [`ProcessService`].
#[derive(Debug)]
pub enum ProcessError {
    /// The policy requires a sandbox and no backend is admitted, or the
    /// admitted backend cannot yet execute work. The child was never spawned.
    Unavailable {
        /// Reason the sandbox requirement cannot be satisfied.
        reason: String,
    },
    /// The effective policy forbids the requested execution path. The child
    /// was never spawned.
    Denied {
        /// Reason execution was denied.
        reason: String,
    },
    /// The request failed validation before admission or spawn.
    InvalidRequest {
        /// Validation failure detail.
        reason: String,
    },
    /// Spawning the child process failed.
    Spawn {
        /// Program that failed to spawn.
        program: String,
        /// Underlying OS spawn error.
        source: io::Error,
    },
    /// Reading child output or waiting for the child failed.
    Io(io::Error),
}

impl fmt::Display for ProcessError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable { reason } => write!(f, "sandbox unavailable: {reason}"),
            Self::Denied { reason } => write!(f, "process execution denied: {reason}"),
            Self::InvalidRequest { reason } => write!(f, "invalid process request: {reason}"),
            Self::Spawn { program, source } => {
                write!(f, "failed to spawn `{program}`: {source}")
            }
            Self::Io(source) => write!(f, "process I/O failed: {source}"),
        }
    }
}

impl std::error::Error for ProcessError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Spawn { source, .. } | Self::Io(source) => Some(source),
            Self::Unavailable { .. } | Self::Denied { .. } | Self::InvalidRequest { .. } => None,
        }
    }
}

/// A running child process with piped stdio handles, spawned through
/// [`ProcessService::spawn_piped`].
///
/// Dropping a `PipedProcess` while the child is still running kills the
/// process tree best-effort and reaps the child so orphaned processes do not
/// linger. Call [`Self::kill_tree`] and [`Self::wait`] explicitly for
/// deterministic shutdown.
#[derive(Debug)]
pub struct PipedProcess {
    child: Child,
}

impl PipedProcess {
    /// Returns the OS process identifier of the child.
    #[must_use]
    pub fn id(&self) -> u32 {
        self.child.id()
    }

    /// Returns a mutable reference to the child's stdin handle, if not yet taken.
    pub fn stdin(&mut self) -> Option<&mut ChildStdin> {
        self.child.stdin.as_mut()
    }

    /// Takes ownership of the child's stdin handle.
    pub fn take_stdin(&mut self) -> Option<ChildStdin> {
        self.child.stdin.take()
    }

    /// Takes ownership of the child's stdout handle.
    pub fn take_stdout(&mut self) -> Option<ChildStdout> {
        self.child.stdout.take()
    }

    /// Takes ownership of the child's stderr handle.
    pub fn take_stderr(&mut self) -> Option<ChildStderr> {
        self.child.stderr.take()
    }

    /// Polls the child exit status without blocking.
    pub fn try_wait(&mut self) -> Result<Option<ExitStatus>, ProcessError> {
        self.child.try_wait().map_err(ProcessError::Io)
    }

    /// Waits for the child to exit and returns its exit status.
    pub fn wait(&mut self) -> Result<ExitStatus, ProcessError> {
        wait_for_child(&mut self.child)
    }

    /// Kills the child and best-effort its descendants if it is still running.
    pub fn kill_tree(&mut self) {
        if matches!(self.child.try_wait(), Ok(None)) {
            kill_process_tree(&mut self.child);
        }
    }
}

impl Drop for PipedProcess {
    fn drop(&mut self) {
        if matches!(self.child.try_wait(), Ok(None)) {
            kill_process_tree(&mut self.child);
            let _ = self.child.wait();
        }
    }
}

/// Policy-scoped process runner with fail-closed sandbox admission.
///
/// See the module documentation for the exact admission rules and current
/// host-execution limitations.
#[derive(Clone, Debug)]
pub struct ProcessService {
    admission: SandboxAdmission,
}

impl Default for ProcessService {
    fn default() -> Self {
        Self::new()
    }
}

impl ProcessService {
    /// Creates a process service with the current platform's admission state.
    pub fn new() -> Self {
        Self {
            admission: current_sandbox_admission(),
        }
    }

    #[cfg(test)]
    fn with_admission(admission: SandboxAdmission) -> Self {
        Self { admission }
    }

    /// Returns the admission decision this service applies to mandatory
    /// sandbox requests.
    pub fn admission(&self) -> &SandboxAdmission {
        &self.admission
    }

    /// Runs `request` under `policy`, optionally observing `cancel`.
    ///
    /// Admission is checked fail-closed before any spawn:
    ///
    /// 1. When `policy.sandbox_required` is required, an admitted backend
    ///    ([`SandboxAdmission::WindowsAppContainer`] on Windows) executes the
    ///    request inside the OS sandbox; any unadmitted state returns
    ///    [`ProcessError::Unavailable`] and never falls back to the host.
    /// 2. When host execution is forbidden, returns [`ProcessError::Denied`];
    ///    the child is never spawned.
    /// 3. Otherwise the child runs on the host with the allowlisted
    ///    environment plus the request's explicit `extra_env` entries, null
    ///    stdin, piped stdout/stderr, timeout and cancellation enforcement,
    ///    and the configured combined output cap.
    ///
    /// A pre-set cancellation flag returns an outcome with `cancelled = true`
    /// without spawning. During execution the timeout and cancellation flag
    /// kill the child and return an outcome carrying `timed_out` or
    /// `cancelled` and a non-zero elapsed duration.
    pub fn run(
        &self,
        request: &ProcessRequest,
        policy: &EffectivePolicy,
        cancel: Option<&AtomicBool>,
    ) -> Result<ProcessOutcome, ProcessError> {
        validate_request(request, policy)?;
        if policy.sandbox_required.is_required() {
            return self.run_sandboxed(request, policy, cancel);
        }
        if !policy.host_execution.is_allowed() {
            return Err(ProcessError::Denied {
                reason: "policy forbids host execution and no sandbox backend is admitted"
                    .to_owned(),
            });
        }
        let start = Instant::now();
        if is_cancelled(cancel) {
            return Ok(cancelled_outcome(start.elapsed()));
        }
        run_host_child(request, policy, cancel, start)
    }

    /// Spawns `request` under `policy` with piped stdin, stdout, and stderr.
    ///
    /// Applies the same request validation, `cwd` containment check against
    /// `policy.fs_read_roots`, fail-closed sandbox/host admission gate, and
    /// environment allowlist plus `extra_env` construction as [`Self::run`].
    /// Mandatory-sandbox requests always return [`ProcessError::Unavailable`]
    /// rather than downgrading piped processes to host execution. Sets
    /// `CREATE_NO_WINDOW` on Windows.
    pub fn spawn_piped(
        &self,
        request: &ProcessRequest,
        policy: &EffectivePolicy,
    ) -> Result<PipedProcess, ProcessError> {
        validate_request(request, policy)?;
        self.admit_piped(policy)?;
        let env = child_env(&policy.env, &request.extra_env);
        let mut command = Command::new(&request.program);
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt as _;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        command
            .args(&request.args)
            .current_dir(&request.cwd)
            .env_clear()
            .envs(&env)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let child = command.spawn().map_err(|source| ProcessError::Spawn {
            program: request.program.clone(),
            source,
        })?;
        Ok(PipedProcess { child })
    }

    fn run_sandboxed(
        &self,
        request: &ProcessRequest,
        policy: &EffectivePolicy,
        cancel: Option<&AtomicBool>,
    ) -> Result<ProcessOutcome, ProcessError> {
        #[cfg(target_os = "windows")]
        if matches!(self.admission, SandboxAdmission::WindowsAppContainer) {
            let start = Instant::now();
            if is_cancelled(cancel) {
                return Ok(cancelled_outcome(start.elapsed()));
            }
            return run_windows_sandbox(request, policy, cancel, start);
        }
        #[cfg(not(target_os = "windows"))]
        let _ = (request, policy, cancel);

        if let Some(reason) = self.admission.unsupported_reason() {
            return Err(ProcessError::Unavailable {
                reason: reason.to_owned(),
            });
        }
        Err(ProcessError::Unavailable {
            reason: "admitted sandbox backend execution is not wired on this platform".to_owned(),
        })
    }

    fn admit_piped(&self, policy: &EffectivePolicy) -> Result<(), ProcessError> {
        if policy.sandbox_required.is_required() {
            if let Some(reason) = self.admission.unsupported_reason() {
                return Err(ProcessError::Unavailable {
                    reason: reason.to_owned(),
                });
            }
            // Never downgrade mandatory-sandbox piped MCP servers to host.
            return Err(ProcessError::Unavailable {
                reason: "admitted sandbox backend does not support piped stdio processes yet"
                    .to_owned(),
            });
        }
        if !policy.host_execution.is_allowed() {
            return Err(ProcessError::Denied {
                reason: "policy forbids host execution and no sandbox backend is admitted"
                    .to_owned(),
            });
        }
        Ok(())
    }
}

fn validate_request(
    request: &ProcessRequest,
    policy: &EffectivePolicy,
) -> Result<(), ProcessError> {
    if request.program.trim().is_empty() {
        return Err(ProcessError::InvalidRequest {
            reason: "program must not be empty".to_owned(),
        });
    }
    if !request.cwd.is_absolute() {
        return Err(ProcessError::InvalidRequest {
            reason: format!(
                "working directory must be absolute: {}",
                request.cwd.display()
            ),
        });
    }
    if request
        .cwd
        .components()
        .any(|component| matches!(component, Component::ParentDir))
    {
        return Err(ProcessError::InvalidRequest {
            reason: format!(
                "working directory must not contain `..` components: {}",
                request.cwd.display()
            ),
        });
    }
    if !cwd_within_read_roots(&request.cwd, &policy.fs_read_roots) {
        return Err(ProcessError::Denied {
            reason: format!(
                "working directory {} is outside the policy's fs_read_roots; host execution \
                 does not mount or enforce filesystem roots",
                request.cwd.display()
            ),
        });
    }
    Ok(())
}

/// Cheap lexical check that `cwd` sits under at least one read root.
///
/// Returns `true` when the policy declares no read roots. Components are
/// compared case-insensitively on Windows and exactly elsewhere. This is a
/// lexical prefix check only; symlinks and reparse points are not resolved
/// because real confinement belongs to the sandbox backend.
fn cwd_within_read_roots(cwd: &Path, roots: &[WorkspaceRoot]) -> bool {
    if roots.is_empty() {
        return true;
    }
    let cwd_parts = lexical_components(cwd);
    roots.iter().any(|root| {
        let root_parts = lexical_components(root.as_path());
        cwd_parts.len() >= root_parts.len() && cwd_parts.starts_with(&root_parts)
    })
}

fn lexical_components(path: &Path) -> Vec<String> {
    path.components()
        .filter(|component| !matches!(component, Component::CurDir))
        .map(|component| {
            let text = component.as_os_str().to_string_lossy();
            if cfg!(windows) {
                text.to_ascii_lowercase()
            } else {
                text.into_owned()
            }
        })
        .collect()
}

fn is_cancelled(cancel: Option<&AtomicBool>) -> bool {
    cancel.is_some_and(|flag| flag.load(Ordering::Relaxed))
}

/// Builds the final child environment for `request` under `policy`.
///
/// Starts from the pure policy-allowlisted parent environment
/// ([`build_process_env`]) and then inserts every `request.extra_env` entry
/// verbatim. `extra_env` values are never resolved from the parent process;
/// they override same-named allowlisted values, including case-variant
/// spellings on Windows where environment names are case-insensitive.
fn child_env(policy: &EnvPolicy, extra: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    let mut env = build_process_env(policy);
    for (name, value) in extra {
        if cfg!(windows) {
            env.retain(|existing, _| !existing.eq_ignore_ascii_case(name));
        }
        env.insert(name.clone(), value.clone());
    }
    env
}

fn cancelled_outcome(elapsed: Duration) -> ProcessOutcome {
    ProcessOutcome {
        exit_code: None,
        stdout: String::new(),
        stderr: String::new(),
        truncated: false,
        timed_out: false,
        cancelled: true,
        elapsed,
    }
}

#[cfg(target_os = "windows")]
fn has_env_key_ci(env: &BTreeMap<String, String>, name: &str) -> bool {
    env.keys().any(|key| key.eq_ignore_ascii_case(name))
}

#[cfg(target_os = "windows")]
fn build_windows_sandbox_env(
    policy: &EnvPolicy,
    extra: &BTreeMap<String, String>,
    scratch_root: &Path,
) -> Vec<(String, String)> {
    let mut env = child_env(policy, extra);
    for sys_var in ["SystemRoot", "WINDIR"] {
        if !has_env_key_ci(&env, sys_var) {
            if let Some(value) = std::env::var_os(sys_var).and_then(|raw| raw.into_string().ok()) {
                env.insert(sys_var.to_owned(), value);
            }
        }
    }
    // `CreateProcessW` in an AppContainer fails with ERROR_ENVVAR_NOT_FOUND
    // (win32=203) if TEMP/TMP/LOCALAPPDATA/USERPROFILE are absent. Point them
    // at a granted sandbox root unless explicitly supplied in `extra_env`,
    // never leaking parent user profile paths into the container.
    let scratch = scratch_root.to_string_lossy().into_owned();
    for var in ["TEMP", "TMP", "LOCALAPPDATA", "USERPROFILE"] {
        let explicitly_supplied = extra.keys().any(|key| key.eq_ignore_ascii_case(var));
        if !explicitly_supplied {
            env.retain(|existing, _| !existing.eq_ignore_ascii_case(var));
            env.insert(var.to_owned(), scratch.clone());
        }
    }
    env.into_iter().collect()
}

#[cfg(target_os = "windows")]
fn build_scoped_command(
    request: &ProcessRequest,
    policy: &EffectivePolicy,
    cancel: Option<Arc<AtomicBool>>,
) -> openagent_sandbox_windows::ScopedCommand {
    let scratch_root = policy
        .fs_write_roots
        .first()
        .map_or(request.cwd.as_path(), WorkspaceRoot::as_path);
    let env = build_windows_sandbox_env(&policy.env, &request.extra_env, scratch_root);
    let read_roots = policy
        .fs_read_roots
        .iter()
        .map(|root| root.as_path().to_path_buf())
        .collect();
    let write_roots = policy
        .fs_write_roots
        .iter()
        .map(|root| root.as_path().to_path_buf())
        .collect();
    // AppContainer exposes binary `internetClient` capability only, so only
    // `NetworkPolicy::AllowAll` grants outbound access (fail-closed otherwise).
    let allow_network = matches!(policy.network, NetworkPolicy::AllowAll);
    openagent_sandbox_windows::ScopedCommand {
        program: request.program.clone(),
        args: request.args.clone(),
        cwd: request.cwd.clone(),
        read_roots,
        write_roots,
        env,
        allow_network,
        timeout: request.timeout,
        cancel,
        output_cap_bytes: request.output_cap_bytes,
    }
}

#[cfg(target_os = "windows")]
fn run_windows_sandbox(
    request: &ProcessRequest,
    policy: &EffectivePolicy,
    cancel: Option<&AtomicBool>,
    start: Instant,
) -> Result<ProcessOutcome, ProcessError> {
    let run_result = if let Some(cancel_flag) = cancel {
        let shared = Arc::new(AtomicBool::new(cancel_flag.load(Ordering::Relaxed)));
        let done = Arc::new(AtomicBool::new(false));
        let shared_for_relay = Arc::clone(&shared);
        let done_for_relay = Arc::clone(&done);
        let cmd = build_scoped_command(request, policy, Some(shared));
        thread::scope(|scope| {
            let relay = scope.spawn(move || {
                while !done_for_relay.load(Ordering::Relaxed) {
                    if cancel_flag.load(Ordering::Relaxed) {
                        shared_for_relay.store(true, Ordering::Relaxed);
                        break;
                    }
                    thread::sleep(SANDBOX_CANCEL_POLL_INTERVAL);
                }
            });
            let result = openagent_sandbox_windows::run_scoped(&cmd);
            done.store(true, Ordering::Relaxed);
            let _ = relay.join();
            result
        })
    } else {
        let cmd = build_scoped_command(request, policy, None);
        openagent_sandbox_windows::run_scoped(&cmd)
    };
    let output = run_result.map_err(|error| ProcessError::Io(io::Error::other(error)))?;
    Ok(ProcessOutcome {
        exit_code: output.exit_code,
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        truncated: output.truncated,
        timed_out: output.timed_out,
        cancelled: output.cancelled,
        elapsed: start.elapsed(),
    })
}

fn run_host_child(
    request: &ProcessRequest,
    policy: &EffectivePolicy,
    cancel: Option<&AtomicBool>,
    start: Instant,
) -> Result<ProcessOutcome, ProcessError> {
    let env = child_env(&policy.env, &request.extra_env);
    let mut command = Command::new(&request.program);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt as _;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
        .args(&request.args)
        .current_dir(&request.cwd)
        .env_clear()
        .envs(&env)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().map_err(|source| ProcessError::Spawn {
        program: request.program.clone(),
        source,
    })?;

    let Some(stdout) = child.stdout.take() else {
        kill_process_tree(&mut child);
        let _ = child.wait();
        return Err(ProcessError::Io(io::Error::other(
            "child stdout pipe was not captured",
        )));
    };
    let Some(stderr) = child.stderr.take() else {
        kill_process_tree(&mut child);
        let _ = child.wait();
        return Err(ProcessError::Io(io::Error::other(
            "child stderr pipe was not captured",
        )));
    };

    let capture = Arc::new(Mutex::new(CaptureState::new(request.output_cap_bytes)));
    let stdout_handle = spawn_reader(stdout, Arc::clone(&capture), OutputStream::Stdout);
    let stderr_handle = spawn_reader(stderr, Arc::clone(&capture), OutputStream::Stderr);

    let mut timed_out = false;
    let mut cancelled = false;
    let status = loop {
        if is_cancelled(cancel) {
            cancelled = true;
            kill_process_tree(&mut child);
            break wait_for_child(&mut child)?;
        }
        if start.elapsed() >= request.timeout {
            timed_out = true;
            kill_process_tree(&mut child);
            break wait_for_child(&mut child)?;
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => thread::sleep(WAIT_POLL_INTERVAL),
            Err(error) => {
                kill_process_tree(&mut child);
                let _ = child.wait();
                let _ = join_reader(stdout_handle);
                let _ = join_reader(stderr_handle);
                return Err(ProcessError::Io(error));
            }
        }
    };

    join_reader(stdout_handle)?;
    join_reader(stderr_handle)?;

    let (stdout_bytes, stderr_bytes, truncated) = {
        let mut state = lock_capture(&capture);
        (
            std::mem::take(&mut state.stdout),
            std::mem::take(&mut state.stderr),
            state.truncated,
        )
    };

    Ok(ProcessOutcome {
        exit_code: status.code(),
        stdout: String::from_utf8_lossy(&stdout_bytes).into_owned(),
        stderr: String::from_utf8_lossy(&stderr_bytes).into_owned(),
        truncated,
        timed_out,
        cancelled,
        elapsed: start.elapsed(),
    })
}

fn wait_for_child(child: &mut Child) -> Result<std::process::ExitStatus, ProcessError> {
    child.wait().map_err(ProcessError::Io)
}

fn join_reader(handle: JoinHandle<()>) -> Result<(), ProcessError> {
    handle
        .join()
        .map_err(|_| ProcessError::Io(io::Error::other("output reader thread panicked")))
}

struct CaptureState {
    remaining: usize,
    truncated: bool,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

impl CaptureState {
    fn new(cap_bytes: usize) -> Self {
        Self {
            remaining: cap_bytes,
            truncated: false,
            stdout: Vec::new(),
            stderr: Vec::new(),
        }
    }

    fn append(&mut self, stream: OutputStream, chunk: &[u8]) {
        if self.remaining == 0 {
            self.truncated = true;
            return;
        }
        let take = chunk.len().min(self.remaining);
        match stream {
            OutputStream::Stdout => self.stdout.extend_from_slice(&chunk[..take]),
            OutputStream::Stderr => self.stderr.extend_from_slice(&chunk[..take]),
        }
        self.remaining -= take;
        if take < chunk.len() {
            self.truncated = true;
        }
    }
}

#[derive(Clone, Copy)]
enum OutputStream {
    Stdout,
    Stderr,
}

fn lock_capture(capture: &Mutex<CaptureState>) -> MutexGuard<'_, CaptureState> {
    match capture.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

fn spawn_reader<R>(
    mut reader: R,
    capture: Arc<Mutex<CaptureState>>,
    stream: OutputStream,
) -> JoinHandle<()>
where
    R: Read + Send + 'static,
{
    thread::spawn(move || {
        let mut buffer = [0_u8; READ_BUFFER_BYTES];
        loop {
            match reader.read(&mut buffer) {
                Ok(0) => break,
                Ok(count) => {
                    let mut state = lock_capture(&capture);
                    state.append(stream, &buffer[..count]);
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(_) => break,
            }
        }
    })
}

/// Best-effort child kill, including direct descendants on Windows.
///
/// Windows uses `taskkill /PID <pid> /T /F` with plain [`std::process::Command`]
/// (never PowerShell, so no secrets enter a shell command line) and then falls
/// back to [`Child::kill`]. Unix sends SIGTERM via `kill` and then SIGKILL via
/// [`Child::kill`]. A full validated job-object tree kill arrives with the
/// admitted sandbox backend.
#[cfg(target_os = "windows")]
fn kill_process_tree(child: &mut Child) {
    use std::os::windows::process::CommandExt as _;
    let pid = child.id().to_string();
    let _ = Command::new("taskkill")
        .creation_flags(CREATE_NO_WINDOW)
        .args(["/PID", pid.as_str(), "/T", "/F"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let _ = child.kill();
}

/// Best-effort child kill on Unix: SIGTERM, a short grace period, then SIGKILL
/// to the direct child. Descendants that leave the process group are not
/// covered; a full validated tree kill arrives with the admitted sandbox
/// backend.
#[cfg(not(target_os = "windows"))]
fn kill_process_tree(child: &mut Child) {
    let pid = child.id().to_string();
    let _ = Command::new("kill")
        .args(["-TERM", pid.as_str()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    thread::sleep(Duration::from_millis(20));
    let _ = child.kill();
}

#[cfg(test)]
mod tests {
    use super::*;
    use openagent_protocol::policy::{HostExecution, PolicyGeneration, SandboxRequirement};
    use std::sync::atomic::AtomicU64;

    static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

    fn test_dir(label: &str) -> Result<PathBuf, String> {
        let unique = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "openagent-process-service-{label}-{}-{unique}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
        Ok(dir)
    }

    fn cleanup(dir: &Path) {
        let _ = std::fs::remove_dir_all(dir);
    }

    fn baseline_env_names() -> Vec<&'static str> {
        if cfg!(windows) {
            vec!["PATH", "SystemRoot", "ComSpec", "TEMP", "TMP"]
        } else {
            vec!["PATH", "HOME", "LANG", "LC_ALL"]
        }
    }

    fn policy_for(
        root: &Path,
        host_execution: HostExecution,
        sandbox_required: SandboxRequirement,
        env_names: &[&str],
    ) -> Result<EffectivePolicy, String> {
        let workspace_root = WorkspaceRoot::new(root)?;
        Ok(EffectivePolicy {
            generation: PolicyGeneration::initial(),
            fs_read_roots: vec![workspace_root.clone()],
            fs_write_roots: vec![workspace_root],
            network: NetworkPolicy::Deny,
            env: EnvPolicy::new(env_names.iter().copied()),
            host_execution,
            sandbox_required,
        })
    }

    fn echo_program(text: &str) -> (String, Vec<String>) {
        if cfg!(windows) {
            (
                "cmd".to_owned(),
                vec!["/C".to_owned(), format!("echo {text}")],
            )
        } else {
            (
                "sh".to_owned(),
                vec!["-c".to_owned(), format!("echo {text}")],
            )
        }
    }

    fn marker_program(marker: &str) -> (String, Vec<String>) {
        if cfg!(windows) {
            (
                "cmd".to_owned(),
                vec!["/C".to_owned(), format!("echo ran > {marker}")],
            )
        } else {
            (
                "sh".to_owned(),
                vec!["-c".to_owned(), format!("echo ran > {marker}")],
            )
        }
    }

    fn slow_program() -> (String, Vec<String>) {
        if cfg!(windows) {
            (
                "ping".to_owned(),
                vec!["-n".to_owned(), "6".to_owned(), "127.0.0.1".to_owned()],
            )
        } else {
            ("sleep".to_owned(), vec!["5".to_owned()])
        }
    }

    fn request(
        program: (String, Vec<String>),
        cwd: &Path,
        timeout: Duration,
        output_cap_bytes: usize,
    ) -> ProcessRequest {
        ProcessRequest {
            program: program.0,
            args: program.1,
            cwd: cwd.to_path_buf(),
            timeout,
            output_cap_bytes,
            extra_env: BTreeMap::new(),
        }
    }

    fn env_dump_program() -> (String, Vec<String>) {
        if cfg!(windows) {
            ("cmd".to_owned(), vec!["/C".to_owned(), "set".to_owned()])
        } else {
            ("sh".to_owned(), vec!["-c".to_owned(), "env".to_owned()])
        }
    }

    /// Finds a non-empty parent environment variable that is not part of the
    /// baseline allowlist, returning its name and value. The test process
    /// cannot set its own variables safely (`set_var` is `unsafe` in edition
    /// 2024), so an existing non-allowlisted parent variable serves as the
    /// canary.
    fn parent_canary() -> Result<(String, String), String> {
        let candidates: &[&str] = if cfg!(windows) {
            &["USERPROFILE", "APPDATA", "USERNAME", "OS"]
        } else {
            &["USER", "PWD", "LOGNAME"]
        };
        let baseline = baseline_env_names();
        for name in candidates {
            if baseline
                .iter()
                .any(|allowed| allowed.eq_ignore_ascii_case(name))
            {
                continue;
            }
            if let Ok(value) = std::env::var(name) {
                if !value.is_empty() {
                    return Ok(((*name).to_owned(), value));
                }
            }
        }
        Err("no non-allowlisted parent canary variable is available".to_owned())
    }

    /// Splits an `env` / `set` dump into `(name, value)` entries.
    fn env_entries(stdout: &str) -> Vec<(&str, &str)> {
        stdout
            .lines()
            .filter_map(|line| line.trim_end_matches('\r').split_once('='))
            .collect()
    }

    fn env_names_match(left: &str, right: &str) -> bool {
        if cfg!(windows) {
            left.eq_ignore_ascii_case(right)
        } else {
            left == right
        }
    }

    fn has_env_name(stdout: &str, name: &str) -> bool {
        env_entries(stdout)
            .iter()
            .any(|(key, _)| env_names_match(key, name))
    }

    fn has_env_entry(stdout: &str, name: &str, value: &str) -> bool {
        env_entries(stdout)
            .iter()
            .any(|(key, entry)| env_names_match(key, name) && *entry == value)
    }

    #[test]
    fn unsupported_sandbox_admission_never_spawns() -> Result<(), String> {
        let dir = test_dir("sandbox-unavailable")?;
        let marker = "sandbox-marker.txt";
        let policy = policy_for(
            &dir,
            HostExecution::Allowed,
            SandboxRequirement::Required,
            &baseline_env_names(),
        )?;
        let req = request(marker_program(marker), &dir, Duration::from_secs(5), 4096);
        let service = ProcessService::with_admission(SandboxAdmission::Unsupported {
            reason: "forced unsupported backend for test".to_owned(),
        });
        assert!(!service.admission().is_admitted());
        let result = service.run(&req, &policy, None);
        match result {
            Err(ProcessError::Unavailable { reason }) => {
                assert_ne!(reason, "");
            }
            other => {
                cleanup(&dir);
                return Err(format!("expected Unavailable, got {other:?}"));
            }
        }
        let marker_exists = dir.join(marker).exists();
        cleanup(&dir);
        assert!(!marker_exists, "program must not spawn when unavailable");
        Ok(())
    }

    #[test]
    fn admission_probe_mapping_is_fail_closed() -> Result<(), String> {
        let incomplete_caps = [
            SandboxCapability::FsReadConfinement,
            SandboxCapability::FsWriteConfinement,
            SandboxCapability::ProcessIsolation,
            SandboxCapability::NetworkControl,
        ];
        for probe in [
            CapabilitySet::unavailable(),
            CapabilitySet::host_process(),
            CapabilitySet::os_sandbox(incomplete_caps),
        ] {
            let admission = admission_from_capability_probe(&probe);
            assert!(!admission.is_admitted());
            let reason = admission
                .unsupported_reason()
                .ok_or_else(|| "unsupported admission must carry a reason".to_owned())?;
            assert_ne!(reason, "");
            assert!(admission.to_string().starts_with("unsupported sandbox:"));
        }

        let full_probe = CapabilitySet::os_sandbox(REQUIRED_SANDBOX_CAPABILITIES);
        let full_admission = admission_from_capability_probe(&full_probe);
        if cfg!(target_os = "windows") {
            assert_eq!(full_admission, SandboxAdmission::WindowsAppContainer);
            assert!(full_admission.is_admitted());
            assert!(full_admission.unsupported_reason().is_none());
            assert!(full_admission.to_string().starts_with("admitted sandbox:"));
        } else {
            assert!(!full_admission.is_admitted());
            let reason = full_admission
                .unsupported_reason()
                .ok_or_else(|| "non-Windows admission must stay unsupported".to_owned())?;
            assert_ne!(reason, "");
        }
        Ok(())
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn sandboxed_run_executes_in_appcontainer_and_blocks_outside_writes() -> Result<(), String> {
        let base = test_dir("appcontainer-run")?;
        let write_dir = base.join("write");
        let outside_dir = base.join("outside");
        std::fs::create_dir_all(&write_dir).map_err(|error| error.to_string())?;
        std::fs::create_dir_all(&outside_dir).map_err(|error| error.to_string())?;

        let workspace_root = WorkspaceRoot::new(&write_dir)?;
        let policy = EffectivePolicy {
            generation: PolicyGeneration::initial(),
            fs_read_roots: vec![workspace_root.clone()],
            fs_write_roots: vec![workspace_root],
            network: NetworkPolicy::Deny,
            env: EnvPolicy::new(baseline_env_names()),
            host_execution: HostExecution::Forbidden,
            sandbox_required: SandboxRequirement::Required,
        };
        let inside_file = write_dir.join("inside.txt");
        let outside_file = outside_dir.join("escaped.txt");
        let script_file = write_dir.join("probe.cmd");
        let script = format!(
            "@echo off\r\necho ok> \"{}\"\r\necho nope> \"{}\"\r\n",
            inside_file.display(),
            outside_file.display()
        );
        std::fs::write(&script_file, script).map_err(|error| error.to_string())?;
        let req = request(
            (
                "cmd".to_owned(),
                vec!["/C".to_owned(), "probe.cmd".to_owned()],
            ),
            &write_dir,
            Duration::from_secs(10),
            16 * 1024,
        );
        let service = ProcessService::new();
        assert_eq!(service.admission(), &SandboxAdmission::WindowsAppContainer);
        let run_result = service.run(&req, &policy, None);
        let inside_exists = inside_file.exists();
        let outside_exists = outside_file.exists();
        cleanup(&base);

        let outcome = run_result.map_err(|error| error.to_string())?;
        assert!(!outcome.timed_out, "sandboxed run should not time out");
        assert!(!outcome.cancelled, "sandboxed run should not be cancelled");
        assert!(
            inside_exists,
            "write inside granted write_root must succeed; stderr={}",
            outcome.stderr
        );
        assert!(
            !outside_exists,
            "write outside granted write_root must be blocked by AppContainer"
        );
        Ok(())
    }

    #[test]
    fn forbidden_host_execution_returns_denied_without_spawn() -> Result<(), String> {
        let dir = test_dir("host-denied")?;
        let marker = "denied-marker.txt";
        let policy = policy_for(
            &dir,
            HostExecution::Forbidden,
            SandboxRequirement::NotRequired,
            &baseline_env_names(),
        )?;
        let req = request(marker_program(marker), &dir, Duration::from_secs(5), 4096);
        let service = ProcessService::new();
        let result = service.run(&req, &policy, None);
        match result {
            Err(ProcessError::Denied { reason }) => {
                assert_ne!(reason, "");
            }
            other => {
                cleanup(&dir);
                return Err(format!("expected Denied, got {other:?}"));
            }
        }
        let marker_exists = dir.join(marker).exists();
        cleanup(&dir);
        assert!(!marker_exists, "program must not spawn when denied");
        Ok(())
    }

    #[test]
    fn build_env_excludes_canary_and_honors_allowlist() {
        let mut parent = BTreeMap::new();
        parent.insert("PATH".to_owned(), "/usr/bin".to_owned());
        parent.insert("CANARY_SECRET".to_owned(), "top-secret".to_owned());

        let policy = EnvPolicy::new(["PATH"]);
        let env = build_env(&policy, &parent);
        assert_eq!(env.len(), 1);
        assert_eq!(env.get("PATH").map(String::as_str), Some("/usr/bin"));
        assert!(!env.contains_key("CANARY_SECRET"));

        let empty = build_env(&EnvPolicy::empty(), &parent);
        assert!(empty.is_empty());

        let missing = build_env(&EnvPolicy::new(["NOT_PRESENT"]), &parent);
        assert!(missing.is_empty());

        let explicit_canary = build_env(&EnvPolicy::new(["CANARY_SECRET"]), &parent);
        assert_eq!(
            explicit_canary.get("CANARY_SECRET").map(String::as_str),
            Some("top-secret")
        );

        let mut case_parent = BTreeMap::new();
        case_parent.insert("Path".to_owned(), "C:\\Windows".to_owned());
        let case_env = build_env(&EnvPolicy::new(["PATH"]), &case_parent);
        if cfg!(windows) {
            assert_eq!(
                case_env.get("PATH").map(String::as_str),
                Some("C:\\Windows"),
                "Windows env name matching must be case-insensitive"
            );
        } else {
            assert!(
                case_env.is_empty(),
                "non-Windows env name matching must be exact"
            );
        }
    }

    #[test]
    fn successful_run_captures_stdout_and_exit_code() -> Result<(), String> {
        let dir = test_dir("success")?;
        let policy = policy_for(
            &dir,
            HostExecution::Allowed,
            SandboxRequirement::NotRequired,
            &baseline_env_names(),
        )?;
        let req = request(echo_program("hello"), &dir, Duration::from_secs(10), 4096);
        let service = ProcessService::new();
        let outcome = service
            .run(&req, &policy, None)
            .map_err(|error| error.to_string())?;
        cleanup(&dir);
        assert_eq!(outcome.exit_code, Some(0));
        assert!(outcome.stdout.contains("hello"));
        assert!(!outcome.truncated);
        assert!(!outcome.timed_out);
        assert!(!outcome.cancelled);
        Ok(())
    }

    #[test]
    fn output_cap_truncates_and_flags() -> Result<(), String> {
        let dir = test_dir("truncate")?;
        let policy = policy_for(
            &dir,
            HostExecution::Allowed,
            SandboxRequirement::NotRequired,
            &baseline_env_names(),
        )?;
        let long = "a".repeat(120);
        let cap = 16;
        let req = request(echo_program(&long), &dir, Duration::from_secs(10), cap);
        let service = ProcessService::new();
        let outcome = service
            .run(&req, &policy, None)
            .map_err(|error| error.to_string())?;
        cleanup(&dir);
        assert!(outcome.truncated, "expected truncation flag");
        assert!(
            outcome.stdout.len() + outcome.stderr.len() <= cap,
            "captured output must not exceed cap"
        );
        assert_eq!(outcome.stdout.len() + outcome.stderr.len(), cap);
        Ok(())
    }

    #[test]
    fn timeout_kills_child_and_reports_elapsed() -> Result<(), String> {
        let dir = test_dir("timeout")?;
        let policy = policy_for(
            &dir,
            HostExecution::Allowed,
            SandboxRequirement::NotRequired,
            &baseline_env_names(),
        )?;
        let req = request(slow_program(), &dir, Duration::from_millis(500), 4096);
        let service = ProcessService::new();
        let outcome = service
            .run(&req, &policy, None)
            .map_err(|error| error.to_string())?;
        cleanup(&dir);
        assert!(outcome.timed_out, "expected timed_out outcome");
        assert!(!outcome.cancelled);
        assert!(outcome.elapsed > Duration::ZERO, "elapsed must be non-zero");
        assert!(
            outcome.elapsed < Duration::from_secs(4),
            "timeout must kill the slow child instead of waiting for it"
        );
        Ok(())
    }

    #[test]
    fn preset_cancellation_prevents_spawn() -> Result<(), String> {
        let dir = test_dir("cancel")?;
        let marker = "cancel-marker.txt";
        let policy = policy_for(
            &dir,
            HostExecution::Allowed,
            SandboxRequirement::NotRequired,
            &baseline_env_names(),
        )?;
        let req = request(marker_program(marker), &dir, Duration::from_secs(5), 4096);
        let cancel = AtomicBool::new(true);
        let service = ProcessService::new();
        let outcome = service
            .run(&req, &policy, Some(&cancel))
            .map_err(|error| error.to_string())?;
        let marker_exists = dir.join(marker).exists();
        cleanup(&dir);
        assert!(outcome.cancelled);
        assert!(!outcome.timed_out);
        assert!(!outcome.truncated);
        assert_eq!(outcome.exit_code, None);
        assert_eq!(outcome.stdout, "");
        assert!(!marker_exists, "pre-set cancel must not spawn the child");
        Ok(())
    }

    #[test]
    fn relative_cwd_and_empty_program_are_rejected() -> Result<(), String> {
        let dir = test_dir("validation")?;
        let policy = policy_for(
            &dir,
            HostExecution::Allowed,
            SandboxRequirement::NotRequired,
            &baseline_env_names(),
        )?;
        let service = ProcessService::new();

        let relative_req = request(
            echo_program("nope"),
            Path::new("relative/workdir"),
            Duration::from_secs(5),
            4096,
        );
        match service.run(&relative_req, &policy, None) {
            Err(ProcessError::InvalidRequest { .. }) => {}
            other => {
                cleanup(&dir);
                return Err(format!("expected InvalidRequest, got {other:?}"));
            }
        }

        let mut empty_req = request(echo_program("nope"), &dir, Duration::from_secs(5), 4096);
        empty_req.program = String::new();
        match service.run(&empty_req, &policy, None) {
            Err(ProcessError::InvalidRequest { .. }) => {}
            other => {
                cleanup(&dir);
                return Err(format!("expected InvalidRequest, got {other:?}"));
            }
        }

        let parent_req = request(
            echo_program("nope"),
            &dir.join(".."),
            Duration::from_secs(5),
            4096,
        );
        let result = service.run(&parent_req, &policy, None);
        cleanup(&dir);
        match result {
            Err(ProcessError::InvalidRequest { .. }) => Ok(()),
            other => Err(format!("expected InvalidRequest, got {other:?}")),
        }
    }

    #[test]
    fn extra_env_is_passed_and_non_allowlisted_parent_canary_is_absent() -> Result<(), String> {
        let dir = test_dir("extra-env")?;
        let (canary_name, canary_value) = parent_canary()?;
        let policy = policy_for(
            &dir,
            HostExecution::Allowed,
            SandboxRequirement::NotRequired,
            &baseline_env_names(),
        )?;
        let mut req = request(env_dump_program(), &dir, Duration::from_secs(10), 65_536);
        req.extra_env
            .insert("FREEHAND_SESSION".to_owned(), "marker-value".to_owned());
        let service = ProcessService::new();
        let outcome = service
            .run(&req, &policy, None)
            .map_err(|error| error.to_string())?;
        cleanup(&dir);
        assert_eq!(outcome.exit_code, Some(0));
        assert!(
            has_env_entry(&outcome.stdout, "FREEHAND_SESSION", "marker-value"),
            "extra_env must reach the child; stdout was: {}",
            outcome.stdout
        );
        assert!(
            !has_env_name(&outcome.stdout, &canary_name),
            "non-allowlisted parent variable {canary_name} must not be inherited; stdout was: {}",
            outcome.stdout
        );
        assert!(
            !has_env_entry(&outcome.stdout, &canary_name, &canary_value),
            "the parent canary value must never appear under its own name"
        );
        Ok(())
    }

    #[test]
    fn extra_env_overrides_allowlisted_parent_variable() -> Result<(), String> {
        let dir = test_dir("extra-env-override")?;
        let (canary_name, canary_value) = parent_canary()?;
        let mut env_names: Vec<&str> = baseline_env_names();
        env_names.push(canary_name.as_str());
        let policy = policy_for(
            &dir,
            HostExecution::Allowed,
            SandboxRequirement::NotRequired,
            &env_names,
        )?;
        let mut req = request(env_dump_program(), &dir, Duration::from_secs(10), 65_536);
        req.extra_env
            .insert(canary_name.clone(), "override-marker-value".to_owned());
        let service = ProcessService::new();
        let outcome = service
            .run(&req, &policy, None)
            .map_err(|error| error.to_string())?;
        cleanup(&dir);
        assert_eq!(outcome.exit_code, Some(0));
        assert!(
            has_env_entry(&outcome.stdout, &canary_name, "override-marker-value"),
            "extra_env override must reach the child; stdout was: {}",
            outcome.stdout
        );
        assert!(
            !has_env_entry(&outcome.stdout, &canary_name, &canary_value),
            "extra_env must override the allowlisted parent value of {canary_name}; stdout was: {}",
            outcome.stdout
        );
        Ok(())
    }

    #[test]
    fn extra_env_does_not_bypass_request_validation() -> Result<(), String> {
        let dir = test_dir("extra-env-validation")?;
        let policy = policy_for(
            &dir,
            HostExecution::Allowed,
            SandboxRequirement::NotRequired,
            &baseline_env_names(),
        )?;
        let service = ProcessService::new();

        let mut relative_req = request(
            echo_program("nope"),
            Path::new("relative/workdir"),
            Duration::from_secs(5),
            4096,
        );
        relative_req
            .extra_env
            .insert("FREEHAND_SESSION".to_owned(), "marker-value".to_owned());
        match service.run(&relative_req, &policy, None) {
            Err(ProcessError::InvalidRequest { .. }) => {}
            other => {
                cleanup(&dir);
                return Err(format!("expected InvalidRequest, got {other:?}"));
            }
        }

        let mut empty_req = request(echo_program("nope"), &dir, Duration::from_secs(5), 4096);
        empty_req.program = String::new();
        empty_req
            .extra_env
            .insert("FREEHAND_SESSION".to_owned(), "marker-value".to_owned());
        let result = service.run(&empty_req, &policy, None);
        cleanup(&dir);
        match result {
            Err(ProcessError::InvalidRequest { .. }) => Ok(()),
            other => Err(format!("expected InvalidRequest, got {other:?}")),
        }
    }

    #[test]
    fn cwd_outside_read_roots_is_denied() -> Result<(), String> {
        let allowed_dir = test_dir("containment-allowed")?;
        let outside_dir = test_dir("containment-outside")?;
        let policy = policy_for(
            &allowed_dir,
            HostExecution::Allowed,
            SandboxRequirement::NotRequired,
            &baseline_env_names(),
        )?;
        let service = ProcessService::new();

        let outside_req = request(
            echo_program("outside"),
            &outside_dir,
            Duration::from_secs(5),
            4096,
        );
        let result = service.run(&outside_req, &policy, None);
        let inside_req = request(
            echo_program("inside"),
            &allowed_dir,
            Duration::from_secs(5),
            4096,
        );
        let inside_result = service.run(&inside_req, &policy, None);
        cleanup(&allowed_dir);
        cleanup(&outside_dir);

        match result {
            Err(ProcessError::Denied { .. }) => {}
            other => return Err(format!("expected Denied outside roots, got {other:?}")),
        }
        let inside = inside_result.map_err(|error| error.to_string())?;
        assert_eq!(inside.exit_code, Some(0));
        assert!(inside.stdout.contains("inside"));
        Ok(())
    }

    #[test]
    fn spawn_piped_rejects_unavailable_sandbox_without_spawning() -> Result<(), String> {
        let dir = test_dir("piped-sandbox-unavailable")?;
        let marker = "piped-sandbox-marker.txt";
        let policy = policy_for(
            &dir,
            HostExecution::Allowed,
            SandboxRequirement::Required,
            &baseline_env_names(),
        )?;
        let req = request(marker_program(marker), &dir, Duration::from_secs(5), 0);
        let service = ProcessService::new();
        let result = service.spawn_piped(&req, &policy);
        let marker_exists = dir.join(marker).exists();
        cleanup(&dir);
        match result {
            Err(ProcessError::Unavailable { reason }) => {
                assert_ne!(reason, "");
                assert!(
                    !marker_exists,
                    "spawn_piped must not spawn when sandbox is unavailable"
                );
                Ok(())
            }
            other => Err(format!("expected Unavailable, got {other:?}")),
        }
    }

    #[test]
    fn spawn_piped_rejects_forbidden_host_without_spawning() -> Result<(), String> {
        let dir = test_dir("piped-host-denied")?;
        let marker = "piped-denied-marker.txt";
        let policy = policy_for(
            &dir,
            HostExecution::Forbidden,
            SandboxRequirement::NotRequired,
            &baseline_env_names(),
        )?;
        let req = request(marker_program(marker), &dir, Duration::from_secs(5), 0);
        let service = ProcessService::new();
        let result = service.spawn_piped(&req, &policy);
        let marker_exists = dir.join(marker).exists();
        cleanup(&dir);
        match result {
            Err(ProcessError::Denied { reason }) => {
                assert_ne!(reason, "");
                assert!(
                    !marker_exists,
                    "spawn_piped must not spawn when host execution is denied"
                );
                Ok(())
            }
            other => Err(format!("expected Denied, got {other:?}")),
        }
    }

    #[test]
    fn spawn_piped_rejects_cwd_outside_read_roots() -> Result<(), String> {
        let allowed_dir = test_dir("piped-allowed")?;
        let outside_dir = test_dir("piped-outside")?;
        let policy = policy_for(
            &allowed_dir,
            HostExecution::Allowed,
            SandboxRequirement::NotRequired,
            &baseline_env_names(),
        )?;
        let req = request(
            echo_program("outside"),
            &outside_dir,
            Duration::from_secs(5),
            0,
        );
        let service = ProcessService::new();
        let result = service.spawn_piped(&req, &policy);
        cleanup(&allowed_dir);
        cleanup(&outside_dir);
        match result {
            Err(ProcessError::Denied { .. }) => Ok(()),
            other => Err(format!("expected Denied outside roots, got {other:?}")),
        }
    }

    #[test]
    fn spawn_piped_honors_env_allowlist_and_extra_env() -> Result<(), String> {
        let dir = test_dir("piped-env")?;
        let (canary_name, canary_value) = parent_canary()?;
        let policy = policy_for(
            &dir,
            HostExecution::Allowed,
            SandboxRequirement::NotRequired,
            &baseline_env_names(),
        )?;
        let mut req = request(env_dump_program(), &dir, Duration::from_secs(10), 0);
        req.extra_env
            .insert("MCP_EXPLICIT_VAR".to_owned(), "explicit-value".to_owned());
        let service = ProcessService::new();
        let mut child = service
            .spawn_piped(&req, &policy)
            .map_err(|error| error.to_string())?;
        assert!(child.stdin().is_some());
        drop(child.take_stdin());
        drop(child.take_stderr());
        let mut stdout = child
            .take_stdout()
            .ok_or_else(|| "expected piped stdout".to_owned())?;
        let mut output = String::new();
        stdout
            .read_to_string(&mut output)
            .map_err(|error| error.to_string())?;
        let status = child.wait().map_err(|error| error.to_string())?;
        cleanup(&dir);
        assert_eq!(status.code(), Some(0));
        assert!(
            has_env_entry(&output, "MCP_EXPLICIT_VAR", "explicit-value"),
            "extra_env must reach piped child; stdout was: {output}"
        );
        assert!(
            !has_env_name(&output, &canary_name),
            "non-allowlisted parent variable {canary_name} must not leak; stdout was: {output}"
        );
        assert!(
            !has_env_entry(&output, &canary_name, &canary_value),
            "parent canary value must not leak to piped child"
        );
        Ok(())
    }

    #[test]
    fn spawn_piped_kill_tree_terminates_running_child() -> Result<(), String> {
        let dir = test_dir("piped-kill")?;
        let policy = policy_for(
            &dir,
            HostExecution::Allowed,
            SandboxRequirement::NotRequired,
            &baseline_env_names(),
        )?;
        let req = request(slow_program(), &dir, Duration::from_secs(10), 0);
        let service = ProcessService::new();
        let mut child = service
            .spawn_piped(&req, &policy)
            .map_err(|error| error.to_string())?;
        let running = child.try_wait().map_err(|error| error.to_string())?;
        assert!(running.is_none(), "slow child should still be running");
        child.kill_tree();
        let status = child.wait().map_err(|error| error.to_string())?;
        cleanup(&dir);
        assert!(!status.success(), "killed child must not report success");
        Ok(())
    }
}
