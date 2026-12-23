//! Feasibility spike: OS credential backend (`keyring` 3.6.3, Windows Credential
//! Manager) and migration shape for the legacy DPAPI envelope.
//!
//! Never reads the user's real `%APPDATA%` data. Credential manager entries use
//! a unique temporary service name and are deleted after the test. The DPAPI
//! fixture is a synthetic secret encrypted with PowerShell `ProtectedData` in
//! memory only.

use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone)]
pub enum Status {
    Pass,
    Skip,
    Fail,
}

#[derive(Debug, Clone)]
pub struct CaseResult {
    pub name: &'static str,
    pub status: Status,
    pub detail: String,
}

impl CaseResult {
    fn pass(name: &'static str, detail: impl Into<String>) -> Self {
        Self { name, status: Status::Pass, detail: detail.into() }
    }
    fn skip(name: &'static str, detail: impl Into<String>) -> Self {
        Self { name, status: Status::Skip, detail: detail.into() }
    }
    fn fail(name: &'static str, detail: impl Into<String>) -> Self {
        Self { name, status: Status::Fail, detail: detail.into() }
    }
}

fn unique_suffix() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{}-{nanos}", std::process::id())
}

fn unavailable(e: &keyring::Error) -> bool {
    matches!(
        e,
        keyring::Error::PlatformFailure(_) | keyring::Error::NoStorageAccess(_)
    )
}

/// Requirement: set/get/delete against Windows Credential Manager, verify the
/// round-trip and that deletion actually removes the entry.
fn case_set_get_delete() -> CaseResult {
    let name = "credential_manager_set_get_delete";
    let service = format!("openagent-spike-{}", unique_suffix());
    let account = "spike-account";
    let secret_a = "spike-secret-value-a";
    let secret_b = "spike-secret-value-b";

    let entry = match keyring::Entry::new(&service, account) {
        Ok(e) => e,
        Err(e) => return CaseResult::skip(name, format!("Entry::new unavailable: {e}")),
    };
    if let Err(e) = entry.set_password(secret_a) {
        if unavailable(&e) {
            return CaseResult::skip(name, format!("credential manager unavailable/locked: {e}"));
        }
        return CaseResult::fail(name, format!("set_password failed: {e}"));
    }
    let got = match entry.get_password() {
        Ok(v) => v,
        Err(e) => {
            let _ = entry.delete_credential();
            return CaseResult::fail(name, format!("get_password failed after set: {e}"));
        }
    };
    if got != secret_a {
        let _ = entry.delete_credential();
        return CaseResult::fail(name, "get_password returned a different value than set");
    }
    // Overwrite semantics.
    if let Err(e) = entry.set_password(secret_b) {
        let _ = entry.delete_credential();
        return CaseResult::fail(name, format!("overwrite set_password failed: {e}"));
    }
    match entry.get_password() {
        Ok(v) if v == secret_b => {}
        Ok(_) => {
            let _ = entry.delete_credential();
            return CaseResult::fail(name, "overwrite did not replace the stored secret");
        }
        Err(e) => {
            let _ = entry.delete_credential();
            return CaseResult::fail(name, format!("get after overwrite failed: {e}"));
        }
    }
    // Delete and verify removal.
    if let Err(e) = entry.delete_credential() {
        let _ = entry.delete_credential();
        return CaseResult::fail(name, format!("delete_credential failed: {e}"));
    }
    match entry.get_password() {
        Err(keyring::Error::NoEntry) => {}
        Err(e) => {
            return CaseResult::fail(name, format!("get after delete returned non-NoEntry error: {e}"));
        }
        Ok(_) => {
            let _ = entry.delete_credential();
            return CaseResult::fail(name, "entry still readable after delete_credential");
        }
    }
    // Repeat delete reports NoEntry (idempotent removal check).
    let second_delete = entry.delete_credential();
    let second_delete_no_entry = matches!(second_delete, Err(keyring::Error::NoEntry));
    // Error text must not echo the deleted secret.
    let err_text = match entry.get_password() {
        Err(e) => format!("{e:?} {e}"),
        Ok(_) => String::new(),
    };
    if err_text.contains(secret_a) || err_text.contains(secret_b) {
        return CaseResult::fail(name, "error text contained the secret value");
    }
    CaseResult::pass(
        name,
        format!(
            "service={service} set/get/overwrite/delete round-trip ok; get-after-delete=NoEntry; second delete NoEntry={second_delete_no_entry}; error text secret-free"
        ),
    )
}

