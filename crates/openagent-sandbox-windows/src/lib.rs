//! Audited Win32 leaf crate for Windows `AppContainer` process sandboxing,
//! Job Object process-tree cleanup, and `CurrentUser` DPAPI decryption.
//!
//! # Why `unsafe` lives here
//!
//! The rest of the `openagent` workspace enforces `unsafe_code = "forbid"`.
//! Creating an `AppContainer` profile, launching a child process with
//! `STARTUPINFOEXW` / `PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES` and a
//! `PROC_THREAD_ATTRIBUTE_HANDLE_LIST`, updating directory DACLs via Win32
//! authorization APIs, managing a `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` Job
//! Object, and calling `CryptUnprotectData` directly (without spawning
//! PowerShell) all require Win32 FFI that safe Rust cannot express.
//!
//! Every `unsafe` call is isolated inside this crate with:
//! - `#![deny(unsafe_op_in_unsafe_fn)]` enforced at the crate root.
//! - A `// SAFETY:` proof comment on every `unsafe` block.
//! - RAII `Drop` wrappers for every Win32 handle, SID, ACL, attribute list,
//!   and DPAPI output buffer.
//! - A strictly safe public API; no `unsafe fn` is exported.
//!
//! On non-Windows targets this crate compiles cleanly with stubbed
//! implementations that report unsupported.

#![deny(unsafe_op_in_unsafe_fn)]

use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

#[cfg(windows)]
mod acl;
mod dpapi;
#[cfg(windows)]
mod handles;
#[cfg(windows)]
mod piped;
#[cfg(windows)]
mod process;

#[cfg(test)]
mod tests;

#[cfg(windows)]
pub use piped::{HostPipedChild, HostPipedKillHandle, PipedStderr, PipedStdin, PipedStdout};

/// Stable `AppContainer` profile name shared per user install.
#[cfg(windows)]
pub(crate) const APPCONTAINER_PROFILE_NAME: &str = "openagent.sandbox.v1";

/// Result of probing whether the Windows `AppContainer` sandbox backend is usable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxProbe {
    /// Whether the `AppContainer` sandbox backend is available on this host.
    pub available: bool,
    /// Human-readable diagnostic detail (never contains secrets).
    pub detail: String,
}

/// Specification for launching a command inside the Windows `AppContainer` sandbox.
#[derive(Debug, Clone)]
pub struct ScopedCommand {
    /// Executable path or name to launch via `CreateProcessW`.
    pub program: String,
    /// Arguments passed to the executable (quoted per `CommandLineToArgvW`).
    pub args: Vec<String>,
    /// Working directory for the child; must lie within a granted read or write root.
    pub cwd: PathBuf,
    /// Paths granted read/execute (`(OI)(CI)RX` on directories) when not also in `write_roots`.
    pub read_roots: Vec<PathBuf>,
    /// Paths granted full access (`(OI)(CI)F` on directories).
    pub write_roots: Vec<PathBuf>,
    /// Complete environment passed to the child (`KEY=VALUE` pairs); parent env is NOT inherited.
    pub env: Vec<(String, String)>,
    /// When `false`, zero capability SIDs are attached (blocks internet and loopback).
    /// When `true`, attaches the `internetClient` capability SID (`S-1-15-3-1`).
    pub allow_network: bool,
    /// Maximum wall-clock runtime before the Job Object terminates the process tree.
    pub timeout: Duration,
    /// Optional cooperative cancellation flag polled alongside `timeout`.
    pub cancel: Option<Arc<AtomicBool>>,
    /// Combined byte cap across captured stdout and stderr (pipes keep draining after cap).
    pub output_cap_bytes: usize,
}

/// Specification for launching a host command inside a kill-on-close Job Object
/// with explicit handle-list inheritance (no `AppContainer` or ACL changes).
#[derive(Debug, Clone)]
pub struct HostProcessCommand {
    /// Executable path or name to launch via `CreateProcessW`.
    pub program: String,
    /// Arguments passed to the executable (quoted per `CommandLineToArgvW`).
    pub args: Vec<String>,
    /// Working directory for the child.
    pub cwd: PathBuf,
    /// Complete environment passed to the child (`KEY=VALUE` pairs); parent env is NOT inherited.
    pub env: Vec<(String, String)>,
    /// Maximum wall-clock runtime before the Job Object terminates the process tree.
    pub timeout: Duration,
    /// Optional cooperative cancellation flag polled alongside `timeout`.
    pub cancel: Option<Arc<AtomicBool>>,
    /// Combined byte cap across captured stdout and stderr (pipes keep draining after cap).
    pub output_cap_bytes: usize,
}

