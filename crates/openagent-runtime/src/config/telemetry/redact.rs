//! Exact-value redaction registry for logs, crash reports, and diagnostics exports.

use crate::secrets::{MIN_EXACT_SCRUB_LEN, redact_with_values};
use std::collections::BTreeSet;
use std::sync::{OnceLock, RwLock};

fn redaction_registry() -> &'static RwLock<BTreeSet<String>> {
    static REGISTRY: OnceLock<RwLock<BTreeSet<String>>> = OnceLock::new();
    REGISTRY.get_or_init(|| RwLock::new(BTreeSet::new()))
}

fn short_redaction_registry() -> &'static RwLock<BTreeSet<String>> {
    static SHORT_REGISTRY: OnceLock<RwLock<BTreeSet<String>>> = OnceLock::new();
    SHORT_REGISTRY.get_or_init(|| RwLock::new(BTreeSet::new()))
}

/// Registers one exact secret value for redaction in logs, reports, and outbound gates.
///
/// Values shorter than six characters are stored separately so ordinary prose logs
/// stay readable while the final outbound wire gate can still protect short credentials.
pub fn register_redaction_value(value: &str) {
    register_redaction_values([value]);
}

/// Registers several exact secret values for redaction in logs, reports, and outbound gates.
pub fn register_redaction_values(values: impl IntoIterator<Item = impl AsRef<str>>) {
    let mut normal = match redaction_registry().write() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    let mut short = match short_redaction_registry().write() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    for value in values {
        let trimmed = value.as_ref().trim();
        if trimmed.len() >= MIN_EXACT_SCRUB_LEN {
            normal.insert(trimmed.to_owned());
        } else if !trimmed.is_empty() {
            short.insert(trimmed.to_owned());
        }
    }
}

/// Returns a snapshot of all exact secret values (`>= MIN_EXACT_SCRUB_LEN`) registered for scrubbing.
pub(crate) fn registered_redaction_values() -> Vec<String> {
    let registry = redaction_registry();
    let guard = match registry.read() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    guard.iter().cloned().collect()
}

/// Returns a snapshot of all short registered secret values (`1..MIN_EXACT_SCRUB_LEN`).
///
/// Excluded from [`redact_for_log`] to avoid corrupting ordinary prose; enforced by
/// the final outbound wire gate (`protect_crypto_meta = true`, word-bounded `4..=5`
/// chars outside JSON protocol-enum keys, and exact `1..=5` chars inside crypto metadata).
pub(crate) fn registered_short_redaction_values() -> Vec<String> {
    let registry = short_redaction_registry();
    let guard = match registry.read() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    guard.iter().cloned().collect()
}

/// Scrubs token patterns and every registered exact secret value from `text`.
#[must_use]
pub fn redact_for_log(text: &str) -> String {
    let registry = redaction_registry();
    let guard = match registry.read() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    let values: Vec<&str> = guard.iter().map(String::as_str).collect();
    redact_with_values(text, &values)
}
