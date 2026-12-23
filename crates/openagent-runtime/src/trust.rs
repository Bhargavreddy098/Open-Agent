//! Workspace trust records: persistence and lookup for per-workspace trust
//! levels consumed by the policy resolver's trust ceiling.
//!
//! This module is the persistence-side trust store: it reads and writes
//! [`WorkspaceTrust`] records inside [`PersistedData::workspace_trust`] and
//! knows nothing about sandboxes. The pure resolver in `crate::policy` maps a
//! record to an effective ceiling; nothing here enforces anything.
//!
//! Every function is IO-free: it operates on a caller-supplied [`PersistedData`]
//! value and never touches the filesystem. Persistence belongs to
//! [`crate::store::LocalStore`]; callers flush mutations with `LocalStore::save`.
//!
//! # Keys and matching
//!
//! Every path is validated through [`WorkspaceRoot::new`], which rejects
//! relative paths, `..` components, and bare filesystem roots (`C:\`, `/`), and
//! records are stored under the normalized absolute path string (intermediate
//! `.` components are removed). On Windows (`std::env::consts::OS == "windows"`)
//! keys match ASCII case-insensitively, because the Windows filesystem is
//! case-insensitive; on other platforms matching is exact. A missing record
//! always means [`TrustLevel::Untrusted`], so unknown, corrupted, or
//! unaddressable entries fail closed instead of granting trust.
//!
//! Trust records carry only the level, grant time, and optional note. Secrets
//! never enter a trust record.

use crate::store::{PersistedData, now_ms};
use openagent_protocol::policy::{TrustLevel, WorkspaceRoot, WorkspaceTrust};
use std::collections::BTreeMap;
use std::path::Path;

/// `true` when host keys match case-insensitively (Windows filesystems).
///
/// Compile-time form of `std::env::consts::OS == "windows"`.
const CASE_INSENSITIVE_KEYS: bool = cfg!(windows);

/// Normalizes `path` into its trust-store key.
///
/// # Errors
///
/// Returns an error when `path` fails [`WorkspaceRoot::new`] validation: it is
/// not absolute, contains `..` components, or is a bare filesystem root.
pub fn normalize_key(path: &Path) -> Result<String, String> {
    Ok(WorkspaceRoot::new(path)?.as_str().to_owned())
}

/// Returns the existing key that matches `key`, honoring Windows case folding.
fn find_key(map: &BTreeMap<String, WorkspaceTrust>, key: &str) -> Option<String> {
    if map.contains_key(key) {
        return Some(key.to_owned());
    }
    if CASE_INSENSITIVE_KEYS {
        map.keys()
            .find(|stored| stored.eq_ignore_ascii_case(key))
            .map(String::as_str)
            .map(str::to_owned)
    } else {
        None
    }
}

/// Returns the stored trust record for `path`, or `None` when the workspace was
/// never recorded. Callers must treat `None` as [`TrustLevel::Untrusted`].
///
/// # Errors
///
/// Returns an error when `path` fails [`WorkspaceRoot::new`] validation.
pub fn lookup<'a>(
    data: &'a PersistedData,
    path: &Path,
) -> Result<Option<&'a WorkspaceTrust>, String> {
    let key = normalize_key(path)?;
    Ok(match find_key(&data.workspace_trust, &key) {
        Some(stored) => data.workspace_trust.get(&stored),
        None => None,
    })
}

/// Returns the trust ceiling for `path`, defaulting to [`TrustLevel::Untrusted`].
///
/// # Errors
///
/// Returns an error when `path` fails [`WorkspaceRoot::new`] validation.
pub fn trust_level(data: &PersistedData, path: &Path) -> Result<TrustLevel, String> {
    Ok(lookup(data, path)?.map_or(TrustLevel::Untrusted, WorkspaceTrust::level))
}