/// Captured outcome of running a [`ScopedCommand`] or [`HostProcessCommand`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScopedOutput {
    /// Captured standard output bytes (bounded by `output_cap_bytes`).
    pub stdout: Vec<u8>,
    /// Captured standard error bytes (bounded by `output_cap_bytes`).
    pub stderr: Vec<u8>,
    /// Process exit code when the process terminated and reported one.
    pub exit_code: Option<i32>,
    /// `true` when `timeout` elapsed and the Job Object was terminated.
    pub timed_out: bool,
    /// `true` when `cancel` was observed and the Job Object was terminated.
    pub cancelled: bool,
    /// `true` when combined output exceeded `output_cap_bytes` and extra bytes were discarded.
    pub truncated: bool,
}

/// Probes whether `AppContainer` profile creation or SID derivation works on this host.
pub fn probe() -> SandboxProbe {
    #[cfg(windows)]
    {
        process::probe()
    }
    #[cfg(not(windows))]
    {
        SandboxProbe {
            available: false,
            detail: "Windows AppContainer sandbox is only supported on Windows".to_string(),
        }
    }
}

/// Runs `cmd` inside the Windows `AppContainer` sandbox with explicit ACL grants,
/// an isolated environment block, pipe redirection, and a Job Object kill-on-close guard.
pub fn run_scoped(cmd: &ScopedCommand) -> Result<ScopedOutput, String> {
    #[cfg(windows)]
    {
        process::run_scoped(cmd)
    }
    #[cfg(not(windows))]
    {
        let _ = cmd;
        Err("Windows AppContainer sandbox is only supported on Windows".to_string())
    }
}

/// Specification for spawning a long-lived host command with piped stdio
/// inside a `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` Job Object.
///
/// **Note:** Job Objects provide process-tree lifetime termination only —
/// they are **not** a security sandbox (`AppContainer` / ACL isolation is not
/// applied).
#[derive(Debug, Clone)]
pub struct HostPipedCommand {
    /// Executable path or name to launch via `CreateProcessW`.
    pub program: String,
    /// Arguments passed to the executable (quoted per `CommandLineToArgvW`).
    pub args: Vec<String>,
    /// Working directory for the child.
    pub cwd: PathBuf,
    /// Complete environment passed to the child (`KEY=VALUE` pairs); parent env is NOT inherited.
    pub env: Vec<(String, String)>,
}

/// Categorized errors returned by [`spawn_host_in_job`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostSpawnError {
    /// Command input failed validation (empty program, embedded NUL, or invalid env entry).
    InvalidInput {
        /// Human-readable error detail.
        message: String,
    },
    /// `CreateProcessW` failed to start the child process.
    Spawn {
        /// Human-readable error detail.
        message: String,
    },
    /// Job Object creation, assignment, or thread resume failed.
    Job {
        /// Human-readable error detail.
        message: String,
    },
    /// Pipe or attribute-list I/O setup failed.
    Io {
        /// Human-readable error detail.
        message: String,
    },
}

impl fmt::Display for HostSpawnError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidInput { message } => write!(f, "invalid input: {message}"),
            Self::Spawn { message } => write!(f, "spawn failed: {message}"),
            Self::Job { message } => write!(f, "job object error: {message}"),
            Self::Io { message } => write!(f, "pipe/io setup error: {message}"),
        }
    }
}

impl std::error::Error for HostSpawnError {}

/// Non-Windows stub for [`PipedStdin`].
#[cfg(not(windows))]
#[derive(Debug)]
pub struct PipedStdin(());

#[cfg(not(windows))]
impl std::io::Write for PipedStdin {
    fn write(&mut self, _buf: &[u8]) -> std::io::Result<usize> {
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "Windows Job Object piped runner is only supported on Windows",
        ))
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Non-Windows stub for [`PipedStdout`].
#[cfg(not(windows))]
#[derive(Debug)]
pub struct PipedStdout(());

#[cfg(not(windows))]
impl std::io::Read for PipedStdout {
    fn read(&mut self, _buf: &mut [u8]) -> std::io::Result<usize> {
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "Windows Job Object piped runner is only supported on Windows",
        ))
    }
}

/// Non-Windows stub for [`PipedStderr`].
#[cfg(not(windows))]
#[derive(Debug)]
pub struct PipedStderr(());

