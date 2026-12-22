//! OS-backed API key storage keeping secrets out of plaintext JSON and logs.
//!
//! On Windows, secrets are encrypted per-user with DPAPI via
//! `System.Security.Cryptography.ProtectedData` (zero `unsafe` code).

use crate::store::atomic_write_file;
use crate::telemetry::{register_redaction_value, register_redaction_values};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::process::Command;

const SECRETS_FILE: &str = "provider-secrets.json";
pub(crate) const MIN_EXACT_SCRUB_LEN: usize = 6;
const TOKEN_PREFIXES: &[&str] = &[
    "sk-or-v1-",
    "sk-or-",
    "sk-bf-",
    "sk-ant-",
    "sk-",
    "github_pat_",
    "ghp_",
    "gho_",
    "ghu_",
    "ghs_",
    "ghr_",
    "glpat-",
    "figd_",
    "xoxb-",
    "xoxp-",
    "ntn_",
    "lin_api_",
    "tvly-",
    "AIza",
];

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Default, Serialize, Deserialize)]
struct SecretEnvelope {
    dpapi: bool,
    payload: String,
}

/// Manages per-provider and scoped plugin/MCP credentials encrypted on disk with Windows DPAPI.
pub struct SecretStore {
    path: PathBuf,
    keys: BTreeMap<String, String>,
    dpapi_available: bool,
}

impl fmt::Debug for SecretStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SecretStore")
            .field("path", &self.path)
            .field("key_count", &self.keys.len())
            .field("dpapi_available", &self.dpapi_available)
            .finish()
    }
}

