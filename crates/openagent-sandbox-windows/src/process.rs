//! `AppContainer` profile management, command/env encoding, and sandboxed process runner.

use std::collections::BTreeMap;
use std::ffi::c_void;
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::ERROR_ALREADY_EXISTS;
use windows::Win32::Security::Authorization::ConvertStringSidToSidW;
use windows::Win32::Security::Isolation::{
    CreateAppContainerProfile, DeriveAppContainerSidFromAppContainerName,
};
use windows::Win32::Security::PSID;
use windows::Win32::System::Threading::{
    CREATE_NO_WINDOW, CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT, CreateProcessW,
    EXTENDED_STARTUPINFO_PRESENT, PROCESS_INFORMATION, STARTF_USESTDHANDLES, STARTUPINFOEXW,
};
use windows::core::{PCWSTR, PWSTR};

use crate::acl::{AclGuard, normalize_existing_path};
use crate::handles::{
    AttrList, ChildProcess, JobObject, LocalPtr, OwnedHandle, OwnedSid, PipePair, err_text,
    open_nul_stdin, to_wide, win32_code,
};
use crate::{
    APPCONTAINER_PROFILE_NAME, HostProcessCommand, SandboxProbe, ScopedCommand, ScopedOutput,
};

/// Capability SID for `internetClient` (`S-1-15-3-1`).
const INTERNET_CLIENT_SID: &str = "S-1-15-3-1";

/// Read chunk size for background pipe drain threads.
const PIPE_CHUNK_BYTES: usize = 16 * 1024;

/// Polling interval while waiting for exit, timeout, or cooperative cancel.
const WAIT_POLL_MS: u32 = 25;

/// Grace window to wait after `TerminateJobObject` before dropping the job handle.
const POST_KILL_WAIT_MS: u32 = 2_000;

/// Serializes `CreateAppContainerProfile` across threads in this process so
/// concurrent callers never race profile creation (which fails with
/// `ERROR_BAD_ENVIRONMENT` / `E_UNEXPECTED` or causes `CreateProcessW` to see
/// a half-initialized profile with `ERROR_FILE_NOT_FOUND`).
fn profile_mutex() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

/// Cached flag indicating the profile has already been confirmed to exist.
fn profile_ready() -> &'static AtomicBool {
    static READY: OnceLock<AtomicBool> = OnceLock::new();
    READY.get_or_init(|| AtomicBool::new(false))
}

/// Ensures the stable `AppContainer` profile exists and returns its SID.
fn ensure_profile_sid() -> Result<(OwnedSid, bool), String> {
    let _guard = profile_mutex()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let wname = to_wide(APPCONTAINER_PROFILE_NAME);

    if profile_ready().load(Ordering::Acquire) {
        // SAFETY: `wname` is a valid NUL-terminated UTF-16 profile name;
        // the returned `PSID` is freed with `FreeSid` via `OwnedSid`.
        if let Ok(sid) =
            unsafe { DeriveAppContainerSidFromAppContainerName(PCWSTR(wname.as_ptr())) }
        {
            return Ok((OwnedSid::new(sid)?, false));
        }
        profile_ready().store(false, Ordering::Release);
    }

    let wdisp = to_wide("OpenAgent Sandbox");
    let wdesc = to_wide("Isolated AppContainer profile for scoped agent commands");
    // SAFETY: All three string pointers are valid NUL-terminated UTF-16 buffers
    // living for the synchronous call. On success `CreateAppContainerProfile`
    // returns a `PSID` owned by the caller and freed with `FreeSid`.
    let result = unsafe {
        CreateAppContainerProfile(
            PCWSTR(wname.as_ptr()),
            PCWSTR(wdisp.as_ptr()),
            PCWSTR(wdesc.as_ptr()),
            None,
        )
    };
    match result {
        Ok(sid) => {
            let owned = OwnedSid::new(sid)?;
            profile_ready().store(true, Ordering::Release);
            Ok((owned, true))
        }
        Err(err) if win32_code(&err) == ERROR_ALREADY_EXISTS.0 => {
            // SAFETY: `wname` is a valid NUL-terminated UTF-16 profile name;
            // the returned `PSID` is freed with `FreeSid` via `OwnedSid`.
            let sid = unsafe { DeriveAppContainerSidFromAppContainerName(PCWSTR(wname.as_ptr())) }
                .map_err(|e2| err_text("DeriveAppContainerSidFromAppContainerName", &e2))?;
            let owned = OwnedSid::new(sid)?;
            profile_ready().store(true, Ordering::Release);
            Ok((owned, false))
        }
        Err(err) => Err(err_text("CreateAppContainerProfile", &err)),
    }
}

