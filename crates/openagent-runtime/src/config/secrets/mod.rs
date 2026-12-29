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

/// Minimum exact secret length scrubbed by general log helpers (`redact_with_values`
/// and `redact_for_log`).
///
/// Credentials shorter than 6 characters are skipped in general logs to avoid corrupting
/// ordinary prose, but are tracked separately and enforced by the final outbound wire
/// gate (`protect_outbound_text` with `protect_crypto_meta = true`).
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

mod env;
mod keychain;
mod legacy;
mod protect;
mod redact;
mod scoped;
mod store;

use env::{env_fallback_for_target, env_fallback_for_url};
use keychain::{KeychainState, keychain_entry, keychain_probe, scrub_keychain_error};
#[cfg(windows)]
use legacy::{
    parse_decrypted_secret_map, parse_legacy_dpapi_envelope, sha256_hex,
    write_migration_backup_and_marker,
};

pub use env::{dev_env_file_path, load_dev_env_file, parse_dotenv_entries};
pub use keychain::scoped_secret_key;
pub use protect::{SecretProtectionOutcome, protect_outbound_text, scrub_text_with_registry};
pub use redact::{mask_secret, redact_secrets, redact_with_values};

#[cfg(test)]
use legacy::{MigrationMarker, decode_base64_strict};
#[cfg(test)]
mod tests;

/// Manages per-provider and scoped plugin/MCP credentials in the OS keychain.
pub struct SecretStore {
    path: PathBuf,
    pub(super) service: String,
    pub(super) keys: BTreeMap<String, String>,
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
