use openagent_protocol::{
    AgentExecutionState, ProviderId, Session, SessionCheckpoint, SessionUsage, SubagentStatus,
};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use super::data::PersistedData;
use super::files::{now_ms, validate_session_id};
use super::{FREEHAND_DIR, LocalStore};

const MAX_CHECKPOINTS_PER_SESSION: usize = 25;

impl LocalStore {
    /// Renames an existing session after trimming whitespace and persists atomically.
    ///
    /// Returns `Ok(true)` if the session existed and was renamed, or `Ok(false)` if not found.
    ///
    /// # Errors
    ///
    /// Returns an error if `session_id` is invalid, `title` is empty after trimming,
    /// or persisting the updated snapshot fails.
    pub fn rename_session(&mut self, session_id: &str, title: &str) -> Result<bool, String> {
        validate_session_id(session_id)?;
        let trimmed = title.trim();
        if trimmed.is_empty() {
            return Err("session title must not be empty".to_owned());
        }
        let Some(session) = self
            .data
            .sessions
            .iter_mut()
            .find(|s| s.id.as_str() == session_id)
        else {
            return Ok(false);
        };
        trimmed.clone_into(&mut session.title);
        session.updated_at = now_ms();
        self.save()?;
        Ok(true)
    }

    /// Toggles the pinned flag for an existing session and persists atomically.
    ///
    /// Returns `Ok(true)` if the session existed and was updated, or `Ok(false)` if not found.
    ///
    /// # Errors
    ///
    /// Returns an error if `session_id` is invalid or persisting the snapshot fails.
    pub fn toggle_pin_session(&mut self, session_id: &str) -> Result<bool, String> {
        validate_session_id(session_id)?;
        let Some(session) = self
            .data
            .sessions
            .iter_mut()
            .find(|s| s.id.as_str() == session_id)
        else {
            return Ok(false);
        };
        session.pinned = !session.pinned;
        session.updated_at = now_ms();
        self.save()?;
        Ok(true)
    }

    /// Toggles the archived flag for an existing session and persists atomically.
    ///
    /// Returns `Ok(true)` if the session existed and was updated, or `Ok(false)` if not found.
    ///
    /// # Errors
    ///
    /// Returns an error if `session_id` is invalid or persisting the snapshot fails.
    pub fn toggle_archive_session(&mut self, session_id: &str) -> Result<bool, String> {
        validate_session_id(session_id)?;
        let Some(session) = self
            .data
            .sessions
            .iter_mut()
            .find(|s| s.id.as_str() == session_id)
        else {
            return Ok(false);
        };
        session.archived = !session.archived;
        session.updated_at = now_ms();
        self.save()?;
        Ok(true)
    }

    /// Removes a session, its persisted state, and its contained `freehand/<session_id>/` directory.
    ///
    /// Delegates to [`Self::delete_session_with_files`].
    ///
    /// # Errors
    ///
    /// Returns an error if `session_id` is invalid, directory removal fails containment checks
    /// or I/O, or saving the updated store fails.
    pub fn delete_session(&mut self, session_id: &str) -> Result<bool, String> {
        self.delete_session_with_files(session_id)
    }

    /// Removes a session, its messages and checkpoints, and its contained Freehand directory.
    ///
    /// Returns `Ok(true)` if any persisted state or session directory was removed.
    ///
    /// # Errors
    ///
    /// Returns an error if `session_id` is invalid, the Freehand session path is a symlink
    /// or escapes `<data_dir>/freehand/`, removing the directory fails, or saving fails.
    pub fn delete_session_with_files(&mut self, session_id: &str) -> Result<bool, String> {
        let session_dir = self.freehand_session_dir(session_id)?;

        let mut removed_dir = false;
        if let Ok(meta) = std::fs::symlink_metadata(&session_dir) {
            if !meta.file_type().is_dir() || meta.file_type().is_symlink() {
                return Err(format!(
                    "refusing to delete non-directory or symlink at {}",
                    session_dir.display()
                ));
            }
            let canon_base = std::fs::canonicalize(self.data_dir.join(FREEHAND_DIR))
                .map_err(|e| format!("failed to canonicalize freehand directory: {e}"))?;
            let canon_target = std::fs::canonicalize(&session_dir)
                .map_err(|e| format!("failed to canonicalize freehand session directory: {e}"))?;
            if !canon_target.starts_with(&canon_base) || canon_target == canon_base {
                return Err("refusing to delete path outside freehand directory".to_owned());
            }
            std::fs::remove_dir_all(&canon_target).map_err(|e| {
                format!(
                    "failed to remove freehand session directory {}: {e}",
                    session_dir.display()
                )
            })?;
            removed_dir = true;
        }

        let before_sessions = self.data.sessions.len();
        self.data.sessions.retain(|s| s.id.as_str() != session_id);
        let removed_session = self.data.sessions.len() != before_sessions;
        let removed_messages = self.data.messages.remove(session_id).is_some();
        let before_checkpoints = self.data.checkpoints.len();
        self.data
            .checkpoints
            .retain(|cp| cp.session_id.as_str() != session_id);
        let removed_checkpoints = self.data.checkpoints.len() != before_checkpoints;

        if removed_session || removed_messages || removed_checkpoints {
            self.save()?;
        }

        Ok(removed_session || removed_messages || removed_checkpoints || removed_dir)
    }

