//! Persistent managed-gateway identity, credentials, and dedicated data paths.
//!
//! Encryption keys and management credentials are persisted in the OS keychain
//! before Bifrost initializes encrypted storage. A missing key never causes a
//! silent regeneration when encrypted data already exists.

use std::collections::HashMap;
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::RwLock;

use serde::{Deserialize, Serialize};

use crate::contracts::{TypedError, TypedErrorCode};
use crate::platform::gateway::GatewaySecret;
use crate::platform::gateway::artifact::GatewayArtifactManifest;
use crate::platform::secrets::keychain::KEYRING_SERVICE;
use crate::platform::secrets::token::generate_session_token;

const IDENTITY_FILE: &str = "identity.json";
const IDENTITY_FORMAT: &str = "openagent-managed-gateway";
const IDENTITY_SCHEMA_VERSION: u32 = 1;
const CONFIG_FILE: &str = "config.json";
const PRICING_FILE: &str = "pricing.json";
const MODEL_PARAMETERS_FILE: &str = "model-parameters.json";
const ENV_OPENAGENT_DATA_DIR: &str = "OPENAGENT_DATA_DIR";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManagedGatewayPaths {
    pub gateway_root: PathBuf,
    pub data_dir: PathBuf,
    pub identity_file: PathBuf,
    pub config_file: PathBuf,
}

