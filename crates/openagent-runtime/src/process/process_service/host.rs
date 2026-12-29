use super::env::child_env;
#[cfg(not(target_os = "windows"))]
use super::env::is_cancelled;
use super::{ProcessError, ProcessOutcome, ProcessRequest};
use openagent_protocol::policy::EffectivePolicy;
use std::io;
#[cfg(target_os = "windows")]
use std::process::ExitStatus;
#[cfg(not(target_os = "windows"))]
use std::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command, ExitStatus, Stdio};
use std::sync::atomic::AtomicBool;
#[cfg(not(target_os = "windows"))]
use std::sync::{Arc, Mutex, MutexGuard};
#[cfg(not(target_os = "windows"))]
use std::thread::{self, JoinHandle};
#[cfg(not(target_os = "windows"))]
use std::time::Duration;
use std::time::Instant;

/// Poll interval used while waiting for a child to exit.
#[cfg(not(target_os = "windows"))]
const WAIT_POLL_INTERVAL: Duration = Duration::from_millis(10);

/// Size of the stack buffer each output reader uses per read call.
#[cfg(not(target_os = "windows"))]
const READ_BUFFER_BYTES: usize = 8 * 1024;

/// Bounded wait after terminating a Job Object so a hung handle/pipe cannot
/// stall shutdown or drop indefinitely.
#[cfg(target_os = "windows")]
const POST_KILL_WAIT_MS: u32 = 2_000;

#[cfg(target_os = "windows")]
type PipedStdinInner = openagent_sandbox_windows::PipedStdin;
#[cfg(not(target_os = "windows"))]
type PipedStdinInner = ChildStdin;

#[cfg(target_os = "windows")]
type PipedStdoutInner = openagent_sandbox_windows::PipedStdout;
#[cfg(not(target_os = "windows"))]
type PipedStdoutInner = ChildStdout;

#[cfg(target_os = "windows")]
type PipedStderrInner = openagent_sandbox_windows::PipedStderr;
#[cfg(not(target_os = "windows"))]
type PipedStderrInner = ChildStderr;

/// Write end of a [`PipedProcess`]'s standard input stream.
#[derive(Debug)]
pub struct PipedStdin(PipedStdinInner);

impl io::Write for PipedStdin {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

/// Read end of a [`PipedProcess`]'s standard output stream.
#[derive(Debug)]
pub struct PipedStdout(PipedStdoutInner);

impl io::Read for PipedStdout {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.0.read(buf)
    }
}

/// Read end of a [`PipedProcess`]'s standard error stream.
#[derive(Debug)]
pub struct PipedStderr(PipedStderrInner);

impl io::Read for PipedStderr {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.0.read(buf)
    }
}

/// Thread-safe handle to terminate a [`PipedProcess`] tree from any thread
/// without locking the session owning its stdio pipes.
///
/// On Windows, terminates the child's Job Object process tree atomically.
/// Job Objects provide process-tree lifetime termination only — they are
/// **not** a security sandbox.
#[cfg(target_os = "windows")]
#[derive(Clone, Debug)]
pub struct ChildKillHandle(openagent_sandbox_windows::HostPipedKillHandle);

#[cfg(target_os = "windows")]
impl ChildKillHandle {
    /// Terminates the process tree unconditionally.
    pub fn kill_tree(&self) {
        self.0.kill_tree();
    }
}

/// Thread-safe handle to terminate a [`PipedProcess`] tree from any thread
/// without locking the session owning its stdio pipes.
#[cfg(not(target_os = "windows"))]
#[derive(Clone, Debug)]
pub struct ChildKillHandle(Arc<Mutex<Option<u32>>>);