    /// Returns checkpoints belonging to `session_id` (newest first).
    pub fn checkpoints_for(&self, session_id: &str) -> Vec<SessionCheckpoint> {
        self.data
            .checkpoints
            .iter()
            .filter(|cp| cp.session_id.as_str() == session_id)
            .cloned()
            .collect()
    }

    /// Appends a checkpoint snapshot, keeping at most 25 per session, and persists atomically.
    ///
    /// # Errors
    ///
    /// Returns an error if persisting the updated snapshot fails.
    pub fn add_checkpoint(&mut self, checkpoint: SessionCheckpoint) -> Result<(), String> {
        let prev = self.data.checkpoints.clone();
        let sid = checkpoint.session_id.as_str().to_owned();
        self.data.checkpoints.insert(0, checkpoint);
        let mut count = 0usize;
        self.data.checkpoints.retain(|cp| {
            if cp.session_id.as_str() == sid {
                count += 1;
                count <= MAX_CHECKPOINTS_PER_SESSION
            } else {
                true
            }
        });
        if let Err(err) = self.save() {
            self.data.checkpoints = prev;
            return Err(err);
        }
        Ok(())
    }

    /// Attaches a runtime transcript snapshot and cumulative usage to `checkpoint` and persists.
    ///
    /// # Errors
    ///
    /// Returns an error if persisting the updated snapshot fails.
    pub fn add_checkpoint_with_snapshot(
        &mut self,
        mut checkpoint: SessionCheckpoint,
        transcript_snapshot: Option<String>,
        session_usage: SessionUsage,
    ) -> Result<(), String> {
        checkpoint.transcript_snapshot = transcript_snapshot;
        checkpoint.session_usage = session_usage;
        self.add_checkpoint(checkpoint)
    }

    /// Reconciles persisted state after startup or crash recovery.
    ///
    /// - Transitions active sessions to [`AgentExecutionState::Interrupted`].
    /// - Cancels active subagents with `error = "Interrupted by restart"` when empty.
    /// - Synchronizes legacy `total_tokens`/`total_cost_usd` fields with `usage`.
    /// - Ensures `usage.total_sessions` is at least `sessions.len()`.
    /// - Reports orphaned directories under `<data_dir>/freehand/` without deleting them.
    ///
    /// Persists changes if any state was modified and returns all warnings/notices.
    pub fn reconcile_on_startup(&mut self) -> Vec<String> {
        let span = tracing::info_span!("recovery_reconcile");
        let _span_guard = span.enter();
        let mut warnings = Vec::new();
        let mut mutated = false;

        for session in &mut self.data.sessions {
            if reconcile_session(session, &mut warnings) {
                mutated = true;
            }
        }

        if migrate_provider_identity(&mut self.data) {
            mutated = true;
        }

        let session_count = u64::try_from(self.data.sessions.len()).unwrap_or(u64::MAX);
        if self.data.usage.total_sessions < session_count {
            self.data.usage.total_sessions = session_count;
            mutated = true;
        }

        let known_ids: BTreeSet<&str> = self.data.sessions.iter().map(|s| s.id.as_str()).collect();
        warnings.extend(collect_orphaned_freehand_dirs(&self.data_dir, &known_ids));

        let unowned: Vec<String> = self
            .data
            .models
            .iter()
            .filter(|m| m.provider_id.is_empty() && !m.provider.trim().is_empty())
            .map(|m| m.id.clone())
            .collect();
        if !unowned.is_empty() {
            warnings.push(format!(
                "Legacy models {unowned:?} have no owning provider recorded; re-fetch them to bind a stable provider ID."
            ));
        }

        if mutated && let Err(err) = self.save() {
            warnings.push(format!(
                "Failed to save startup reconciliation changes: {err}"
            ));
        }
        tracing::info!(
            mutated,
            warnings = warnings.len(),
            "startup reconciliation finished"
        );
        warnings
    }
}

