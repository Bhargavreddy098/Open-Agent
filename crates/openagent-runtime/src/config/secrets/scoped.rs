use super::{
    BTreeMap, BTreeSet, KEYCHAIN_INDEX_ACCOUNT, KeychainState, MAX_KEYCHAIN_SECRET_CHARS,
    SecretStore, keychain_entry, mask_secret, redact_with_values, register_redaction_value,
    scoped_secret_key, scrub_keychain_error,
};

impl SecretStore {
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

    pub(super) fn write_index_for(&self, keys: &BTreeMap<String, String>) -> Result<(), String> {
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

    pub(super) fn persist(&mut self) -> Result<(), String> {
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