#[cfg(not(target_os = "windows"))]
impl ChildKillHandle {
    /// Terminates the child best-effort using `kill -TERM` followed by `kill -KILL`.
    pub fn kill_tree(&self) {
        let pid = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(pid) = pid {
            let pid_str = pid.to_string();
            let _ = Command::new("kill")
                .args(["-TERM", pid_str.as_str()])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            thread::sleep(Duration::from_millis(20));
            let _ = Command::new("kill")
                .args(["-KILL", pid_str.as_str()])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
    }
}

/// A running child process with piped stdio handles, spawned through
/// [`super::ProcessService::spawn_piped`].
///
/// On Windows, the child runs inside a `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`
/// Job Object so killing or dropping terminates the entire process tree
/// atomically (note: Job Objects provide lifetime termination only, **not** a
/// security sandbox). Dropping a `PipedProcess` while the child is still
/// running terminates the process tree and waits for exit (bounded by
/// `POST_KILL_WAIT_MS` on Windows). Call [`Self::shutdown`] explicitly for
/// deterministic teardown.
#[cfg(target_os = "windows")]
#[derive(Debug)]
pub struct PipedProcess {
    child: openagent_sandbox_windows::HostPipedChild,
    stdin: Option<PipedStdin>,
    stdout: Option<PipedStdout>,
    stderr: Option<PipedStderr>,
    killed: bool,
}

#[cfg(target_os = "windows")]
impl PipedProcess {
    fn from_host_child(mut child: openagent_sandbox_windows::HostPipedChild) -> Self {
        let stdin = child.take_stdin().map(PipedStdin);
        let stdout = child.take_stdout().map(PipedStdout);
        let stderr = child.take_stderr().map(PipedStderr);
        Self {
            child,
            stdin,
            stdout,
            stderr,
            killed: false,
        }
    }

    /// Returns the OS process identifier of the child.
    #[must_use]
    pub fn id(&self) -> u32 {
        self.child.id()
    }

    /// Returns a cloneable handle that terminates this child's Job Object
    /// process tree without locking the stdio session.
    #[must_use]
    pub fn kill_handle(&self) -> ChildKillHandle {
        ChildKillHandle(self.child.kill_handle())
    }

    /// Returns a mutable reference to the child's stdin handle, if not yet taken.
    pub fn stdin(&mut self) -> Option<&mut PipedStdin> {
        self.stdin.as_mut()
    }

    /// Takes ownership of the child's stdin handle.
    pub fn take_stdin(&mut self) -> Option<PipedStdin> {
        self.stdin.take()
    }

    /// Takes ownership of the child's stdout handle.
    pub fn take_stdout(&mut self) -> Option<PipedStdout> {
        self.stdout.take()
    }

    /// Takes ownership of the child's stderr handle.
    pub fn take_stderr(&mut self) -> Option<PipedStderr> {
        self.stderr.take()
    }

    /// Polls the child exit status without blocking.
    pub fn try_wait(&mut self) -> Result<Option<ExitStatus>, ProcessError> {
        self.child
            .try_wait()
            .map(|opt| opt.map(exit_status_from_code))
            .map_err(|error| ProcessError::Io(io::Error::other(error)))
    }

    /// Waits for the child to exit and returns its exit status.
    ///
    /// After [`Self::kill_tree`], waits at most `POST_KILL_WAIT_MS` so a hung
    /// process cannot stall shutdown indefinitely.
    pub fn wait(&mut self) -> Result<ExitStatus, ProcessError> {
        let timeout_ms = if self.killed {
            POST_KILL_WAIT_MS
        } else {
            u32::MAX
        };
        match self
            .child
            .wait_millis(timeout_ms)
            .map_err(|error| ProcessError::Io(io::Error::other(error)))?
        {
            Some(code) => Ok(exit_status_from_code(code)),
            None => Err(ProcessError::Io(io::Error::new(
                io::ErrorKind::TimedOut,
                "piped child did not exit within bounded post-kill wait",
            ))),
        }
    }

    /// Terminates the Job Object process tree unconditionally.
    pub fn kill_tree(&mut self) {
        self.child.kill_tree();
        self.killed = true;
    }

