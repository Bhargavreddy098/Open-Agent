//! Piped host child runner backed by a `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`
//! Job Object with explicit `PROC_THREAD_ATTRIBUTE_HANDLE_LIST` inheritance.
//!
//! **Important:** Job Objects provide process-tree lifetime termination only;
//! they are **not** a security sandbox (`AppContainer` / ACL isolation is not
//! applied).

use std::ffi::c_void;
use std::fmt;
use std::fs::File;
use std::io::{self, Read, Write};
use std::mem::size_of;
use std::sync::{Arc, Mutex, PoisonError};

use windows::Win32::System::Threading::{
    CREATE_NO_WINDOW, CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT, CreateProcessW,
    EXTENDED_STARTUPINFO_PRESENT, PROCESS_INFORMATION, STARTF_USESTDHANDLES, STARTUPINFOEXW,
};
use windows::core::{PCWSTR, PWSTR};

use crate::handles::{AttrList, ChildProcess, JobObject, PipePair, err_text, to_wide};
use crate::process::{
    build_command_line, build_environment_block, resolve_application_name, validate_cwd_wide,
};
use crate::{HostPipedCommand, HostSpawnError};

/// Write end of a piped host child's standard input.
#[derive(Debug)]
pub struct PipedStdin(File);

impl Write for PipedStdin {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

/// Read end of a piped host child's standard output.
#[derive(Debug)]
pub struct PipedStdout(File);

impl Read for PipedStdout {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.0.read(buf)
    }
}

/// Read end of a piped host child's standard error.
#[derive(Debug)]
pub struct PipedStderr(File);

impl Read for PipedStderr {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.0.read(buf)
    }
}

/// Thread-safe handle that terminates a [`HostPipedChild`]'s Job Object
/// process tree from any thread without locking the child's stdio pipes.
///
/// **Note:** Job Objects provide process-tree lifetime termination only —
/// they are **not** a security sandbox.
#[derive(Clone)]
pub struct HostPipedKillHandle(Arc<Mutex<JobObject>>);

impl HostPipedKillHandle {
    /// Terminates the entire Job Object process tree unconditionally.
    pub fn kill_tree(&self) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .terminate(1);
    }
}

impl fmt::Debug for HostPipedKillHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HostPipedKillHandle")
            .finish_non_exhaustive()
    }
}

/// Handle to a long-lived host child running inside a kill-on-close Job Object.
///
/// **Note:** Job Objects provide process-tree lifetime termination only —
/// they are **not** a security sandbox.
///
/// Both [`HostPipedChild::kill_tree`] and [`Drop`] terminate the entire Job
/// Object process tree unconditionally.
pub struct HostPipedChild {
    stdin: Option<PipedStdin>,
    stdout: Option<PipedStdout>,
    stderr: Option<PipedStderr>,
    child: ChildProcess,
    job: Arc<Mutex<JobObject>>,
}

impl HostPipedChild {
    /// Returns the OS process identifier of the child process.
    #[must_use]
    pub fn id(&self) -> u32 {
        self.child.id()
    }

    /// Returns a cloneable, thread-safe handle to terminate this child's
    /// Job Object process tree without holding a mutable borrow on `self`.
    #[must_use]
    pub fn kill_handle(&self) -> HostPipedKillHandle {
        HostPipedKillHandle(Arc::clone(&self.job))
    }

    /// Takes ownership of the child's standard input pipe, if not already taken.
    pub fn take_stdin(&mut self) -> Option<PipedStdin> {
        self.stdin.take()
    }

    /// Takes ownership of the child's standard output pipe, if not already taken.
    pub fn take_stdout(&mut self) -> Option<PipedStdout> {
        self.stdout.take()
    }

    /// Takes ownership of the child's standard error pipe, if not already taken.
    pub fn take_stderr(&mut self) -> Option<PipedStderr> {
        self.stderr.take()
    }

    /// Non-blocking poll for child process exit.
    pub fn try_wait(&self) -> Result<Option<i32>, String> {
        self.child.wait_millis(0)
    }

    /// Waits up to `ms` milliseconds for the child process to exit.
    pub fn wait_millis(&self, ms: u32) -> Result<Option<i32>, String> {
        self.child.wait_millis(ms)
    }

    /// Terminates the entire Job Object process tree unconditionally.
    pub fn kill_tree(&mut self) {
        self.job
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .terminate(1);
    }
}

impl fmt::Debug for HostPipedChild {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HostPipedChild")
            .field("stdin_open", &self.stdin.is_some())
            .field("stdout_open", &self.stdout.is_some())
            .field("stderr_open", &self.stderr.is_some())
            .finish_non_exhaustive()
    }
}