impl ManagedGatewayPaths {
    pub fn from_base(base_root: &Path, manifest: &GatewayArtifactManifest) -> Self {
        let data_dir = base_root.join(&manifest.data.directory);
        let gateway_root = data_dir
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| base_root.to_path_buf());
        Self {
            identity_file: gateway_root.join(IDENTITY_FILE),
            config_file: data_dir.join(CONFIG_FILE),
            gateway_root,
            data_dir,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GatewayIdentity {
    pub schema_version: u32,
    pub format: String,
    pub gateway_id: String,
}

impl GatewayIdentity {
    pub fn is_valid(&self) -> bool {
        self.schema_version == IDENTITY_SCHEMA_VERSION
            && self.format == IDENTITY_FORMAT
            && self.gateway_id.len() == 32
            && self
                .gateway_id
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct GatewayCredentials {
    pub(crate) management_username: GatewaySecret,
    pub(crate) management_password: GatewaySecret,
    pub(crate) encryption_key: GatewaySecret,
}

impl fmt::Debug for GatewayCredentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GatewayCredentials")
            .field("management_username", &self.management_username)
            .field("management_password", &self.management_password)
            .field("encryption_key", &self.encryption_key)
            .finish()
    }
}

#[derive(Serialize, Deserialize)]
struct StoredGatewayCredentials {
    management_username: String,
    management_password: String,
    encryption_key: String,
}

impl GatewayCredentials {
    fn validate(&self) -> Result<(), TypedError> {
        let values = [
            self.management_username.expose(),
            self.management_password.expose(),
            self.encryption_key.expose(),
        ];
        if values
            .iter()
            .any(|value| value.is_empty() || value.len() > 4096)
        {
            return Err(credential_error(
                "Stored managed gateway credentials are invalid",
            ));
        }
        Ok(())
    }
}

/// Secure storage seam for managed gateway bootstrap secrets.
pub trait GatewaySecretStore: Send + Sync {
    fn get(&self, gateway_id: &str) -> Result<Option<GatewayCredentials>, TypedError>;
    fn set(&self, gateway_id: &str, credentials: &GatewayCredentials) -> Result<(), TypedError>;
}

/// OS keychain implementation under the existing desktop keyring service.
#[derive(Debug, Default)]
pub struct OsKeyringGatewaySecretStore;

impl OsKeyringGatewaySecretStore {
    pub fn new() -> Self {
        Self
    }

    fn account_key(gateway_id: &str) -> String {
        format!("gateway:{gateway_id}")
    }

    fn entry(gateway_id: &str) -> Result<keyring::Entry, TypedError> {
        keyring::Entry::new(KEYRING_SERVICE, &Self::account_key(gateway_id)).map_err(|error| {
            credential_error(format!(
                "Failed to initialize managed gateway keyring entry: {error}"
            ))
        })
    }
}

impl GatewaySecretStore for OsKeyringGatewaySecretStore {
    fn get(&self, gateway_id: &str) -> Result<Option<GatewayCredentials>, TypedError> {
        let entry = Self::entry(gateway_id)?;
        match entry.get_password() {
            Ok(raw) => {
                let stored: StoredGatewayCredentials =
                    serde_json::from_str(&raw).map_err(|error| {
                        credential_error(format!(
                            "Failed to parse stored managed gateway credentials: {error}"
                        ))
                    })?;
                let credentials = GatewayCredentials {
                    management_username: GatewaySecret::new(stored.management_username),
                    management_password: GatewaySecret::new(stored.management_password),
                    encryption_key: GatewaySecret::new(stored.encryption_key),
                };
                credentials.validate()?;
                Ok(Some(credentials))
            }
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(error) => Err(credential_error(format!(
                "Failed reading managed gateway credentials from OS keyring: {error}"
            ))),
        }
    }

    fn set(&self, gateway_id: &str, credentials: &GatewayCredentials) -> Result<(), TypedError> {
        credentials.validate()?;
        let entry = Self::entry(gateway_id)?;
        let stored = StoredGatewayCredentials {
            management_username: credentials.management_username.expose().to_owned(),
            management_password: credentials.management_password.expose().to_owned(),
            encryption_key: credentials.encryption_key.expose().to_owned(),
        };
        let serialized = serde_json::to_string(&stored).map_err(|error| {
            credential_error(format!(
                "Failed to serialize managed gateway credentials: {error}"
            ))
        })?;
        entry.set_password(&serialized).map_err(|error| {
            credential_error(format!(
                "Failed saving managed gateway credentials to OS keyring: {error}"
            ))
        })
    }
}

/// Process-local store used by deterministic tests.
#[derive(Debug, Default)]
pub struct InMemoryGatewaySecretStore {
    entries: RwLock<HashMap<String, GatewayCredentials>>,
}

impl InMemoryGatewaySecretStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn remove(&self, gateway_id: &str) -> Result<Option<GatewayCredentials>, TypedError> {
        let mut guard = self.entries.write().map_err(|_| {
            credential_error("In-memory gateway credential store write lock poisoned")
        })?;
        Ok(guard.remove(gateway_id))
    }
}

impl GatewaySecretStore for InMemoryGatewaySecretStore {
    fn get(&self, gateway_id: &str) -> Result<Option<GatewayCredentials>, TypedError> {
        let guard = self.entries.read().map_err(|_| {
            credential_error("In-memory gateway credential store read lock poisoned")
        })?;
        Ok(guard.get(gateway_id).cloned())
    }

    fn set(&self, gateway_id: &str, credentials: &GatewayCredentials) -> Result<(), TypedError> {
        let mut guard = self.entries.write().map_err(|_| {
            credential_error("In-memory gateway credential store write lock poisoned")
        })?;
        guard.insert(gateway_id.to_owned(), credentials.clone());
        Ok(())
    }
}

/// Resolves the user-scoped base directory that holds the managed gateway state.
pub fn resolve_managed_data_root(
    read_env: &dyn Fn(&str) -> Option<String>,
) -> Result<PathBuf, TypedError> {
    if let Some(explicit) = read_env(ENV_OPENAGENT_DATA_DIR)
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
    {
        return Ok(PathBuf::from(explicit));
    }
    let home = read_env("USERPROFILE")
        .or_else(|| read_env("HOME"))
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| {
            TypedError::new(
                TypedErrorCode::GatewayStartupFailed,
                "Unable to resolve the user data directory for the managed gateway; set OPENAGENT_DATA_DIR",
            )
        })?;
    Ok(PathBuf::from(home).join(".openagent").join("desktop"))
}