    /// Terminates the process tree and waits up to `POST_KILL_WAIT_MS` for exit.
    pub fn shutdown(&mut self) {
        self.kill_tree();
        let _ = self.wait();
    }
}

#[cfg(target_os = "windows")]
impl Drop for PipedProcess {
    fn drop(&mut self) {
        self.child.kill_tree();
        self.killed = true;
        if matches!(self.child.try_wait(), Ok(None)) {
            let _ = self.child.wait_millis(POST_KILL_WAIT_MS);
        }
    }
}

/// A running child process with piped stdio handles, spawned through
/// [`super::ProcessService::spawn_piped`].
///
/// Dropping a `PipedProcess` while the child is still running kills the
/// process tree best-effort and reaps the child so orphaned processes do not
/// linger. Call [`Self::shutdown`] explicitly for deterministic teardown.
#[cfg(not(target_os = "windows"))]
#[derive(Debug)]
pub struct PipedProcess {
    child: Child,
    pid_slot: Arc<Mutex<Option<u32>>>,
    stdin: Option<PipedStdin>,
    stdout: Option<PipedStdout>,
    stderr: Option<PipedStderr>,
}

#[cfg(not(target_os = "windows"))]
impl PipedProcess {
    fn from_child(mut child: Child) -> Self {
        let pid_slot = Arc::new(Mutex::new(Some(child.id())));
        let stdin = child.stdin.take().map(PipedStdin);
        let stdout = child.stdout.take().map(PipedStdout);
        let stderr = child.stderr.take().map(PipedStderr);
        Self {
            child,
            pid_slot,
            stdin,
            stdout,
            stderr,
        }
    }

    /// Returns the OS process identifier of the child.
    #[must_use]
    pub fn id(&self) -> u32 {
        self.child.id()
    }

    /// Returns a cloneable handle that terminates this child best-effort
    /// without locking the stdio session.
    #[must_use]
    pub fn kill_handle(&self) -> ChildKillHandle {
        ChildKillHandle(Arc::clone(&self.pid_slot))
    }

    /// Returns a mutable reference to the child's stdin handle, if not yet taken.
    pub fn stdin(&mut self) -> Option<&mut PipedStdin> {
        self.stdin.as_mut()
    }

    /// Takes ownership of the child's stdin handle.
    pub fn take_stdin(&mut self) -> Option<PipedStdin> {
        self.stdin.take()
    }

    /// Takes ownership of the child's stdout handle.
    pub fn take_stdout(&mut self) -> Option<PipedStdout> {
        self.stdout.take()
    }

