//! OS-keychain-backed API key storage keeping secrets out of plaintext JSON and logs.
//!
//! The production backend is the operating system keychain (`keyring` 3.6.3):
//! Windows Credential Manager, macOS Keychain, or Linux Secret Service. No
//! PowerShell child process is ever spawned to protect or unprotect secrets.
//! When the OS keychain is unavailable or locked, persistent saving is denied
//! with a clear state and the store degrades to session-only memory with a
//! visible warning instead of writing plaintext or falling back to DPAPI.
//!
//! On Windows, when the OS keychain is active and a legacy
//! `provider-secrets.json` DPAPI envelope exists without a
//! `credentials.migration.json` marker, the store performs a one-time in-process
//! migration via `openagent-sandbox-windows::dpapi_unprotect_current_user`:
//! every entry and the keychain index are verified by read-back before copying
//! the still-encrypted legacy file to `provider-secrets.json.migrated.bak`,
//! writing `credentials.migration.json`, and removing `provider-secrets.json`.
//! On failure, newly written entries are rolled back, the legacy file stays
//! untouched, and [`SecretStore::storage_warning`] reports a scrubbed error.

use crate::telemetry::{register_redaction_value, register_redaction_values};
#[cfg(any(target_os = "windows", test))]
use serde::Deserialize;
#[cfg(any(target_os = "windows", test))]
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Path, PathBuf};

const SECRETS_FILE: &str = "provider-secrets.json";
#[cfg(any(target_os = "windows", test))]
const MIGRATION_BACKUP_FILE: &str = "provider-secrets.json.migrated.bak";
const MIGRATION_MARKER_FILE: &str = "credentials.migration.json";
#[cfg(any(target_os = "windows", test))]
const DPAPI_MIN_HEADER_LEN: usize = 20;
const KEYCHAIN_SERVICE: &str = "openagent";
const KEYCHAIN_INDEX_ACCOUNT: &str = "__openagent_index__";
const MAX_KEYCHAIN_SECRET_CHARS: usize = 1000;

pub(crate) const MIN_EXACT_SCRUB_LEN: usize = 6;
const TOKEN_PREFIXES: &[&str] = &[
    "sk-or-v1-",
    "sk-or-",
    "sk-bf-",
    "sk-ant-",
    "sk-proj-",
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeychainState {
    /// Persistent keychain reads and writes succeeded.
    Available,
    /// No usable OS keychain: secrets stay in memory for this session only.
    SessionOnly,
}

/// Manages per-provider and scoped plugin/MCP credentials in the OS keychain.
///
/// On backends that have not passed credential admission (or when the OS
/// keychain is locked or unavailable), the store holds secrets in memory for
/// the current session, [`SecretStore::storage_warning`] explains why they will
/// not persist, and every save returns an explicit error.
pub struct SecretStore {
    path: PathBuf,
    service: String,
    keys: BTreeMap<String, String>,
    persisted: BTreeMap<String, String>,
    state: KeychainState,
    legacy_dpapi_present: bool,
    migration_warning: Option<String>,
}

impl fmt::Debug for SecretStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SecretStore")
            .field("path", &self.path)
            .field("service", &self.service)
            .field("key_count", &self.keys.len())
            .field("persisted_key_count", &self.persisted.len())
            .field("keychain_state", &self.state)
            .field("legacy_dpapi_present", &self.legacy_dpapi_present)
            .field("has_migration_warning", &self.migration_warning.is_some())
            .finish()
    }
}

#[cfg(any(target_os = "windows", test))]
#[derive(Deserialize)]
struct LegacyDpapiEnvelope {
    dpapi: bool,
    payload: String,
}

#[cfg(any(target_os = "windows", test))]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct MigrationMarker {
    version: u32,
    source_sha256: String,
    migrated_count: usize,
    completed_at_ms: u64,
}