/// Validates that the gateway directory is empty or already belongs to us.
pub fn ensure_gateway_directories(paths: &ManagedGatewayPaths) -> Result<(), TypedError> {
    let identity_exists = paths.identity_file.is_file();
    if !identity_exists && paths.gateway_root.exists() {
        let entries = fs::read_dir(&paths.gateway_root).map_err(|error| {
            TypedError::new(
                TypedErrorCode::GatewayOwnershipConflict,
                format!(
                    "Failed to inspect managed gateway directory {}: {error}",
                    paths.gateway_root.display()
                ),
            )
        })?;
        for entry in entries {
            let entry = entry.map_err(|error| {
                TypedError::new(
                    TypedErrorCode::GatewayOwnershipConflict,
                    format!(
                        "Failed to inspect managed gateway directory {}: {error}",
                        paths.gateway_root.display()
                    ),
                )
            })?;
            let is_expected_data = entry.path() == paths.data_dir
                && entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false)
                && fs::read_dir(&paths.data_dir)
                    .map(|mut entries| entries.next().is_none())
                    .unwrap_or(false);
            if !is_expected_data {
                return Err(TypedError::new(
                    TypedErrorCode::GatewayOwnershipConflict,
                    format!(
                        "Managed gateway directory {} already contains unmanaged data; refusing to overwrite it",
                        paths.gateway_root.display()
                    ),
                ));
            }
        }
    }
    if !identity_exists && paths.data_dir.exists() {
        let mut entries = fs::read_dir(&paths.data_dir).map_err(|error| {
            TypedError::new(
                TypedErrorCode::GatewayOwnershipConflict,
                format!(
                    "Failed to inspect managed gateway data directory {}: {error}",
                    paths.data_dir.display()
                ),
            )
        })?;
        if entries.next().is_some() {
            return Err(TypedError::new(
                TypedErrorCode::GatewayOwnershipConflict,
                format!(
                    "Managed gateway data directory {} is not empty and has no ownership identity; refusing to adopt existing Bifrost data",
                    paths.data_dir.display()
                ),
            ));
        }
    }
    create_dir_restricted(&paths.gateway_root)?;
    create_dir_restricted(&paths.data_dir)?;
    Ok(())
}

fn create_dir_restricted(path: &Path) -> Result<(), TypedError> {
    fs::create_dir_all(path).map_err(|error| {
        TypedError::new(
            TypedErrorCode::GatewayStartupFailed,
            format!(
                "Failed to create managed gateway directory {}: {error}",
                path.display()
            ),
        )
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).map_err(|error| {
            TypedError::new(
                TypedErrorCode::GatewayPermissionsFailed,
                format!("Failed to restrict managed gateway directory permissions: {error}"),
            )
        })?;
    }
    Ok(())
}

pub fn load_or_create_identity(paths: &ManagedGatewayPaths) -> Result<GatewayIdentity, TypedError> {
    if paths.identity_file.exists() {
        let bytes = fs::read(&paths.identity_file).map_err(|error| {
            TypedError::new(
                TypedErrorCode::GatewayOwnershipConflict,
                format!("Failed to read managed gateway identity: {error}"),
            )
        })?;
        let identity: GatewayIdentity = serde_json::from_slice(&bytes).map_err(|_| {
            TypedError::new(
                TypedErrorCode::GatewayOwnershipConflict,
                "Managed gateway identity file is invalid; refusing to overwrite it",
            )
        })?;
        if !identity.is_valid() {
            return Err(TypedError::new(
                TypedErrorCode::GatewayOwnershipConflict,
                "Managed gateway identity file has invalid values; refusing to overwrite it",
            ));
        }
        return Ok(identity);
    }

    let mut entropy = [0_u8; 16];
    getrandom::getrandom(&mut entropy).map_err(|error| {
        TypedError::new(
            TypedErrorCode::GatewayStartupFailed,
            format!("Failed to read OS CSPRNG entropy for gateway identity: {error}"),
        )
    })?;
    let mut gateway_id = String::with_capacity(32);
    for byte in entropy {
        gateway_id.push_str(&format!("{byte:02x}"));
    }
    let identity = GatewayIdentity {
        schema_version: IDENTITY_SCHEMA_VERSION,
        format: IDENTITY_FORMAT.to_owned(),
        gateway_id,
    };
    let serialized = serde_json::to_vec_pretty(&identity).map_err(|error| {
        TypedError::new(
            TypedErrorCode::GatewayStartupFailed,
            format!("Failed to serialize managed gateway identity: {error}"),
        )
    })?;
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&paths.identity_file).map_err(|error| {
        TypedError::new(
            TypedErrorCode::GatewayOwnershipConflict,
            format!("Failed to create managed gateway identity: {error}"),
        )
    })?;
    file.write_all(&serialized).map_err(|error| {
        TypedError::new(
            TypedErrorCode::GatewayStartupFailed,
            format!("Failed to write managed gateway identity: {error}"),
        )
    })?;
    file.sync_all().map_err(|error| {
        TypedError::new(
            TypedErrorCode::GatewayStartupFailed,
            format!("Failed to persist managed gateway identity: {error}"),
        )
    })?;
    Ok(identity)
}

