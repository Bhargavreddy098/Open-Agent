//! Audited RAII wrappers for Win32 handles, SIDs, attribute lists, pipes,
//! Job Objects, and suspended/running child processes.

use std::ffi::c_void;
use std::fs::File;
use std::mem::size_of;
use std::os::windows::io::FromRawHandle;
use std::ptr;

use windows::Win32::Foundation::{
    CloseHandle, ERROR_BROKEN_PIPE, GENERIC_READ, GetLastError, HANDLE, HANDLE_FLAG_INHERIT,
    HANDLE_FLAGS, HLOCAL, LocalFree, SetHandleInformation, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows::Win32::Security::{
    FreeSid, PSID, SECURITY_ATTRIBUTES, SECURITY_CAPABILITIES, SID_AND_ATTRIBUTES,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING, ReadFile,
};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject, TerminateJobObject,
};
use windows::Win32::System::Pipes::CreatePipe;
use windows::Win32::System::Threading::{
    DeleteProcThreadAttributeList, GetExitCodeProcess, InitializeProcThreadAttributeList,
    LPPROC_THREAD_ATTRIBUTE_LIST, PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
    PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, PROCESS_INFORMATION, ResumeThread,
    TerminateProcess, UpdateProcThreadAttribute, WaitForSingleObject,
};
use windows::core::{BOOL, Error, PCWSTR};

/// `SE_GROUP_ENABLED` flag required for capability entries in `SID_AND_ATTRIBUTES`.
const SE_GROUP_ENABLED: u32 = 4;

/// Converts a Rust string to a NUL-terminated UTF-16 vector.
pub(crate) fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Extracts the Win32 error code from a `windows::core::Error`.
pub(crate) fn win32_code(err: &Error) -> u32 {
    let hr = u32::from_ne_bytes(err.code().0.to_ne_bytes());
    if hr & 0xFFFF_0000 == 0x8007_0000 {
        hr & 0xFFFF
    } else if hr == 0 {
        // SAFETY: `GetLastError` reads the calling thread's last-error slot.
        unsafe { GetLastError().0 }
    } else {
        hr
    }
}

/// Formats a Win32 error without leaking any command arguments or secret data.
pub(crate) fn err_text(context: &str, err: &Error) -> String {
    let code = win32_code(err);
    let hr = u32::from_ne_bytes(err.code().0.to_ne_bytes());
    format!("{context} failed: win32={code} hr=0x{hr:08X}")
}

/// Owns a Win32 kernel `HANDLE` and closes it exactly once on drop.
pub(crate) struct OwnedHandle(HANDLE);

// SAFETY: Win32 kernel file, pipe, process, thread, and job handles owned
// exclusively by `OwnedHandle` have no thread affinity and may be moved to a
// worker thread for reading or waiting, then closed once on drop.
unsafe impl Send for OwnedHandle {}

impl OwnedHandle {
    /// Wraps a raw handle; invalid or null handles become `Err`.
    pub(crate) fn from_raw(handle: HANDLE, label: &str) -> Result<Self, String> {
        if handle.is_invalid() || handle.0.is_null() {
            return Err(format!("{label} returned an invalid handle"));
        }
        Ok(Self(handle))
    }

    pub(crate) fn raw(&self) -> HANDLE {
        self.0
    }

    /// Transfers sole ownership of this handle into a `std::fs::File`.
    pub(crate) fn into_file(mut self) -> File {
        let raw = self.0.0;
        self.0 = HANDLE::default();
        // SAFETY: `self` uniquely owned `raw`, which is a valid non-null open
        // Win32 pipe handle. Clearing `self.0` prevents `OwnedHandle::drop` from
        // closing it, transferring sole ownership to `File::from_raw_handle`.
        unsafe { File::from_raw_handle(raw) }
    }

    /// Reads up to `buf.len()` bytes; returns `Ok(0)` on pipe EOF (`ERROR_BROKEN_PIPE`).
    pub(crate) fn read_some(&self, buf: &mut [u8]) -> Result<usize, String> {
        let mut read: u32 = 0;
        // SAFETY: `self.0` is a valid open pipe read handle, `buf` is uniquely
        // borrowed and writable for its length, and `read` is valid writable storage.
        let res = unsafe { ReadFile(self.0, Some(buf), Some(&raw mut read), None) };
        match res {
            Ok(()) => Ok(read as usize),
            Err(err) if win32_code(&err) == ERROR_BROKEN_PIPE.0 => Ok(0),
            Err(err) => Err(err_text("ReadFile", &err)),
        }
    }
}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_invalid() && !self.0.0.is_null() {
            // SAFETY: `self.0` is uniquely owned and has not been closed yet.
            let _ = unsafe { CloseHandle(self.0) };
            self.0 = HANDLE::default();
        }
    }
}

