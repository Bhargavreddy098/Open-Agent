//! OS-backed API key storage keeping secrets out of plaintext JSON and logs.
//!
//! On Windows, secrets are encrypted per-user with DPAPI via
//! `System.Security.Cryptography.ProtectedData` (zero `unsafe` code).

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

const SECRETS_FILE: &str = "provider-secrets.json";

#[derive(Debug, Default, Serialize, Deserialize)]
struct SecretEnvelope {
    dpapi: bool,
    payload: String,
}

/// Manages per-provider API keys encrypted on disk with Windows DPAPI.
#[derive(Debug)]
pub struct SecretStore {
    path: PathBuf,
    keys: BTreeMap<String, String>,
    dpapi_available: bool,
}

impl SecretStore {
    /// Opens or creates a secret store inside `data_dir`.
    pub fn open(data_dir: &Path) -> Self {
        let _ = std::fs::create_dir_all(data_dir);
        let path = data_dir.join(SECRETS_FILE);
        let dpapi_available = cfg!(target_os = "windows");
        let mut store = Self {
            path,
            keys: BTreeMap::new(),
            dpapi_available,
        };
        store.reload();
        store
    }

    /// Returns `true` when OS-level DPAPI encryption is active.
    pub const fn is_dpapi_active(&self) -> bool {
        self.dpapi_available
    }

    /// Reloads encrypted secrets from disk.
    pub fn reload(&mut self) {
        let Ok(raw) = std::fs::read_to_string(&self.path) else {
            return;
        };
        let Ok(envelope) = serde_json::from_str::<SecretEnvelope>(&raw) else {
            return;
        };
        let decoded = if envelope.dpapi {
            dpapi_unprotect(&envelope.payload)
        } else {
            None
        };
        if let Some(json) = decoded
            && let Ok(map) = serde_json::from_str::<BTreeMap<String, String>>(&json)
        {
            self.keys = map;
        }
    }

    /// Saves or updates an API key for `provider_id`.
    pub fn set_key(&mut self, provider_id: &str, api_key: &str) -> Result<(), String> {
        let trimmed = api_key.trim();
        if trimmed.is_empty() {
            self.keys.remove(provider_id);
        } else {
            self.keys.insert(provider_id.to_owned(), trimmed.to_owned());
        }
        self.persist()
    }

    /// Removes the stored API key for `provider_id`.
    pub fn remove_key(&mut self, provider_id: &str) -> Result<(), String> {
        self.keys.remove(provider_id);
        self.persist()
    }

    /// Returns the stored key for `provider_id`, falling back to environment variables
    /// matching the provider host or well-known variable names.
    pub fn get_key(&self, provider_id: &str, base_url: &str) -> Option<String> {
        if let Some(stored) = self.keys.get(provider_id)
            && !stored.trim().is_empty()
        {
            return Some(stored.clone());
        }
        env_fallback_for_url(base_url)
    }

    /// Returns whether a key is available (stored or env fallback).
    pub fn has_key(&self, provider_id: &str, base_url: &str) -> bool {
        self.get_key(provider_id, base_url).is_some()
    }

    /// Returns a masked representation suitable for display in UI.
    pub fn masked_key(&self, provider_id: &str, base_url: &str) -> Option<String> {
        self.get_key(provider_id, base_url).map(|k| mask_secret(&k))
    }

    fn persist(&mut self) -> Result<(), String> {
        if !self.dpapi_available {
            return Err("OS DPAPI encryption is unavailable on this platform; key held in memory only.".to_owned());
        }
        let json = serde_json::to_string(&self.keys).map_err(|e| e.to_string())?;
        let protected = dpapi_protect(&json)?;
        let envelope = SecretEnvelope {
            dpapi: true,
            payload: protected,
        };
        let encoded = serde_json::to_string_pretty(&envelope).map_err(|e| e.to_string())?;
        let tmp = self.path.with_extension("tmp");
        std::fs::write(&tmp, encoded).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &self.path).map_err(|e| e.to_string())?;
        Ok(())
    }
}

/// Masks a secret token for safe UI display (never reveals the full key).
pub fn mask_secret(key: &str) -> String {
    let trimmed = key.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= 10 {
        return "••••••••".to_owned();
    }
    let prefix: String = chars[..6].iter().collect();
    let suffix: String = chars[chars.len() - 4..].iter().collect();
    format!("{prefix}••••••{suffix}")
}

/// Redacts recognizable API key patterns from error messages and logs.
pub fn redact_secrets(text: &str) -> String {
    let mut out = text.to_owned();
    for prefix in ["sk-or-v1-", "sk-or-", "sk-bf-", "sk-"] {
        while let Some(start) = out.find(prefix) {
            let tail = &out[start + prefix.len()..];
            let len = tail
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
                .count();
            if len < 8 {
                break;
            }
            let end = start + prefix.len() + len;
            out.replace_range(start..end, "[REDACTED]");
        }
    }
    out
}

fn env_fallback_for_url(base_url: &str) -> Option<String> {
    let lower = base_url.to_lowercase();
    let candidates: &[&str] = if lower.contains("openrouter.ai") {
        &["OPENROUTER_API_KEY"]
    } else if lower.contains("deepseek.com") {
        &["DEEPSEEK_API_KEY", "OPENROUTER_API_KEY"]
    } else if lower.contains("openai.com") {
        &["OPENAI_API_KEY"]
    } else {
        &["BIFROST_VIRTUAL_KEY", "OPENROUTER_API_KEY", "OPENAI_API_KEY"]
    };
    for name in candidates {
        if let Ok(val) = std::env::var(name)
            && !val.trim().is_empty()
        {
            return Some(val.trim().to_owned());
        }
    }
    None
}

#[cfg(target_os = "windows")]
fn dpapi_protect(plaintext: &str) -> Result<String, String> {
    use std::io::Write as _;
    let mut child = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "Add-Type -AssemblyName System.Security; \
             $in = [Console]::In.ReadToEnd(); \
             $bytes = [Text.Encoding]::UTF8.GetBytes($in); \
             $enc = [Security.Cryptography.ProtectedData]::Protect($bytes, $null, [Security.Cryptography.DataProtectionScope]::CurrentUser); \
             [Console]::Out.Write([Convert]::ToBase64String($enc))",
        ])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("Failed to invoke Windows DPAPI: {e}"))?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(plaintext.as_bytes())
            .map_err(|e| format!("DPAPI stdin error: {e}"))?;
    }
    let output = child
        .wait_with_output()
        .map_err(|e| format!("DPAPI wait error: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "DPAPI encryption failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

#[cfg(not(target_os = "windows"))]
fn dpapi_protect(_plaintext: &str) -> Result<String, String> {
    Err("DPAPI unavailable on non-Windows platform".to_owned())
}

#[cfg(target_os = "windows")]
fn dpapi_unprotect(encoded: &str) -> Option<String> {
    use std::io::Write as _;
    let mut child = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "Add-Type -AssemblyName System.Security; \
             $in = [Console]::In.ReadToEnd().Trim(); \
             $enc = [Convert]::FromBase64String($in); \
             $bytes = [Security.Cryptography.ProtectedData]::Unprotect($enc, $null, [Security.Cryptography.DataProtectionScope]::CurrentUser); \
             [Console]::Out.Write([Text.Encoding]::UTF8.GetString($bytes))",
        ])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;

    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(encoded.as_bytes());
    }
    let output = child.wait_with_output().ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).into_owned())
}

#[cfg(not(target_os = "windows"))]
fn dpapi_unprotect(_encoded: &str) -> Option<String> {
    None
}