/// Records `path` as trusted at the current time ([`now_ms`]).
///
/// When a record already matches (Windows: case-insensitively), it is updated
/// in place and the stored key spelling is preserved, so re-granting trust
/// never duplicates the key.
///
/// # Errors
///
/// Returns an error when `path` fails [`WorkspaceRoot::new`] validation.
pub fn set_trusted(
    data: &mut PersistedData,
    path: &Path,
    note: Option<String>,
) -> Result<WorkspaceTrust, String> {
    let key = normalize_key(path)?;
    let trust = match note {
        Some(note) => WorkspaceTrust::trusted_with_note(now_ms(), note),
        None => WorkspaceTrust::trusted(now_ms()),
    };
    let existing = find_key(&data.workspace_trust, &key);
    data.workspace_trust
        .insert(existing.unwrap_or(key), trust.clone());
    Ok(trust)
}

/// Records `path` as explicitly untrusted, preserving any existing key
/// spelling (Windows: matched case-insensitively).
///
/// # Errors
///
/// Returns an error when `path` fails [`WorkspaceRoot::new`] validation.
pub fn set_untrusted(data: &mut PersistedData, path: &Path) -> Result<WorkspaceTrust, String> {
    let key = normalize_key(path)?;
    let existing = find_key(&data.workspace_trust, &key);
    data.workspace_trust
        .insert(existing.unwrap_or(key), WorkspaceTrust::Untrusted);
    Ok(WorkspaceTrust::Untrusted)
}

/// Removes the record for `path` (Windows: matched case-insensitively) and
/// returns it, so later lookups fall back to [`TrustLevel::Untrusted`].
///
/// Returns `Ok(None)` when no record matched.
///
/// # Errors
///
/// Returns an error when `path` fails [`WorkspaceRoot::new`] validation.
pub fn clear(data: &mut PersistedData, path: &Path) -> Result<Option<WorkspaceTrust>, String> {
    let key = normalize_key(path)?;
    Ok(match find_key(&data.workspace_trust, &key) {
        Some(stored) => data.workspace_trust.remove(&stored),
        None => None,
    })
}

