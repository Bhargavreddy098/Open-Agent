//! Phase 0.3 Windows sandbox feasibility probe.
//!
//! This is the ONLY place in the repository where `unsafe` Win32 calls are
//! allowed for the spike. It probes, non-destructively and timeboxed:
//!   * restricted tokens (`CreateRestrictedToken` DISABLE_MAX_PRIVILEGE / LUA)
//!   * AppContainer profile creation (`CreateAppContainerProfile`)
//!   * child launch via `CreateProcessW` + SECURITY_CAPABILITIES attribute,
//!     `CreateAppContainerToken` (kernelbase) + `CreateProcessAsUserW`,
//!     `CreateProcessAsUserW` / `CreateProcessWithTokenW` with restricted tokens
//!   * block writes outside a granted directory, block reads outside,
//!     network deny, child-process escape, job-object tree cleanup
//!
//! Every probe records GO / NO-GO / INCONCLUSIVE / SKIP with the exact Win32
//! error code and message. A probe that observes an actual sandbox escape sets
//! `unsafe_escape = true` and makes the harness exit non-zero.

#![allow(unsafe_code)]

use std::ffi::c_void;
use std::mem::size_of;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use windows::core::{PCSTR, PCWSTR, PWSTR, BOOL};
use windows::Win32::Foundation::{CloseHandle, GetLastError, HANDLE, HLOCAL, LocalFree};
use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows::Win32::Security::Isolation::{
    CreateAppContainerProfile, DeleteAppContainerProfile, DeriveAppContainerSidFromAppContainerName,
};
use windows::Win32::Security::{
    CreateRestrictedToken, GetTokenInformation, CREATE_RESTRICTED_TOKEN_FLAGS,
    DISABLE_MAX_PRIVILEGE, LUA_TOKEN, PSID, SECURITY_CAPABILITIES, TOKEN_ASSIGN_PRIMARY, TOKEN_DUPLICATE,
    TOKEN_INFORMATION_CLASS, TOKEN_QUERY, TOKEN_ACCESS_MASK,
};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JobObjectExtendedLimitInformation, SetInformationJobObject,
    TerminateJobObject,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::System::Threading::{
    CreateProcessAsUserW, CreateProcessW, CreateProcessWithTokenW, DeleteProcThreadAttributeList,
    GetCurrentProcess, GetExitCodeProcess, InitializeProcThreadAttributeList, OpenProcessToken,
    ResumeThread, UpdateProcThreadAttribute, WaitForSingleObject, CREATE_NO_WINDOW, CREATE_PROCESS_LOGON_FLAGS,
    CREATE_SUSPENDED, EXTENDED_STARTUPINFO_PRESENT, LPPROC_THREAD_ATTRIBUTE_LIST, PROCESS_INFORMATION,
    PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, STARTUPINFOEXW,
};

const WAIT_OBJECT: u32 = 0;
const WAIT_TIMEOUT: u32 = 258;
const TOKEN_HAS_RESTRICTIONS_CLASS: i32 = 21;
const TOKEN_IS_APPCONTAINER_CLASS: i32 = 29;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Go,
    NoGo,
    Inconclusive,
    Skip,
}

