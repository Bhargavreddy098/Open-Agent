#[cfg(target_os = "windows")]
use super::env::child_env;
#[cfg(target_os = "windows")]
use super::{ProcessError, ProcessOutcome, ProcessRequest};
use openagent_protocol::policy::{CapabilitySet, SandboxBackendKind, SandboxCapability};
#[cfg(target_os = "windows")]
use openagent_protocol::policy::{EffectivePolicy, EnvPolicy, NetworkPolicy, WorkspaceRoot};
#[cfg(target_os = "windows")]
use std::collections::BTreeMap;
use std::fmt;
#[cfg(target_os = "windows")]
use std::io;
#[cfg(target_os = "windows")]
use std::path::Path;
#[cfg(target_os = "windows")]
use std::sync::Arc;
#[cfg(target_os = "windows")]
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(target_os = "windows")]
use std::thread;
#[cfg(target_os = "windows")]
use std::time::{Duration, Instant};

/// Poll interval used to mirror cooperative cancellation into the Windows
/// sandbox runner.
#[cfg(target_os = "windows")]
const SANDBOX_CANCEL_POLL_INTERVAL: Duration = Duration::from_millis(15);

/// All isolation capabilities required before an OS sandbox backend is admitted.
pub(super) const REQUIRED_SANDBOX_CAPABILITIES: [SandboxCapability; 5] = [
    SandboxCapability::FsReadConfinement,
    SandboxCapability::FsWriteConfinement,
    SandboxCapability::ProcessIsolation,
    SandboxCapability::NetworkControl,
    SandboxCapability::EnvControl,
];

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
struct SetDoneGuard<'a>(&'a AtomicBool);

#[cfg(target_os = "windows")]
impl Drop for SetDoneGuard<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

#[cfg(target_os = "windows")]
pub(super) fn run_with_cancel_relay(
    cancel: Option<&AtomicBool>,
    run: impl FnOnce(Option<Arc<AtomicBool>>) -> Result<openagent_sandbox_windows::ScopedOutput, String>,
) -> Result<openagent_sandbox_windows::ScopedOutput, String> {
    if let Some(cancel_flag) = cancel {
        let shared = Arc::new(AtomicBool::new(cancel_flag.load(Ordering::Relaxed)));
        let done = Arc::new(AtomicBool::new(false));
        let shared_for_relay = Arc::clone(&shared);
        let done_for_relay = Arc::clone(&done);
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
            let result = {
                // Ensure the relay exits before `thread::scope` joins it even if `run` panics.
                let _done_guard = SetDoneGuard(&done);
                run(Some(shared))
            };
            let _ = relay.join();
            result
        })
    } else {
        run(None)
    }
}

#[cfg(target_os = "windows")]
pub(super) fn run_windows_sandbox(
    request: &ProcessRequest,
    policy: &EffectivePolicy,
    cancel: Option<&AtomicBool>,
    start: Instant,
) -> Result<ProcessOutcome, ProcessError> {
    let run_result = run_with_cancel_relay(cancel, |shared| {
        let cmd = build_scoped_command(request, policy, shared);
        openagent_sandbox_windows::run_scoped(&cmd)
    });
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