/// Owns a `PSID` allocated by `userenv.dll` (`CreateAppContainerProfile` /
/// `DeriveAppContainerSidFromAppContainerName`) and frees it with `FreeSid`.
pub(crate) struct OwnedSid(PSID);

impl OwnedSid {
    pub(crate) fn new(sid: PSID) -> Result<Self, String> {
        if sid.0.is_null() {
            return Err("AppContainer SID pointer is null".to_string());
        }
        Ok(Self(sid))
    }

    pub(crate) fn raw(&self) -> PSID {
        self.0
    }
}

impl Drop for OwnedSid {
    fn drop(&mut self) {
        if !self.0.0.is_null() {
            // SAFETY: `self.0` was allocated by `userenv.dll` and must be freed
            // once using `FreeSid`.
            let _ = unsafe { FreeSid(self.0) };
            self.0 = PSID::default();
        }
    }
}

/// Owns a `LocalAlloc`-backed buffer (such as a `PSID` from `ConvertStringSidToSidW`
/// or a `PSECURITY_DESCRIPTOR` from `GetNamedSecurityInfoW`) and frees it with `LocalFree`.
pub(crate) struct LocalPtr(pub(crate) *mut c_void);

impl LocalPtr {
    pub(crate) fn as_psid(&self) -> PSID {
        PSID(self.0)
    }
}

impl Drop for LocalPtr {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: `self.0` was allocated by a Win32 API documented to pair
            // with `LocalFree`, and is freed exactly once here.
            let _ = unsafe { LocalFree(Some(HLOCAL(self.0))) };
            self.0 = ptr::null_mut();
        }
    }
}

/// An anonymous pipe with one end inheritable and the opposite parent end non-inheritable.
pub(crate) struct PipePair {
    pub(crate) read: OwnedHandle,
    pub(crate) write: OwnedHandle,
}

impl PipePair {
    /// Creates a stdout/stderr pipe: child write end inheritable, parent read end non-inheritable.
    pub(crate) fn new() -> Result<Self, String> {
        Self::create_pair(true)
    }

    /// Creates a stdin pipe: child read end inheritable, parent write end non-inheritable.
    pub(crate) fn new_stdin() -> Result<Self, String> {
        Self::create_pair(false)
    }

    fn create_pair(clear_inherit_on_read: bool) -> Result<Self, String> {
        let sa = SECURITY_ATTRIBUTES {
            nLength: u32::try_from(size_of::<SECURITY_ATTRIBUTES>())
                .map_err(|_| "SECURITY_ATTRIBUTES size overflow".to_string())?,
            lpSecurityDescriptor: ptr::null_mut(),
            bInheritHandle: BOOL(1),
        };
        let mut read_raw = HANDLE::default();
        let mut write_raw = HANDLE::default();
        // SAFETY: `read_raw`, `write_raw`, and `sa` are valid initialized stack
        // variables; `CreatePipe` populates both output handles on success.
        unsafe {
            CreatePipe(
                &raw mut read_raw,
                &raw mut write_raw,
                Some(&raw const sa),
                0,
            )
        }
        .map_err(|e| err_text("CreatePipe", &e))?;
        let read = OwnedHandle::from_raw(read_raw, "CreatePipe(read)")?;
        let write = OwnedHandle::from_raw(write_raw, "CreatePipe(write)")?;

        let (parent_end, label) = if clear_inherit_on_read {
            (&read, "SetHandleInformation(read)")
        } else {
            (&write, "SetHandleInformation(write)")
        };
        // Ensure the parent's end is never inherited by the child.
        // SAFETY: `parent_end.raw()` is a valid pipe handle owned by `parent_end`.
        unsafe { SetHandleInformation(parent_end.raw(), HANDLE_FLAG_INHERIT.0, HANDLE_FLAGS(0)) }
            .map_err(|e| err_text(label, &e))?;
        Ok(Self { read, write })
    }
}