/// Builds the canonical namespaced key for a plugin or MCP credential inside [`SecretStore`].
pub fn scoped_secret_key(scope: &str, owner_id: &str, env_var: &str) -> String {
    format!("{}:{}:{}", scope.trim(), owner_id.trim(), env_var.trim())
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
            register_redaction_values(self.keys.values().map(String::as_str));
        }
    }

    /// Saves or updates an API key for `provider_id`.
    pub fn set_key(&mut self, provider_id: &str, api_key: &str) -> Result<(), String> {
        let trimmed = api_key.trim();
        if trimmed.is_empty() {
            self.keys.remove(provider_id);
        } else {
            self.keys.insert(provider_id.to_owned(), trimmed.to_owned());
            register_redaction_value(trimmed);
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

    /// Saves or clears a namespaced credential (e.g. `plugin:<id>:<ENV>` or `mcp:<id>:<ENV>`).
    pub fn set_scoped_secret(
        &mut self,
        scope: &str,
        owner_id: &str,
        env_var: &str,
        value: &str,
    ) -> Result<(), String> {
        let key = scoped_secret_key(scope, owner_id, env_var);
        let trimmed = value.trim();
        if trimmed.is_empty() {
            self.keys.remove(&key);
        } else {
            self.keys.insert(key, trimmed.to_owned());
            register_redaction_value(trimmed);
        }
        self.persist()
    }

    /// Removes a single namespaced credential.
    pub fn remove_scoped_secret(
        &mut self,
        scope: &str,
        owner_id: &str,
        env_var: &str,
    ) -> Result<(), String> {
        let key = scoped_secret_key(scope, owner_id, env_var);
        if self.keys.remove(&key).is_some() {
            self.persist()?;
        }
        Ok(())
    }

    /// Removes every stored credential belonging to `scope:owner_id:*`.
    pub fn remove_all_scoped_secrets(&mut self, scope: &str, owner_id: &str) -> Result<(), String> {
        let prefix = format!("{}:{}:", scope.trim(), owner_id.trim());
        let before = self.keys.len();
        self.keys.retain(|k, _| !k.starts_with(&prefix));
        if self.keys.len() != before {
            self.persist()?;
        }
        Ok(())
    }

    /// Returns a stored namespaced credential without falling back to process env vars.
    pub fn get_scoped_secret(&self, scope: &str, owner_id: &str, env_var: &str) -> Option<String> {
        let key = scoped_secret_key(scope, owner_id, env_var);
        self.keys
            .get(&key)
            .filter(|v| !v.trim().is_empty())
            .cloned()
    }

    /// Returns a stored namespaced credential, falling back to the matching process env var.
    pub fn get_scoped_secret_or_env(
        &self,
        scope: &str,
        owner_id: &str,
        env_var: &str,
    ) -> Option<String> {
        if let Some(stored) = self.get_scoped_secret(scope, owner_id, env_var) {
            return Some(stored);
        }
        let env_name = env_var.trim();
        if env_name.is_empty() {
            return None;
        }
        let value = std::env::var(env_name).ok()?.trim().to_owned();
        if value.is_empty() {
            return None;
        }
        register_redaction_value(&value);
        Some(value)
    }

    /// Returns whether a namespaced credential is available in the store or process env.
    pub fn has_scoped_secret_or_env(&self, scope: &str, owner_id: &str, env_var: &str) -> bool {
        self.get_scoped_secret_or_env(scope, owner_id, env_var)
            .is_some()
    }

    /// Returns a masked representation of a namespaced credential (store or env fallback).
    pub fn masked_scoped_secret(
        &self,
        scope: &str,
        owner_id: &str,
        env_var: &str,
    ) -> Option<String> {
        self.get_scoped_secret_or_env(scope, owner_id, env_var)
            .map(|k| mask_secret(&k))
    }

    /// Lists stored environment variable names for `scope:owner_id:*`.
    pub fn list_scoped_keys(&self, scope: &str, owner_id: &str) -> Vec<String> {
        let prefix = format!("{}:{}:", scope.trim(), owner_id.trim());
        self.keys
            .keys()
            .filter_map(|k| k.strip_prefix(&prefix).map(str::to_owned))
            .collect()
    }

    /// Returns a cloned snapshot of stored keys for safe cross-thread secret resolution.
    pub fn secret_snapshot(&self) -> BTreeMap<String, String> {
        self.keys.clone()
    }

    /// Scrubs both recognizable token patterns and every exact secret value held in this store.
    pub fn redact_known_secrets(&self, text: &str) -> String {
        let values: Vec<&str> = self.keys.values().map(String::as_str).collect();
        redact_with_values(text, &values)
    }

    fn persist(&mut self) -> Result<(), String> {
        if !self.dpapi_available {
            return Err(
                "OS DPAPI encryption is unavailable on this platform; key held in memory only."
                    .to_owned(),
            );
        }
        let json = serde_json::to_string(&self.keys).map_err(|e| e.to_string())?;
        let protected = dpapi_protect(&json)?;
        let envelope = SecretEnvelope {
            dpapi: true,
            payload: protected,
        };
        let encoded = serde_json::to_string_pretty(&envelope).map_err(|e| e.to_string())?;
        atomic_write_file(&self.path, encoded.as_bytes())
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

/// Redacts recognizable API key/token patterns and `Bearer` headers from error messages and logs.
pub fn redact_secrets(text: &str) -> String {
    let mut out = text.to_owned();
    for prefix in TOKEN_PREFIXES {
        let mut cursor = 0usize;
        while cursor < out.len() {
            let Some(rel) = out.get(cursor..).and_then(|s| s.find(prefix)) else {
                break;
            };
            let start = cursor + rel;
            let tail_start = start + prefix.len();
            let tail = out.get(tail_start..).unwrap_or("");
            let token_bytes: usize = tail
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
                .map(char::len_utf8)
                .sum();
            let token_chars = tail
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
                .count();
            if token_chars < 8 {
                cursor = tail_start;
                continue;
            }
            let end = tail_start + token_bytes;
            out.replace_range(start..end, "[REDACTED]");
            cursor = start + "[REDACTED]".len();
        }
    }
    redact_bearer_tokens(&out)
}

/// Redacts recognizable token patterns plus any exact secret values (`>= 6` chars).
pub fn redact_with_values(text: &str, values: &[&str]) -> String {
    let mut out = redact_secrets(text);
    let mut sorted: Vec<&str> = values
        .iter()
        .map(|v| v.trim())
        .filter(|v| v.len() >= MIN_EXACT_SCRUB_LEN)
        .collect();
    sorted.sort_by_key(|v| std::cmp::Reverse(v.len()));
    for secret in sorted {
        if out.contains(secret) {
            out = out.replace(secret, "[REDACTED]");
        }
    }
    out
}

fn redact_bearer_tokens(text: &str) -> String {
    const NEEDLE: &[u8] = b"bearer ";
    let mut out = text.to_owned();
    let mut cursor = 0usize;
    while cursor + NEEDLE.len() <= out.len() {
        let found = out.as_bytes()[cursor..]
            .windows(NEEDLE.len())
            .position(|w| w.eq_ignore_ascii_case(NEEDLE));
        let Some(rel) = found else {
            break;
        };
        let tok_start = cursor + rel + NEEDLE.len();
        let tail = out.get(tok_start..).unwrap_or("");
        let tok_chars = tail
            .chars()
            .take_while(|c| {
                c.is_ascii_alphanumeric() || matches!(*c, '-' | '_' | '.' | '+' | '/' | '=')
            })
            .count();
        let tok_bytes: usize = tail
            .chars()
            .take_while(|c| {
                c.is_ascii_alphanumeric() || matches!(*c, '-' | '_' | '.' | '+' | '/' | '=')
            })
            .map(char::len_utf8)
            .sum();
        if tok_chars < 12 {
            cursor = tok_start;
            continue;
        }
        let end = tok_start + tok_bytes;
        out.replace_range(tok_start..end, "[REDACTED]");
        cursor = tok_start + "[REDACTED]".len();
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
        &[
            "BIFROST_VIRTUAL_KEY",
            "OPENROUTER_API_KEY",
            "OPENAI_API_KEY",
        ]
    };
    for name in candidates {
        if let Ok(val) = std::env::var(name) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                register_redaction_value(trimmed);
                return Some(trimmed.to_owned());
            }
        }
    }
    None
}

#[cfg(target_os = "windows")]
fn dpapi_protect(plaintext: &str) -> Result<String, String> {
    use std::io::Write as _;
    use std::os::windows::process::CommandExt as _;
    let mut child = Command::new("powershell.exe")
        .creation_flags(CREATE_NO_WINDOW)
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
    use std::os::windows::process::CommandExt as _;
    let mut child = Command::new("powershell.exe")
        .creation_flags(CREATE_NO_WINDOW)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::new_id;

    #[test]
    fn secret_store_debug_never_prints_values() {
        let dir = std::env::temp_dir().join(format!("openagent-sec-dbg-{}", new_id("sec")));
        let mut store = SecretStore {
            path: dir.join(SECRETS_FILE),
            keys: BTreeMap::new(),
            dpapi_available: false,
        };
        store.keys.insert(
            "plugin:github:GITHUB_TOKEN".to_owned(),
            "ghp_superSecretValue12345".to_owned(),
        );
        let dbg = format!("{store:?}");
        assert!(!dbg.contains("ghp_superSecretValue12345"));
        assert!(dbg.contains("key_count: 1"));
    }

    #[test]
    fn redact_secrets_handles_short_prefix_without_early_break() {
        let text = "note sk-short then real sk-1234567890abcdef here";
        let scrubbed = redact_secrets(text);
        assert!(scrubbed.contains("sk-short"));
        assert!(!scrubbed.contains("1234567890abcdef"));
        assert!(scrubbed.contains("[REDACTED]"));
    }

    #[test]
    fn redact_secrets_covers_provider_plugin_and_bearer_tokens() {
        let samples = [
            "ghp_abcdefghijklmnopqrstuvwxyz1234",
            "github_pat_11AAABBBCCC_1234567890",
            "glpat-1234567890abcdefghij",
            "figd_1234567890abcdefghij",
            "xoxb-1234567890-abcdefghij",
            "ntn_1234567890abcdefghij",
            "lin_api_1234567890abcdefghij",
            "tvly-1234567890abcdefghij",
            "Bearer eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.abc",
        ];
        for tok in samples {
            let line = format!("error calling api with {tok} failed");
            let scrubbed = redact_secrets(&line);
            assert!(
                scrubbed.contains("[REDACTED]"),
                "expected redaction for: {tok} -> {scrubbed}"
            );
            if let Some(raw_bearer) = tok.strip_prefix("Bearer ") {
                assert!(!scrubbed.contains(raw_bearer), "bearer leaked: {scrubbed}");
            } else {
                assert!(!scrubbed.contains(tok), "token leaked: {scrubbed}");
            }
        }
    }

    #[test]
    fn redact_known_secrets_scrubs_exact_values_in_large_log() {
        let mut store = SecretStore {
            path: PathBuf::from("unused"),
            keys: BTreeMap::new(),
            dpapi_available: false,
        };
        for i in 0..20 {
            store.keys.insert(
                scoped_secret_key("plugin", &format!("p{i}"), "API_TOKEN"),
                format!("custom-secret-token-{i:02}-xyz"),
            );
        }
        let mut log = "log entry line for redaction padding.\n".repeat(1650);
        log.push_str("leaked custom-secret-token-07-xyz and custom-secret-token-19-xyz");
        assert!(log.len() >= 60_000);

        let scrubbed = store.redact_known_secrets(&log);

        assert!(!scrubbed.contains("custom-secret-token-07-xyz"));
        assert!(!scrubbed.contains("custom-secret-token-19-xyz"));
        assert!(scrubbed.contains("[REDACTED]"));
        for value in store.keys.values() {
            assert!(!scrubbed.contains(value.as_str()), "secret leaked: {value}");
        }
        assert!(scrubbed.contains("log entry line for redaction padding."));
        // Redacting an already scrubbed log is a no-op.
        assert_eq!(store.redact_known_secrets(&scrubbed), scrubbed);
        // A large log with no secret material passes through unchanged.
        let benign = "log entry line for redaction padding.\n".repeat(1650);
        assert_eq!(store.redact_known_secrets(&benign), benign);
    }

    #[test]
    fn scoped_secret_crud_and_dpapi_atomic_roundtrip() -> Result<(), String> {
        let dir = std::env::temp_dir().join(format!("openagent-sec-rt-{}", new_id("sec")));
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let mut store = SecretStore::open(&dir);

        if store.is_dpapi_active() {
            store.set_scoped_secret(
                "plugin",
                "github",
                "GITHUB_TOKEN",
                "ghp_testRoundTrip123456",
            )?;
            assert_eq!(
                store.list_scoped_keys("plugin", "github"),
                vec!["GITHUB_TOKEN".to_owned()]
            );
            assert!(store.has_scoped_secret_or_env("plugin", "github", "GITHUB_TOKEN"));

            // Ensure no leftover .tmp files and plaintext is not stored on disk.
            let disk =
                std::fs::read_to_string(dir.join(SECRETS_FILE)).map_err(|e| e.to_string())?;
            assert!(!disk.contains("ghp_testRoundTrip123456"));
            for entry in std::fs::read_dir(&dir)
                .map_err(|e| e.to_string())?
                .flatten()
            {
                assert!(!entry.file_name().to_string_lossy().ends_with(".tmp"));
            }

            let reopened = SecretStore::open(&dir);
            assert_eq!(
                reopened
                    .get_scoped_secret("plugin", "github", "GITHUB_TOKEN")
                    .as_deref(),
                Some("ghp_testRoundTrip123456")
            );
            store.remove_all_scoped_secrets("plugin", "github")?;
            assert_eq!(
                store.list_scoped_keys("plugin", "github"),
                [] as [std::string::String; 0]
            );
        } else {
            let _ =
                store.set_scoped_secret("plugin", "github", "GITHUB_TOKEN", "ghp_memOnly123456");
            assert_eq!(
                store
                    .get_scoped_secret("plugin", "github", "GITHUB_TOKEN")
                    .as_deref(),
                Some("ghp_memOnly123456")
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }
}
