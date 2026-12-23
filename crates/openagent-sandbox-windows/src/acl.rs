//! Win32 DACL grant/revoke management for `AppContainer` roots.
//!
//! Uses `GetNamedSecurityInfoW`, `SetEntriesInAclW`, and `SetNamedSecurityInfoW`
//! directly (no `icacls.exe` child processes). Active grants are refcounted per
//! normalized path so concurrent `run_scoped` calls on the same workspace do not
//! revoke ACEs out from under one another.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::{Mutex, OnceLock};

use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::Security::Authorization::{
    EXPLICIT_ACCESS_W, GRANT_ACCESS, GetNamedSecurityInfoW, NO_MULTIPLE_TRUSTEE, REVOKE_ACCESS,
    SE_FILE_OBJECT, SetEntriesInAclW, SetNamedSecurityInfoW, TRUSTEE_IS_SID, TRUSTEE_IS_UNKNOWN,
    TRUSTEE_W,
};
use windows::Win32::Security::{
    ACE_FLAGS, ACL, CONTAINER_INHERIT_ACE, DACL_SECURITY_INFORMATION, OBJECT_INHERIT_ACE,
    PSECURITY_DESCRIPTOR, PSID,
};
use windows::Win32::Storage::FileSystem::{
    FILE_ALL_ACCESS, FILE_GENERIC_EXECUTE, FILE_GENERIC_READ,
};
use windows::core::{PCWSTR, PWSTR};

use crate::handles::{LocalPtr, to_wide};

#[derive(Default)]
struct RootRefCounts {
    read: usize,
    write: usize,
}