    /// Takes ownership of the child's stderr handle.
    pub fn take_stderr(&mut self) -> Option<PipedStderr> {
        self.stderr.take()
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

    /// Kills the process tree and waits for exit.
    pub fn shutdown(&mut self) {
        self.kill_tree();
        let _ = self.wait();
    }
}

#[cfg(not(target_os = "windows"))]
impl Drop for PipedProcess {
    fn drop(&mut self) {
        if matches!(self.child.try_wait(), Ok(None)) {
            kill_process_tree(&mut self.child);
            let _ = self.child.wait();
        }
    }
}

#[cfg(target_os = "windows")]
fn exit_status_from_code(code: i32) -> ExitStatus {
    use std::os::windows::process::ExitStatusExt as _;
    ExitStatus::from_raw(u32::from_ne_bytes(code.to_ne_bytes()))
}

#[cfg(target_os = "windows")]
fn parse_win32_io_error(message: &str) -> io::Error {
    if let Some(rest) = message.split("win32=").nth(1) {
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        if let Ok(code) = digits.parse::<i32>() {
            if code > 0 {
                return io::Error::from_raw_os_error(code);
            }
        }
    }
    io::Error::other(message.to_owned())
}

#[cfg(target_os = "windows")]
pub(super) fn spawn_host_piped(
    request: &ProcessRequest,
    policy: &EffectivePolicy,
) -> Result<PipedProcess, ProcessError> {
    use openagent_sandbox_windows::{HostPipedCommand, HostSpawnError};

    let env: Vec<(String, String)> = child_env(&policy.env, &request.extra_env)
        .into_iter()
        .collect();
    let cmd = HostPipedCommand {
        program: request.program.clone(),
        args: request.args.clone(),
        cwd: request.cwd.clone(),
        env,
    };
    let child = openagent_sandbox_windows::spawn_host_in_job(&cmd).map_err(|err| match err {
        HostSpawnError::InvalidInput { message } => {
            ProcessError::InvalidRequest { reason: message }
        }
        HostSpawnError::Spawn { message } => ProcessError::Spawn {
            program: request.program.clone(),
            source: parse_win32_io_error(&message),
        },
        HostSpawnError::Job { message } | HostSpawnError::Io { message } => {
            ProcessError::Io(io::Error::other(message))
        }
    })?;
    Ok(PipedProcess::from_host_child(child))
}

#[cfg(not(target_os = "windows"))]
pub(super) fn spawn_host_piped(
    request: &ProcessRequest,
    policy: &EffectivePolicy,
) -> Result<PipedProcess, ProcessError> {
    let env = child_env(&policy.env, &request.extra_env);
    let mut command = Command::new(&request.program);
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
    Ok(PipedProcess::from_child(child))
}

#[cfg(target_os = "windows")]
pub(super) fn run_host_child(
    request: &ProcessRequest,
    policy: &EffectivePolicy,
    cancel: Option<&AtomicBool>,
    start: Instant,
) -> Result<ProcessOutcome, ProcessError> {
    let env: Vec<(String, String)> = child_env(&policy.env, &request.extra_env)
        .into_iter()
        .collect();
    let run_result = super::sandbox::run_with_cancel_relay(cancel, |shared| {
        let cmd = openagent_sandbox_windows::HostProcessCommand {
            program: request.program.clone(),
            args: request.args.clone(),
            cwd: request.cwd.clone(),
            env,
            timeout: request.timeout,
            cancel: shared,
            output_cap_bytes: request.output_cap_bytes,
        };
        openagent_sandbox_windows::run_host_in_job(&cmd)
    });
    let output = run_result.map_err(|error| {
        if error.starts_with("CreateProcessW(") {
            ProcessError::Spawn {
                program: request.program.clone(),
                source: parse_win32_io_error(&error),
            }
        } else {
            ProcessError::Io(io::Error::other(error))
        }
    })?;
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

#[cfg(not(target_os = "windows"))]
pub(super) fn run_host_child(
    request: &ProcessRequest,
    policy: &EffectivePolicy,
    cancel: Option<&AtomicBool>,
    start: Instant,
) -> Result<ProcessOutcome, ProcessError> {
    let env = child_env(&policy.env, &request.extra_env);
    let mut command = Command::new(&request.program);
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

#[cfg(not(target_os = "windows"))]
fn wait_for_child(child: &mut Child) -> Result<std::process::ExitStatus, ProcessError> {
    child.wait().map_err(ProcessError::Io)
}

#[cfg(not(target_os = "windows"))]
fn join_reader(handle: JoinHandle<()>) -> Result<(), ProcessError> {
    handle
        .join()
        .map_err(|_| ProcessError::Io(io::Error::other("output reader thread panicked")))
}

#[cfg(not(target_os = "windows"))]
struct CaptureState {
    remaining: usize,
    truncated: bool,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

#[cfg(not(target_os = "windows"))]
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

#[cfg(not(target_os = "windows"))]
#[derive(Clone, Copy)]
enum OutputStream {
    Stdout,
    Stderr,
}

#[cfg(not(target_os = "windows"))]
fn lock_capture(capture: &Mutex<CaptureState>) -> MutexGuard<'_, CaptureState> {
    match capture.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

#[cfg(not(target_os = "windows"))]
fn spawn_reader<R>(
    mut reader: R,
    capture: Arc<Mutex<CaptureState>>,
    stream: OutputStream,
) -> JoinHandle<()>
where
    R: io::Read + Send + 'static,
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