fn internet_client_sid() -> Result<LocalPtr, String> {
    let wide = to_wide(INTERNET_CLIENT_SID);
    let mut sid = PSID::default();
    // SAFETY: `wide` is NUL-terminated UTF-16 and `sid` is valid writable storage.
    // `ConvertStringSidToSidW` allocates with `LocalAlloc`, paired with `LocalPtr`.
    unsafe { ConvertStringSidToSidW(PCWSTR(wide.as_ptr()), &raw mut sid) }
        .map_err(|e| err_text("ConvertStringSidToSidW(internetClient)", &e))?;
    if sid.0.is_null() {
        return Err("ConvertStringSidToSidW returned null SID".to_string());
    }
    Ok(LocalPtr(sid.0))
}

/// Probes whether `AppContainer` profile creation/derivation succeeds on this host.
pub(crate) fn probe() -> SandboxProbe {
    match ensure_profile_sid() {
        Ok((_sid, created)) => SandboxProbe {
            available: true,
            detail: if created {
                format!("AppContainer profile '{APPCONTAINER_PROFILE_NAME}' created")
            } else {
                format!(
                    "AppContainer profile '{APPCONTAINER_PROFILE_NAME}' available (derived SID)"
                )
            },
        },
        Err(err) => SandboxProbe {
            available: false,
            detail: err,
        },
    }
}

/// Quotes a single argument according to `CommandLineToArgvW` rules.
pub(crate) fn quote_windows_arg(arg: &str) -> String {
    if arg.is_empty() {
        return "\"\"".to_string();
    }
    let needs_quotes = arg
        .chars()
        .any(|ch| matches!(ch, ' ' | '\t' | '\n' | '\r' | '"'));
    if !needs_quotes {
        return arg.to_string();
    }
    let mut out = String::with_capacity(arg.len() + 2);
    out.push('"');
    let mut backslashes = 0usize;
    for ch in arg.chars() {
        match ch {
            '\\' => backslashes += 1,
            '"' => {
                for _ in 0..=(backslashes * 2) {
                    out.push('\\');
                }
                out.push('"');
                backslashes = 0;
            }
            _ => {
                for _ in 0..backslashes {
                    out.push('\\');
                }
                backslashes = 0;
                out.push(ch);
            }
        }
    }
    for _ in 0..(backslashes * 2) {
        out.push('\\');
    }
    out.push('"');
    out
}

pub(crate) fn build_command_line(program: &str, args: &[String]) -> Result<Vec<u16>, String> {
    if program.is_empty() {
        return Err("program must not be empty".to_string());
    }
    if program.contains('\0') {
        return Err("program must not contain NUL bytes".to_string());
    }
    let mut line = quote_windows_arg(program);
    for arg in args {
        if arg.contains('\0') {
            return Err("argument must not contain NUL bytes".to_string());
        }
        line.push(' ');
        line.push_str(&quote_windows_arg(arg));
    }
    Ok(to_wide(&line))
}

/// Builds a sorted, double-NUL-terminated Unicode environment block for `CREATE_UNICODE_ENVIRONMENT`.
///
/// Only entries present in `env` are included; parent environment variables are never inherited.
pub(crate) fn build_environment_block(env: &[(String, String)]) -> Result<Vec<u16>, String> {
    let mut entries: BTreeMap<Vec<u16>, (&str, &str)> = BTreeMap::new();
    for (key, value) in env {
        if key.is_empty() || key.contains('=') || key.contains('\0') {
            return Err("environment variable name is invalid".to_string());
        }
        if value.contains('\0') {
            return Err("environment variable value contains NUL".to_string());
        }
        let sort_key: Vec<u16> = key.to_uppercase().encode_utf16().collect();
        entries.insert(sort_key, (key.as_str(), value.as_str()));
    }
    if entries.is_empty() {
        return Ok(vec![0, 0]);
    }
    let mut block = Vec::new();
    for (key, value) in entries.values() {
        block.extend(key.encode_utf16());
        block.push(u16::from(b'='));
        block.extend(value.encode_utf16());
        block.push(0);
    }
    block.push(0);
    Ok(block)
}