pub fn load_or_create_credentials(
    paths: &ManagedGatewayPaths,
    identity: &GatewayIdentity,
    store: &dyn GatewaySecretStore,
) -> Result<(GatewayCredentials, bool), TypedError> {
    if let Some(existing) = store.get(&identity.gateway_id)? {
        existing.validate()?;
        return Ok((existing, false));
    }

    let encrypted_storage_exists =
        paths.data_dir.join("config.db").exists() || paths.data_dir.join("logs.db").exists();
    if encrypted_storage_exists {
        return Err(TypedError::new(
            TypedErrorCode::GatewayEncryptionKeyMissing,
            "Managed gateway encryption key is missing from the OS keychain while encrypted gateway data exists; refusing to regenerate it or start with different credentials",
        ));
    }

    let password = generate_session_token().map_err(|error| {
        credential_error(format!(
            "Failed to generate gateway management password: {error}"
        ))
    })?;
    let encryption_key = generate_session_token().map_err(|error| {
        credential_error(format!(
            "Failed to generate gateway encryption key: {error}"
        ))
    })?;
    let credentials = GatewayCredentials {
        management_username: GatewaySecret::new("openagent-admin"),
        management_password: GatewaySecret::new(password),
        encryption_key: GatewaySecret::new(encryption_key),
    };
    credentials.validate()?;
    store.set(&identity.gateway_id, &credentials)?;
    Ok((credentials, true))
}

fn create_empty_json_file(path: &Path, label: &str) -> Result<(), TypedError> {
    if path.exists() {
        return Ok(());
    }
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    match options.open(path) {
        Ok(mut file) => {
            file.write_all(b"{}").map_err(|error| {
                TypedError::new(
                    TypedErrorCode::GatewayStartupFailed,
                    format!("Failed to write managed gateway {label}: {error}"),
                )
            })?;
            file.sync_all().map_err(|error| {
                TypedError::new(
                    TypedErrorCode::GatewayStartupFailed,
                    format!("Failed to persist managed gateway {label}: {error}"),
                )
            })?;
            Ok(())
        }
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
        Err(error) => Err(TypedError::new(
            TypedErrorCode::GatewayStartupFailed,
            format!("Failed to create managed gateway {label}: {error}"),
        )),
    }
}

