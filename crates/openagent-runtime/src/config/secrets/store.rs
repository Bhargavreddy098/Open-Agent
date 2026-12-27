use super::{
    BTreeMap, KEYCHAIN_INDEX_ACCOUNT, KEYCHAIN_SERVICE, KeychainState, MIGRATION_BACKUP_FILE,
    MIGRATION_MARKER_FILE, Path, SECRETS_FILE, SecretStore, env, env_fallback_for_target,
    env_fallback_for_url, keychain_entry, keychain_probe, mask_secret, parse_decrypted_secret_map,
    parse_legacy_dpapi_envelope, redact_secrets, register_redaction_value,
    register_redaction_values, scrub_keychain_error, sha256_hex, write_migration_backup_and_marker,
};

impl SecretStore {
    /// Opens the secret store backed by the OS keychain for `data_dir`.
    pub fn open(data_dir: &Path) -> Self {
        Self::open_with_service(data_dir, KEYCHAIN_SERVICE, true)
    }

    pub(super) fn open_with_service(data_dir: &Path, service: &str, check_legacy: bool) -> Self {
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
    pub(super) fn open_in_memory_for_test(data_dir: &Path) -> Self {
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

    /// Returns the stored key for `provider_id`, falling back to HTTPS host-matched
    /// BYOK environment variables (never reads `BIFROST_VIRTUAL_KEY`).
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
    /// OS keychain (or session memory when unavailable) always takes precedence.
    /// `BIFROST_VIRTUAL_KEY` env fallback is allowed ONLY for explicitly configured
    /// loopback `SelfHostedGateway` targets using `AuthHeaderMode::BifrostVirtualKey`.
    /// Remote gateways require OS keychain credentials.
    pub fn get_key_for_target(
        &self,
        provider_id: &str,
        base_url: &str,
        auth_mode: openagent_protocol::AuthHeaderMode,
        source_kind: openagent_protocol::ProviderSourceKind,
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
        env_fallback_for_target(base_url, auth_mode, source_kind).map(|(value, var_name)| {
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
        source_kind: openagent_protocol::ProviderSourceKind,
    ) -> openagent_protocol::CredentialSource {
        self.get_key_for_target(provider_id, base_url, auth_mode, source_kind)
            .map_or(openagent_protocol::CredentialSource::None, |(_, src)| src)
    }

    /// Returns a masked key string for a provider target without exposing raw secrets.
    pub fn masked_key_for_target(
        &self,
        provider_id: &str,
        base_url: &str,
        auth_mode: openagent_protocol::AuthHeaderMode,
        source_kind: openagent_protocol::ProviderSourceKind,
    ) -> Option<String> {
        self.get_key_for_target(provider_id, base_url, auth_mode, source_kind)
            .map(|(k, _)| mask_secret(&k))
    }

    /// Returns the names (never values) of known provider env vars currently populated.
    pub fn detected_env_vars(&self) -> Vec<String> {
        env::detected_provider_env_vars()
    }

    /// Returns whether a key is available (stored or env fallback).
    pub fn has_key(&self, provider_id: &str, base_url: &str) -> bool {
        self.get_key(provider_id, base_url).is_some()
    }

    /// Returns a masked representation suitable for display in UI.
    pub fn masked_key(&self, provider_id: &str, base_url: &str) -> Option<String> {
        self.get_key(provider_id, base_url).map(|k| mask_secret(&k))
    }
}
