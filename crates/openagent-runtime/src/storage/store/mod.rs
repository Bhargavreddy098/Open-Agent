//! Atomic local JSON persistence for workspaces, sessions, messages, settings,
//! masked provider entries, discovered models, allow rules, and usage stats.

mod data;
mod files;
mod sessions;

use openagent_protocol::ChatMessage;
use std::path::{Path, PathBuf};

pub use data::PersistedData;
use files::backup_corrupt_store;
pub(crate) use files::{atomic_copy_file_with_rename, retry_windows_rename};
pub use files::{atomic_write_file, default_data_dir, new_id, now_ms, validate_session_id};

pub(super) const STORE_FILE: &str = "store.json";
pub(super) const FREEHAND_DIR: &str = "freehand";

/// Atomic file-backed local database for the standalone GPUI desktop app.
#[derive(Debug)]
pub struct LocalStore {
    pub(super) data_dir: PathBuf,
    pub(super) path: PathBuf,
    pub(super) data: PersistedData,
    pub(super) startup_warnings: Vec<String>,
}

impl LocalStore {
    /// Loads existing state from `data_dir/store.json` or initializes a clean store.
    ///
    /// If `store.json` exists and cannot be read or parsed, it is preserved via a
    /// best-effort backup copy (`store.corrupt.<unix_ts>.json`) and a warning is
    /// recorded in [`Self::startup_warnings`].
    pub fn open(data_dir: PathBuf) -> Self {
        let mut startup_warnings = Vec::new();
        if let Err(err) = std::fs::create_dir_all(&data_dir) {
            startup_warnings.push(format!(
                "Failed to create data directory {}: {err}",
                data_dir.display()
            ));
        }
        let path = data_dir.join(STORE_FILE);
        let span = tracing::info_span!("store_load", path = %path.display());
        let _span_guard = span.enter();
        let data = if path.exists() {
            match std::fs::read_to_string(&path) {
                Ok(text) => match serde_json::from_str::<PersistedData>(&text) {
                    Ok(parsed) => parsed,
                    Err(err) => {
                        let backup_note = match backup_corrupt_store(&data_dir, &path) {
                            Ok(backup) => format!("Backed up to {}.", backup.display()),
                            Err(backup_err) => format!("Backup failed: {backup_err}"),
                        };
                        startup_warnings.push(format!(
                            "Failed to parse {}: {err}. {backup_note} Starting with empty state.",
                            path.display()
                        ));
                        PersistedData::default()
                    }
                },
                Err(err) => {
                    let backup_note = match backup_corrupt_store(&data_dir, &path) {
                        Ok(backup) => format!("Backed up to {}.", backup.display()),
                        Err(backup_err) => format!("Backup failed: {backup_err}"),
                    };
                    startup_warnings.push(format!(
                        "Failed to read {}: {err}. {backup_note} Starting with empty state.",
                        path.display()
                    ));
                    PersistedData::default()
                }
            }
        } else {
            PersistedData::default()
        };
        tracing::info!(warnings = startup_warnings.len(), "store loaded");

        Self {
            data_dir,
            path,
            data,
            startup_warnings,
        }
    }

    /// Opens the store at [`default_data_dir`].
    pub fn open_default() -> Self {
        Self::open(default_data_dir())
    }

    /// Returns any warnings recorded while opening the store.
    pub fn startup_warnings(&self) -> &[String] {
        &self.startup_warnings
    }

    /// Drains and returns warnings recorded while opening the store.
    pub fn take_startup_warnings(&mut self) -> Vec<String> {
        std::mem::take(&mut self.startup_warnings)
    }

    /// Returns the directory holding `store.json` and `provider-secrets.json`.
    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    /// Returns the full path to `store.json`.
    pub fn db_path(&self) -> &Path {
        &self.path
    }

    /// Resolves `<data_dir>/freehand/<session_id>` after validating containment.
    ///
    /// Prevents path traversal and symlink escapes out of `<data_dir>/freehand/`.
    ///
    /// # Errors
    ///
    /// Returns an error if `session_id` is invalid, if the target path is a symlink,
    /// or if canonical path resolution escapes `<data_dir>/freehand/`.
    pub fn freehand_session_dir(&self, session_id: &str) -> Result<PathBuf, String> {
        validate_session_id(session_id)?;
        let base = self.data_dir.join(FREEHAND_DIR);
        let target = base.join(session_id);
        if target.parent() != Some(base.as_path()) || !target.starts_with(&base) {
            return Err("freehand session directory escapes base directory".to_owned());
        }

        if let Ok(meta) = std::fs::symlink_metadata(&target) {
            if meta.file_type().is_symlink() {
                return Err("freehand session directory must not be a symlink".to_owned());
            }
            let canon_base = std::fs::canonicalize(&base)
                .map_err(|e| format!("failed to canonicalize freehand directory: {e}"))?;
            let canon_target = std::fs::canonicalize(&target)
                .map_err(|e| format!("failed to canonicalize freehand session directory: {e}"))?;
            if !canon_target.starts_with(&canon_base) || canon_target == canon_base {
                return Err("freehand session directory escapes base directory".to_owned());
            }
        } else if base.exists() {
            let canon_base = std::fs::canonicalize(&base)
                .map_err(|e| format!("failed to canonicalize freehand directory: {e}"))?;
            let candidate = canon_base.join(session_id);
            if candidate.parent() != Some(canon_base.as_path())
                || !candidate.starts_with(&canon_base)
            {
                return Err("freehand session directory escapes base directory".to_owned());
            }
        }

        Ok(target)
    }

    /// Immutable access to the current persisted state.
    pub const fn data(&self) -> &PersistedData {
        &self.data
    }

    /// Mutable access to the persisted state; call [`Self::save`] to flush to disk.
    pub fn data_mut(&mut self) -> &mut PersistedData {
        &mut self.data
    }

    /// Atomically writes the current snapshot to disk via a unique temp file rename.
    ///
    /// # Errors
    ///
    /// Returns an error if serialization or atomic file replacement fails.
    pub fn save(&self) -> Result<(), String> {
        let span = tracing::debug_span!("store_save", path = %self.path.display());
        let _span_guard = span.enter();
        let json = serde_json::to_string_pretty(&self.data).map_err(|e| e.to_string())?;
        let result = atomic_write_file(&self.path, json.as_bytes());
        if let Err(err) = &result {
            tracing::warn!("store save failed: {err}");
        }
        result
    }

    /// Returns messages stored for `session_id`.
    pub fn messages_for(&self, session_id: &str) -> Vec<ChatMessage> {
        self.data
            .messages
            .get(session_id)
            .cloned()
            .unwrap_or_default()
    }

    /// Replaces messages stored for `session_id` and persists atomically.
    ///
    /// # Errors
    ///
    /// Returns an error if persisting the updated snapshot fails.
    pub fn set_messages(
        &mut self,
        session_id: &str,
        messages: Vec<ChatMessage>,
    ) -> Result<(), String> {
        let key = session_id.to_owned();
        let prev = self.data.messages.insert(key.clone(), messages);
        if let Err(err) = self.save() {
            if let Some(old) = prev {
                self.data.messages.insert(key, old);
            } else {
                self.data.messages.remove(&key);
            }
            return Err(err);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