pub fn write_bifrost_config(
    paths: &ManagedGatewayPaths,
    credentials: &GatewayCredentials,
    data_volume: &str,
) -> Result<(), TypedError> {
    credentials.validate()?;
    create_empty_json_file(&paths.data_dir.join(PRICING_FILE), "pricing file")?;
    create_empty_json_file(
        &paths.data_dir.join(MODEL_PARAMETERS_FILE),
        "model parameters file",
    )?;
    let config = serde_json::json!({
        "disable_onboarding": true,
        "encryption_key": credentials.encryption_key.expose(),
        "auth_config": {
            "is_enabled": true,
            "admin_username": credentials.management_username.expose(),
            "admin_password": credentials.management_password.expose()
        },
        "framework": {
            "pricing": {
                "pricing_url": format!("file://{data_volume}/{PRICING_FILE}"),
                "model_parameters_url": format!("file://{data_volume}/{MODEL_PARAMETERS_FILE}"),
                "pricing_sync_interval": 86400,
                "mcp_library_sync_interval": 0,
                "live_models_sync_interval": 0
            }
        }
    });
    let serialized = serde_json::to_vec_pretty(&config).map_err(|error| {
        credential_error(format!(
            "Failed to serialize managed gateway bootstrap config: {error}"
        ))
    })?;
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&paths.config_file).map_err(|error| {
        TypedError::new(
            TypedErrorCode::GatewayStartupFailed,
            format!("Failed to write managed gateway bootstrap config: {error}"),
        )
    })?;
    file.write_all(&serialized).map_err(|error| {
        TypedError::new(
            TypedErrorCode::GatewayStartupFailed,
            format!("Failed to write managed gateway bootstrap config: {error}"),
        )
    })?;
    file.sync_all().map_err(|error| {
        TypedError::new(
            TypedErrorCode::GatewayStartupFailed,
            format!("Failed to persist managed gateway bootstrap config: {error}"),
        )
    })?;
    Ok(())
}

pub fn remove_bifrost_config(paths: &ManagedGatewayPaths) -> Result<(), TypedError> {
    match fs::remove_file(&paths.config_file) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(TypedError::new(
            TypedErrorCode::GatewayStartupFailed,
            format!("Failed to remove managed gateway bootstrap config: {error}"),
        )),
    }
}

fn credential_error(message: impl Into<String>) -> TypedError {
    TypedError::new(TypedErrorCode::GatewayCredentialError, message)
}