impl Drop for HostPipedChild {
    fn drop(&mut self) {
        self.job
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .terminate(1);
    }
}

/// Spawns `cmd` on the host with piped stdin/stdout/stderr inside a
/// `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` Job Object.
pub(crate) fn spawn_host_in_job(cmd: &HostPipedCommand) -> Result<HostPipedChild, HostSpawnError> {
    let mut cmd_line = build_command_line(&cmd.program, &cmd.args)
        .map_err(|message| HostSpawnError::InvalidInput { message })?;
    let cwd_w =
        validate_cwd_wide(&cmd.cwd).map_err(|message| HostSpawnError::InvalidInput { message })?;
    let env_block = build_environment_block(&cmd.env)
        .map_err(|message| HostSpawnError::InvalidInput { message })?;
    let app_name_w = resolve_application_name(&cmd.program, &cmd.env).map(|p| to_wide(&p));
    let app_name_pcwstr = app_name_w
        .as_ref()
        .map_or(PCWSTR::null(), |buf| PCWSTR(buf.as_ptr()));

    let stdin_pipe = PipePair::new_stdin().map_err(|message| HostSpawnError::Io { message })?;
    let stdout_pipe = PipePair::new().map_err(|message| HostSpawnError::Io { message })?;
    let stderr_pipe = PipePair::new().map_err(|message| HostSpawnError::Io { message })?;

    let inherit_handles = [
        stdin_pipe.read.raw(),
        stdout_pipe.write.raw(),
        stderr_pipe.write.raw(),
    ];
    let attr_list = AttrList::new_handle_list(inherit_handles)
        .map_err(|message| HostSpawnError::Io { message })?;
    let job = JobObject::new_kill_on_close().map_err(|message| HostSpawnError::Job { message })?;

    let mut siex = STARTUPINFOEXW::default();
    siex.StartupInfo.cb =
        u32::try_from(size_of::<STARTUPINFOEXW>()).map_err(|_| HostSpawnError::Io {
            message: "STARTUPINFOEXW size overflow".to_string(),
        })?;
    siex.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    siex.StartupInfo.hStdInput = stdin_pipe.read.raw();
    siex.StartupInfo.hStdOutput = stdout_pipe.write.raw();
    siex.StartupInfo.hStdError = stderr_pipe.write.raw();
    siex.lpAttributeList = attr_list.as_raw();

    let mut pi = PROCESS_INFORMATION::default();
    let flags = EXTENDED_STARTUPINFO_PRESENT
        | CREATE_SUSPENDED
        | CREATE_NO_WINDOW
        | CREATE_UNICODE_ENVIRONMENT;

    // SAFETY: All wide strings, `env_block` (double-NUL-terminated UTF-16),
    // `siex` (pointing to live `attr_list` and inheritable handles), and `pi`
    // remain valid for the synchronous `CreateProcessW` call.
    let create_res = unsafe {
        CreateProcessW(
            app_name_pcwstr,
            Some(PWSTR(cmd_line.as_mut_ptr())),
            None,
            None,
            true,
            flags,
            Some(env_block.as_ptr().cast::<c_void>()),
            PCWSTR(cwd_w.as_ptr()),
            &raw const siex.StartupInfo,
            &raw mut pi,
        )
    };
    // Drop attribute list and child-side pipe ends immediately after CreateProcessW.
    drop(attr_list);
    drop(stdin_pipe.read);
    drop(stdout_pipe.write);
    drop(stderr_pipe.write);

    create_res.map_err(|e| HostSpawnError::Spawn {
        message: err_text("CreateProcessW(host-piped)", &e),
    })?;
    let mut child =
        ChildProcess::from_pi(pi).map_err(|message| HostSpawnError::Spawn { message })?;

    if let Err(message) = job.assign(&child) {
        // `child` is still armed; dropping terminates the suspended PID.
        drop(child);
        return Err(HostSpawnError::Job { message });
    }
    child.disarm();
    if let Err(message) = child.resume() {
        job.terminate(1);
        return Err(HostSpawnError::Job { message });
    }

    Ok(HostPipedChild {
        stdin: Some(PipedStdin(stdin_pipe.write.into_file())),
        stdout: Some(PipedStdout(stdout_pipe.read.into_file())),
        stderr: Some(PipedStderr(stderr_pipe.read.into_file())),
        child,
        job: Arc::new(Mutex::new(job)),
    })
}