fn cwd_is_contained(cwd: &Path, granted_roots: &[PathBuf]) -> bool {
    let cwd_lower = PathBuf::from(cwd.to_string_lossy().to_ascii_lowercase());
    granted_roots.iter().any(|root| {
        let root_lower = PathBuf::from(root.to_string_lossy().to_ascii_lowercase());
        cwd_lower.starts_with(&root_lower)
    })
}

fn spawn_pipe_reader(
    pipe: OwnedHandle,
    remaining: Arc<AtomicUsize>,
    truncated: Arc<AtomicBool>,
) -> thread::JoinHandle<Vec<u8>> {
    thread::spawn(move || {
        let mut captured = Vec::new();
        let mut chunk = vec![0u8; PIPE_CHUNK_BYTES];
        loop {
            match pipe.read_some(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let bytes = &chunk[..n];
                    let take = reserve_budget(&remaining, n);
                    if take > 0 {
                        captured.extend_from_slice(&bytes[..take]);
                    }
                    if take < n {
                        truncated.store(true, Ordering::Relaxed);
                    }
                }
            }
        }
        captured
    })
}

fn reserve_budget(remaining: &AtomicUsize, wanted: usize) -> usize {
    let mut current = remaining.load(Ordering::Relaxed);
    loop {
        if current == 0 {
            return 0;
        }
        let take = current.min(wanted);
        match remaining.compare_exchange_weak(
            current,
            current - take,
            Ordering::Relaxed,
            Ordering::Relaxed,
        ) {
            Ok(_) => return take,
            Err(actual) => current = actual,
        }
    }
}

fn wait_with_limits(
    child: &ChildProcess,
    job: &JobObject,
    timeout: Duration,
    cancel: Option<&AtomicBool>,
) -> Result<(Option<i32>, bool, bool), String> {
    let start = Instant::now();
    loop {
        if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            job.terminate(1);
            let exit_code = child.wait_millis(POST_KILL_WAIT_MS).unwrap_or(None);
            return Ok((exit_code, false, true));
        }
        let elapsed = start.elapsed();
        if elapsed >= timeout {
            job.terminate(1);
            let exit_code = child.wait_millis(POST_KILL_WAIT_MS).unwrap_or(None);
            return Ok((exit_code, true, false));
        }
        let rem_ms = timeout.saturating_sub(elapsed).as_millis();
        let slice_ms = u32::try_from(rem_ms.min(u128::from(WAIT_POLL_MS))).unwrap_or(WAIT_POLL_MS);
        let slice_ms = slice_ms.max(1);
        if let Some(exit_code) = child.wait_millis(slice_ms)? {
            return Ok((Some(exit_code), false, false));
        }
    }
}

fn is_explicit_program_path(program: &str) -> bool {
    program.contains('\\') || program.contains('/') || program.contains(':')
}

/// Validates that `cwd` contains no embedded NUL UTF-16 code units and returns
/// a NUL-terminated UTF-16 buffer suitable for `CreateProcessW`.
pub(crate) fn validate_cwd_wide(cwd: &Path) -> Result<Vec<u16>, String> {
    let mut wide: Vec<u16> = cwd.as_os_str().encode_wide().collect();
    if wide.contains(&0) {
        return Err("working directory must not contain NUL bytes".to_string());
    }
    wide.push(0);
    Ok(wide)
}