#[cfg(test)]
mod tests {
    use super::{
        GatewayCredentials, GatewaySecretStore, InMemoryGatewaySecretStore, MODEL_PARAMETERS_FILE,
        ManagedGatewayPaths, PRICING_FILE, ensure_gateway_directories, load_or_create_credentials,
        load_or_create_identity, remove_bifrost_config, write_bifrost_config,
    };
    use crate::contracts::TypedErrorCode;
    use crate::platform::gateway::artifact::{ArtifactLocations, GatewayArtifactManifest};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, Ordering};

    fn test_manifest() -> GatewayArtifactManifest {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("gateway-artifact.json");
        GatewayArtifactManifest::load_verified(
            &ArtifactLocations {
                manifest_path: path,
                package_manifest_path: None,
            },
            "windows-x64",
        )
        .expect("repository gateway manifest")
    }

    fn paths_for(base: &Path) -> ManagedGatewayPaths {
        ManagedGatewayPaths::from_base(base, &test_manifest())
    }

    struct FailingStore {
        fail_get: AtomicBool,
        fail_set: AtomicBool,
    }

    impl GatewaySecretStore for FailingStore {
        fn get(
            &self,
            _gateway_id: &str,
        ) -> Result<Option<GatewayCredentials>, crate::contracts::TypedError> {
            if self.fail_get.load(Ordering::SeqCst) {
                return Err(crate::contracts::TypedError::new(
                    TypedErrorCode::GatewayCredentialError,
                    "simulated keychain read failure",
                ));
            }
            Ok(None)
        }

        fn set(
            &self,
            _gateway_id: &str,
            _credentials: &GatewayCredentials,
        ) -> Result<(), crate::contracts::TypedError> {
            if self.fail_set.load(Ordering::SeqCst) {
                return Err(crate::contracts::TypedError::new(
                    TypedErrorCode::GatewayCredentialError,
                    "simulated keychain write failure",
                ));
            }
            Ok(())
        }
    }

    #[test]
    fn persists_credentials_before_storage_and_reuses_them() {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = paths_for(temp.path());
        ensure_gateway_directories(&paths).expect("dirs");
        let identity = load_or_create_identity(&paths).expect("identity");
        assert!(identity.is_valid());
        let store = InMemoryGatewaySecretStore::new();
        let (credentials, created) =
            load_or_create_credentials(&paths, &identity, &store).expect("credentials");
        assert!(created);
        assert_eq!(
            store.get(&identity.gateway_id).unwrap(),
            Some(credentials.clone())
        );

        std::fs::write(paths.data_dir.join("config.db"), b"encrypted placeholder")
            .expect("fake config db");
        let (reloaded, created_again) =
            load_or_create_credentials(&paths, &identity, &store).expect("reload");
        assert!(!created_again);
        assert_eq!(reloaded, credentials);

        write_bifrost_config(&paths, &credentials, "/app/data").expect("config");
        let raw = std::fs::read_to_string(&paths.config_file).expect("read config");
        let parsed: serde_json::Value = serde_json::from_str(&raw).expect("config json");
        assert_eq!(
            parsed
                .pointer("/framework/pricing/pricing_url")
                .and_then(serde_json::Value::as_str),
            Some("file:///app/data/pricing.json")
        );
        assert_eq!(
            parsed
                .pointer("/framework/pricing/model_parameters_url")
                .and_then(serde_json::Value::as_str),
            Some("file:///app/data/model-parameters.json")
        );
        assert_eq!(
            std::fs::read_to_string(paths.data_dir.join(PRICING_FILE)).expect("pricing file"),
            "{}"
        );
        assert_eq!(
            std::fs::read_to_string(paths.data_dir.join(MODEL_PARAMETERS_FILE))
                .expect("model parameters file"),
            "{}"
        );
        assert_eq!(
            parsed
                .get("encryption_key")
                .and_then(serde_json::Value::as_str),
            Some(credentials.encryption_key.expose())
        );
        assert_eq!(
            parsed
                .pointer("/auth_config/admin_username")
                .and_then(serde_json::Value::as_str),
            Some(credentials.management_username.expose())
        );
        remove_bifrost_config(&paths).expect("remove config");
        assert!(!paths.config_file.exists());
    }

    #[test]
    fn refuses_to_regenerate_a_missing_key_for_existing_data() {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = paths_for(temp.path());
        ensure_gateway_directories(&paths).expect("dirs");
        let identity = load_or_create_identity(&paths).expect("identity");
        std::fs::write(paths.data_dir.join("config.db"), b"existing encrypted data")
            .expect("fake db");
        let store = InMemoryGatewaySecretStore::new();
        let error = load_or_create_credentials(&paths, &identity, &store)
            .expect_err("missing key must fail");
        assert_eq!(error.code, TypedErrorCode::GatewayEncryptionKeyMissing);
        assert!(store.get(&identity.gateway_id).unwrap().is_none());
        assert!(!paths.config_file.exists());
    }

    #[test]
    fn keychain_failures_do_not_leave_bootstrap_files_or_keys() {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = paths_for(temp.path());
        ensure_gateway_directories(&paths).expect("dirs");
        let identity = load_or_create_identity(&paths).expect("identity");
        let failing_set = FailingStore {
            fail_get: AtomicBool::new(false),
            fail_set: AtomicBool::new(true),
        };
        let error = load_or_create_credentials(&paths, &identity, &failing_set)
            .expect_err("set failure must fail");
        assert_eq!(error.code, TypedErrorCode::GatewayCredentialError);
        assert!(!paths.config_file.exists());
        assert!(!paths.data_dir.join("config.db").exists());

        let failing_get = FailingStore {
            fail_get: AtomicBool::new(true),
            fail_set: AtomicBool::new(false),
        };
        let error = load_or_create_credentials(&paths, &identity, &failing_get)
            .expect_err("get failure must fail");
        assert_eq!(error.code, TypedErrorCode::GatewayCredentialError);
        assert!(!paths.config_file.exists());
    }

    #[test]
    fn restored_backup_keeps_identity_and_key_but_fails_without_key() {
        let temp = tempfile::tempdir().expect("source");
        let paths = paths_for(temp.path());
        ensure_gateway_directories(&paths).expect("dirs");
        let identity = load_or_create_identity(&paths).expect("identity");
        let store = InMemoryGatewaySecretStore::new();
        let (credentials, _) =
            load_or_create_credentials(&paths, &identity, &store).expect("credentials");
        std::fs::write(paths.data_dir.join("config.db"), b"backed up data").expect("db");

        let backup_root = tempfile::tempdir().expect("backup");
        let backup_paths = paths_for(backup_root.path());
        std::fs::create_dir_all(&backup_paths.data_dir).expect("backup data dir");
        std::fs::copy(&paths.identity_file, &backup_paths.identity_file).expect("copy identity");
        std::fs::copy(
            paths.data_dir.join("config.db"),
            backup_paths.data_dir.join("config.db"),
        )
        .expect("copy db");

        let restored_store = InMemoryGatewaySecretStore::new();
        restored_store
            .set(&identity.gateway_id, &credentials)
            .expect("restore key");
        let restored_identity = load_or_create_identity(&backup_paths).expect("restored identity");
        assert_eq!(restored_identity, identity);
        let (restored_credentials, created) =
            load_or_create_credentials(&backup_paths, &restored_identity, &restored_store)
                .expect("restored credentials");
        assert!(!created);
        assert_eq!(restored_credentials, credentials);

        let empty_store = InMemoryGatewaySecretStore::new();
        let error = load_or_create_credentials(&backup_paths, &restored_identity, &empty_store)
            .expect_err("restored data without key must fail");
        assert_eq!(error.code, TypedErrorCode::GatewayEncryptionKeyMissing);
    }

    #[test]
    fn rejects_unmanaged_directories_and_corrupt_identity_without_overwrite() {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = paths_for(temp.path());
        std::fs::create_dir_all(&paths.data_dir).expect("pre-existing data");
        std::fs::write(paths.data_dir.join("config.json"), b"{\"external\":true}")
            .expect("external file");
        let error = ensure_gateway_directories(&paths).expect_err("must reject foreign data");
        assert_eq!(error.code, TypedErrorCode::GatewayOwnershipConflict);
        assert!(paths.data_dir.join("config.json").exists());

        let second = tempfile::tempdir().expect("second");
        let second_paths = paths_for(second.path());
        ensure_gateway_directories(&second_paths).expect("dirs");
        std::fs::write(&second_paths.identity_file, b"not-json").expect("corrupt identity");
        let error = load_or_create_identity(&second_paths).expect_err("corrupt identity fails");
        assert_eq!(error.code, TypedErrorCode::GatewayOwnershipConflict);
        assert_eq!(
            std::fs::read_to_string(&second_paths.identity_file).unwrap(),
            "not-json"
        );
    }
}