/// Opens `NUL` for read with inheritance enabled so the child has a valid empty stdin.
pub(crate) fn open_nul_stdin() -> Result<OwnedHandle, String> {
    let nul_w = to_wide("NUL");
    let sa = SECURITY_ATTRIBUTES {
        nLength: u32::try_from(size_of::<SECURITY_ATTRIBUTES>())
            .map_err(|_| "SECURITY_ATTRIBUTES size overflow".to_string())?,
        lpSecurityDescriptor: ptr::null_mut(),
        bInheritHandle: BOOL(1),
    };
    // SAFETY: `nul_w` is a valid NUL-terminated UTF-16 string and `sa` is valid
    // for the duration of `CreateFileW`.
    let handle = unsafe {
        CreateFileW(
            PCWSTR(nul_w.as_ptr()),
            GENERIC_READ.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            Some(&raw const sa),
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            None,
        )
    }
    .map_err(|e| err_text("CreateFileW(NUL)", &e))?;
    OwnedHandle::from_raw(handle, "CreateFileW(NUL)")
}

/// Owns a `PROC_THREAD_ATTRIBUTE_LIST` and every buffer referenced by its attributes.
///
/// `DeleteProcThreadAttributeList` executes in `Drop::drop` before any owned
/// backing buffer field (`_buf`, `_caps`, `_cap_sids`, `_handles`) is dropped.
pub(crate) struct AttrList {
    ptr: LPPROC_THREAD_ATTRIBUTE_LIST,
    _buf: Vec<usize>,
    _caps: Option<Box<SECURITY_CAPABILITIES>>,
    _cap_sids: Option<Box<[SID_AND_ATTRIBUTES; 1]>>,
    _handles: Box<[HANDLE; 3]>,
}

impl AttrList {
    /// Builds an attribute list containing only `PROC_THREAD_ATTRIBUTE_HANDLE_LIST`,
    /// restricting inherited handles to `inherit_handles` so concurrent spawns never
    /// inherit one another's anonymous pipe write ends.
    pub(crate) fn new_handle_list(inherit_handles: [HANDLE; 3]) -> Result<Self, String> {
        let mut size: usize = 0;
        // SAFETY: First call queries the required byte size for 1 attribute;
        // Win32 documents it returns failure with `ERROR_INSUFFICIENT_BUFFER`.
        let _ = unsafe { InitializeProcThreadAttributeList(None, 1, None, &raw mut size) };
        if size == 0 {
            return Err("InitializeProcThreadAttributeList returned size 0".to_string());
        }

        let words = size.div_ceil(size_of::<usize>());
        let mut buf = vec![0usize; words];
        let ptr = LPPROC_THREAD_ATTRIBUTE_LIST(buf.as_mut_ptr().cast::<c_void>());
        // SAFETY: `buf` is aligned to `usize` (at least pointer alignment) and
        // has capacity >= `size` bytes.
        unsafe { InitializeProcThreadAttributeList(Some(ptr), 1, None, &raw mut size) }
            .map_err(|e| err_text("InitializeProcThreadAttributeList", &e))?;

        let handles = Box::new(inherit_handles);
        // SAFETY: `handles` is heap-boxed and lives inside `Self` until after
        // `DeleteProcThreadAttributeList` runs in `Drop`.
        let handle_res = unsafe {
            UpdateProcThreadAttribute(
                ptr,
                0,
                PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
                Some(handles.as_ptr().cast::<c_void>()),
                size_of::<[HANDLE; 3]>(),
                None,
                None,
            )
        };
        if let Err(err) = handle_res {
            // SAFETY: `ptr` was successfully initialized above and has not been deleted.
            unsafe { DeleteProcThreadAttributeList(ptr) };
            return Err(err_text("UpdateProcThreadAttribute(HANDLE_LIST)", &err));
        }

        Ok(Self {
            ptr,
            _buf: buf,
            _caps: None,
            _cap_sids: None,
            _handles: handles,
        })
    }