/// Resolves a bare executable name against `env`'s `PATH` (falling back to
/// `None` so `CreateProcessW` searches via `lpCommandLine`).
pub(crate) fn resolve_application_name(program: &str, env: &[(String, String)]) -> Option<String> {
    if is_explicit_program_path(program) {
        return Some(program.to_string());
    }
    let path_var = env
        .iter()
        .rev()
        .find(|(k, _)| k.eq_ignore_ascii_case("PATH"))
        .map(|(_, v)| v.as_str())?;
    let has_ext = Path::new(program).extension().is_some();
    for dir in std::env::split_paths(path_var) {
        let candidate = dir.join(program);
        if candidate.is_file() {
            return Some(candidate.to_string_lossy().into_owned());
        }
        if !has_ext {
            for ext in ["exe", "com"] {
                let with_ext = dir.join(format!("{program}.{ext}"));
                if with_ext.is_file() {
                    return Some(with_ext.to_string_lossy().into_owned());
                }
            }
        }
    }
    None
}

/// Runs `cmd` inside the `AppContainer` sandbox.
#[allow(clippy::too_many_lines)]
pub(crate) fn run_scoped(cmd: &ScopedCommand) -> Result<ScopedOutput, String> {
    let _ = validate_cwd_wide(&cmd.cwd)?;
    let norm_cwd = normalize_existing_path(&cmd.cwd)?;
    let cmd_line_raw = build_command_line(&cmd.program, &cmd.args)?;
    let env_block = build_environment_block(&cmd.env)?;
    let app_name_w = resolve_application_name(&cmd.program, &cmd.env).map(|p| to_wide(&p));
    let app_name_pcwstr = app_name_w
        .as_ref()
        .map_or(PCWSTR::null(), |buf| PCWSTR(buf.as_ptr()));
    let cwd_w = validate_cwd_wide(&norm_cwd)?;

    let (ac_sid, _) = ensure_profile_sid()?;
    let net_sid = if cmd.allow_network {
        Some(internet_client_sid()?)
    } else {
        None
    };

    // SAFETY: `ac_sid` outlives `acl_guard` because it is declared earlier in
    // this function and dropped after `acl_guard`.
    let (_acl_guard, granted_roots) =
        unsafe { AclGuard::acquire(ac_sid.raw(), &cmd.read_roots, &cmd.write_roots) }?;

    if !cwd_is_contained(&norm_cwd, &granted_roots) {
        return Err(format!(
            "cwd '{}' is not inside any granted read_root or write_root",
            norm_cwd.display()
        ));
    }

    let stdout_pipe = PipePair::new()?;
    let stderr_pipe = PipePair::new()?;
    let stdin_nul = open_nul_stdin()?;

    let inherit_handles = [
        stdin_nul.raw(),
        stdout_pipe.write.raw(),
        stderr_pipe.write.raw(),
    ];
    // SAFETY: `ac_sid` and `net_sid` outlive `attr_list` and are not mutated
    // while `attr_list` is alive.
    let attr_list = unsafe {
        AttrList::new(
            ac_sid.raw(),
            net_sid.as_ref().map(LocalPtr::as_psid),
            inherit_handles,
        )
    }?;

    let job = JobObject::new_kill_on_close()?;

    let mut cmd_line = cmd_line_raw;
    let mut siex = STARTUPINFOEXW::default();
    siex.StartupInfo.cb = u32::try_from(size_of::<STARTUPINFOEXW>())
        .map_err(|_| "STARTUPINFOEXW size overflow".to_string())?;
    siex.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    siex.StartupInfo.hStdInput = stdin_nul.raw();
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
    drop(attr_list);
    drop(stdin_nul);
    drop(stdout_pipe.write);
    drop(stderr_pipe.write);

    create_res.map_err(|e| err_text("CreateProcessW(AppContainer)", &e))?;
    let mut child = ChildProcess::from_pi(pi)?;

    if let Err(err) = job.assign(&child) {
        drop(child);
        return Err(err);
    }
    child.disarm();
    if let Err(err) = child.resume() {
        job.terminate(1);
        return Err(err);
    }

    let remaining = Arc::new(AtomicUsize::new(cmd.output_cap_bytes));
    let truncated = Arc::new(AtomicBool::new(false));
    let out_thread = spawn_pipe_reader(
        stdout_pipe.read,
        Arc::clone(&remaining),
        Arc::clone(&truncated),
    );
    let err_thread = spawn_pipe_reader(
        stderr_pipe.read,
        Arc::clone(&remaining),
        Arc::clone(&truncated),
    );

    let wait_res = wait_with_limits(&child, &job, cmd.timeout, cmd.cancel.as_deref());
    // Ensure no descendant lingers with an open copy of the pipe write ends.
    job.terminate(1);
    let (exit_code, timed_out, cancelled) = wait_res?;
    drop(job);

    let stdout = out_thread.join().unwrap_or_default();
    let stderr = err_thread.join().unwrap_or_default();

    Ok(ScopedOutput {
        stdout,
        stderr,
        exit_code,
        timed_out,
        cancelled,
        truncated: truncated.load(Ordering::Relaxed),
    })
}

