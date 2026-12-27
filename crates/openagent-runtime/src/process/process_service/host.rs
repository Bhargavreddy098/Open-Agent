use super::env::child_env;
#[cfg(not(target_os = "windows"))]
use super::env::is_cancelled;
use super::{ProcessError, ProcessOutcome, ProcessRequest};
use openagent_protocol::policy::EffectivePolicy;
use std::io;
#[cfg(not(target_os = "windows"))]
use std::io::Read;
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

#[cfg(target_os = "windows")]
pub(super) const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// A running child process with piped stdio handles, spawned through
/// [`super::ProcessService::spawn_piped`].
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
    pub(super) fn from_child(child: Child) -> Self {
        Self { child }
    }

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

#[cfg(not(target_os = "windows"))]
pub(super) fn run_host_child(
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