/// Returns all stored trust records keyed by their normalized path string.
pub fn records(data: &PersistedData) -> &BTreeMap<String, WorkspaceTrust> {
    &data.workspace_trust
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn sample_path(label: &str) -> PathBuf {
        std::env::temp_dir()
            .join("openagent_trust_test")
            .join(format!("{label}_{}", std::process::id()))
    }

    #[test]
    fn normalize_key_rejects_relative_traversal_and_bare_roots() -> Result<(), String> {
        for bad in [
            Path::new(""),
            Path::new("relative/workspace"),
            Path::new("./ws"),
            Path::new(".."),
        ] {
            assert!(
                normalize_key(bad).is_err(),
                "expected invalid path to be rejected: {bad:?}"
            );
        }
        let fs_root = std::env::temp_dir()
            .ancestors()
            .last()
            .map(Path::to_path_buf)
            .ok_or_else(|| "filesystem root not found".to_owned())?;
        assert!(
            normalize_key(&fs_root).is_err(),
            "bare filesystem root must be rejected: {fs_root:?}"
        );
        Ok(())
    }

    #[test]
    fn normalize_key_accepts_absolute_paths_and_drops_cur_dirs() -> Result<(), String> {
        let base = sample_path("norm");
        let dotted = base.join("src").join(".").join("main");
        let expected = WorkspaceRoot::new(base.join("src").join("main"))?
            .as_str()
            .to_owned();
        assert_eq!(normalize_key(&dotted)?, expected);
        assert_eq!(normalize_key(&base)?, WorkspaceRoot::new(&base)?.as_str());
        Ok(())
    }

    #[test]
    fn set_trusted_records_now_ms_and_clear_falls_back_to_untrusted() -> Result<(), String> {
        let mut data = PersistedData::default();
        let path = sample_path("trusted");
        let before = now_ms();
        let record = set_trusted(&mut data, &path, Some("reviewed".to_owned()))?;
        assert!(record.is_trusted());
        assert_eq!(record.level(), TrustLevel::Trusted);
        match &record {
            WorkspaceTrust::Trusted {
                granted_at_ms,
                note,
            } => {
                assert!(
                    *granted_at_ms >= before,
                    "granted_at_ms must come from now_ms"
                );
                assert_eq!(note.as_deref(), Some("reviewed"));
            }
            WorkspaceTrust::Untrusted => return Err("expected a trusted record".to_owned()),
        }
        assert_eq!(trust_level(&data, &path)?, TrustLevel::Trusted);
        assert_eq!(records(&data).len(), 1);

        // Re-granting updates the record in place without duplicating the key.
        let again = set_trusted(&mut data, &path, None)?;
        assert_eq!(records(&data).len(), 1);
        assert!(matches!(again, WorkspaceTrust::Trusted { note: None, .. }));
        assert!(again.is_trusted());

        // Clearing removes the record; the workspace fails closed to untrusted.
        let removed = clear(&mut data, &path)?;
        assert!(removed.is_some());
        assert!(lookup(&data, &path)?.is_none());
        assert_eq!(trust_level(&data, &path)?, TrustLevel::Untrusted);
        assert!(clear(&mut data, &path)?.is_none());
        assert!(records(&data).is_empty());

        // set_untrusted stores an explicit untrusted record.
        let untrusted = set_untrusted(&mut data, &path)?;
        assert!(!untrusted.is_trusted());
        assert_eq!(trust_level(&data, &path)?, TrustLevel::Untrusted);
        assert!(lookup(&data, &path)?.is_some());
        assert_eq!(records(&data).len(), 1);
        Ok(())
    }

    #[test]
    fn operations_reject_invalid_paths() {
        let mut data = PersistedData::default();
        let bad = Path::new("relative/workspace");
        assert!(lookup(&data, bad).is_err());
        assert!(trust_level(&data, bad).is_err());
        assert!(set_trusted(&mut data, bad, None).is_err());
        assert!(set_untrusted(&mut data, bad).is_err());
        assert!(clear(&mut data, bad).is_err());
        assert!(records(&data).is_empty());
    }

    #[test]
    fn corrupted_entries_fail_closed_without_panicking() -> Result<(), String> {
        let mut data = PersistedData::default();
        data.workspace_trust
            .insert("relative/evil".to_owned(), WorkspaceTrust::trusted(1));
        data.workspace_trust
            .insert("..".to_owned(), WorkspaceTrust::trusted(1));
        let path = sample_path("clean");
        // Junk keys never satisfy a valid query and lookups never panic.
        assert!(lookup(&data, &path)?.is_none());
        assert_eq!(trust_level(&data, &path)?, TrustLevel::Untrusted);
        // The junk keys are not addressable through the validating API.
        assert!(lookup(&data, Path::new("relative/evil")).is_err());
        assert!(lookup(&data, Path::new("..")).is_err());
        // A fresh grant for a different workspace leaves the junk untouched.
        set_trusted(&mut data, &path, None)?;
        assert_eq!(records(&data).len(), 3);
        assert_eq!(trust_level(&data, &path)?, TrustLevel::Trusted);
        Ok(())
    }

    #[test]
    fn windows_keys_match_case_insensitively() -> Result<(), String> {
        if !CASE_INSENSITIVE_KEYS {
            println!(
                "notice: skipping case-insensitive trust lookup test; requires Windows \
                 (std::env::consts::OS = {:?})",
                std::env::consts::OS
            );
            return Ok(());
        }
        let mut data = PersistedData::default();
        let path = sample_path("CaseVariant");
        let stored_key = normalize_key(&path)?;
        set_trusted(&mut data, &path, None)?;

        let variant = std::env::temp_dir()
            .join("openagent_trust_test")
            .join(format!("casevariant_{}", std::process::id()));
        // The variant differs from the stored key in case only.
        assert_ne!(normalize_key(&variant)?, stored_key);

        let record = lookup(&data, &variant)?.ok_or("expected case-insensitive hit")?;
        assert!(record.is_trusted());
        assert_eq!(trust_level(&data, &variant)?, TrustLevel::Trusted);

        // Clearing through the variant removes the record stored under the
        // original spelling.
        assert!(clear(&mut data, &variant)?.is_some());
        assert!(lookup(&data, &path)?.is_none());
        assert!(records(&data).is_empty());
        Ok(())
    }
}