/// Runs `cmd` on the host inside a kill-on-close Job Object with suspended
/// assignment and explicit `PROC_THREAD_ATTRIBUTE_HANDLE_LIST` inheritance so
/// concurrent spawns never leak anonymous pipe handles and multi-level child
/// trees terminate atomically on timeout, cancellation, or drop.
pub(crate) fn run_host_in_job(cmd: &HostProcessCommand) -> Result<ScopedOutput, String> {
    let cmd_line_raw = build_command_line(&cmd.program, &cmd.args)?;
    let env_block = build_environment_block(&cmd.env)?;
    let app_name_w = resolve_application_name(&cmd.program, &cmd.env).map(|p| to_wide(&p));
    let app_name_pcwstr = app_name_w
        .as_ref()
        .map_or(PCWSTR::null(), |buf| PCWSTR(buf.as_ptr()));
    let cwd_w = validate_cwd_wide(&cmd.cwd)?;

    let stdout_pipe = PipePair::new()?;
    let stderr_pipe = PipePair::new()?;
    let stdin_nul = open_nul_stdin()?;

    let inherit_handles = [
        stdin_nul.raw(),
        stdout_pipe.write.raw(),
        stderr_pipe.write.raw(),
    ];
    let attr_list = AttrList::new_handle_list(inherit_handles)?;
    let job = JobObject::new_kill_on_close()?;

    let mut cmd_line = cmd_line_raw;
    let mut siex = STARTUPINFOEXW::default();
    siex.StartupInfo.cb = u32::try_from(size_of::<STARTUPINFOEXW>())
        .map_err(|_| "STARTUPINFOEXW size overflow".to_string())?;
    siex.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    siex.StartupInfo.hStdInput = stdin_nul.raw();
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
    drop(attr_list);
    drop(stdin_nul);
    drop(stdout_pipe.write);
    drop(stderr_pipe.write);

    create_res.map_err(|e| err_text("CreateProcessW(host)", &e))?;
    let mut child = ChildProcess::from_pi(pi)?;

    if let Err(err) = job.assign(&child) {
        drop(child);
        return Err(err);
    }
    child.disarm();
    if let Err(err) = child.resume() {
        job.terminate(1);
        return Err(err);
    }

    let remaining = Arc::new(AtomicUsize::new(cmd.output_cap_bytes));
    let truncated = Arc::new(AtomicBool::new(false));
    let out_thread = spawn_pipe_reader(
        stdout_pipe.read,
        Arc::clone(&remaining),
        Arc::clone(&truncated),
    );
    let err_thread = spawn_pipe_reader(
        stderr_pipe.read,
        Arc::clone(&remaining),
        Arc::clone(&truncated),
    );

    let wait_res = wait_with_limits(&child, &job, cmd.timeout, cmd.cancel.as_deref());
    // Ensure no descendant lingers with an open copy of the pipe write ends.
    job.terminate(1);
    let (exit_code, timed_out, cancelled) = wait_res?;
    drop(job);

    let stdout = out_thread.join().unwrap_or_default();
    let stderr = err_thread.join().unwrap_or_default();

    Ok(ScopedOutput {
        stdout,
        stderr,
        exit_code,
        timed_out,
        cancelled,
        truncated: truncated.load(Ordering::Relaxed),
    })
}