#[cfg(any(target_os = "windows", test))]
fn decode_base64_char(byte: u8) -> Option<u8> {
    match byte {
        b'A'..=b'Z' => Some(byte - b'A'),
        b'a'..=b'z' => Some(byte - b'a' + 26),
        b'0'..=b'9' => Some(byte - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

#[cfg(any(target_os = "windows", test))]
fn decode_base64_strict(input: &str) -> Result<Vec<u8>, String> {
    let bytes = input.as_bytes();
    if bytes.is_empty() {
        return Err("Base64 payload is empty.".to_owned());
    }
    if bytes.len() % 4 != 0 {
        return Err("Base64 payload length is not a multiple of 4.".to_owned());
    }
    let chunk_count = bytes.len() / 4;
    let mut out = Vec::with_capacity(chunk_count * 3);
    for (idx, chunk) in bytes.chunks_exact(4).enumerate() {
        let [b0, b1, b2, b3] = *chunk else {
            return Err("Base64 payload chunk is malformed.".to_owned());
        };
        let is_last = idx + 1 == chunk_count;
        let c0 = decode_base64_char(b0)
            .ok_or_else(|| "Base64 payload contains an invalid character.".to_owned())?;
        let c1 = decode_base64_char(b1)
            .ok_or_else(|| "Base64 payload contains an invalid character.".to_owned())?;
        if b2 == b'=' {
            if !is_last || b3 != b'=' {
                return Err("Base64 payload has misplaced padding.".to_owned());
            }
            if c1 & 0x0F != 0 {
                return Err("Base64 payload has non-canonical padding bits.".to_owned());
            }
            out.push((c0 << 2) | (c1 >> 4));
        } else {
            let c2 = decode_base64_char(b2)
                .ok_or_else(|| "Base64 payload contains an invalid character.".to_owned())?;
            if b3 == b'=' {
                if !is_last {
                    return Err("Base64 payload has misplaced padding.".to_owned());
                }
                if c2 & 0x03 != 0 {
                    return Err("Base64 payload has non-canonical padding bits.".to_owned());
                }
                out.push((c0 << 2) | (c1 >> 4));
                out.push(((c1 & 0x0F) << 4) | (c2 >> 2));
            } else {
                let c3 = decode_base64_char(b3)
                    .ok_or_else(|| "Base64 payload contains an invalid character.".to_owned())?;
                out.push((c0 << 2) | (c1 >> 4));
                out.push(((c1 & 0x0F) << 4) | (c2 >> 2));
                out.push(((c2 & 0x03) << 6) | c3);
            }
        }
    }
    Ok(out)
}

#[cfg(any(target_os = "windows", test))]
fn parse_legacy_dpapi_envelope(raw: &[u8]) -> Result<Vec<u8>, String> {
    let envelope: LegacyDpapiEnvelope = serde_json::from_slice(raw)
        .map_err(|_| "Legacy provider-secrets.json envelope is invalid.".to_owned())?;
    if !envelope.dpapi {
        return Err("Legacy provider-secrets.json does not specify dpapi=true.".to_owned());
    }
    if envelope.payload.is_empty() {
        return Err("Legacy provider-secrets.json payload is empty.".to_owned());
    }
    let blob = decode_base64_strict(&envelope.payload)?;
    if blob.len() < DPAPI_MIN_HEADER_LEN {
        return Err("Legacy provider-secrets.json DPAPI blob is too short.".to_owned());
    }
    Ok(blob)
}

#[cfg(any(target_os = "windows", test))]
fn parse_decrypted_secret_map(bytes: &[u8]) -> Result<BTreeMap<String, String>, String> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| "Decrypted legacy secret payload is not valid UTF-8.".to_owned())?;
    let raw_map: BTreeMap<String, String> = serde_json::from_str(text)
        .map_err(|_| "Decrypted legacy secret payload is not a JSON string object.".to_owned())?;
    let mut validated = BTreeMap::new();
    for (key, value) in raw_map {
        let clean_key = key.trim();
        if clean_key.is_empty() {
            return Err("Decrypted legacy secret map contains an empty key.".to_owned());
        }
        if clean_key.contains('\n') || clean_key.contains('\r') {
            return Err("Decrypted legacy secret map contains an invalid key.".to_owned());
        }
        let clean_value = value.trim();
        if clean_value.is_empty() {
            continue;
        }
        if clean_value.chars().count() > MAX_KEYCHAIN_SECRET_CHARS {
            return Err(format!(
                "A legacy secret exceeds the OS keychain limit of {MAX_KEYCHAIN_SECRET_CHARS} \
                 characters."
            ));
        }
        validated.insert(clean_key.to_owned(), clean_value.to_owned());
    }
    Ok(validated)
}

#[cfg(any(target_os = "windows", test))]
fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    use std::fmt::Write as _;

    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

#[cfg(target_os = "windows")]
fn write_migration_backup_and_marker(
    raw_legacy: &[u8],
    backup_path: &Path,
    marker_path: &Path,
    source_sha256: &str,
    migrated_count: usize,
) -> Result<(), String> {
    // Keep the backup strictly DPAPI-encrypted; never write plaintext to disk.
    crate::store::atomic_write_file(backup_path, raw_legacy)
        .map_err(|_| "Could not write encrypted legacy backup file.".to_owned())?;
    let marker = MigrationMarker {
        version: 1,
        source_sha256: source_sha256.to_owned(),
        migrated_count,
        completed_at_ms: crate::store::now_ms(),
    };
    let marker_bytes = serde_json::to_vec_pretty(&marker)
        .map_err(|_| "Could not serialize credentials migration marker.".to_owned())?;
    crate::store::atomic_write_file(marker_path, &marker_bytes)
        .map_err(|_| "Could not write credentials migration marker.".to_owned())?;
    Ok(())
}

/// Builds the canonical namespaced key for a plugin or MCP credential inside [`SecretStore`].
pub fn scoped_secret_key(scope: &str, owner_id: &str, env_var: &str) -> String {
    format!("{}:{}:{}", scope.trim(), owner_id.trim(), env_var.trim())
}

fn keychain_entry(service: &str, account: &str) -> Result<keyring::Entry, String> {
    keyring::Entry::new(service, account).map_err(|_| {
        "OS keychain is unavailable; credentials cannot be persisted and will stay in memory \
         for this session only."
            .to_owned()
    })
}

fn keychain_probe(service: &str) -> bool {
    let Ok(entry) = keyring::Entry::new(service, KEYCHAIN_INDEX_ACCOUNT) else {
        return false;
    };
    matches!(entry.get_password(), Ok(_) | Err(keyring::Error::NoEntry))
}

fn scrub_keychain_error(action: &str, err: &keyring::Error) -> String {
    let detail = err.to_string();
    let scrubbed = redact_secrets(&detail);
    format!("{action} failed: {scrubbed}")
}

impl SecretStore {
    /// Opens the secret store backed by the OS keychain for `data_dir`.
    pub fn open(data_dir: &Path) -> Self {
        Self::open_with_service(data_dir, KEYCHAIN_SERVICE, true)
    }

    fn open_with_service(data_dir: &Path, service: &str, check_legacy: bool) -> Self {
        let path = data_dir.join(SECRETS_FILE);
        let marker_path = data_dir.join(MIGRATION_MARKER_FILE);
        let legacy_dpapi_present = check_legacy && path.exists() && !marker_path.exists();
        let mut store = Self {
            path,
            service: service.to_owned(),
            keys: BTreeMap::new(),
            persisted: BTreeMap::new(),
            state: KeychainState::SessionOnly,
            legacy_dpapi_present,
            migration_warning: None,
        };
        store.reload();
        if check_legacy && store.state == KeychainState::Available && store.legacy_dpapi_present {
            store.migrate_legacy_dpapi();
        }
        store
    }

    #[cfg(test)]
    fn open_in_memory_for_test(data_dir: &Path) -> Self {
        Self {
            path: data_dir.join(SECRETS_FILE),
            service: "openagent-test-memory".to_owned(),
            keys: BTreeMap::new(),
            persisted: BTreeMap::new(),
            state: KeychainState::SessionOnly,
            legacy_dpapi_present: false,
            migration_warning: None,
        }
    }

    /// Returns `true` when the OS keychain is active for persistent storage.
    pub const fn is_keychain_active(&self) -> bool {
        matches!(self.state, KeychainState::Available)
    }

    /// Compatibility alias for callers that previously checked DPAPI state.
    pub const fn is_dpapi_active(&self) -> bool {
        self.is_keychain_active()
    }

    /// Returns a user-visible warning when secrets are session-only, legacy
    /// migration failed, or a legacy DPAPI envelope still awaits migration.
    pub fn storage_warning(&self) -> Option<String> {
        let mut warnings = Vec::new();
        if matches!(self.state, KeychainState::SessionOnly) {
            warnings.push(
                "OS keychain is unavailable; credentials are held in memory for this session \
                 only and will not persist after exit."
                    .to_owned(),
            );
        }
        if let Some(warning) = &self.migration_warning {
            warnings.push(warning.clone());
        } else if self.legacy_dpapi_present {
            #[cfg(target_os = "windows")]
            warnings.push(
                "Legacy provider-secrets.json was found and left untouched until the OS keychain \
                 is available for migration."
                    .to_owned(),
            );
            #[cfg(not(target_os = "windows"))]
            warnings.push(
                "Legacy provider-secrets.json (Windows DPAPI) was found and left untouched; \
                 automatic DPAPI migration is only supported on Windows."
                    .to_owned(),
            );
        }
        if warnings.is_empty() {
            None
        } else {
            Some(warnings.join(" "))
        }
    }

    #[cfg(target_os = "windows")]
    fn migrate_legacy_dpapi(&mut self) {
        if !matches!(self.state, KeychainState::Available) {
            return;
        }
        let Some(data_dir) = self.path.parent().map(Path::to_path_buf) else {
            return;
        };
        let marker_path = data_dir.join(MIGRATION_MARKER_FILE);
        if !self.path.exists() || marker_path.exists() {
            self.legacy_dpapi_present = false;
            return;
        }
        if let Err(err) = self.try_migrate_legacy_dpapi(&data_dir, &marker_path) {
            let scrubbed = redact_secrets(&err);
            self.migration_warning = Some(format!(
                "Legacy provider-secrets.json migration failed: {scrubbed} \
                 The legacy file was left untouched."
            ));
            self.legacy_dpapi_present = true;
        }
    }

    #[cfg(not(target_os = "windows"))]
    fn migrate_legacy_dpapi(&mut self) {
        if let Some(data_dir) = self.path.parent()
            && data_dir.join(MIGRATION_MARKER_FILE).exists()
        {
            self.legacy_dpapi_present = false;
        }
    }

    #[cfg(target_os = "windows")]
    fn try_migrate_legacy_dpapi(
        &mut self,
        data_dir: &Path,
        marker_path: &Path,
    ) -> Result<(), String> {
        let raw = std::fs::read(&self.path)
            .map_err(|_| "Could not read legacy provider-secrets.json.".to_owned())?;
        let source_sha256 = sha256_hex(&raw);
        let blob = parse_legacy_dpapi_envelope(&raw)?;
        let decrypted = openagent_sandbox_windows::dpapi_unprotect_current_user(&blob)?;
        let entries = parse_decrypted_secret_map(&decrypted)?;
        drop(decrypted);

        register_redaction_values(entries.values().map(String::as_str));

        let mut merged = self.persisted.clone();
        for (account, value) in &entries {
            merged.insert(account.clone(), value.clone());
        }

        let mut written_keys: Vec<String> = Vec::with_capacity(entries.len());
        let write_result = (|| -> Result<(), String> {
            for (account, value) in &entries {
                let entry = keychain_entry(&self.service, account)?;
                entry
                    .set_password(value)
                    .map_err(|err| scrub_keychain_error("Migrating secret to keychain", &err))?;
                written_keys.push(account.clone());
                let readback = entry
                    .get_password()
                    .map_err(|err| scrub_keychain_error("Verifying migrated secret", &err))?;
                if &readback != value {
                    return Err(
                        "Verifying migrated secret failed: read-back did not match.".to_owned()
                    );
                }
            }
            self.write_index_for(&merged)
        })();
        if let Err(err) = write_result {
            self.rollback_migrated_keys(&written_keys);
            return Err(err);
        }

        let backup_path = data_dir.join(MIGRATION_BACKUP_FILE);
        if let Err(err) = write_migration_backup_and_marker(
            &raw,
            &backup_path,
            marker_path,
            &source_sha256,
            entries.len(),
        ) {
            self.rollback_migrated_keys(&written_keys);
            return Err(err);
        }

        self.persisted = merged.clone();
        self.keys = merged;
        self.legacy_dpapi_present = false;
        if std::fs::remove_file(&self.path).is_err() {
            self.migration_warning = Some(
                "Legacy provider-secrets.json was migrated to the OS keychain, but the original \
                 encrypted file could not be removed."
                    .to_owned(),
            );
        } else {
            self.migration_warning = None;
        }
        Ok(())
    }

    #[cfg(target_os = "windows")]
    fn rollback_migrated_keys(&self, written_keys: &[String]) {
        for account in written_keys {
            let Ok(entry) = keychain_entry(&self.service, account) else {
                continue;
            };
            match self.persisted.get(account) {
                Some(previous) => {
                    let _ = entry.set_password(previous);
                }
                None => {
                    let _ = entry.delete_credential();
                }
            }
        }
        let _ = self.write_index_for(&self.persisted);
    }

    /// Reloads secrets from the OS keychain into memory.
    pub fn reload(&mut self) {
        self.keys.clear();
        self.persisted.clear();
        if !keychain_probe(&self.service) {
            self.state = KeychainState::SessionOnly;
            return;
        }
        let Ok(index_entry) = keychain_entry(&self.service, KEYCHAIN_INDEX_ACCOUNT) else {
            self.state = KeychainState::SessionOnly;
            return;
        };
        let index = match index_entry.get_password() {
            Ok(index) => index,
            Err(keyring::Error::NoEntry) => {
                self.state = KeychainState::Available;
                return;
            }
            Err(_) => {
                self.state = KeychainState::SessionOnly;
                return;
            }
        };
        let mut loaded = BTreeMap::new();
        for account in index.lines().map(str::trim).filter(|line| !line.is_empty()) {
            let Ok(entry) = keychain_entry(&self.service, account) else {
                self.state = KeychainState::SessionOnly;
                return;
            };
            match entry.get_password() {
                Ok(value) if !value.trim().is_empty() => {
                    loaded.insert(account.to_owned(), value);
                }
                Ok(_) | Err(keyring::Error::NoEntry) => {}
                Err(_) => {
                    self.state = KeychainState::SessionOnly;
                    return;
                }
            }
        }
        register_redaction_values(loaded.values().map(String::as_str));
        self.persisted = loaded.clone();
        self.keys = loaded;
        self.state = KeychainState::Available;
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
    /// matching the provider host or explicit `auth_mode` / `provider_preset`.
    pub fn get_key(&self, provider_id: &str, base_url: &str) -> Option<String> {
        if let Some(stored) = self.keys.get(provider_id)
            && !stored.trim().is_empty()
        {
            return Some(stored.clone());
        }
        env_fallback_for_url(base_url)
    }

    /// Returns the resolved credential and its source for a specific provider target.
    ///
    /// Uses `BIFROST_VIRTUAL_KEY` only when `auth_mode == AuthHeaderMode::BifrostVirtualKey`,
    /// `provider_preset == Some("Bifrost Local")`, or the host explicitly names `bifrost`.
    /// Never leaks unrelated provider keys to custom endpoints.
    pub fn get_key_for_target(
        &self,
        provider_id: &str,
        base_url: &str,
        auth_mode: openagent_protocol::AuthHeaderMode,
        provider_preset: Option<&str>,
    ) -> Option<(String, openagent_protocol::CredentialSource)> {
        if let Some(stored) = self.keys.get(provider_id)
            && !stored.trim().is_empty()
        {
            let source = if self.state == KeychainState::Available {
                openagent_protocol::CredentialSource::Keychain
            } else {
                openagent_protocol::CredentialSource::SessionMemory
            };
            return Some((stored.clone(), source));
        }
        env_fallback_for_target(base_url, auth_mode, provider_preset).map(|(value, var_name)| {
            (
                value,
                openagent_protocol::CredentialSource::Env {
                    var_name: var_name.to_owned(),
                },
            )
        })
    }

    /// Returns the secret-free credential source label for a provider target.
    pub fn credential_source_for_target(
        &self,
        provider_id: &str,
        base_url: &str,
        auth_mode: openagent_protocol::AuthHeaderMode,
        provider_preset: Option<&str>,
    ) -> openagent_protocol::CredentialSource {
        self.get_key_for_target(provider_id, base_url, auth_mode, provider_preset)
            .map_or(openagent_protocol::CredentialSource::None, |(_, src)| src)
    }

    /// Returns a masked key string for a provider target without exposing raw secrets.
    pub fn masked_key_for_target(
        &self,
        provider_id: &str,
        base_url: &str,
        auth_mode: openagent_protocol::AuthHeaderMode,
        provider_preset: Option<&str>,
    ) -> Option<String> {
        self.get_key_for_target(provider_id, base_url, auth_mode, provider_preset)
            .map(|(k, _)| mask_secret(&k))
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

    fn restore_persisted_snapshot(&mut self) {
        let union: BTreeSet<String> = self
            .persisted
            .keys()
            .chain(self.keys.keys())
            .cloned()
            .collect();
        for account in union {
            let Ok(entry) = keychain_entry(&self.service, &account) else {
                continue;
            };
            match self.persisted.get(&account) {
                Some(value) => {
                    let _ = entry.set_password(value);
                }
                None => {
                    let _ = entry.delete_credential();
                }
            }
        }
        let _ = self.write_index_for(&self.persisted);
    }

    fn write_index_for(&self, keys: &BTreeMap<String, String>) -> Result<(), String> {
        let entry = keychain_entry(&self.service, KEYCHAIN_INDEX_ACCOUNT)?;
        if keys.is_empty() {
            match entry.delete_credential() {
                Ok(()) | Err(keyring::Error::NoEntry) => return Ok(()),
                Err(err) => return Err(scrub_keychain_error("Deleting keychain index", &err)),
            }
        }
        let index = keys.keys().cloned().collect::<Vec<_>>().join("\n");
        entry
            .set_password(&index)
            .map_err(|err| scrub_keychain_error("Updating keychain index", &err))?;
        let readback = entry
            .get_password()
            .map_err(|err| scrub_keychain_error("Verifying keychain index", &err))?;
        if readback != index {
            return Err(
                "Verifying keychain index failed: the stored index did not match.".to_owned(),
            );
        }
        Ok(())
    }

    fn persist(&mut self) -> Result<(), String> {
        if !matches!(self.state, KeychainState::Available) {
            return Err(
                "OS keychain is unavailable; secret kept in memory for this session only and \
                 not persisted."
                    .to_owned(),
            );
        }
        for (account, value) in &self.keys {
            if account.trim().is_empty() {
                return Err("Cannot persist a secret with an empty account name.".to_owned());
            }
            if value.chars().count() > MAX_KEYCHAIN_SECRET_CHARS {
                return Err(format!(
                    "Secret for {account} exceeds the OS keychain limit of \
                     {MAX_KEYCHAIN_SECRET_CHARS} characters and was not persisted; it remains \
                     available for this session only."
                ));
            }
        }
        let result = (|| -> Result<(), String> {
            for (account, value) in &self.keys {
                let entry = keychain_entry(&self.service, account)?;
                entry
                    .set_password(value)
                    .map_err(|err| scrub_keychain_error("Saving secret to keychain", &err))?;
                let readback = entry
                    .get_password()
                    .map_err(|err| scrub_keychain_error("Verifying keychain secret", &err))?;
                if &readback != value {
                    return Err(
                        "Verifying keychain secret failed: read-back did not match.".to_owned()
                    );
                }
            }
            // Remove credentials that were previously indexed but are now gone.
            for account in self.persisted.keys() {
                if self.keys.contains_key(account) {
                    continue;
                }
                let entry = keychain_entry(&self.service, account)?;
                match entry.delete_credential() {
                    Ok(()) | Err(keyring::Error::NoEntry) => {}
                    Err(err) => {
                        return Err(scrub_keychain_error("Removing secret from keychain", &err));
                    }
                }
            }
            self.write_index_for(&self.keys)
        })();
        match result {
            Ok(()) => {
                self.persisted = self.keys.clone();
                Ok(())
            }
            Err(err) => {
                self.restore_persisted_snapshot();
                Err(err)
            }
        }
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
    let out = redact_bearer_tokens(&out);
    redact_auth_headers_and_query_keys(&out)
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

/// Header names whose bearer-style token values are scrubbed from logs and
/// errors even when the value is not a registered secret.
const AUTH_HEADER_NAMES: &[&str] = &["x-bf-vk", "x-api-key", "x-goog-api-key"];

/// Redacts `Authorization: Bearer`, `x-bf-vk`, `x-api-key`,
/// `x-goog-api-key` header values and Gemini `?key=` / `&key=` query
/// parameter values from `text` even for unregistered values.
fn redact_auth_headers_and_query_keys(text: &str) -> String {
    let mut out = text.to_owned();
    let mut lower = out.to_lowercase();

    for name in AUTH_HEADER_NAMES {
        let name_lower = name.to_lowercase();
        let mut cursor = 0usize;
        while cursor < lower.len() {
            let Some(rel) = lower
                .get(cursor..)
                .and_then(|s| s.find(name_lower.as_str()))
            else {
                break;
            };
            let start = cursor + rel;
            let after_name = start + name.len();
            let Some(colon_rel) = lower.get(after_name..).and_then(|s| s.find(':')) else {
                cursor = after_name;
                continue;
            };
            let colon_abs = after_name + colon_rel;
            let value_start = colon_abs + 1;
            let tail = out.get(value_start..).unwrap_or("");
            let ws_len = tail.len() - tail.trim_start().len();
            let token_start = value_start + ws_len;
            let token_tail = out.get(token_start..).unwrap_or("");
            let tok_chars = token_tail
                .chars()
                .take_while(|c| {
                    c.is_ascii_alphanumeric() || matches!(*c, '-' | '_' | '.' | '+' | '/' | '=')
                })
                .count();
            if tok_chars < 6 {
                cursor = token_start;
                continue;
            }
            let tok_bytes: usize = token_tail
                .chars()
                .take_while(|c| {
                    c.is_ascii_alphanumeric() || matches!(*c, '-' | '_' | '.' | '+' | '/' | '=')
                })
                .map(char::len_utf8)
                .sum();
            let end = token_start + tok_bytes;
            out.replace_range(token_start..end, "[REDACTED]");
            lower.replace_range(token_start..end, "[redacted]");
            cursor = token_start + "[REDACTED]".len();
        }
    }

    // Scrub Gemini `?key=` and `&key=` query parameter values.
    let key_marker = "key=";
    let key_marker_lower = key_marker.to_lowercase();
    let mut cursor = 0usize;
    while cursor < lower.len() {
        let Some(rel) = lower
            .get(cursor..)
            .and_then(|s| s.find(key_marker_lower.as_str()))
        else {
            break;
        };
        let key_start = cursor + rel;
        if key_start > 0 {
            let prev = lower.get(key_start - 1..key_start);
            if prev != Some("?") && prev != Some("&") {
                cursor = key_start + key_marker.len();
                continue;
            }
        }
        let value_start = key_start + key_marker.len();
        let tail = out.get(value_start..).unwrap_or("");
        let tok_chars = tail
            .chars()
            .take_while(|c| {
                c.is_ascii_alphanumeric() || matches!(*c, '-' | '_' | '.' | '+' | '/' | '=')
            })
            .count();
        if tok_chars < 6 {
            cursor = value_start;
            continue;
        }
        let tok_bytes: usize = tail
            .chars()
            .take_while(|c| {
                c.is_ascii_alphanumeric() || matches!(*c, '-' | '_' | '.' | '+' | '/' | '=')
            })
            .map(char::len_utf8)
            .sum();
        let end = value_start + tok_bytes;
        out.replace_range(value_start..end, "[REDACTED]");
        lower.replace_range(value_start..end, "[redacted]");
        cursor = value_start + "[REDACTED]".len();
    }

    out
}

fn env_fallback_for_url(base_url: &str) -> Option<String> {
    env_fallback_for_target(base_url, openagent_protocol::AuthHeaderMode::Bearer, None)
        .map(|(val, _)| val)
}

fn env_fallback_for_target(
    base_url: &str,
    auth_mode: openagent_protocol::AuthHeaderMode,
    provider_preset: Option<&str>,
) -> Option<(String, &'static str)> {
    let lower = base_url.to_lowercase();
    let is_explicit_bifrost = auth_mode == openagent_protocol::AuthHeaderMode::BifrostVirtualKey
        || provider_preset.is_some_and(|p| p.trim().eq_ignore_ascii_case("bifrost local"))
        || lower.contains("bifrost");
    let candidates: &[&str] = if is_explicit_bifrost {
        &["BIFROST_VIRTUAL_KEY"]
    } else if lower.contains("api.openai.com") {
        &["OPENAI_API_KEY"]
    } else if lower.contains("api.anthropic.com") {
        &["ANTHROPIC_API_KEY"]
    } else if lower.contains("generativelanguage.googleapis.com") {
        &["GEMINI_API_KEY"]
    } else if lower.contains("openrouter.ai") {
        &["OPENROUTER_API_KEY"]
    } else if lower.contains("api.deepseek.com") {
        &["DEEPSEEK_API_KEY"]
    } else {
        // Never leak OpenAI / OpenRouter / Bifrost keys to unrelated custom or
        // local URLs.
        &[]
    };
    for name in candidates {
        if let Some(trimmed) = lookup_env_or_dev_dotenv(name) {
            register_redaction_value(&trimmed);
            return Some((trimmed, name));
        }
    }
    None
}

/// Parses simple `KEY=VALUE` lines from a `.env` file body.
///
/// Ignores blank lines, `#` comments, strips optional matching quotes, and
/// skips malformed lines without panicking.
pub fn parse_dotenv_entries(content: &str) -> Vec<(String, String)> {
    let mut entries = Vec::new();
    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line.strip_prefix("export ").map_or(line, str::trim);
        let Some((key, val)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        if key.is_empty() || !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            continue;
        }
        let raw_val = val.trim();
        let unquoted = if (raw_val.starts_with('"') && raw_val.ends_with('"') && raw_val.len() >= 2)
            || (raw_val.starts_with('\'') && raw_val.ends_with('\'') && raw_val.len() >= 2)
        {
            &raw_val[1..raw_val.len() - 1]
        } else {
            raw_val
        };
        entries.push((key.to_owned(), unquoted.to_owned()));
    }
    entries
}

/// Returns the explicit dev `.env` path (`OPENAGENT_ENV_FILE` if set, otherwise
/// `app_config_dir.join(".env")`). Never resolves against a user workspace.
pub fn dev_env_file_path(app_config_dir: &Path) -> PathBuf {
    if let Ok(explicit) = std::env::var("OPENAGENT_ENV_FILE") {
        let trimmed = explicit.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    app_config_dir.join(".env")
}

/// Loads variables from the explicit application config `.env` file **in debug
/// (development) builds only**.
///
/// - Never reads from the selected workspace directory.
/// - Never overrides already-exported process environment variables.
/// - Registers loaded credential-like values in the runtime redaction registry.
/// - Release builds compile this function as a strict no-op returning `None`.
#[cfg(debug_assertions)]
pub fn load_dev_env_file(app_config_dir: &Path) -> Option<PathBuf> {
    let path = dev_env_file_path(app_config_dir);
    let content = std::fs::read_to_string(&path).ok()?;
    for (key, value) in parse_dotenv_entries(&content) {
        if std::env::var_os(&key).is_some() || value.is_empty() {
            continue;
        }
        let upper = key.to_ascii_uppercase();
        if upper.contains("KEY") || upper.contains("TOKEN") || upper.contains("SECRET") {
            register_redaction_value(&value);
        }
        // SAFETY NOTE: `unsafe_code = "forbid"` applies in this crate. Instead
        // of calling `std::env::set_var` (unsafe in Rust 2024), store loaded
        // dev `.env` entries in a process-local `OnceLock<Mutex<BTreeMap<...>>>`
        // consulted by `env_fallback_for_target`!
        dev_env_cache()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(key, value);
    }
    Some(path)
}

/// Release-build no-op: automatic `.env` loading is disabled in release builds.
#[cfg(not(debug_assertions))]
pub fn load_dev_env_file(_app_config_dir: &Path) -> Option<PathBuf> {
    None
}

#[cfg(debug_assertions)]
fn dev_env_cache() -> &'static std::sync::Mutex<BTreeMap<String, String>> {
    static CACHE: std::sync::OnceLock<std::sync::Mutex<BTreeMap<String, String>>> =
        std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new(BTreeMap::new()))
}

#[cfg(debug_assertions)]
fn lookup_env_or_dev_dotenv(name: &str) -> Option<String> {
    if let Ok(val) = std::env::var(name) {
        let trimmed = val.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_owned());
        }
    }
    let cache = dev_env_cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    cache
        .get(name)
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

#[cfg(not(debug_assertions))]
fn lookup_env_or_dev_dotenv(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::new_id;

    fn memory_store_for_tests(dir: &std::path::Path) -> SecretStore {
        SecretStore::open_in_memory_for_test(dir)
    }

    #[test]
    fn parses_dotenv_and_isolates_bifrost_key_to_explicit_targets() {
        let parsed = parse_dotenv_entries(
            "# comment\nexport BIFROST_VIRTUAL_KEY=\"bf-test-secret-12345\"\nEMPTY=\nOPENAI_API_KEY='sk-proj-abc123456'\nBAD LINE\n",
        );
        assert_eq!(
            parsed,
            vec![
                (
                    "BIFROST_VIRTUAL_KEY".to_owned(),
                    "bf-test-secret-12345".to_owned()
                ),
                ("EMPTY".to_owned(), String::new()),
                ("OPENAI_API_KEY".to_owned(), "sk-proj-abc123456".to_owned()),
            ]
        );
        // Unknown custom URL with Bearer auth must never match env fallback.
        assert!(
            env_fallback_for_target(
                "http://127.0.0.1:9999/v1",
                openagent_protocol::AuthHeaderMode::Bearer,
                None
            )
            .is_none()
        );
    }

    #[test]
    fn secret_store_debug_never_prints_values() {
        let dir = std::env::temp_dir().join(format!("openagent-sec-dbg-{}", new_id("sec")));
        let mut store = memory_store_for_tests(&dir);
        store.keys.insert(
            "plugin:github:GITHUB_TOKEN".to_owned(),
            "ghp_superSecretValue12345".to_owned(),
        );
        let dbg = format!("{store:?}");
        assert!(!dbg.contains("ghp_superSecretValue12345"));
        assert!(dbg.contains("key_count: 1"));
    }

    #[test]
    fn session_only_store_reports_warning_and_refuses_persistence() {
        let dir = std::env::temp_dir().join(format!("openagent-sec-warn-{}", new_id("sec")));
        let mut store = memory_store_for_tests(&dir);
        assert!(!store.is_keychain_active());
        let warning = store.storage_warning().unwrap_or_default();
        assert!(warning.contains("keychain is unavailable"));
        assert!(
            store
                .set_scoped_secret("plugin", "p", "TOKEN", "ghp_memSecret123456")
                .is_err()
        );
        // The secret stays usable for this session only.
        assert_eq!(
            store.get_scoped_secret("plugin", "p", "TOKEN").as_deref(),
            Some("ghp_memSecret123456")
        );
        assert!(!dir.join(SECRETS_FILE).exists());
    }

    #[test]
    fn legacy_dpapi_file_is_preserved_and_reported() -> Result<(), String> {
        let dir = std::env::temp_dir().join(format!("openagent-sec-legacy-{}", new_id("sec")));
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let legacy = dir.join(SECRETS_FILE);
        let bytes = br#"{"dpapi":true,"payload":"AAAA"}"#;
        std::fs::write(&legacy, bytes).map_err(|e| e.to_string())?;
        let store = SecretStore::open_with_service(
            &dir,
            &format!("openagent-test-{}", new_id("svc")),
            true,
        );
        let warning = store.storage_warning().unwrap_or_default();
        assert!(warning.contains("Legacy provider-secrets.json"));
        assert_eq!(std::fs::read(&legacy).map_err(|e| e.to_string())?, bytes);
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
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
        let mut store = memory_store_for_tests(std::path::Path::new("unused"));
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
    fn scoped_secret_crud_and_keychain_atomic_roundtrip() -> Result<(), String> {
        let dir = std::env::temp_dir().join(format!("openagent-sec-rt-{}", new_id("sec")));
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let service = format!("openagent-test-{}", new_id("svc"));
        let mut store = SecretStore::open_with_service(&dir, &service, false);

        if store.is_keychain_active() {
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

            // No plaintext file is written and no .tmp files are left behind.
            assert!(!dir.join(SECRETS_FILE).exists());
            for entry in std::fs::read_dir(&dir)
                .map_err(|e| e.to_string())?
                .flatten()
            {
                assert!(!entry.file_name().to_string_lossy().ends_with(".tmp"));
            }

            let reopened = SecretStore::open_with_service(&dir, &service, false);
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
            let after_cleanup = SecretStore::open_with_service(&dir, &service, false);
            assert_eq!(
                after_cleanup.get_scoped_secret("plugin", "github", "GITHUB_TOKEN"),
                None
            );
        } else {
            eprintln!("SKIP keychain roundtrip: OS keychain backend unavailable");
            let err = store
                .set_scoped_secret("plugin", "github", "GITHUB_TOKEN", "ghp_memOnly123456")
                .err()
                .unwrap_or_default();
            assert!(err.contains("unavailable"));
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

    #[test]
    fn decode_base64_strict_accepts_valid_and_padded_inputs() -> Result<(), String> {
        assert_eq!(decode_base64_strict("AAAA")?, vec![0, 0, 0]);
        assert_eq!(decode_base64_strict("TWFu")?, b"Man");
        assert_eq!(decode_base64_strict("TWE=")?, b"Ma");
        assert_eq!(decode_base64_strict("TQ==")?, b"M");
        assert_eq!(decode_base64_strict("TWFuTQ==")?, b"ManM");
        assert_eq!(decode_base64_strict("+/8=")?, vec![0xFB, 0xFF]);
        Ok(())
    }

    #[test]
    fn decode_base64_strict_rejects_invalid_whitespace_and_padding() {
        let invalid_inputs = [
            "", "A", "AAA", "AA AA", "AAAA\n", " AAAA", "\tAAAA", "AA!A", "AA-A", "AA_A", "A=AA",
            "====", "AA==AAAA", "AB==", "TWF=",
        ];
        for input in invalid_inputs {
            assert!(
                decode_base64_strict(input).is_err(),
                "expected rejection for base64 input: {input:?}"
            );
        }
    }

    #[test]
    fn legacy_envelope_validation_rejects_malformed_envelopes() -> Result<(), String> {
        // Valid 24-byte payload ("AAAAAAAAAAAAAAAAAAAAAAAA" = 18 bytes; 32 chars = 24 bytes).
        let valid = br#"{"dpapi":true,"payload":"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"}"#;
        let decoded = parse_legacy_dpapi_envelope(valid)?;
        assert_eq!(decoded.len(), 24);

        let cases: &[&[u8]] = &[
            br#"{"dpapi":false,"payload":"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"}"#,
            br#"{"payload":"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"}"#,
            br#"{"dpapi":true}"#,
            br#"{"dpapi":true,"payload":""}"#,
            br#"{"dpapi":true,"payload":"not valid base64!"}"#,
            br#"{"dpapi":true,"payload":"AAAA"}"#,
            br#"{"dpapi":true,"payload":"AAAAAAAAAAAAAAAAAAAAAAAA"}"#,
            br"not-json-SENTINEL_RAW_INPUT",
        ];
        for raw in cases {
            let err = parse_legacy_dpapi_envelope(raw).err().unwrap_or_default();
            assert!(!err.is_empty(), "expected error for invalid envelope");
            assert!(
                !err.contains("SENTINEL_RAW_INPUT"),
                "error leaked raw input: {err}"
            );
        }
        Ok(())
    }

    #[test]
    fn decrypted_secret_map_validation_enforces_schema_and_limits() -> Result<(), String> {
        let valid = br#"{"openai":"sk-test1234567890","empty":"   ","plugin:p:K":"val"}"#;
        let parsed = parse_decrypted_secret_map(valid)?;
        assert_eq!(parsed.len(), 2);
        assert_eq!(
            parsed.get("openai").map(String::as_str),
            Some("sk-test1234567890")
        );
        assert!(!parsed.contains_key("empty"));

        assert!(parse_decrypted_secret_map(&[0xFF, 0xFE]).is_err());
        assert!(parse_decrypted_secret_map(br#"["not","an","object"]"#).is_err());
        assert!(parse_decrypted_secret_map(br#"{"  ":"val"}"#).is_err());
        assert!(parse_decrypted_secret_map(br#"{"bad\nkey":"val"}"#).is_err());

        let oversize_val = "x".repeat(MAX_KEYCHAIN_SECRET_CHARS + 1);
        let oversize_json = serde_json::json!({ "openai": oversize_val }).to_string();
        let err = parse_decrypted_secret_map(oversize_json.as_bytes())
            .err()
            .unwrap_or_default();
        assert!(err.contains("limit"));
        assert!(!err.contains(&oversize_val));
        Ok(())
    }

    #[test]
    fn migration_marker_prevents_rerunning_legacy_migration() -> Result<(), String> {
        let dir = std::env::temp_dir().join(format!("openagent-sec-marker-{}", new_id("sec")));
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let legacy = dir.join(SECRETS_FILE);
        let marker = dir.join(MIGRATION_MARKER_FILE);
        let legacy_bytes = br#"{"dpapi":false,"payload":"AAAA"}"#;
        let marker_bytes = serde_json::to_vec(&MigrationMarker {
            version: 1,
            source_sha256: sha256_hex(legacy_bytes),
            migrated_count: 0,
            completed_at_ms: 1,
        })
        .map_err(|e| e.to_string())?;
        std::fs::write(&legacy, legacy_bytes).map_err(|e| e.to_string())?;
        std::fs::write(&marker, &marker_bytes).map_err(|e| e.to_string())?;

        let store = SecretStore::open_with_service(
            &dir,
            &format!("openagent-test-{}", new_id("svc")),
            true,
        );
        assert!(!store.legacy_dpapi_present);
        assert!(store.migration_warning.is_none());
        if store.is_keychain_active() {
            assert!(store.storage_warning().is_none());
        }
        assert_eq!(
            std::fs::read(&legacy).map_err(|e| e.to_string())?,
            legacy_bytes
        );
        assert_eq!(
            std::fs::read(&marker).map_err(|e| e.to_string())?,
            marker_bytes
        );
        assert!(!dir.join(MIGRATION_BACKUP_FILE).exists());
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn failed_migration_preserves_legacy_file_and_never_leaks_bytes() -> Result<(), String> {
        let dir = std::env::temp_dir().join(format!("openagent-sec-failmig-{}", new_id("sec")));
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let legacy = dir.join(SECRETS_FILE);
        // Base64 of "SENTINEL_BAD_DPAPI_HEADER_2026!!" (32 bytes, wrong DPAPI header).
        let sentinel_plain = "SENTINEL_BAD_DPAPI_HEADER_2026!!";
        let sentinel_b64 = "U0VOVElORUxfQkFEX0RQQVBJX0hFQURFUl8yMDI2ISE=";
        assert_eq!(
            decode_base64_strict(sentinel_b64)?,
            sentinel_plain.as_bytes()
        );
        let legacy_bytes = format!(r#"{{"dpapi":true,"payload":"{sentinel_b64}"}}"#);
        std::fs::write(&legacy, legacy_bytes.as_bytes()).map_err(|e| e.to_string())?;

        let store = SecretStore::open_with_service(
            &dir,
            &format!("openagent-test-{}", new_id("svc")),
            true,
        );
        let warning = store.storage_warning().unwrap_or_default();
        assert!(warning.contains("Legacy provider-secrets.json"));
        assert!(!warning.contains(sentinel_plain));
        assert!(!warning.contains(sentinel_b64));
        assert_eq!(
            std::fs::read(&legacy).map_err(|e| e.to_string())?,
            legacy_bytes.as_bytes()
        );
        assert!(!dir.join(MIGRATION_BACKUP_FILE).exists());
        assert!(!dir.join(MIGRATION_MARKER_FILE).exists());
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }
}