#[cfg(test)]
mod keychain_tests {
    use super::{GatewayCredentials, GatewaySecretStore, OsKeyringGatewaySecretStore};
    use crate::platform::gateway::GatewaySecret;
    use crate::platform::secrets::keychain::KEYRING_SERVICE;

    #[test]
    fn os_keyring_round_trips_gateway_bootstrap_credentials() {
        let gateway_id = "0a1b2c3d4e5f60718293a4b5c6d7e8f9";
        let entry = keyring::Entry::new(KEYRING_SERVICE, &format!("gateway:{gateway_id}"))
            .expect("keyring entry");
        let _ = entry.delete_credential();
        let store = OsKeyringGatewaySecretStore::new();
        let credentials = GatewayCredentials {
            management_username: GatewaySecret::new("selftest-user"),
            management_password: GatewaySecret::new("selftest-password-not-real"),
            encryption_key: GatewaySecret::new("selftest-encryption-not-real"),
        };
        if let Err(error) = store.set(gateway_id, &credentials) {
            eprintln!("skipped OS keychain gateway credential round trip: {error}");
            return;
        }
        let restored = store.get(gateway_id);
        let deleted = entry.delete_credential();
        let restored = restored
            .expect("stored gateway credentials are readable")
            .expect("stored gateway credentials exist");
        assert_eq!(restored, credentials);
        deleted.expect("test keychain entry is deleted");
        assert_eq!(store.get(gateway_id).expect("absent after delete"), None);
    }
}