    /// Builds an attribute list containing `PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES`
    /// and `PROC_THREAD_ATTRIBUTE_HANDLE_LIST` (restricting inheritance to `inherit_handles`).
    ///
    /// # Safety
    ///
    /// `app_container_sid` and (when provided) `network_cap_sid` must remain valid
    /// and unmodified until this `AttrList` is dropped.
    pub(crate) unsafe fn new(
        app_container_sid: PSID,
        network_cap_sid: Option<PSID>,
        inherit_handles: [HANDLE; 3],
    ) -> Result<Self, String> {
        let mut size: usize = 0;
        // SAFETY: First call queries the required byte size for 2 attributes;
        // Win32 documents it returns failure with `ERROR_INSUFFICIENT_BUFFER`.
        let _ = unsafe { InitializeProcThreadAttributeList(None, 2, None, &raw mut size) };
        if size == 0 {
            return Err("InitializeProcThreadAttributeList returned size 0".to_string());
        }

        let words = size.div_ceil(size_of::<usize>());
        let mut buf = vec![0usize; words];
        let ptr = LPPROC_THREAD_ATTRIBUTE_LIST(buf.as_mut_ptr().cast::<c_void>());
        // SAFETY: `buf` is aligned to `usize` (at least pointer alignment) and
        // has capacity >= `size` bytes.
        unsafe { InitializeProcThreadAttributeList(Some(ptr), 2, None, &raw mut size) }
            .map_err(|e| err_text("InitializeProcThreadAttributeList", &e))?;

        let mut cap_sids = network_cap_sid.map(|sid| {
            Box::new([SID_AND_ATTRIBUTES {
                Sid: sid,
                Attributes: SE_GROUP_ENABLED,
            }])
        });
        let (cap_ptr, cap_count) = match cap_sids.as_mut() {
            Some(arr) => (arr.as_mut_ptr(), 1u32),
            None => (ptr::null_mut(), 0u32),
        };
        let caps = Box::new(SECURITY_CAPABILITIES {
            AppContainerSid: app_container_sid,
            Capabilities: cap_ptr,
            CapabilityCount: cap_count,
            Reserved: 0,
        });
        let handles = Box::new(inherit_handles);

        // SAFETY: `caps` is heap-boxed and lives inside `Self` until after
        // `DeleteProcThreadAttributeList` runs in `Drop`.
        let cap_res = unsafe {
            UpdateProcThreadAttribute(
                ptr,
                0,
                PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES as usize,
                Some(ptr::from_ref::<SECURITY_CAPABILITIES>(caps.as_ref()).cast::<c_void>()),
                size_of::<SECURITY_CAPABILITIES>(),
                None,
                None,
            )
        };
        if let Err(err) = cap_res {
            // SAFETY: `ptr` was successfully initialized above and has not been deleted.
            unsafe { DeleteProcThreadAttributeList(ptr) };
            return Err(err_text(
                "UpdateProcThreadAttribute(SECURITY_CAPABILITIES)",
                &err,
            ));
        }

        // SAFETY: `handles` is heap-boxed and lives inside `Self` until after
        // `DeleteProcThreadAttributeList` runs in `Drop`.
        let handle_res = unsafe {
            UpdateProcThreadAttribute(
                ptr,
                0,
                PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
                Some(handles.as_ptr().cast::<c_void>()),
                size_of::<[HANDLE; 3]>(),
                None,
                None,
            )
        };
        if let Err(err) = handle_res {
            // SAFETY: `ptr` was successfully initialized above and has not been deleted.
            unsafe { DeleteProcThreadAttributeList(ptr) };
            return Err(err_text("UpdateProcThreadAttribute(HANDLE_LIST)", &err));
        }

        Ok(Self {
            ptr,
            _buf: buf,
            _caps: Some(caps),
            _cap_sids: cap_sids,
            _handles: handles,
        })
    }

    pub(crate) fn as_raw(&self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        self.ptr
    }
}

impl Drop for AttrList {
    fn drop(&mut self) {
        // SAFETY: `self.ptr` was initialized by `InitializeProcThreadAttributeList`
        // and is deleted once here while all backing buffers are still alive.
        unsafe { DeleteProcThreadAttributeList(self.ptr) };
    }
}

/// Owns a Job Object configured with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`.
pub(crate) struct JobObject(OwnedHandle);

impl JobObject {
    pub(crate) fn new_kill_on_close() -> Result<Self, String> {
        // SAFETY: Creating an unnamed Job Object with default security takes no pointers.
        let raw = unsafe { CreateJobObjectW(None, PCWSTR::null()) }
            .map_err(|e| err_text("CreateJobObjectW", &e))?;
        let handle = OwnedHandle::from_raw(raw, "CreateJobObjectW")?;

        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let info_len = u32::try_from(size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>())
            .map_err(|_| "JOBOBJECT_EXTENDED_LIMIT_INFORMATION size overflow".to_string())?;
        // SAFETY: `handle` is a valid Job Object and `info` is an initialized
        // `JOBOBJECT_EXTENDED_LIMIT_INFORMATION` struct living for the call.
        unsafe {
            SetInformationJobObject(
                handle.raw(),
                JobObjectExtendedLimitInformation,
                ptr::from_ref(&info).cast::<c_void>(),
                info_len,
            )
        }
        .map_err(|e| err_text("SetInformationJobObject", &e))?;
        Ok(Self(handle))
    }

