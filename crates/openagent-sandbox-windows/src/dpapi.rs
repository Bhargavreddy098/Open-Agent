//! Direct Win32 `CryptUnprotectData` wrapper for `CurrentUser` DPAPI blobs.

/// Standard Windows DPAPI blob header: version `0x00000001` followed by the
/// `CryptProtectData` provider GUID `d08c9ddf-0115-11d1-8c7a-00c04fc297eb`
/// in little-endian field order.
pub(crate) const DPAPI_HEADER: [u8; 20] = [
    0x01, 0x00, 0x00, 0x00, 0xD0, 0x8C, 0x9D, 0xDF, 0x01, 0x15, 0xD1, 0x11, 0x8C, 0x7A, 0x00, 0xC0,
    0x4F, 0xC2, 0x97, 0xEB,
];

fn validate_blob(blob: &[u8]) -> Result<(), String> {
    if blob.is_empty() {
        return Err("DPAPI blob is empty".to_string());
    }
    if blob.len() < DPAPI_HEADER.len() || blob[..DPAPI_HEADER.len()] != DPAPI_HEADER {
        return Err("DPAPI blob is missing the standard header".to_string());
    }
    if u32::try_from(blob.len()).is_err() {
        return Err("DPAPI blob exceeds maximum supported length".to_string());
    }
    Ok(())
}

/// Validates and decrypts a `CurrentUser`-scoped DPAPI blob without PowerShell.
pub(crate) fn unprotect_current_user(blob: &[u8]) -> Result<Vec<u8>, String> {
    validate_blob(blob)?;

    #[cfg(windows)]
    {
        unprotect_win32(blob)
    }
    #[cfg(not(windows))]
    {
        Err("DPAPI decryption is only supported on Windows".to_string())
    }
}

#[cfg(windows)]
fn unprotect_win32(blob: &[u8]) -> Result<Vec<u8>, String> {
    use std::ffi::c_void;
    use std::sync::atomic::{Ordering, compiler_fence};

    use windows::Win32::Foundation::{HLOCAL, LocalFree};
    use windows::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptUnprotectData,
    };

    /// RAII guard that volatile-zeros and frees the buffer returned by `CryptUnprotectData`.
    struct DpapiOutGuard(CRYPT_INTEGER_BLOB);

    impl Drop for DpapiOutGuard {
        fn drop(&mut self) {
            if !self.0.pbData.is_null() {
                let len = self.0.cbData as usize;
                for offset in 0..len {
                    // SAFETY: `pbData` is exclusively owned by this guard and
                    // valid for writes of `cbData` bytes until `LocalFree` runs.
                    unsafe {
                        std::ptr::write_volatile(self.0.pbData.add(offset), 0);
                    }
                }
                compiler_fence(Ordering::SeqCst);
                // SAFETY: `CryptUnprotectData` allocates `pbData` with `LocalAlloc`;
                // freeing it once with `LocalFree` transfers memory back to the OS.
                let _ = unsafe { LocalFree(Some(HLOCAL(self.0.pbData.cast::<c_void>()))) };
                self.0.pbData = std::ptr::null_mut();
                self.0.cbData = 0;
            }
        }
    }

    let len = u32::try_from(blob.len())
        .map_err(|_| "DPAPI blob exceeds maximum supported length".to_string())?;

    // Win32 `CryptUnprotectData` only reads from `pDataIn` and does not mutate it.
    let data_in = CRYPT_INTEGER_BLOB {
        cbData: len,
        pbData: blob.as_ptr().cast_mut(),
    };
    let mut out_guard = DpapiOutGuard(CRYPT_INTEGER_BLOB::default());

    // SAFETY: `data_in` references `blob` for the entire synchronous call and
    // `out_guard.0` is valid, writable storage for the output descriptor.
    // Only `CRYPTPROTECT_UI_FORBIDDEN` is set (CurrentUser scope, never
    // `CRYPTPROTECT_LOCAL_MACHINE`).
    let result = unsafe {
        CryptUnprotectData(
            &raw const data_in,
            None,
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &raw mut out_guard.0,
        )
    };
    if let Err(err) = result {
        let code = crate::handles::win32_code(&err);
        // Never include plaintext, blob bytes, or OS message text that could echo input.
        return Err(format!("CryptUnprotectData failed: win32={code}"));
    }

    if out_guard.0.pbData.is_null() {
        return Ok(Vec::new());
    }
    let out_len = out_guard.0.cbData as usize;
    // SAFETY: `CryptUnprotectData` succeeded and initialized `out_len` bytes at `pbData`;
    // the slice does not escape before `out_guard` scrubs and frees the buffer on drop.
    let bytes = unsafe { std::slice::from_raw_parts(out_guard.0.pbData, out_len) };
    Ok(bytes.to_vec())
}
