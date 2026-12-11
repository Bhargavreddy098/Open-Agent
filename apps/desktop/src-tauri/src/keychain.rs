use std::collections::HashMap;
use std::sync::RwLock;

use serde::{Deserialize, Serialize};

use crate::error::{TypedError, TypedErrorCode};

const KEYRING_SERVICE: &str = "dev.openagent.desktop";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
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

pub trait SecretStore: Send + Sync {
    fn get(&self, provider_id: &str) -> Result<Option<VaultSecretPayload>, TypedError>;
    fn set(&self, provider_id: &str, payload: &VaultSecretPayload) -> Result<(), TypedError>;
    fn delete(&self, provider_id: &str) -> Result<(), TypedError>;
}

fn account_key(provider_id: &str) -> String {
    format!("provider:{provider_id}")
}

#[derive(Debug, Default)]
pub struct OsKeyringSecretStore;

impl OsKeyringSecretStore {
    pub fn new() -> Self {
        Self
    }
}

impl SecretStore for OsKeyringSecretStore {
    fn get(&self, provider_id: &str) -> Result<Option<VaultSecretPayload>, TypedError> {
        let entry =
            keyring::Entry::new(KEYRING_SERVICE, &account_key(provider_id)).map_err(|err| {
                TypedError::new(
                    TypedErrorCode::KeychainError,
                    format!("Failed to initialize OS keyring entry: {err}"),
                )
            })?;

        match entry.get_password() {
            Ok(raw) => {
                let decoded: VaultSecretPayload = serde_json::from_str(&raw).map_err(|err| {
                    TypedError::new(
                        TypedErrorCode::KeychainError,
                        format!("Failed to parse stored OS keyring payload: {err}"),
                    )
                })?;
                Ok(Some(decoded))
            }
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(err) => Err(TypedError::new(
                TypedErrorCode::KeychainError,
                format!("Failed reading credential from OS keyring: {err}"),
            )),
        }
    }

    fn set(&self, provider_id: &str, payload: &VaultSecretPayload) -> Result<(), TypedError> {
        let entry =
            keyring::Entry::new(KEYRING_SERVICE, &account_key(provider_id)).map_err(|err| {
                TypedError::new(
                    TypedErrorCode::KeychainError,
                    format!("Failed to initialize OS keyring entry: {err}"),
                )
            })?;
        let serialized = serde_json::to_string(payload).map_err(|err| {
            TypedError::new(
                TypedErrorCode::KeychainError,
                format!("Failed to serialize credential payload: {err}"),
            )
        })?;

        entry.set_password(&serialized).map_err(|err| {
            TypedError::new(
                TypedErrorCode::KeychainError,
                format!("Failed saving credential in OS keyring: {err}"),
            )
        })
    }

    fn delete(&self, provider_id: &str) -> Result<(), TypedError> {
        let entry =
            keyring::Entry::new(KEYRING_SERVICE, &account_key(provider_id)).map_err(|err| {
                TypedError::new(
                    TypedErrorCode::KeychainError,
                    format!("Failed to initialize OS keyring entry: {err}"),
                )
            })?;

        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(err) => Err(TypedError::new(
                TypedErrorCode::KeychainError,
                format!("Failed deleting credential from OS keyring: {err}"),
            )),
        }
    }
}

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