fn ref_table() -> &'static Mutex<HashMap<String, RootRefCounts>> {
    static TABLE: OnceLock<Mutex<HashMap<String, RootRefCounts>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Strips Windows verbatim `\\?\` prefix for standard drive paths (`\\?\C:\...`).
pub(crate) fn strip_verbatim(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix(r"\\?\") {
        let bytes = rest.as_bytes();
        if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            return PathBuf::from(rest);
        }
    }
    path.to_path_buf()
}

/// Returns a canonicalized path with any drive verbatim prefix removed.
pub(crate) fn normalize_existing_path(path: &Path) -> Result<PathBuf, String> {
    let canon = std::fs::canonicalize(path)
        .map_err(|e| format!("failed to canonicalize root '{}': {e}", path.display()))?;
    Ok(strip_verbatim(&canon))
}

fn normalize_key(path: &Path) -> String {
    let stripped = strip_verbatim(path);
    let mut s = stripped.to_string_lossy().replace('/', "\\");
    while s.len() > 3 && s.ends_with('\\') {
        s.pop();
    }
    s.to_ascii_lowercase()
}

fn is_broad_root(path: &Path) -> bool {
    let stripped = strip_verbatim(path);
    // Drive roots (C:\, D:\) and UNC share roots have no parent.
    if stripped.parent().is_none() {
        return true;
    }

    let key = normalize_key(&stripped);
    let mut forbidden = Vec::new();
    forbidden.push(std::env::temp_dir());
    for var in [
        "TEMP",
        "TMP",
        "USERPROFILE",
        "HOME",
        "SystemRoot",
        "WINDIR",
        "ProgramFiles",
        "ProgramFiles(x86)",
        "ProgramData",
        "APPDATA",
        "LOCALAPPDATA",
    ] {
        if let Some(val) = std::env::var_os(var) {
            let p = PathBuf::from(val);
            if var == "USERPROFILE" {
                forbidden.extend(p.parent().map(Path::to_path_buf));
            }
            forbidden.push(p);
        }
    }

    forbidden.into_iter().any(|bad| {
        if normalize_key(&bad) == key {
            return true;
        }
        std::fs::canonicalize(&bad).is_ok_and(|canon| normalize_key(&canon) == key)
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum GrantMode {
    ReadExecute,
    Full,
}

struct AcquiredGrant {
    key: String,
    path: PathBuf,
    is_dir: bool,
    mode: GrantMode,
}

/// RAII guard that revokes (or downgrades) `AppContainer` ACEs acquired by `acquire`.
pub(crate) struct AclGuard {
    sid: PSID,
    grants: Vec<AcquiredGrant>,
}

impl AclGuard {
    /// Validates and grants ACLs for `read_roots` (RX) and `write_roots` (F).
    ///
    /// Paths present in both sets receive only `Full`. Broad system/user/temp
    /// roots are rejected before any DACL is modified.
    ///
    /// # Safety
    ///
    /// `sid` must remain valid until this `AclGuard` is dropped.
    pub(crate) unsafe fn acquire(
        sid: PSID,
        read_roots: &[PathBuf],
        write_roots: &[PathBuf],
    ) -> Result<(Self, Vec<PathBuf>), String> {
        let mut write_set = HashSet::new();
        let mut normalized_writes = Vec::new();
        let mut normalized_reads = Vec::new();
        let mut all_roots = Vec::new();

        for raw in write_roots {
            let norm = normalize_existing_path(raw)?;
            if is_broad_root(&norm) {
                return Err(format!(
                    "refusing to grant AppContainer ACL on broad root '{}'",
                    norm.display()
                ));
            }
            let key = normalize_key(&norm);
            if write_set.insert(key.clone()) {
                all_roots.push(norm.clone());
                normalized_writes.push((key, norm));
            }
        }

        let mut read_set = HashSet::new();
        for raw in read_roots {
            let norm = normalize_existing_path(raw)?;
            if is_broad_root(&norm) {
                return Err(format!(
                    "refusing to grant AppContainer ACL on broad root '{}'",
                    norm.display()
                ));
            }
            let key = normalize_key(&norm);
            if !write_set.contains(&key) && read_set.insert(key.clone()) {
                all_roots.push(norm.clone());
                normalized_reads.push((key, norm));
            }
        }

        let mut guard = Self {
            sid,
            grants: Vec::with_capacity(normalized_writes.len() + normalized_reads.len()),
        };

        for (key, path) in normalized_writes {
            let is_dir = path.is_dir();
            acquire_one(sid, &key, &path, is_dir, GrantMode::Full)?;
            guard.grants.push(AcquiredGrant {
                key,
                path,
                is_dir,
                mode: GrantMode::Full,
            });
        }
        for (key, path) in normalized_reads {
            let is_dir = path.is_dir();
            acquire_one(sid, &key, &path, is_dir, GrantMode::ReadExecute)?;
            guard.grants.push(AcquiredGrant {
                key,
                path,
                is_dir,
                mode: GrantMode::ReadExecute,
            });
        }

        Ok((guard, all_roots))
    }
}

impl Drop for AclGuard {
    fn drop(&mut self) {
        let mut table = ref_table()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for grant in self.grants.iter().rev() {
            let Some(counts) = table.get_mut(&grant.key) else {
                continue;
            };
            match grant.mode {
                GrantMode::Full => {
                    counts.write = counts.write.saturating_sub(1);
                    if counts.write == 0 {
                        if counts.read > 0 {
                            let _ = apply_ace(
                                &grant.path,
                                grant.is_dir,
                                self.sid,
                                AceAction::Grant(GrantMode::ReadExecute),
                            );
                        } else {
                            let _ =
                                apply_ace(&grant.path, grant.is_dir, self.sid, AceAction::Revoke);
                            table.remove(&grant.key);
                        }
                    }
                }
                GrantMode::ReadExecute => {
                    counts.read = counts.read.saturating_sub(1);
                    if counts.write == 0 && counts.read == 0 {
                        let _ = apply_ace(&grant.path, grant.is_dir, self.sid, AceAction::Revoke);
                        table.remove(&grant.key);
                    }
                }
            }
        }
    }
}

fn acquire_one(
    sid: PSID,
    key: &str,
    path: &Path,
    is_dir: bool,
    mode: GrantMode,
) -> Result<(), String> {
    let mut table = ref_table()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let counts = table.entry(key.to_string()).or_default();
    let needs_apply = match mode {
        GrantMode::Full => counts.write == 0,
        GrantMode::ReadExecute => counts.write == 0 && counts.read == 0,
    };
    if needs_apply {
        apply_ace(path, is_dir, sid, AceAction::Grant(mode))?;
    }
    match mode {
        GrantMode::Full => counts.write += 1,
        GrantMode::ReadExecute => counts.read += 1,
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum AceAction {
    Grant(GrantMode),
    Revoke,
}

fn apply_ace(path: &Path, is_dir: bool, sid: PSID, action: AceAction) -> Result<(), String> {
    let path_w = to_wide(&path.to_string_lossy());
    let mut old_dacl: *mut ACL = ptr::null_mut();
    let mut sd = PSECURITY_DESCRIPTOR::default();

    // SAFETY: `path_w` is NUL-terminated UTF-16; `old_dacl` and `sd` are valid
    // out-pointers. `sd` owns the memory backing `old_dacl` and is freed by
    // `_sd_guard` when this function returns.
    let get_err = unsafe {
        GetNamedSecurityInfoW(
            PCWSTR(path_w.as_ptr()),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            None,
            None,
            Some(&raw mut old_dacl),
            None,
            &raw mut sd,
        )
    };
    if get_err != ERROR_SUCCESS {
        return Err(format!(
            "GetNamedSecurityInfoW('{}') failed: win32={}",
            path.display(),
            get_err.0
        ));
    }
    let _sd_guard = LocalPtr(sd.0);

    let (access_mask, access_mode, inheritance) = match action {
        AceAction::Grant(GrantMode::ReadExecute) => (
            (FILE_GENERIC_READ | FILE_GENERIC_EXECUTE).0,
            GRANT_ACCESS,
            if is_dir {
                OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE
            } else {
                ACE_FLAGS(0)
            },
        ),
        AceAction::Grant(GrantMode::Full) => (
            FILE_ALL_ACCESS.0,
            GRANT_ACCESS,
            if is_dir {
                OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE
            } else {
                ACE_FLAGS(0)
            },
        ),
        AceAction::Revoke => (0, REVOKE_ACCESS, ACE_FLAGS(0)),
    };

    let ea = EXPLICIT_ACCESS_W {
        grfAccessPermissions: access_mask,
        grfAccessMode: access_mode,
        grfInheritance: inheritance,
        Trustee: TRUSTEE_W {
            pMultipleTrustee: ptr::null_mut(),
            MultipleTrusteeOperation: NO_MULTIPLE_TRUSTEE,
            TrusteeForm: TRUSTEE_IS_SID,
            TrusteeType: TRUSTEE_IS_UNKNOWN,
            // Win32 `TRUSTEE_W.ptstrName` carries a `PSID` when `TrusteeForm == TRUSTEE_IS_SID`.
            ptstrName: PWSTR(sid.0.cast::<u16>()),
        },
    };

    let mut new_dacl: *mut ACL = ptr::null_mut();
    let old_opt = if old_dacl.is_null() {
        None
    } else {
        Some(old_dacl.cast_const())
    };
    // SAFETY: `ea` contains a valid `PSID` living for this call, `old_opt` is
    // either `None` or points into `_sd_guard`, and `new_dacl` is freed via
    // `_dacl_guard` (`LocalFree`).
    let acl_err = unsafe { SetEntriesInAclW(Some(&[ea]), old_opt, &raw mut new_dacl) };
    if acl_err != ERROR_SUCCESS {
        return Err(format!(
            "SetEntriesInAclW('{}') failed: win32={}",
            path.display(),
            acl_err.0
        ));
    }
    let _dacl_guard = LocalPtr(new_dacl.cast());

    let new_opt = if new_dacl.is_null() {
        None
    } else {
        Some(new_dacl.cast_const())
    };
    // SAFETY: `path_w` is NUL-terminated UTF-16 and `new_opt` stays alive in
    // `_dacl_guard` for the duration of `SetNamedSecurityInfoW`.
    let set_err = unsafe {
        SetNamedSecurityInfoW(
            PCWSTR(path_w.as_ptr()),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            None,
            None,
            new_opt,
            None,
        )
    };
    if set_err != ERROR_SUCCESS {
        return Err(format!(
            "SetNamedSecurityInfoW('{}') failed: win32={}",
            path.display(),
            set_err.0
        ));
    }
    Ok(())
}
