//! Exact-value redaction registry for logs, crash reports, and diagnostics exports.

use crate::secrets::{MIN_EXACT_SCRUB_LEN, redact_with_values};
use std::collections::BTreeSet;
use std::sync::{OnceLock, RwLock};

fn redaction_registry() -> &'static RwLock<BTreeSet<String>> {
    static REGISTRY: OnceLock<RwLock<BTreeSet<String>>> = OnceLock::new();
    REGISTRY.get_or_init(|| RwLock::new(BTreeSet::new()))
}

/// Registers one exact secret value for redaction in every log line and report.
///
/// Values shorter than six characters are ignored because exact scrubbing would
/// redact ordinary prose; token-pattern redaction still applies to them.
pub fn register_redaction_value(value: &str) {
    register_redaction_values([value]);
}

/// Registers several exact secret values for redaction in logs and reports.
pub fn register_redaction_values(values: impl IntoIterator<Item = impl AsRef<str>>) {
    let registry = redaction_registry();
    let mut guard = match registry.write() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    for value in values {
        let trimmed = value.as_ref().trim();
        if trimmed.len() >= MIN_EXACT_SCRUB_LEN {
            guard.insert(trimmed.to_owned());
        }
    }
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