#[cfg(not(windows))]
impl std::io::Read for PipedStderr {
    fn read(&mut self, _buf: &mut [u8]) -> std::io::Result<usize> {
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "Windows Job Object piped runner is only supported on Windows",
        ))
    }
}

/// Non-Windows stub for [`HostPipedKillHandle`].
#[cfg(not(windows))]
#[derive(Clone, Debug)]
pub struct HostPipedKillHandle(());

#[cfg(not(windows))]
impl HostPipedKillHandle {
    /// No-op on non-Windows.
    pub fn kill_tree(&self) {}
}

/// Non-Windows stub for [`HostPipedChild`].
#[cfg(not(windows))]
#[derive(Debug)]
pub struct HostPipedChild(());

#[cfg(not(windows))]
impl HostPipedChild {
    /// Returns the OS process identifier of the child (always `0` on non-Windows).
    #[must_use]
    pub fn id(&self) -> u32 {
        0
    }

    /// Returns a no-op kill handle on non-Windows.
    #[must_use]
    pub fn kill_handle(&self) -> HostPipedKillHandle {
        HostPipedKillHandle(())
    }

    /// Takes ownership of the child's standard input pipe (always `None` on non-Windows).
    pub fn take_stdin(&mut self) -> Option<PipedStdin> {
        None
    }

    /// Takes ownership of the child's standard output pipe (always `None` on non-Windows).
    pub fn take_stdout(&mut self) -> Option<PipedStdout> {
        None
    }

    /// Takes ownership of the child's standard error pipe (always `None` on non-Windows).
    pub fn take_stderr(&mut self) -> Option<PipedStderr> {
        None
    }

    /// Non-blocking poll for child process exit (unsupported on non-Windows).
    pub fn try_wait(&self) -> Result<Option<i32>, String> {
        Err("Windows Job Object host runner is only supported on Windows".to_string())
    }

    /// Waits up to `ms` milliseconds for exit (unsupported on non-Windows).
    pub fn wait_millis(&self, _ms: u32) -> Result<Option<i32>, String> {
        Err("Windows Job Object host runner is only supported on Windows".to_string())
    }

    /// No-op on non-Windows.
    pub fn kill_tree(&mut self) {}
}

/// Runs `cmd` directly on the host (no `AppContainer` or ACL changes) inside a
/// `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` Job Object with `CREATE_SUSPENDED`
/// assignment and `PROC_THREAD_ATTRIBUTE_HANDLE_LIST` pipe isolation.
///
/// **Note:** Job Objects provide process-tree lifetime termination only —
/// they are **not** a security sandbox.
///
/// Guarantees kernel-enforced termination of the entire process tree — including
/// multi-level MSYS2/Cygwin shell trees — on timeout, cancellation, or drop.
pub fn run_host_in_job(cmd: &HostProcessCommand) -> Result<ScopedOutput, String> {
    #[cfg(windows)]
    {
        process::run_host_in_job(cmd)
    }
    #[cfg(not(windows))]
    {
        let _ = cmd;
        Err("Windows Job Object host runner is only supported on Windows".to_string())
    }
}

/// Spawns `cmd` directly on the host with piped stdin/stdout/stderr inside a
/// `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` Job Object with `CREATE_SUSPENDED`
/// assignment and `PROC_THREAD_ATTRIBUTE_HANDLE_LIST` pipe isolation.
///
/// **Note:** Job Objects provide process-tree lifetime termination only —
/// they are **not** a security sandbox (`AppContainer` / ACL isolation is not
/// applied).
pub fn spawn_host_in_job(cmd: &HostPipedCommand) -> Result<HostPipedChild, HostSpawnError> {
    #[cfg(windows)]
    {
        piped::spawn_host_in_job(cmd)
    }
    #[cfg(not(windows))]
    {
        let _ = cmd;
        Err(HostSpawnError::Spawn {
            message: "Windows Job Object host runner is only supported on Windows".to_string(),
        })
    }
}

/// Decrypts a Windows DPAPI blob protected with `CurrentUser` scope.
///
/// Calls Win32 `CryptUnprotectData` directly with `CRYPTPROTECT_UI_FORBIDDEN`
/// and without `CRYPTPROTECT_LOCAL_MACHINE`. Never spawns PowerShell and never
/// includes plaintext or raw blob bytes in error messages.
pub fn dpapi_unprotect_current_user(blob: &[u8]) -> Result<Vec<u8>, String> {
    dpapi::unprotect_current_user(blob)
}