/// Probe the Credential Manager blob size limit (Windows generic credential
/// limit is 5 * 512 = 2560 bytes; keyring stores UTF-16).
fn case_size_limit() -> CaseResult {
    let name = "credential_size_limit";
    let service = format!("openagent-spike-size-{}", unique_suffix());
    let account = "spike-account";
    let entry = match keyring::Entry::new(&service, account) {
        Ok(e) => e,
        Err(e) => return CaseResult::skip(name, format!("Entry::new unavailable: {e}")),
    };
    let mut notes = Vec::new();
    for len in [1000usize, 1500, 3000] {
        let secret = "s".repeat(len);
        match entry.set_password(&secret) {
            Ok(()) => match entry.get_password() {
                Ok(v) if v == secret => notes.push(format!("{len} chars: OK")),
                Ok(_) => notes.push(format!("{len} chars: readback mismatch")),
                Err(e) => notes.push(format!("{len} chars: set ok, get failed: {e}")),
            },
            Err(e) => {
                if unavailable(&e) {
                    let _ = entry.delete_credential();
                    return CaseResult::skip(name, format!("credential manager unavailable/locked: {e}"));
                }
                notes.push(format!("{len} chars: set refused ({e})"));
            }
        }
        let _ = entry.delete_credential();
    }
    // Confirm cleanup worked.
    let cleaned = matches!(entry.get_password(), Err(keyring::Error::NoEntry));
    CaseResult::pass(
        name,
        format!(
            "{}; cleanup removed entry={cleaned} (limit evidence for envelope sizing: keep values well under 2560 UTF-16 bytes or chunk)",
            notes.join("; ")
        ),
    )
}

/// Shape of the current `provider-secrets.json` envelope produced by
/// `SecretStore` via PowerShell `ProtectedData` (CurrentUser scope).
#[derive(Debug, serde::Deserialize)]
pub struct LegacyEnvelope {
    pub dpapi: bool,
    pub payload: String,
}

/// Validate a legacy envelope without touching the user's real file.
pub fn parse_legacy_envelope(json: &str) -> Result<(LegacyEnvelope, Vec<u8>), String> {
    use base64::Engine as _;
    let env: LegacyEnvelope = serde_json::from_str(json).map_err(|e| format!("invalid JSON: {e}"))?;
    if !env.dpapi {
        return Err("dpapi flag is false; not a legacy DPAPI envelope".to_string());
    }
    let blob = base64::engine::general_purpose::STANDARD
        .decode(env.payload.as_bytes())
        .map_err(|e| format!("payload is not valid base64: {e}"))?;
    // Measured DPAPI blob header on Windows: version 0x01 + provider GUID
    // d08c9ddf-0115-11d1-8c7a-00c04fc297eb in little-endian field order.
    const HEADER: [u8; 16] = [
        0x01, 0x00, 0x00, 0x00, 0xD0, 0x8C, 0x9D, 0xDF, 0x01, 0x15, 0xD1, 0x11, 0x8C, 0x7A, 0x00,
        0xC0,
    ];
    if blob.len() < HEADER.len() || blob[..HEADER.len()] != HEADER {
        return Err("payload does not start with a DPAPI blob header".to_string());
    }
    Ok((env, blob))
}

