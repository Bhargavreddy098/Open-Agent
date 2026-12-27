use super::{KEYCHAIN_INDEX_ACCOUNT, redact_secrets};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum KeychainState {
    /// Persistent keychain reads and writes succeeded.
    Available,
    /// No usable OS keychain: secrets stay in memory for this session only.
    SessionOnly,
}

/// Builds the canonical namespaced key for a plugin or MCP credential inside [`SecretStore`].
pub fn scoped_secret_key(scope: &str, owner_id: &str, env_var: &str) -> String {
    format!("{}:{}:{}", scope.trim(), owner_id.trim(), env_var.trim())
}

pub(super) fn keychain_entry(service: &str, account: &str) -> Result<keyring::Entry, String> {
    keyring::Entry::new(service, account).map_err(|_| {
        "OS keychain is unavailable; credentials cannot be persisted and will stay in memory \
         for this session only."
            .to_owned()
    })
}

pub(super) fn keychain_probe(service: &str) -> bool {
    let Ok(entry) = keyring::Entry::new(service, KEYCHAIN_INDEX_ACCOUNT) else {
        return false;
    };
    matches!(entry.get_password(), Ok(_) | Err(keyring::Error::NoEntry))
}

pub(super) fn scrub_keychain_error(action: &str, err: &keyring::Error) -> String {
    let detail = err.to_string();
    let scrubbed = redact_secrets(&detail);
    format!("{action} failed: {scrubbed}")
}