    pub(crate) fn assign(&self, child: &ChildProcess) -> Result<(), String> {
        // SAFETY: Both `self.0` (job) and `child.process` are valid open handles.
        unsafe { AssignProcessToJobObject(self.0.raw(), child.process.raw()) }
            .map_err(|e| err_text("AssignProcessToJobObject", &e))
    }

    pub(crate) fn terminate(&self, exit_code: u32) {
        // SAFETY: `self.0` is a valid Job Object handle owned by `self`.
        let _ = unsafe { TerminateJobObject(self.0.raw(), exit_code) };
    }
}

/// Owns the process and primary thread handles returned by `CreateProcessW`.
///
/// Starts armed so dropping before [`ChildProcess::disarm`] (for example on a
/// panic or early return between `CreateProcessW(CREATE_SUSPENDED)` and Job
/// Object assignment) calls `TerminateProcess` instead of leaking a suspended PID.
pub(crate) struct ChildProcess {
    process: OwnedHandle,
    thread: OwnedHandle,
    pid: u32,
    armed: bool,
}

impl ChildProcess {
    pub(crate) fn from_pi(pi: PROCESS_INFORMATION) -> Result<Self, String> {
        let process = OwnedHandle::from_raw(pi.hProcess, "CreateProcessW(hProcess)")?;
        let thread = OwnedHandle::from_raw(pi.hThread, "CreateProcessW(hThread)")?;
        Ok(Self {
            process,
            thread,
            pid: pi.dwProcessId,
            armed: true,
        })
    }

    pub(crate) fn id(&self) -> u32 {
        self.pid
    }

    /// Disarms the drop-time `TerminateProcess` guard once ownership of process
    /// lifetime has been transferred to a Job Object or the process has exited.
    pub(crate) fn disarm(&mut self) {
        self.armed = false;
    }

    #[cfg(test)]
    pub(crate) fn process_raw(&self) -> HANDLE {
        self.process.raw()
    }

    pub(crate) fn resume(&self) -> Result<(), String> {
        // SAFETY: `self.thread` is the valid primary thread handle created suspended.
        let prev = unsafe { ResumeThread(self.thread.raw()) };
        if prev == u32::MAX {
            // SAFETY: `GetLastError` reads the thread-local error set by `ResumeThread`.
            let code = unsafe { GetLastError().0 };
            return Err(format!("ResumeThread failed: win32={code}"));
        }
        Ok(())
    }

    pub(crate) fn terminate(&self, exit_code: u32) {
        // SAFETY: `self.process` is a valid process handle owned by `self`.
        let _ = unsafe { TerminateProcess(self.process.raw(), exit_code) };
    }

    /// Waits up to `ms` milliseconds. Returns `Some(exit_code)` when exited,
    /// `None` on timeout, or `Err` on wait failure.
    pub(crate) fn wait_millis(&self, ms: u32) -> Result<Option<i32>, String> {
        // SAFETY: `self.process` is a valid waitable process handle.
        let event = unsafe { WaitForSingleObject(self.process.raw(), ms) };
        if event == WAIT_OBJECT_0 {
            let mut code: u32 = 0;
            // SAFETY: `self.process` has signaled and `code` is valid writable storage.
            unsafe { GetExitCodeProcess(self.process.raw(), &raw mut code) }
                .map_err(|e| err_text("GetExitCodeProcess", &e))?;
            Ok(Some(i32::from_ne_bytes(code.to_ne_bytes())))
        } else if event == WAIT_TIMEOUT {
            Ok(None)
        } else {
            // SAFETY: `GetLastError` reads the wait failure code for this thread.
            let code = unsafe { GetLastError().0 };
            Err(format!(
                "WaitForSingleObject failed: event={} win32={code}",
                event.0
            ))
        }
    }
}

impl Drop for ChildProcess {
    fn drop(&mut self) {
        if self.armed {
            self.armed = false;
            self.terminate(1);
        }
    }
}
