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
//!   [`openagent_protocol::policy::EnvPolicy`], built by the pure
//!   [`build_env`] function, plus any explicit request-scoped
//!   [`ProcessRequest::extra_env`] entries, which are literal caller-supplied
//!   values that override same-named allowlisted parent values.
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
//! - Process-tree kill uses a `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` Job Object
//!   on Windows for both [`ProcessService::run`] (`run_host_child`) and
//!   [`ProcessService::spawn_piped`] (`PipedProcess`), retiring `taskkill` on
//!   Windows. **Important:** Job Objects provide process-tree lifetime
//!   termination only — they are **not** a security sandbox (`AppContainer` /
//!   ACL isolation applies only to sandboxed runs). Unix sends SIGTERM then
//!   SIGKILL to the direct child best-effort. Sandboxed Windows runs also use
//!   a Job Object with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`.

mod env;
mod host;
mod sandbox;

pub use env::{build_env, build_process_env};
pub use host::{ChildKillHandle, PipedProcess, PipedStderr, PipedStdin, PipedStdout};
pub use sandbox::{SandboxAdmission, admission_from_capability_probe, current_sandbox_admission};

use openagent_protocol::policy::EffectivePolicy;
use std::collections::BTreeMap;
use std::fmt;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use env::{cancelled_outcome, is_cancelled, validate_request};
use host::{run_host_child, spawn_host_piped};
#[cfg(target_os = "windows")]
use sandbox::run_windows_sandbox;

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
    pub(super) fn with_admission(admission: SandboxAdmission) -> Self {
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

    /// Runs `request` under `policy`, observing a [`crate::gateway::handle::CancelHandle`]
    /// via its read-only legacy flag bridge until Phase 6 completes cutover.
    pub fn run_with_cancel_handle(
        &self,
        request: &ProcessRequest,
        policy: &EffectivePolicy,
        cancel: &crate::gateway::handle::CancelHandle,
    ) -> Result<ProcessOutcome, ProcessError> {
        self.run(request, policy, Some(cancel.legacy_flag_ref()))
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
        spawn_host_piped(request, policy)
    }

    fn run_sandboxed(
        &self,
        request: &ProcessRequest,
        policy: &EffectivePolicy,
        cancel: Option<&AtomicBool>,
    ) -> Result<ProcessOutcome, ProcessError> {
        if matches!(
            policy.network,
            openagent_protocol::policy::NetworkPolicy::AllowDomains(_)
        ) {
            return Err(ProcessError::Unavailable {
                reason: "sandbox backend does not support allow domains network filtering yet"
                    .to_owned(),
            });
        }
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

#[cfg(test)]
mod tests;