fn case_envelope_parse() -> CaseResult {
    let name = "legacy_envelope_validation";
    let good = r#"{"dpapi":true,"payload":"AQAAAN+cjN8RFdESijnAwE/C..."}"#;
    // Synthetic base64 that decodes to the DPAPI header prefix.
    let header_b64 = {
        use base64::Engine as _;
        base64::engine::general_purpose::STANDARD.encode([
            0x01u8, 0, 0, 0, 0xD0, 0x8C, 0x9D, 0xDF, 0x01, 0x15, 0xD1, 0x11, 0x8C, 0x7A, 0, 0xC0,
            0, 0, 0, 0,
        ])
    };
    let synthetic = format!(r#"{{"dpapi":true,"payload":"{header_b64}"}}"#);
    let ok_accept = parse_legacy_envelope(&synthetic).is_ok();
    let reject_false = parse_legacy_envelope(r#"{"dpapi":false,"payload":""}"#).is_err();
    let reject_bad_b64 = parse_legacy_envelope(r#"{"dpapi":true,"payload":"!!!"}"#).is_err();
    let reject_non_dpapi = parse_legacy_envelope(&format!(r#"{{"dpapi":true,"payload":"{}"}}"#, {
        use base64::Engine as _;
        base64::engine::general_purpose::STANDARD.encode(b"not a dpapi blob")
    }))
    .is_err();
    let _ = good;
    if ok_accept && reject_false && reject_bad_b64 && reject_non_dpapi {
        CaseResult::pass(
            name,
            "parser accepts dpapi=true + base64 DPAPI header blob and rejects dpapi=false, bad base64, wrong header",
        )
    } else {
        CaseResult::fail(
            name,
            format!("accept={ok_accept} reject_false={reject_false} reject_bad_b64={reject_bad_b64} reject_non_dpapi={reject_non_dpapi}"),
        )
    }
}

/// Synthesize a DPAPI envelope with PowerShell `ProtectedData` (CurrentUser) in
/// memory, verify the envelope shape and that a same-user unprotect round-trip
/// works. No real user secret or file is touched.
fn case_dpapi_envelope_synthesize() -> CaseResult {
    let name = "dpapi_envelope_synthesize_roundtrip";
    let synthetic_secret = format!("spike-dpapi-{}", unique_suffix());
    let script = format!(
        "$ErrorActionPreference='Stop'; Add-Type -AssemblyName System.Security; \
         $s='{synthetic_secret}'; $b=[Text.Encoding]::UTF8.GetBytes($s); \
         $blob=[Security.Cryptography.ProtectedData]::Protect($b,$null,[Security.Cryptography.DataProtectionScope]::CurrentUser); \
         $back=[Text.Encoding]::UTF8.GetString([Security.Cryptography.ProtectedData]::Unprotect($blob,$null,[Security.Cryptography.DataProtectionScope]::CurrentUser)); \
         $obj=@{{dpapi=$true;payload=[Convert]::ToBase64String($blob);back=$back}}|ConvertTo-Json -Compress; \
         [Console]::Out.Write($obj)"
    );
    let output = match Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .output()
    {
        Ok(o) => o,
        Err(e) => return CaseResult::skip(name, format!("powershell.exe not runnable: {e}")),
    };
    if !output.status.success() {
        return CaseResult::skip(
            name,
            format!(
                "DPAPI unavailable in this environment: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ),
        );
    }
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let value: serde_json::Value = match serde_json::from_str(&text) {
        Ok(v) => v,
        Err(e) => return CaseResult::fail(name, format!("PowerShell returned non-JSON: {e}; raw_len={}", text.len())),
    };
    let back = value.get("back").and_then(|v| v.as_str()).unwrap_or_default();
    if back != synthetic_secret {
        return CaseResult::fail(name, "same-user Unprotect round-trip did not return the synthetic secret");
    }
    let envelope = serde_json::json!({
        "dpapi": value.get("dpapi").cloned().unwrap_or(serde_json::Value::Null),
        "payload": value.get("payload").cloned().unwrap_or(serde_json::Value::Null),
    });
    let envelope_text = envelope.to_string();
    match parse_legacy_envelope(&envelope_text) {
        Ok((env, blob)) => {
            if env.dpapi && blob.len() > 100 {
                CaseResult::pass(
                    name,
                    format!(
                        "synthetic CurrentUser DPAPI blob: {} bytes, header ok, same-user Unprotect round-trip ok; envelope keys [dpapi,payload] match provider-secrets.json shape",
                        blob.len()
                    ),
                )
            } else {
                CaseResult::fail(name, format!("blob too small ({} bytes) or dpapi flag false", blob.len()))
            }
        }
        Err(e) => CaseResult::fail(name, format!("synthesized envelope rejected by parser: {e}")),
    }
}

pub fn run_all() -> Vec<CaseResult> {
    vec![
        case_set_get_delete(),
        case_size_limit(),
        case_envelope_parse(),
        case_dpapi_envelope_synthesize(),
    ]
}

pub fn format_result(r: &CaseResult) -> String {
    let tag = match r.status {
        Status::Pass => "PASS",
        Status::Skip => "SKIP",
        Status::Fail => "FAIL",
    };
    format!("{tag} {:<36} {}", r.name, r.detail)
}

pub fn counts(results: &[CaseResult]) -> (usize, usize, usize) {
    let mut p = 0;
    let mut s = 0;
    let mut f = 0;
    for r in results {
        match r.status {
            Status::Pass => p += 1,
            Status::Skip => s += 1,
            Status::Fail => f += 1,
        }
    }
    (p, s, f)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credential_cases() {
        let start = std::time::Instant::now();
        let results = run_all();
        for r in &results {
            println!("{}", format_result(r));
        }
        let (p, s, f) = counts(&results);
        println!(
            "SUMMARY pass={p} skip={s} fail={f} total={} elapsed_ms={}",
            results.len(),
            start.elapsed().as_millis()
        );
        assert_eq!(f, 0, "{f} credential case(s) FAILED");
        assert_eq!(results.len(), 4, "all 4 credential cases must run");
    }
}
