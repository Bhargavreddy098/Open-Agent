//! OS keychain access for provider credentials.
//!
//! The service name and account layout are identical to the legacy Tauri shell,
//! so credentials stored before the native migration stay readable.

use std::collections::HashMap;
use std::fmt;
use std::sync::RwLock;

use serde::{Deserialize, Serialize};

use crate::contracts::{TypedError, TypedErrorCode};

/// Keychain service shared with the legacy desktop shell. Never rename it.
pub const KEYRING_SERVICE: &str = "dev.openagent.desktop";

/// Account name under which a provider's credentials are stored.
pub fn account_key(provider_id: &str) -> String {
    format!("provider:{provider_id}")
}

/// Credential bundle persisted as JSON in one keychain entry.
///
/// `Debug` is implemented by hand: the derived version would print live API
/// keys and OAuth tokens into any log that formats the value.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VaultSecretPayload {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_type: Option<String>,
}

impl fmt::Debug for VaultSecretPayload {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VaultSecretPayload")
            .field("api_key", &presence(&self.api_key))
            .field("access_token", &presence(&self.access_token))
            .field("refresh_token", &presence(&self.refresh_token))
            .field("expires_at", &self.expires_at)
            .field("token_type", &self.token_type)
            .finish()
    }
}

fn presence(value: &Option<String>) -> &'static str {
    if value.is_some() { "set" } else { "unset" }
}

/// Storage seam so tests and previews never touch the real keychain.
pub trait SecretStore: Send + Sync {
    fn get(&self, provider_id: &str) -> Result<Option<VaultSecretPayload>, TypedError>;
    fn set(&self, provider_id: &str, payload: &VaultSecretPayload) -> Result<(), TypedError>;
    fn delete(&self, provider_id: &str) -> Result<(), TypedError>;
}

/// Windows Credential Manager / macOS Keychain / Secret Service implementation.
#[derive(Debug, Default)]
pub struct OsKeyringSecretStore;

impl OsKeyringSecretStore {
    pub fn new() -> Self {
        Self
    }

    fn entry(provider_id: &str) -> Result<keyring::Entry, TypedError> {
        keyring::Entry::new(KEYRING_SERVICE, &account_key(provider_id)).map_err(|error| {
            TypedError::new(
                TypedErrorCode::KeychainError,
                format!("Failed to initialize OS keyring entry: {error}"),
            )
        })
    }
}

impl SecretStore for OsKeyringSecretStore {
    fn get(&self, provider_id: &str) -> Result<Option<VaultSecretPayload>, TypedError> {
        let entry = Self::entry(provider_id)?;

        match entry.get_password() {
            Ok(raw) => {
                let decoded: VaultSecretPayload = serde_json::from_str(&raw).map_err(|error| {
                    TypedError::new(
                        TypedErrorCode::KeychainError,
                        format!("Failed to parse stored OS keyring payload: {error}"),
                    )
                })?;
                Ok(Some(decoded))
            }
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(error) => Err(TypedError::new(
                TypedErrorCode::KeychainError,
                format!("Failed reading credential from OS keyring: {error}"),
            )),
        }
    }

    fn set(&self, provider_id: &str, payload: &VaultSecretPayload) -> Result<(), TypedError> {
        let entry = Self::entry(provider_id)?;
        let serialized = serde_json::to_string(payload).map_err(|error| {
            TypedError::new(
                TypedErrorCode::KeychainError,
                format!("Failed to serialize credential payload: {error}"),
            )
        })?;

        entry.set_password(&serialized).map_err(|error| {
            TypedError::new(
                TypedErrorCode::KeychainError,
                format!("Failed saving credential in OS keyring: {error}"),
            )
        })
    }

    fn delete(&self, provider_id: &str) -> Result<(), TypedError> {
        let entry = Self::entry(provider_id)?;

        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(error) => Err(TypedError::new(
                TypedErrorCode::KeychainError,
                format!("Failed deleting credential from OS keyring: {error}"),
            )),
        }
    }
}

/// Process-local store used by tests and by a vault that must not persist.
#[derive(Debug, Default)]
pub struct InMemorySecretStore {
    entries: RwLock<HashMap<String, VaultSecretPayload>>,
}

impl InMemorySecretStore {
    pub fn new() -> Self {
        Self::default()
    }
}

impl SecretStore for InMemorySecretStore {
    fn get(&self, provider_id: &str) -> Result<Option<VaultSecretPayload>, TypedError> {
        let guard = self.entries.read().map_err(|_| {
            TypedError::new(
                TypedErrorCode::LockPoisoned,
                "In-memory secret store read lock poisoned",
            )
        })?;
        Ok(guard.get(&account_key(provider_id)).cloned())
    }

    fn set(&self, provider_id: &str, payload: &VaultSecretPayload) -> Result<(), TypedError> {
        let mut guard = self.entries.write().map_err(|_| {
            TypedError::new(
                TypedErrorCode::LockPoisoned,
                "In-memory secret store write lock poisoned",
            )
        })?;
        guard.insert(account_key(provider_id), payload.clone());
        Ok(())
    }

    fn delete(&self, provider_id: &str) -> Result<(), TypedError> {
        let mut guard = self.entries.write().map_err(|_| {
            TypedError::new(
                TypedErrorCode::LockPoisoned,
                "In-memory secret store write lock poisoned",
            )
        })?;
        guard.remove(&account_key(provider_id));
        Ok(())
    }
}