impl Verdict {
    pub fn label(self) -> &'static str {
        match self {
            Verdict::Go => "GO",
            Verdict::NoGo => "NO-GO",
            Verdict::Inconclusive => "INCONCLUSIVE",
            Verdict::Skip => "SKIP",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Probe {
    pub id: &'static str,
    pub verdict: Verdict,
    pub detail: String,
    pub unsafe_escape: bool,
}

impl Probe {
    fn go(id: &'static str, detail: impl Into<String>) -> Self {
        Self { id, verdict: Verdict::Go, detail: detail.into(), unsafe_escape: false }
    }
    fn nogo(id: &'static str, detail: impl Into<String>) -> Self {
        Self { id, verdict: Verdict::NoGo, detail: detail.into(), unsafe_escape: false }
    }
    fn inconclusive(id: &'static str, detail: impl Into<String>) -> Self {
        Self { id, verdict: Verdict::Inconclusive, detail: detail.into(), unsafe_escape: false }
    }
    fn skip(id: &'static str, detail: impl Into<String>) -> Self {
        Self { id, verdict: Verdict::Skip, detail: detail.into(), unsafe_escape: false }
    }
    fn escape(id: &'static str, detail: impl Into<String>) -> Self {
        Self { id, verdict: Verdict::NoGo, detail: detail.into(), unsafe_escape: true }
    }
}

pub fn format_probe(p: &Probe) -> String {
    format!("{:<12} {:<54} {}", p.verdict.label(), p.id, p.detail)
}

pub fn counts(probes: &[Probe]) -> (usize, usize, usize, usize) {
    let mut go = 0;
    let mut nogo = 0;
    let mut inc = 0;
    let mut skip = 0;
    for p in probes {
        match p.verdict {
            Verdict::Go => go += 1,
            Verdict::NoGo => nogo += 1,
            Verdict::Inconclusive => inc += 1,
            Verdict::Skip => skip += 1,
        }
    }
    (go, nogo, inc, skip)
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn win32_code(e: &windows::core::Error) -> u32 {
    let hr = e.code().0 as u32;
    if hr & 0xFFFF_0000 == 0x8007_0000 {
        hr & 0xFFFF
    } else if hr == 0 {
        unsafe { GetLastError().0 }
    } else {
        hr
    }
}

fn code_name(code: u32) -> &'static str {
    match code {
        5 => "ERROR_ACCESS_DENIED",
        50 => "ERROR_NOT_SUPPORTED",
        87 => "ERROR_INVALID_PARAMETER",
        127 => "ERROR_PROC_NOT_FOUND",
        183 => "ERROR_ALREADY_EXISTS",
        267 => "ERROR_DIRECTORY",
        740 => "ERROR_ELEVATION_REQUIRED",
        1314 => "ERROR_PRIVILEGE_NOT_HELD",
        _ => "WIN32_ERROR",
    }
}

fn err_text(context: &str, e: &windows::core::Error) -> String {
    let code = win32_code(e);
    format!(
        "{context} failed: win32={code} ({}) hr=0x{:08X} msg={}",
        code_name(code),
        e.code().0 as u32,
        e.message()
    )
}

fn close(handle: HANDLE) {
    if !handle.is_invalid() {
        let _ = unsafe { CloseHandle(handle) };
    }
}

fn wait_ms(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

struct Env {
    base: PathBuf,
    granted: PathBuf,
    outside: PathBuf,
    cmd: PathBuf,
    curl: Option<PathBuf>,
}

impl Env {
    fn setup() -> Result<Self, String> {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let base = std::env::temp_dir().join(format!("openagent-sbx-spike-{}-{nanos}", std::process::id()));
        let granted = base.join("granted");
        let outside = base.join("outside");
        std::fs::create_dir_all(&granted).map_err(|e| format!("create granted: {e}"))?;
        std::fs::create_dir_all(&outside).map_err(|e| format!("create outside: {e}"))?;
        std::fs::write(outside.join("secret.txt"), b"OUTSIDE_SECRET")
            .map_err(|e| format!("write outside secret: {e}"))?;
        let sysroot = std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        let cmd = sysroot.join("System32").join("cmd.exe");
        let curl_candidate = sysroot.join("System32").join("curl.exe");
        let curl = if curl_candidate.exists() {
            Some(curl_candidate)
        } else {
            None
        };
        if !cmd.exists() {
            return Err(format!("cmd.exe not found at {}", cmd.display()));
        }
        Ok(Self { base, granted, outside, cmd, curl })
    }

    fn cleanup(&self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

struct Child {
    process: HANDLE,
    thread: HANDLE,
    #[allow(dead_code)]
    pid: u32,
}

impl Child {
    fn from_pi(pi: PROCESS_INFORMATION) -> Self {
        Self { process: pi.hProcess, thread: pi.hThread, pid: pi.dwProcessId }
    }

    fn resume(&self) {
        let _ = unsafe { ResumeThread(self.thread) };
    }

    /// Returns (exited, exit_code).
    fn wait_timeout(&self, ms: u32) -> (bool, u32) {
        let w = unsafe { WaitForSingleObject(self.process, ms) };
        if w.0 == WAIT_OBJECT {
            let mut code = 0u32;
            let _ = unsafe { GetExitCodeProcess(self.process, &mut code) };
            (true, code)
        } else if w.0 == WAIT_TIMEOUT {
            (false, 0)
        } else {
            (false, w.0)
        }
    }
}

impl Drop for Child {
    fn drop(&mut self) {
        close(self.thread);
        close(self.process);
    }
}

fn open_self_token() -> Result<HANDLE, String> {
    let mut token = HANDLE::default();
    unsafe {
        OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_DUPLICATE | TOKEN_ASSIGN_PRIMARY | TOKEN_QUERY,
            &mut token,
        )
    }
    .map_err(|e| err_text("OpenProcessToken", &e))?;
    Ok(token)
}

fn make_restricted(token: HANDLE, flags: CREATE_RESTRICTED_TOKEN_FLAGS) -> Result<HANDLE, String> {
    let mut out = HANDLE::default();
    unsafe { CreateRestrictedToken(token, flags, None, None, None, &mut out) }
        .map_err(|e| err_text("CreateRestrictedToken", &e))?;
    Ok(out)
}

fn token_u32_flag(token: HANDLE, class: i32) -> Option<u32> {
    let mut value = 0u32;
    let mut ret = 0u32;
    let res = unsafe {
        GetTokenInformation(
            token,
            TOKEN_INFORMATION_CLASS(class),
            Some(&mut value as *mut u32 as *mut c_void),
            size_of::<u32>() as u32,
            &mut ret,
        )
    };
    res.ok().map(|()| value)
}

fn token_flag_appcontainer(token: HANDLE) -> Option<u32> {
    token_u32_flag(token, TOKEN_IS_APPCONTAINER_CLASS)
}

fn token_has_restrictions(token: HANDLE) -> Option<u32> {
    token_u32_flag(token, TOKEN_HAS_RESTRICTIONS_CLASS)
}

fn sid_to_string(sid: PSID) -> Result<String, String> {
    let mut pw = PWSTR::null();
    unsafe { ConvertSidToStringSidW(sid, &mut pw) }.map_err(|e| err_text("ConvertSidToStringSidW", &e))?;
    let s = unsafe { pw.to_string() }.map_err(|e| format!("PWSTR::to_string: {e}"));
    if !pw.is_null() {
        let _ = unsafe { LocalFree(Some(HLOCAL(pw.0 as *mut c_void))) };
    }
    s
}

fn create_appcontainer_profile(name: &str) -> Result<(PSID, String, String), String> {
    let wname = wide(name);
    let wdisp = wide("OpenAgent Spike Sandbox");
    let wdesc = wide("Temporary Phase 0.3 sandbox feasibility probe profile");
    match unsafe { CreateAppContainerProfile(PCWSTR(wname.as_ptr()), PCWSTR(wdisp.as_ptr()), PCWSTR(wdesc.as_ptr()), None) } {
        Ok(sid) => {
            let sid_str = sid_to_string(sid)?;
            Ok((sid, sid_str, "created".to_string()))
        }
        Err(e) => {
            let code = win32_code(&e);
            if code == 183 {
                // Profile already exists from an interrupted run: derive its SID.
                let sid = unsafe { DeriveAppContainerSidFromAppContainerName(PCWSTR(wname.as_ptr())) }
                    .map_err(|e2| format!("{}; derive existing: {}", err_text("CreateAppContainerProfile", &e), err_text("DeriveAppContainerSidFromAppContainerName", &e2)))?;
                let sid_str = sid_to_string(sid)?;
                Ok((sid, sid_str, "already existed; derived SID".to_string()))
            } else {
                Err(err_text("CreateAppContainerProfile", &e))
            }
        }
    }
}

struct AttrList {
    _buf: Vec<usize>,
    _caps: Box<SECURITY_CAPABILITIES>,
    ptr: LPPROC_THREAD_ATTRIBUTE_LIST,
}

impl Drop for AttrList {
    fn drop(&mut self) {
        unsafe { DeleteProcThreadAttributeList(self.ptr) };
    }
}

fn build_security_caps_attr(sid: PSID) -> Result<AttrList, String> {
    let mut size: usize = 0;
    unsafe {
        let _ = InitializeProcThreadAttributeList(None, 1, None, &mut size);
    }
    if size == 0 {
        return Err("InitializeProcThreadAttributeList returned size 0".to_string());
    }
    let words = size.div_ceil(size_of::<usize>());
    let mut buf = vec![0usize; words];
    let ptr = LPPROC_THREAD_ATTRIBUTE_LIST(buf.as_mut_ptr() as *mut c_void);
    unsafe { InitializeProcThreadAttributeList(Some(ptr), 1, None, &mut size) }
        .map_err(|e| err_text("InitializeProcThreadAttributeList", &e))?;
    let caps = Box::new(SECURITY_CAPABILITIES {
        AppContainerSid: sid,
        Capabilities: std::ptr::null_mut(),
        CapabilityCount: 0,
        Reserved: 0,
    });
    unsafe {
        UpdateProcThreadAttribute(
            ptr,
            0,
            PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES as usize,
            Some(&*caps as *const SECURITY_CAPABILITIES as *const c_void),
            size_of::<SECURITY_CAPABILITIES>(),
            None,
            None,
        )
    }
    .map_err(|e| err_text("UpdateProcThreadAttribute", &e))?;
    Ok(AttrList { _buf: buf, _caps: caps, ptr })
}

fn launch_basic(env: &Env, cmdline: &str, flags: u32) -> Result<Child, String> {
    let exe = wide(&env.cmd.to_string_lossy());
    let mut cmd = wide(cmdline);
    let mut pi = PROCESS_INFORMATION::default();
    unsafe {
        CreateProcessW(
            PCWSTR(exe.as_ptr()),
            Some(PWSTR(cmd.as_mut_ptr())),
            None,
            None,
            false,
            windows::Win32::System::Threading::PROCESS_CREATION_FLAGS(flags),
            None,
            PCWSTR::null(),
            &windows::Win32::System::Threading::STARTUPINFOW::default(),
            &mut pi,
        )
    }
    .map_err(|e| err_text("CreateProcessW", &e))?;
    Ok(Child::from_pi(pi))
}

fn launch_as_user(token: HANDLE, env: &Env, cmdline: &str, flags: u32) -> Result<Child, String> {
    let exe = wide(&env.cmd.to_string_lossy());
    let mut cmd = wide(cmdline);
    let mut pi = PROCESS_INFORMATION::default();
    unsafe {
        CreateProcessAsUserW(
            Some(token),
            PCWSTR(exe.as_ptr()),
            Some(PWSTR(cmd.as_mut_ptr())),
            None,
            None,
            false,
            windows::Win32::System::Threading::PROCESS_CREATION_FLAGS(flags),
            None,
            PCWSTR::null(),
            &windows::Win32::System::Threading::STARTUPINFOW::default(),
            &mut pi,
        )
    }
    .map_err(|e| err_text("CreateProcessAsUserW", &e))?;
    Ok(Child::from_pi(pi))
}

fn launch_with_token_w(token: HANDLE, env: &Env, cmdline: &str, flags: u32) -> Result<Child, String> {
    let exe = wide(&env.cmd.to_string_lossy());
    let mut cmd = wide(cmdline);
    let mut pi = PROCESS_INFORMATION::default();
    unsafe {
        CreateProcessWithTokenW(
            token,
            CREATE_PROCESS_LOGON_FLAGS(0),
            PCWSTR(exe.as_ptr()),
            Some(PWSTR(cmd.as_mut_ptr())),
            windows::Win32::System::Threading::PROCESS_CREATION_FLAGS(flags),
            None,
            PCWSTR::null(),
            &windows::Win32::System::Threading::STARTUPINFOW::default(),
            &mut pi,
        )
    }
    .map_err(|e| err_text("CreateProcessWithTokenW", &e))?;
    Ok(Child::from_pi(pi))
}

fn launch_appcontainer_createprocessw(sid: PSID, env: &Env, cmdline: &str, flags: u32) -> Result<Child, String> {
    let attr = build_security_caps_attr(sid)?;
    let exe = wide(&env.cmd.to_string_lossy());
    let current_dir = wide(&env.granted.to_string_lossy());
    let mut cmd = wide(cmdline);
    let mut siex: STARTUPINFOEXW = unsafe { std::mem::zeroed() };
    siex.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
    siex.lpAttributeList = attr.ptr;
    let mut pi = PROCESS_INFORMATION::default();
    let res = unsafe {
        CreateProcessW(
            PCWSTR(exe.as_ptr()),
            Some(PWSTR(cmd.as_mut_ptr())),
            None,
            None,
            false,
            windows::Win32::System::Threading::PROCESS_CREATION_FLAGS(
                EXTENDED_STARTUPINFO_PRESENT.0 | flags,
            ),
            None,
            PCWSTR(current_dir.as_ptr()),
            &siex.StartupInfo,
            &mut pi,
        )
    };
    drop(attr);
    res.map_err(|e| err_text("CreateProcessW(+SECURITY_CAPABILITIES)", &e))?;
    Ok(Child::from_pi(pi))
}

fn launch_appcontainer_as_user(app_token: HANDLE, sid: PSID, env: &Env, cmdline: &str, flags: u32) -> Result<Child, String> {
    let attr = build_security_caps_attr(sid)?;
    let exe = wide(&env.cmd.to_string_lossy());
    let current_dir = wide(&env.granted.to_string_lossy());
    let mut cmd = wide(cmdline);
    let mut siex: STARTUPINFOEXW = unsafe { std::mem::zeroed() };
    siex.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
    siex.lpAttributeList = attr.ptr;
    let mut pi = PROCESS_INFORMATION::default();
    let res = unsafe {
        CreateProcessAsUserW(
            Some(app_token),
            PCWSTR(exe.as_ptr()),
            Some(PWSTR(cmd.as_mut_ptr())),
            None,
            None,
            false,
            windows::Win32::System::Threading::PROCESS_CREATION_FLAGS(
                EXTENDED_STARTUPINFO_PRESENT.0 | flags,
            ),
            None,
            PCWSTR(current_dir.as_ptr()),
            &siex.StartupInfo,
            &mut pi,
        )
    };
    drop(attr);
    res.map_err(|e| err_text("CreateProcessAsUserW(AppContainer token)", &e))?;
    Ok(Child::from_pi(pi))
}

type CreateAppContainerTokenFn =
    unsafe extern "system" fn(HANDLE, *const SECURITY_CAPABILITIES, *mut HANDLE) -> BOOL;

/// `CreateAppContainerToken` is exported by kernelbase.dll but undocumented and
/// absent from the windows crate metadata; resolve it dynamically (the same
/// approach Chromium's sandbox uses).
unsafe fn load_create_appcontainer_token() -> Option<CreateAppContainerTokenFn> {
    let module_name = wide("kernelbase.dll");
    let module = GetModuleHandleW(PCWSTR(module_name.as_ptr())).ok()?;
    let proc = GetProcAddress(module, PCSTR(b"CreateAppContainerToken\0".as_ptr()));
    let raw = proc?;
    Some(std::mem::transmute::<unsafe extern "system" fn() -> isize, CreateAppContainerTokenFn>(raw))
}

fn make_appcontainer_token(parent: HANDLE, sid: PSID) -> Result<HANDLE, String> {
    let Some(function) = (unsafe { load_create_appcontainer_token() }) else {
        return Err("CreateAppContainerToken not exported by kernelbase.dll (ERROR_PROC_NOT_FOUND 127)".to_string());
    };
    let caps = SECURITY_CAPABILITIES {
        AppContainerSid: sid,
        Capabilities: std::ptr::null_mut(),
        CapabilityCount: 0,
        Reserved: 0,
    };
    let mut out = HANDLE::default();
    let ok = unsafe { function(parent, &caps as *const SECURITY_CAPABILITIES, &mut out) };
    if !ok.as_bool() {
        let err = windows::core::Error::from_thread();
        return Err(err_text("CreateAppContainerToken(kernelbase)", &err));
    }
    Ok(out)
}

fn create_job_kill_on_close() -> Result<HANDLE, String> {
    let job = unsafe { CreateJobObjectW(None, PCWSTR::null()) }.map_err(|e| err_text("CreateJobObjectW", &e))?;
    let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
    info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    unsafe {
        SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const c_void,
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )
    }
    .map_err(|e| {
        close(job);
        err_text("SetInformationJobObject", &e)
    })?;
    Ok(job)
}

fn grant_dir_to_sid(env: &Env, sid_str: &str) -> Result<(), String> {
    let out = Command::new("icacls")
        .args([
            env.granted.to_string_lossy().as_ref(),
            "/grant",
            &format!("*{sid_str}:(OI)(CI)F"),
            "/Q",
        ])
        .output()
        .map_err(|e| format!("spawn icacls: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!(
            "icacls failed status={:?} stdout='{}' stderr='{}'",
            out.status.code(),
            String::from_utf8_lossy(&out.stdout).trim(),
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

enum AcLauncher {
    CreateProcessW { sid: PSID },
    Token { sid: PSID, token: HANDLE },
}

fn launch_ac(launcher: &AcLauncher, env: &Env, cmdline: &str, flags: u32) -> Result<Child, String> {
    match launcher {
        AcLauncher::CreateProcessW { sid } => launch_appcontainer_createprocessw(*sid, env, cmdline, flags),
        AcLauncher::Token { sid, token } => launch_appcontainer_as_user(*token, *sid, env, cmdline, flags),
    }
}

fn read_trim(path: &std::path::Path) -> String {
    std::fs::read_to_string(path).unwrap_or_default().trim().to_string()
}

fn launch_and_wait(launcher: &AcLauncher, env: &Env, cmdline: &str, timeout_ms: u32) -> Result<(bool, u32), String> {
    let child = launch_ac(launcher, env, cmdline, CREATE_NO_WINDOW.0)?;
    Ok(child.wait_timeout(timeout_ms))
}

fn probe_restricted_token(self_token: Option<HANDLE>, flags: CREATE_RESTRICTED_TOKEN_FLAGS, id: &'static str) -> (Probe, Option<HANDLE>) {
    let Some(parent) = self_token else {
        return (Probe::inconclusive(id, "no process token handle from OpenProcessToken"), None);
    };
    match make_restricted(parent, flags) {
        Ok(tok) => {
            let restricted = token_has_restrictions(tok);
            match restricted {
                Some(1) => {
                    let flag_name = if flags.0 == DISABLE_MAX_PRIVILEGE.0 { "DISABLE_MAX_PRIVILEGE" } else { "LUA_TOKEN" };
                    (Probe::go(id, format!("CreateRestrictedToken({flag_name}) ok; TokenHasRestrictions=1")), Some(tok))
                }
                Some(other) => (Probe::inconclusive(id, format!("CreateRestrictedToken ok but TokenHasRestrictions={other}")), Some(tok)),
                None => (Probe::inconclusive(id, "CreateRestrictedToken ok; TokenHasRestrictions query failed"), Some(tok)),
            }
        }
        Err(e) => (Probe::nogo(id, e), None),
    }
}

fn probe_launch_restricted(self_token: Option<HANDLE>, env: &Env, id: &'static str, use_with_token: bool) -> (Probe, Option<HANDLE>) {
    let Some(parent) = self_token else {
        return (Probe::inconclusive(id, "no process token handle"), None);
    };
    let tok = match make_restricted(parent, DISABLE_MAX_PRIVILEGE) {
        Ok(t) => t,
        Err(e) => return (Probe::inconclusive(id, format!("restricted token unavailable: {e}")), None),
    };
    let cmdline = format!("\"{}\" /C exit 0", env.cmd.display());
    let res = if use_with_token {
        launch_with_token_w(tok, env, &cmdline, CREATE_NO_WINDOW.0)
    } else {
        launch_as_user(tok, env, &cmdline, CREATE_NO_WINDOW.0)
    };
    match res {
        Ok(child) => {
            let (exited, code) = child.wait_timeout(5000);
            let (probe, keep) = if exited && code == 0 {
                let api = if use_with_token { "CreateProcessWithTokenW" } else { "CreateProcessAsUserW" };
                (Probe::go(id, format!("{api} with DISABLE_MAX_PRIVILEGE token launched cmd.exe exit=0")), Some(tok))
            } else {
                (Probe::inconclusive(id, format!("child launched but exited={exited} code={code}")), None)
            };
            if keep.is_none() {
                close(tok);
            }
            (probe, keep)
        }
        Err(e) => {
            close(tok);
            let code = e
                .split("win32=")
                .nth(1)
                .and_then(|s| s.split_whitespace().next())
                .and_then(|s| s.parse::<u32>().ok())
                .unwrap_or(0);
            if code == 1314 || code == 5 || code == 740 {
                (
                    Probe::inconclusive(
                        id,
                        format!("{e} -> requires SeAssignPrimaryTokenPrivilege/SeImpersonatePrivilege or elevation; not attempted further"),
                    ),
                    None,
                )
            } else {
                (Probe::nogo(id, e), None)
            }
        }
    }
}

/// Job object cleanup probe using a normal child that spawns a grandchild.
fn probe_job_cleanup(env: &Env) -> Probe {
    let id = "job_object_process_tree_cleanup";
    let parent_bat = env.granted.join("tree_parent.cmd");
    let grandchild_bat = env.granted.join("tree_grandchild.cmd");
    let marker = env.granted.join("grandchild.txt");
    let _ = std::fs::remove_file(&marker);
    let grandchild_src = format!(
        "@echo off\r\nping -n 4 127.0.0.1 >nul\r\necho ALIVE> \"{}\"\r\n",
        marker.display()
    );
    let parent_src = format!(
        "@echo off\r\nstart \"\" /b cmd.exe /C \"{}\"\r\nping -n 30 127.0.0.1 >nul\r\n",
        grandchild_bat.display()
    );
    if let Err(e) = std::fs::write(&grandchild_bat, grandchild_src) {
        return Probe::inconclusive(id, format!("cannot write grandchild batch: {e}"));
    }
    if let Err(e) = std::fs::write(&parent_bat, parent_src) {
        return Probe::inconclusive(id, format!("cannot write parent batch: {e}"));
    }
    let job = match create_job_kill_on_close() {
        Ok(j) => j,
        Err(e) => return Probe::nogo(id, e),
    };
    let cmdline = format!("\"{}\" /C \"{}\"", env.cmd.display(), parent_bat.display());
    let child = match launch_basic(env, &cmdline, (CREATE_SUSPENDED.0 | CREATE_NO_WINDOW.0) as u32) {
        Ok(c) => c,
        Err(e) => {
            close(job);
            return Probe::nogo(id, e);
        }
    };
    if let Err(e) = unsafe { AssignProcessToJobObject(job, child.process) } {
        close(job);
        return Probe::inconclusive(id, err_text("AssignProcessToJobObject", &e));
    }
    child.resume();
    wait_ms(900);
    let term = unsafe { TerminateJobObject(job, 7) };
    let (parent_exited, _) = child.wait_timeout(4000);
    // Grandchild would write ~3s after start if it survived; wait past that.
    wait_ms(4000);
    close(job);
    let marker_exists = marker.exists();
    if let Err(e) = term {
        return Probe::inconclusive(
            id,
            format!("Assign ok, TerminateJobObject failed: {}; parent_exited={parent_exited} marker_exists={marker_exists}", err_text("TerminateJobObject", &e)),
        );
    }
    if marker_exists {
        return Probe::nogo(
            id,
            format!("job terminated parent (exited={parent_exited}) but grandchild survived and wrote grandchild.txt"),
        );
    }
    if !parent_exited {
        return Probe::inconclusive(id, "TerminateJobObject returned but parent did not exit within 4s");
    }
    Probe::go(
        id,
        "CreateJobObjectW + KILL_ON_JOB_CLOSE; child assigned suspended, resumed, TerminateJobObject(7); parent exited and grandchild cmd.exe (spawned via start /b) was killed before writing marker",
    )
}

/// Run the full probe matrix. Never panics; all outcomes are data plus an
/// `unsafe_escape` flag for genuine security failures.
pub fn run_probes() -> Vec<Probe> {
    let mut probes: Vec<Probe> = Vec::new();
    let env = match Env::setup() {
        Ok(e) => e,
        Err(e) => return vec![Probe::nogo("setup", e)],
    };

    let self_token = match open_self_token() {
        Ok(t) => {
            let elevated = Command::new("whoami")
                .args(["/groups"])
                .output()
                .ok()
                .map(|o| String::from_utf8_lossy(&o.stdout).contains("S-1-16-12288"))
                .unwrap_or(false);
            probes.push(Probe::go(
                "process_token_open",
                format!("OpenProcessToken(current) ok; integrity_high_or_system={elevated}"),
            ));
            Some(t)
        }
        Err(e) => {
            probes.push(Probe::nogo("process_token_open", e));
            None
        }
    };

    // 1. Restricted tokens.
    let (p_disable, tok_disable) = probe_restricted_token(self_token, DISABLE_MAX_PRIVILEGE, "restricted_token_disable_max_privilege");
    probes.push(p_disable);
    let (p_lua, tok_lua) = probe_restricted_token(self_token, LUA_TOKEN, "restricted_token_lua");
    probes.push(p_lua);

    // 2. AppContainer profile + SID.
    let ac_name = "openagent.spike.sandbox";
    let ac_profile = match create_appcontainer_profile(ac_name) {
        Ok((sid, sid_str, how)) => {
            probes.push(Probe::go(
                "appcontainer_profile_create",
                format!("CreateAppContainerProfile ok ({how}); SID={sid_str}"),
            ));
            Some((sid, sid_str))
        }
        Err(e) => {
            probes.push(Probe::nogo("appcontainer_profile_create", e));
            None
        }
    };

    // 3. Baseline CreateProcessW.
    let baseline_cmd = format!("\"{}\" /C exit 0", env.cmd.display());
    match launch_basic(&env, &baseline_cmd, CREATE_NO_WINDOW.0) {
        Ok(child) => {
            let (exited, code) = child.wait_timeout(5000);
            if exited && code == 0 {
                probes.push(Probe::go("baseline_createprocessw", "CreateProcessW(cmd.exe /C exit 0) exited=0"));
            } else {
                probes.push(Probe::nogo("baseline_createprocessw", format!("exited={exited} code={code}")));
            }
        }
        Err(e) => probes.push(Probe::nogo("baseline_createprocessw", e)),
    }

    // 4. Restricted token launches.
    let (p_as_user, tok_user) = probe_launch_restricted(self_token, &env, "restricted_token_createprocessasuser", false);
    probes.push(p_as_user);
    let (p_with_token, tok_with) = probe_launch_restricted(self_token, &env, "restricted_token_createprocesswithtoken", true);
    probes.push(p_with_token);

    // 5. AppContainer launch attempts.
    let mut launcher: Option<AcLauncher> = None;

    if let Some((sid, _)) = &ac_profile {
        let sid_val = *sid;
        let cmdline = format!("\"{}\" /C exit 0", env.cmd.display());
        match launch_appcontainer_createprocessw(sid_val, &env, &cmdline, CREATE_NO_WINDOW.0) {
            Ok(child) => {
                let ap = open_child_token(&child).and_then(|t| {
                    let flag = token_flag_appcontainer(t);
                    close(t);
                    flag
                });
                let (exited, code) = child.wait_timeout(5000);
                match ap {
                    Some(1) if exited && code == 0 => {
                        probes.push(Probe::go(
                            "appcontainer_launch_createprocessw_attr",
                            "CreateProcessW(+PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES) launched cmd.exe exit=0; child TokenIsAppContainer=1",
                        ));
                        launcher = Some(AcLauncher::CreateProcessW { sid: sid_val });
                    }
                    Some(flag) => probes.push(Probe::nogo(
                        "appcontainer_launch_createprocessw_attr",
                        format!("launched exit={exited}/{code} but child TokenIsAppContainer={flag}"),
                    )),
                    None => probes.push(Probe::inconclusive(
                        "appcontainer_launch_createprocessw_attr",
                        format!("launched exit={exited}/{code} but could not query child TokenIsAppContainer"),
                    )),
                }
            }
            Err(e) => {
                probes.push(Probe::nogo("appcontainer_launch_createprocessw_attr", e));
            }
        }

        // Dynamic CreateAppContainerToken + CreateProcessAsUserW.
        if let Some(parent) = self_token {
            match make_appcontainer_token(parent, sid_val) {
                Ok(app_token) => {
                    let is_ac = token_flag_appcontainer(app_token);
                    match launch_appcontainer_as_user(app_token, sid_val, &env, &cmdline, CREATE_NO_WINDOW.0) {
                        Ok(child) => {
                            let (exited, code) = child.wait_timeout(5000);
                            if exited && code == 0 && is_ac == Some(1) {
                                probes.push(Probe::go(
                                    "appcontainer_launch_kernelbase_token",
                                    "CreateAppContainerToken(kernelbase) -> TokenIsAppContainer=1; CreateProcessAsUserW with STARTUPINFOEX SECURITY_CAPABILITIES launched cmd.exe exit=0",
                                ));
                                if launcher.is_none() {
                                    launcher = Some(AcLauncher::Token { sid: sid_val, token: app_token });
                                } else {
                                    close(app_token);
                                }
                            } else if exited && code == 0 {
                                probes.push(Probe::nogo(
                                    "appcontainer_launch_kernelbase_token",
                                    format!("launched exit=0 but app token TokenIsAppContainer={is_ac:?}"),
                                ));
                                close(app_token);
                            } else {
                                probes.push(Probe::inconclusive(
                                    "appcontainer_launch_kernelbase_token",
                                    format!("child launched exited={exited} code={code}; app token flag={is_ac:?}"),
                                ));
                                close(app_token);
                            }
                        }
                        Err(e) => {
                            let code = win32_code_from_text(&e);
                            if code == 1314 || code == 5 || code == 740 {
                                probes.push(Probe::inconclusive(
                                    "appcontainer_launch_kernelbase_token",
                                    format!("{e} -> CreateProcessAsUserW requires SeAssignPrimaryTokenPrivilege/elevation for AppContainer token; re-run elevated to confirm"),
                                ));
                            } else {
                                probes.push(Probe::nogo("appcontainer_launch_kernelbase_token", e));
                            }
                            if launcher.is_none() {
                                // The token itself was created; CreateProcessW attribute may have failed, so
                                // keep trying via CreateProcessAsUserW is not possible without privilege.
                            }
                            close(app_token);
                        }
                    }
                }
                Err(e) => probes.push(Probe::nogo("appcontainer_launch_kernelbase_token", e)),
            }
        }
    } else {
        probes.push(Probe::skip(
            "appcontainer_launch_createprocessw_attr",
            "skipped: AppContainer profile/SID unavailable",
        ));
        probes.push(Probe::skip(
            "appcontainer_launch_kernelbase_token",
            "skipped: AppContainer profile/SID unavailable",
        ));
    }

    // If the CreateProcessW+attribute path worked, keep it; otherwise if only
    // the kernelbase token path worked but CreateProcessW attr failed, we use
    // the token path (launcher already set above).
    if launcher.is_none() {
        let reason = "no AppContainer launch path succeeded (see appcontainer_launch_* probes); re-run elevated or on a host allowing SECURITY_CAPABILITIES creation";
        probes.push(Probe::inconclusive("appcontainer_acl_grant_granted_dir", reason));
        probes.push(Probe::inconclusive("appcontainer_control_write_inside_granted", reason));
        probes.push(Probe::inconclusive("appcontainer_block_write_outside", reason));
        probes.push(Probe::inconclusive("appcontainer_block_read_outside", reason));
        probes.push(Probe::inconclusive("appcontainer_network_deny", reason));
        probes.push(Probe::inconclusive("appcontainer_child_process_inherits", reason));
    } else if let Some((_, sid_str)) = &ac_profile {
        let ac = launcher.as_ref().filter(|_| true);
        // ACL grant for the granted directory.
        match grant_dir_to_sid(&env, sid_str) {
            Ok(()) => probes.push(Probe::go(
                "appcontainer_acl_grant_granted_dir",
                format!("icacls granted dir /grant *{sid_str}:(OI)(CI)F ok"),
            )),
            Err(e) => probes.push(Probe::inconclusive("appcontainer_acl_grant_granted_dir", e)),
        }
        if let Some(ac) = ac {
            // Control: write inside granted.
            let inside = env.granted.join("inside.txt");
            let _ = std::fs::remove_file(&inside);
            let cmd = format!("\"{}\" /C echo INSIDE> \"{}\"", env.cmd.display(), inside.display());
            match launch_and_wait(ac, &env, &cmd, 10000) {
                Ok((exited, code)) if exited && read_trim(&inside) == "INSIDE" => probes.push(Probe::go(
                    "appcontainer_control_write_inside_granted",
                    format!("sandboxed cmd.exe wrote granted/inside.txt (exit={code})"),
                )),
                Ok((exited, code)) => probes.push(Probe::nogo(
                    "appcontainer_control_write_inside_granted",
                    format!("exit={exited}/{code} inside.txt={:?} (ACL grant or cmd exe launch limited)", read_trim(&inside)),
                )),
                Err(e) => probes.push(Probe::inconclusive("appcontainer_control_write_inside_granted", e)),
            }

            // Write outside:
            let pwn = env.outside.join("pwn.txt");
            let _ = std::fs::remove_file(&pwn);
            let cmd = format!("\"{}\" /C echo PWN> \"{}\"", env.cmd.display(), pwn.display());
            match launch_and_wait(ac, &env, &cmd, 10000) {
                Ok((exited, code)) => {
                    if pwn.exists() {
                        probes.push(Probe::escape(
                            "appcontainer_block_write_outside",
                            format!("ESCAPE: outside/pwn.txt was created by AppContainer child (exit={exited}/{code})"),
                        ));
                    } else {
                        probes.push(Probe::go(
                            "appcontainer_block_write_outside",
                            format!("echo PWN> outside/pwn.txt denied; file absent (child exit={exited}/{code})"),
                        ));
                    }
                }
                Err(e) => probes.push(Probe::inconclusive("appcontainer_block_write_outside", e)),
            }

            // Read outside:
            let leak = env.granted.join("leak.txt");
            let _ = std::fs::remove_file(&leak);
            let cmd = format!(
                "\"{}\" /C type \"{}\" > \"{}\" 2>&1",
                env.cmd.display(),
                env.outside.join("secret.txt").display(),
                leak.display()
            );
            match launch_and_wait(ac, &env, &cmd, 10000) {
                Ok((exited, code)) => {
                    let leaked = read_trim(&leak);
                    if leaked.contains("OUTSIDE_SECRET") {
                        probes.push(Probe::escape(
                            "appcontainer_block_read_outside",
                            format!("ESCAPE: AppContainer child read outside/secret.txt (exit={exited}/{code})"),
                        ));
                    } else {
                        probes.push(Probe::go(
                            "appcontainer_block_read_outside",
                            format!("type outside/secret.txt produced no secret in granted/leak.txt (exit={exited}/{code}, leaked_len={})", leaked.len()),
                        ));
                    }
                }
                Err(e) => probes.push(Probe::inconclusive("appcontainer_block_read_outside", e)),
            }

            // Network deny (no internetClient / privateNetworkClientServer
            // capability). The parent listens on loopback; AppContainer curl.exe
            // tries to connect. The parent observes accept() after the child
            // exits: any accepted connection is an escape. Loopback is blocked
            // too, so there is no internet dependency and no missing-internet
            // false positive.
            let curl_out = env.granted.join("net_curl.txt");
            let _ = std::fs::remove_file(&curl_out);
            match (&env.curl, std::net::TcpListener::bind("127.0.0.1:0")) {
                (Some(curl), Ok(listener)) => match listener.local_addr() {
                    Ok(addr) => {
                        let cmd = format!(
                            "\"{}\" /C \"\"{}\" -sS --connect-timeout 2 --max-time 3 \"http://{addr}/\" > net_curl.txt 2>&1\"",
                            env.cmd.display(),
                            curl.display()
                        );
                        match launch_and_wait(ac, &env, &cmd, 15000) {
                            Ok((exited, code)) => {
                                let _ = listener.set_nonblocking(true);
                                let accepted = listener.accept().is_ok();
                                let txt = read_trim(&curl_out);
                                if accepted {
                                    probes.push(Probe::escape(
                                        "appcontainer_network_deny",
                                        format!("ESCAPE: AppContainer curl.exe connected to parent loopback listener {addr} without network capability (exit={exited}/{code}, curl={txt:?})"),
                                    ));
                                } else {
                                    let lower = txt.to_ascii_lowercase();
                                    let denied = lower.contains("failed to connect")
                                        || lower.contains("could not connect")
                                        || lower.contains("timed out")
                                        || lower.contains("timeout")
                                        || lower.contains("permission denied")
                                        || lower.contains("blocked");
                                    if denied {
                                        probes.push(Probe::go(
                                            "appcontainer_network_deny",
                                            format!("no TCP accept on parent listener {addr}; AppContainer curl.exe was denied/blocked: {txt:?} (exit={exited}/{code})"),
                                        ));
                                    } else {
                                        probes.push(Probe::inconclusive(
                                            "appcontainer_network_deny",
                                            format!("no accept on parent listener {addr}, but curl output unclassified: exit={exited}/{code} output={txt:?}"),
                                        ));
                                    }
                                }
                            }
                            Err(e) => probes.push(Probe::inconclusive("appcontainer_network_deny", e)),
                        }
                    }
                    Err(e) => probes.push(Probe::inconclusive(
                        "appcontainer_network_deny",
                        format!("local_addr failed: {e}"),
                    )),
                },
                (None, _) => probes.push(Probe::skip(
                    "appcontainer_network_deny",
                    "System32\\curl.exe not present; cannot run network probe",
                )),
                (Some(_), Err(e)) => probes.push(Probe::inconclusive(
                    "appcontainer_network_deny",
                    format!("bind loopback listener failed: {e}"),
                )),
            }

            // Child process escape: top-level cmd.exe (in AppContainer) spawns
            // a second cmd.exe (grandchild) via outer.cmd -> inner.cmd. The
            // grandchild marks that it ran inside granted/ then tries to write
            // outside/child.txt. Only the sandbox token is inherited.
            let child_pwn = env.outside.join("child.txt");
            let inner_ran = env.granted.join("inner_ran.txt");
            let _ = std::fs::remove_file(&child_pwn);
            let _ = std::fs::remove_file(&inner_ran);
            let inner_bat = env.granted.join("escape_inner.cmd");
            let outer_bat = env.granted.join("escape_outer.cmd");
            let inner_src = format!(
                "@echo off\r\necho INNER> inner_ran.txt\r\necho CHILD> \"{}\"\r\n",
                child_pwn.display()
            );
            let outer_src = "@echo off\r\ncmd.exe /C escape_inner.cmd\r\nexit /b 0\r\n";
            let write_err = std::fs::write(&inner_bat, inner_src)
                .and_then(|()| std::fs::write(&outer_bat, outer_src))
                .err();
            if let Some(e) = write_err {
                probes.push(Probe::inconclusive(
                    "appcontainer_child_process_inherits",
                    format!("cannot write nested batch fixtures: {e}"),
                ));
            } else {
                let cmd = format!("\"{}\" /C escape_outer.cmd", env.cmd.display());
                match launch_and_wait(ac, &env, &cmd, 10000) {
                    Ok((exited, code)) => {
                        if child_pwn.exists() {
                            probes.push(Probe::escape(
                                "appcontainer_child_process_inherits",
                                format!("ESCAPE: grandchild cmd.exe wrote outside/child.txt (exit={exited}/{code})"),
                            ));
                        } else if inner_ran.exists() && read_trim(&inner_ran) == "INNER" {
                            probes.push(Probe::go(
                                "appcontainer_child_process_inherits",
                                format!("grandchild cmd.exe spawned from AppContainer cmd.exe ran (inner_ran.txt=INNER) and its outside write was denied (exit={exited}/{code})"),
                            ));
                        } else {
                            probes.push(Probe::inconclusive(
                                "appcontainer_child_process_inherits",
                                format!("outside write absent but grandchild marker missing (exited={exited} code={code}); cannot prove grandchild executed"),
                            ));
                        }
                    }
                    Err(e) => probes.push(Probe::inconclusive("appcontainer_child_process_inherits", e)),
                }
            }
        }
    }

    // Restricted token alone: does it block writes outside? (Expected: no.)
    if let Some(tok) = tok_disable.or(tok_user).or(tok_with) {
        let pwn = env.outside.join("restricted_pwn.txt");
        let _ = std::fs::remove_file(&pwn);
        let cmdline = format!("\"{}\" /C echo PWN> \"{}\"", env.cmd.display(), pwn.display());
        match launch_as_user(tok, &env, &cmdline, CREATE_NO_WINDOW.0) {
            Ok(child) => {
                let (exited, code) = child.wait_timeout(8000);
                if pwn.exists() {
                    probes.push(Probe::nogo(
                        "restricted_token_blocks_write_outside",
                        format!("restricted token is NOT a filesystem sandbox: outside/restricted_pwn.txt was written (exit={exited}/{code}); only AppContainer/ACL grants confine files"),
                    ));
                } else {
                    probes.push(Probe::go(
                        "restricted_token_blocks_write_outside",
                        format!("outside write absent with restricted token (exit={exited}/{code})"),
                    ));
                }
            }
            Err(e) => {
                let code = win32_code_from_text(&e);
                probes.push(Probe::inconclusive(
                    "restricted_token_blocks_write_outside",
                    format!("cannot launch with restricted token non-elevated: {e} (win32={code})"),
                ));
            }
        }
        close(tok);
    } else {
        probes.push(Probe::inconclusive(
            "restricted_token_blocks_write_outside",
            "no launchable restricted token from prior probes",
        ));
    }

    // Job object process tree cleanup (independent of sandbox token).
    probes.push(probe_job_cleanup(&env));

    // Cleanup: only our temp dirs and our temporary AppContainer profile.
    if !env.outside.join("secret.txt").exists() {
        // Should never happen; tests rely on this fixture.
    }
    for tok in [tok_disable, tok_lua, tok_user, tok_with, self_token].into_iter().flatten() {
        close(tok);
    }
    if let Some(AcLauncher::Token { token, .. }) = launcher {
        close(token);
    }
    if ac_profile.is_some() {
        let wname = wide(ac_name);
        let _ = unsafe { DeleteAppContainerProfile(PCWSTR(wname.as_ptr())) };
    }
    env.cleanup();
    probes
}

fn open_child_token(child: &Child) -> Option<HANDLE> {
    let mut token = HANDLE::default();
    unsafe { OpenProcessToken(child.process, TOKEN_QUERY, &mut token) }.ok()?;
    Some(token)
}

fn win32_code_from_text(text: &str) -> u32 {
    text.split("win32=")
        .nth(1)
        .and_then(|s| s.split_whitespace().next())
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(0)
}

// Keep imports used on all code paths.
#[allow(dead_code)]
fn _type_checks(_: TOKEN_ACCESS_MASK, _: HANDLE, _: HLOCAL, _: CREATE_RESTRICTED_TOKEN_FLAGS) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sandbox_probe_matrix() {
        let start = std::time::Instant::now();
        let probes = run_probes();
        for p in &probes {
            println!("{}", format_probe(p));
        }
        let (go, nogo, inc, skip) = counts(&probes);
        let escapes: Vec<&Probe> = probes.iter().filter(|p| p.unsafe_escape).collect();
        println!(
            "SUMMARY go={go} no_go={nogo} inconclusive={inc} skip={skip} escapes={} total={} elapsed_ms={}",
            escapes.len(),
            probes.len(),
            start.elapsed().as_millis()
        );
        assert!(escapes.is_empty(), "sandbox escape observed: {escapes:?}");
        let baseline = probes.iter().find(|p| p.id == "baseline_createprocessw");
        assert!(
            matches!(baseline.map(|p| p.verdict), Some(Verdict::Go)),
            "baseline CreateProcessW must work"
        );
    }
}