fn reconcile_session(session: &mut Session, warnings: &mut Vec<String>) -> bool {
    let mut mutated = false;

    if session.last_state.is_active() {
        session.last_state = AgentExecutionState::Interrupted;
        mutated = true;
        warnings.push(format!(
            "Session \"{}\" ({}) was interrupted during the previous run and marked Interrupted.",
            session.title,
            session.id.as_str()
        ));
    }

    for sub in &mut session.subagents {
        if sub.status.is_active() {
            sub.status = SubagentStatus::Cancelled;
            if sub.error.as_deref().is_none_or(str::is_empty) {
                sub.error = Some("Interrupted by restart".to_owned());
            }
            mutated = true;
            warnings.push(format!(
                "Subagent \"{}\" ({}) in session {} was cancelled after restart.",
                sub.role,
                sub.id.as_str(),
                session.id.as_str()
            ));
        }
    }

    if session.usage.total_runs > 0 {
        let cost_diff = (session.total_cost_usd - session.usage.total_cost_usd).abs();
        if session.total_tokens != session.usage.total_tokens || cost_diff > f64::EPSILON {
            session.total_tokens = session.usage.total_tokens;
            session.total_cost_usd = session.usage.total_cost_usd;
            mutated = true;
        }
    } else if session.total_tokens > 0 || session.total_cost_usd > 0.0 {
        session.usage.total_tokens = session.total_tokens;
        session.usage.total_cost_usd = session.total_cost_usd;
        mutated = true;
    }

    mutated
}

fn collect_orphaned_freehand_dirs(data_dir: &Path, known_ids: &BTreeSet<&str>) -> Vec<String> {
    let freehand_root = data_dir.join(FREEHAND_DIR);
    if !freehand_root.is_dir() {
        return Vec::new();
    }

    let entries = match std::fs::read_dir(&freehand_root) {
        Ok(entries) => entries,
        Err(err) => {
            return vec![format!(
                "Could not scan freehand directory {}: {err}",
                freehand_root.display()
            )];
        }
    };

    let mut orphans = Vec::new();
    for entry in entries.flatten() {
        if !entry.file_type().is_ok_and(|ft| ft.is_dir()) {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if !known_ids.contains(name.as_str()) {
            orphans.push(name);
        }
    }
    orphans.sort();
    orphans
        .into_iter()
        .map(|name| format!("Orphaned freehand session directory detected (not deleted): {name}"))
        .collect()
}

/// One-time backwards-compatible migration resolving legacy
/// `ModelConfig.provider` display names to stable `ProviderId` values.
///
/// A legacy model is bound to the provider whose display name matches when
/// that name is unique across saved providers. Ambiguous names (zero or
/// multiple providers) are left explicitly unowned (`provider_id` empty)
/// rather than guessed, so renaming a provider can never silently rebind a
/// model to the wrong owner.
fn migrate_provider_identity(data: &mut PersistedData) -> bool {
    let mut name_counts: BTreeMap<String, usize> = BTreeMap::new();
    for prov in &data.providers {
        *name_counts.entry(prov.name.clone()).or_default() += 1;
    }
    let unique_providers: BTreeMap<&str, &ProviderId> = data
        .providers
        .iter()
        .filter(|prov| name_counts[prov.name.as_str()] == 1)
        .map(|prov| (prov.name.as_str(), &prov.id))
        .collect();
    let mut mutated = false;
    for model in &mut data.models {
        if model.provider_id.is_empty() && !model.provider.trim().is_empty() {
            if let Some(&pid) = unique_providers.get(model.provider.trim()) {
                model.provider_id = pid.clone();
                mutated = true;
            }
        }
    }
    mutated
}
