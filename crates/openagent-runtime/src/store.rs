//! Atomic local JSON persistence for workspaces, sessions, messages, settings,
//! masked provider entries, discovered models, allow rules, and usage stats.

use openagent_protocol::policy::WorkspaceTrust;
use openagent_protocol::{
    AgentExecutionState, AppSettings, AutomationTask, ChatMessage, HookConfig, InstalledPlugin,
    McpServerConfig, ModelConfig, PluginPermissionPolicy, ProviderConnection, ProviderId, Session,
    SessionCheckpoint, SessionUsage, SubagentStatus, UsageSummary, Workspace,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

const STORE_FILE: &str = "store.json";
const FREEHAND_DIR: &str = "freehand";
const MAX_CHECKPOINTS_PER_SESSION: usize = 25;
static ID_COUNTER: AtomicU64 = AtomicU64::new(1);
static TMP_COUNTER: AtomicU64 = AtomicU64::new(1);

/// Generates a monotonic epoch-millisecond timestamp.
pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Generates a unique prefixed identifier.
pub fn new_id(prefix: &str) -> String {
    let seq = ID_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("{prefix}_{}_{seq}", now_ms())
}

/// Validates that a session identifier is safe to use as a single directory name.
///
/// Rejects empty or whitespace-only values, path separators (`/` and `\`), parent
/// traversal segments (`..`), drive separators (`:`), null or control characters,
/// and leading or trailing dots or whitespace.
///
/// # Errors
///
/// Returns a descriptive error message when `id` violates any safety constraint.
pub fn validate_session_id(id: &str) -> Result<(), String> {
    if id.is_empty() || id.trim().is_empty() {
        return Err("session ID must not be empty or whitespace-only".to_owned());
    }
    if id.starts_with('.') || id.ends_with('.') || id.trim() != id {
        return Err("session ID must not start or end with a dot or whitespace".to_owned());
    }
    if id.contains("..") {
        return Err("session ID must not contain path traversal ('..')".to_owned());
    }
    if id
        .chars()
        .any(|c| matches!(c, '/' | '\\' | ':' | '\0') || c.is_control())
    {
        return Err(
            "session ID must not contain path separators, ':', or control characters".to_owned(),
        );
    }
    Ok(())
}

/// Atomically writes `bytes` to `path` via a unique temporary file, `sync_all`, and rename.
///
/// Cleans up the temporary file on any write, sync, or rename failure.
///
/// # Errors
///
/// Returns an error if the parent directory cannot be created, the temporary file
/// cannot be created, written, or synced, or the final rename fails.
pub fn atomic_write_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent)
        .map_err(|e| format!("failed to create directory {}: {e}", parent.display()))?;

    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("tmp");
    let pid = std::process::id();

    let (tmp_path, mut file) = create_unique_temp_file(parent, stem, pid)?;
    let write_res = file
        .write_all(bytes)
        .and_then(|()| file.sync_all())
        .map_err(|e| format!("failed to write temp file {}: {e}", tmp_path.display()));
    drop(file);
    if let Err(err) = write_res {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err);
    }

    if let Err(err) = std::fs::rename(&tmp_path, path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(format!(
            "failed to rename {} to {}: {err}",
            tmp_path.display(),
            path.display()
        ));
    }

    Ok(())
}

fn create_unique_temp_file(
    parent: &Path,
    stem: &str,
    pid: u32,
) -> Result<(PathBuf, std::fs::File), String> {
    loop {
        let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let candidate = parent.join(format!("{stem}.{pid}.{seq}.tmp"));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => return Ok((candidate, file)),
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(err) => {
                return Err(format!(
                    "failed to create temp file {}: {err}",
                    candidate.display()
                ));
            }
        }
    }
}

fn backup_corrupt_store(data_dir: &Path, path: &Path) -> Result<PathBuf, String> {
    let ts = now_secs();
    let mut backup = data_dir.join(format!("store.corrupt.{ts}.json"));
    if backup.exists() {
        let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        backup = data_dir.join(format!("store.corrupt.{ts}.{seq}.json"));
    }
    std::fs::copy(path, &backup)
        .map_err(|e| format!("failed to copy corrupt store to {}: {e}", backup.display()))?;
    Ok(backup)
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

/// Resolves the default per-user data directory (`%APPDATA%\openagent` on Windows).
pub fn default_data_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    if let Ok(appdata) = std::env::var("APPDATA")
        && !appdata.trim().is_empty()
    {
        return PathBuf::from(appdata).join("openagent");
    }
    if let Ok(home) = std::env::var("HOME")
        && !home.trim().is_empty()
    {
        return PathBuf::from(home).join(".openagent");
    }
    PathBuf::from(".openagent")
}

/// Complete persisted application snapshot (never contains raw API keys).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersistedData {
    /// Global application settings.
    #[serde(default)]
    pub settings: AppSettings,
    /// Saved project workspaces.
    #[serde(default)]
    pub workspaces: Vec<Workspace>,
    /// Saved conversation sessions.
    #[serde(default)]
    pub sessions: Vec<Session>,
    /// Transcript messages keyed by session ID string.
    #[serde(default)]
    pub messages: BTreeMap<String, Vec<ChatMessage>>,
    /// Provider connection metadata (keys live exclusively in [`crate::SecretStore`]).
    #[serde(default)]
    pub providers: Vec<ProviderConnection>,
    /// Cached model definitions discovered from providers.
    #[serde(default)]
    pub models: Vec<ModelConfig>,
    /// Persistent permission allow patterns (e.g. `bash:cargo*`).
    #[serde(default)]
    pub allow_rules: Vec<String>,
    /// Persistent permission deny patterns (e.g. `bash:rm*`).
    ///
    /// Explicit deny rules always win over allow rules, session grants, and
    /// Bypass mode in the policy resolver.
    #[serde(default)]
    pub deny_rules: Vec<String>,
    /// Aggregate usage counters.
    #[serde(default)]
    pub usage: UsageSummary,
    /// Configured MCP server connections.
    #[serde(default)]
    pub mcp_servers: Vec<McpServerConfig>,
    /// Skill IDs explicitly disabled by the user.
    #[serde(default)]
    pub disabled_skills: Vec<String>,
    /// Skill IDs actively injected into agent prompts.
    #[serde(default)]
    pub active_skills: Vec<String>,
    /// Configured lifecycle shell hooks.
    #[serde(default)]
    pub hooks: Vec<HookConfig>,
    /// Installed plugin records managed under `<data_dir>/plugins/`.
    #[serde(default)]
    pub installed_plugins: Vec<InstalledPlugin>,
    /// Per-plugin permission policies keyed by plugin ID.
    #[serde(default)]
    pub plugin_permissions: BTreeMap<String, PluginPermissionPolicy>,
    /// Saved session checkpoints for rollback and recovery.
    #[serde(default)]
    pub checkpoints: Vec<SessionCheckpoint>,
    /// Saved workspace automation tasks.
    #[serde(default)]
    pub automations: Vec<AutomationTask>,
    /// Workspace trust records keyed by normalized absolute workspace path.
    ///
    /// Managed through [`crate::trust`]; a missing key means untrusted (fail
    /// closed). Records carry only level, grant time, and an optional note —
    /// never secrets.
    #[serde(default)]
    pub workspace_trust: BTreeMap<String, WorkspaceTrust>,
    /// Trusted instruction bundles keyed by session ID string, current bundle
    /// plus bounded version history.
    ///
    /// Managed through [`crate::instructions`]. A stored bundle is hash
    /// verified on deserialization, so a tampered entry fails the store load
    /// closed with a startup warning instead of being used.
    #[serde(default)]
    pub instruction_bundles: BTreeMap<String, crate::instructions::SessionBundles>,
}

/// Atomic file-backed local database for the standalone GPUI desktop app.
#[derive(Debug)]
pub struct LocalStore {
    data_dir: PathBuf,
    path: PathBuf,
    data: PersistedData,
    startup_warnings: Vec<String>,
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
        self.data.messages.insert(session_id.to_owned(), messages);
        self.save()
    }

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
        self.save()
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

#[cfg(test)]
mod tests {
    use super::*;
    use openagent_protocol::{
        CheckpointId, EffortLevel, ExecutionEnv, MessageId, MessageRole, PermissionMode, RunUsage,
        SessionId, SubagentId, SubagentRecord,
    };

    struct TempDirGuard(PathBuf);

    impl TempDirGuard {
        fn new(label: &str) -> Result<Self, String> {
            let dir = std::env::temp_dir().join(format!(
                "openagent_store_test_{}_{}_{label}",
                std::process::id(),
                new_id("tmp")
            ));
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            Ok(Self(dir))
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn sample_session(id: &str, title: &str) -> Session {
        Session {
            id: SessionId::new(id),
            title: title.to_owned(),
            workspace_id: None,
            workspace_path: None,
            branch: None,
            env: ExecutionEnv::Local,
            model: "test-model".to_owned(),
            provider_id: None,
            permission_mode: PermissionMode::Ask,
            effort: EffortLevel::Medium,
            pinned: false,
            archived: false,
            updated_at: 1,
            total_tokens: 0,
            total_cost_usd: 0.0,
            plan: Vec::new(),
            last_state: AgentExecutionState::Idle,
            usage: SessionUsage::default(),
            runs: Vec::new(),
            applied_run_ids: Vec::new(),
            subagents: Vec::new(),
        }
    }

    #[test]
    fn validate_session_id_rejects_unsafe_and_accepts_valid() {
        for bad in [
            "",
            "   ",
            "../x",
            "..",
            "a/b",
            "a\\b",
            "C:\\foo",
            "a\0b",
            "a\nb",
            "a\tb",
            ".hidden",
            "trailing.",
            " leading",
            "trailing ",
        ] {
            assert!(
                validate_session_id(bad).is_err(),
                "expected invalid session ID to be rejected: {bad:?}"
            );
        }

        for good in ["sess_abc123", "session-1.2", "s1"] {
            assert!(
                validate_session_id(good).is_ok(),
                "expected valid session ID to be accepted: {good:?}"
            );
        }
    }

    // `atomic_write_file` always emits lowercase `.tmp` suffixes, so the
    // case-sensitive suffix check below is intentional.
    #[allow(clippy::case_sensitive_file_extension_comparisons)]
    #[test]
    fn atomic_write_file_writes_valid_json_without_leftover_tmp() -> Result<(), String> {
        let dir = TempDirGuard::new("atomic")?;
        let target = dir.path().join("store.json");
        let payload =
            serde_json::to_vec_pretty(&PersistedData::default()).map_err(|e| e.to_string())?;

        atomic_write_file(&target, &payload)?;

        let written = std::fs::read_to_string(&target).map_err(|e| e.to_string())?;
        let _parsed: PersistedData = serde_json::from_str(&written).map_err(|e| e.to_string())?;

        let entries = std::fs::read_dir(dir.path()).map_err(|e| e.to_string())?;
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            assert!(!name.ends_with(".tmp"), "leftover temp file found: {name}");
        }
        Ok(())
    }

    #[test]
    fn legacy_store_without_extension_fields_deserializes_and_roundtrips() -> Result<(), String> {
        use openagent_protocol::{
            CredentialSpec, InstalledPlugin, PluginPermissionPolicy, PluginSource,
            ToolApprovalDefault,
        };
        let legacy = r#"{
            "mcpServers": [
                {
                    "id": "mcp_old",
                    "name": "Legacy MCP",
                    "transport": "stdio",
                    "command": "node",
                    "args": ["srv.js"],
                    "enabled": true
                }
            ],
            "disabledSkills": ["old-skill"],
            "activeSkills": [],
            "hooks": [
                {
                    "id": "h_old",
                    "name": "Old Hook",
                    "trigger": "post_tool_use",
                    "command": "echo hi",
                    "enabled": true
                }
            ]
        }"#;
        let mut parsed: PersistedData = serde_json::from_str(legacy).map_err(|e| e.to_string())?;
        assert_eq!(parsed.mcp_servers.len(), 1);
        assert_eq!(
            parsed.mcp_servers[0].default_policy,
            ToolApprovalDefault::Ask
        );
        assert!(parsed.mcp_servers[0].plugin_id.is_none());
        assert_eq!(
            parsed.installed_plugins,
            [] as [openagent_protocol::InstalledPlugin; 0]
        );
        assert!(parsed.plugin_permissions.is_empty());
        assert!(parsed.hooks[0].plugin_id.is_none());

        parsed.installed_plugins.push(InstalledPlugin {
            id: "github".to_owned(),
            name: "GitHub".to_owned(),
            version: "1.0.0".to_owned(),
            description: "GitHub integration".to_owned(),
            category: "GitHub".to_owned(),
            author: "OpenAgent".to_owned(),
            license: "MIT".to_owned(),
            repository: String::new(),
            source: PluginSource::Catalog {
                catalog_id: "github".to_owned(),
            },
            install_path: "/plugins/github".to_owned(),
            enabled: true,
            installed_at: 100,
            updated_at: 100,
            mcp_server_ids: vec!["github__api".to_owned()],
            skill_ids: Vec::new(),
            hook_ids: Vec::new(),
            credentials: vec![CredentialSpec {
                env_var: "GITHUB_PERSONAL_ACCESS_TOKEN".to_owned(),
                label: "GitHub Token".to_owned(),
                description: "PAT".to_owned(),
                required: true,
                secret: true,
            }],
        });
        parsed.plugin_permissions.insert(
            "github".to_owned(),
            PluginPermissionPolicy {
                default_mcp_policy: ToolApprovalDefault::Ask,
                allowed_tools: vec!["list_issues".to_owned()],
                denied_tools: Vec::new(),
                allow_network: true,
                allow_shell_hooks: false,
            },
        );
        let encoded = serde_json::to_string(&parsed).map_err(|e| e.to_string())?;
        let redecoded: PersistedData = serde_json::from_str(&encoded).map_err(|e| e.to_string())?;
        assert_eq!(redecoded.installed_plugins.len(), 1);
        assert_eq!(redecoded.installed_plugins[0].id, "github");
        assert_eq!(
            redecoded.plugin_permissions["github"].allowed_tools,
            vec!["list_issues".to_owned()]
        );
        Ok(())
    }

    #[test]
    fn delete_session_with_files_removes_dir_and_blocks_traversal() -> Result<(), String> {
        let root = TempDirGuard::new("delete")?;
        let data_dir = root.path().join("data");
        let outside_dir = root.path().join("outside_keep");
        std::fs::create_dir_all(&outside_dir).map_err(|e| e.to_string())?;
        let keep_file = outside_dir.join("keep.txt");
        std::fs::write(&keep_file, "safe").map_err(|e| e.to_string())?;

        let mut store = LocalStore::open(data_dir.clone());
        store
            .data_mut()
            .sessions
            .push(sample_session("sess_ok", "OK"));
        store.set_messages(
            "sess_ok",
            vec![ChatMessage {
                id: MessageId::new("msg_1"),
                session_id: SessionId::new("sess_ok"),
                role: MessageRole::User,
                content: "hello".to_owned(),
                reasoning: None,
                tool_calls: Vec::new(),
                plan: Vec::new(),
                created_at: 1,
                model: None,
                error: None,
                is_streaming: false,
            }],
        )?;
        store.add_checkpoint_with_snapshot(
            SessionCheckpoint {
                id: CheckpointId::new("cp_1"),
                session_id: SessionId::new("sess_ok"),
                label: "snap".to_owned(),
                created_at: 1,
                git_head: None,
                dirty_files: 0,
                messages: Vec::new(),
                plan: Vec::new(),
                transcript_snapshot: None,
                session_usage: SessionUsage::default(),
            },
            Some("[]".to_owned()),
            SessionUsage::default(),
        )?;

        let sess_dir = data_dir.join("freehand").join("sess_ok");
        std::fs::create_dir_all(&sess_dir).map_err(|e| e.to_string())?;
        std::fs::write(sess_dir.join("transcript.json"), "[]").map_err(|e| e.to_string())?;

        assert!(store.delete_session_with_files("../outside_keep").is_err());
        assert!(store.delete_session_with_files("a/b").is_err());
        assert!(store.delete_session_with_files("a\\b").is_err());
        assert!(keep_file.exists());

        let removed = store.delete_session_with_files("sess_ok")?;
        assert!(removed);
        assert!(!sess_dir.exists());
        assert_eq!(
            store.data().sessions,
            [] as [openagent_protocol::Session; 0]
        );
        assert_eq!(
            store.messages_for("sess_ok"),
            [] as [openagent_protocol::ChatMessage; 0]
        );
        assert_eq!(
            store.checkpoints_for("sess_ok"),
            [] as [openagent_protocol::SessionCheckpoint; 0]
        );
        assert!(keep_file.exists());
        Ok(())
    }

    #[test]
    fn reconcile_on_startup_marks_interrupted_cancels_subagents_syncs_totals_and_warns_orphans()
    -> Result<(), String> {
        let root = TempDirGuard::new("reconcile")?;
        let data_dir = root.path().join("data");
        let orphan_dir = data_dir.join("freehand").join("orphan_sess");
        std::fs::create_dir_all(&orphan_dir).map_err(|e| e.to_string())?;

        let mut store = LocalStore::open(data_dir);

        let mut active = sample_session("sess_active", "Active");
        active.last_state = AgentExecutionState::Streaming;
        active.usage.apply_run(&RunUsage {
            run_id: "run_1".to_owned(),
            turns: 2,
            input_tokens: 100,
            cached_tokens: 20,
            output_tokens: 50,
            last_context_tokens: 120,
            cost_usd: 0.75,
            elapsed_secs: 5,
            estimated: false,
            subagent_input_tokens: 0,
            subagent_cached_tokens: 0,
            subagent_output_tokens: 0,
            subagent_cost_usd: 0.0,
        });
        active.total_tokens = 1;
        active.total_cost_usd = 0.01;
        active.subagents.push(SubagentRecord {
            id: SubagentId::new("sub_run"),
            session_id: SessionId::new("sess_active"),
            role: "Runner".to_owned(),
            task: "work".to_owned(),
            status: SubagentStatus::Running,
            activity: "thinking".to_owned(),
            output: None,
            error: None,
            started_at: 1,
            duration_ms: None,
            tokens_used: 0,
            tool_calls_count: 0,
        });
        active.subagents.push(SubagentRecord {
            id: SubagentId::new("sub_done"),
            session_id: SessionId::new("sess_active"),
            role: "Done".to_owned(),
            task: "finished".to_owned(),
            status: SubagentStatus::Completed,
            activity: "done".to_owned(),
            output: Some("ok".to_owned()),
            error: None,
            started_at: 1,
            duration_ms: Some(10),
            tokens_used: 5,
            tool_calls_count: 1,
        });

        let mut legacy = sample_session("sess_legacy", "Legacy");
        legacy.total_tokens = 420;
        legacy.total_cost_usd = 0.25;

        store.data_mut().sessions.push(active);
        store.data_mut().sessions.push(legacy);
        store.save()?;

        let warnings = store.reconcile_on_startup();
        assert!(
            warnings.iter().any(|w| w.contains("orphan_sess")),
            "expected orphan warning in {warnings:?}"
        );
        assert!(orphan_dir.exists());

        let s_active = store
            .data()
            .sessions
            .iter()
            .find(|s| s.id.as_str() == "sess_active")
            .ok_or_else(|| "missing sess_active".to_owned())?;
        assert_eq!(s_active.last_state, AgentExecutionState::Interrupted);
        assert_eq!(s_active.total_tokens, 150);
        assert!((s_active.total_cost_usd - 0.75).abs() < f64::EPSILON);
        assert_eq!(s_active.subagents[0].status, SubagentStatus::Cancelled);
        assert_eq!(
            s_active.subagents[0].error.as_deref(),
            Some("Interrupted by restart")
        );
        assert_eq!(s_active.subagents[1].status, SubagentStatus::Completed);

        let s_legacy = store
            .data()
            .sessions
            .iter()
            .find(|s| s.id.as_str() == "sess_legacy")
            .ok_or_else(|| "missing sess_legacy".to_owned())?;
        assert_eq!(s_legacy.usage.total_tokens, 420);
        assert!((s_legacy.usage.total_cost_usd - 0.25).abs() < f64::EPSILON);
        assert!(store.data().usage.total_sessions >= 2);
        Ok(())
    }

    // The corrupt-store backup writer always emits lowercase `.json`
    // suffixes, so the case-sensitive suffix check below is intentional.
    #[allow(clippy::case_sensitive_file_extension_comparisons)]
    #[test]
    fn open_backs_up_corrupt_store_and_records_warning() -> Result<(), String> {
        let root = TempDirGuard::new("corrupt")?;
        let store_path = root.path().join(STORE_FILE);
        std::fs::write(&store_path, "{ not valid json").map_err(|e| e.to_string())?;

        let mut store = LocalStore::open(root.path().to_path_buf());
        let warnings = store.take_startup_warnings();
        assert_eq!(warnings.len(), 1);
        assert_eq!(
            store.take_startup_warnings(),
            [] as [std::string::String; 0]
        );

        let mut found_backup = false;
        let entries = std::fs::read_dir(root.path()).map_err(|e| e.to_string())?;
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with("store.corrupt.") && name.ends_with(".json") {
                found_backup = true;
            }
        }
        assert!(found_backup, "expected store.corrupt.*.json backup file");
        Ok(())
    }

    #[test]
    fn session_crud_updates_and_rejects_empty_title() -> Result<(), String> {
        let root = TempDirGuard::new("crud")?;
        let mut store = LocalStore::open(root.path().to_path_buf());
        store
            .data_mut()
            .sessions
            .push(sample_session("sess_crud", "Initial"));
        store.save()?;

        assert!(store.rename_session("sess_crud", "   ").is_err());
        assert!(store.rename_session("sess_crud", "  Renamed  ")?);
        assert!(store.toggle_pin_session("sess_crud")?);
        assert!(store.toggle_archive_session("sess_crud")?);
        assert!(!store.rename_session("sess_missing", "Nope")?);

        let reopened = LocalStore::open(root.path().to_path_buf());
        let sess = reopened
            .data()
            .sessions
            .first()
            .ok_or_else(|| "missing session after reopen".to_owned())?;
        assert_eq!(sess.title, "Renamed");
        assert!(sess.pinned);
        assert!(sess.archived);
        Ok(())
    }

    #[test]
    fn workspace_trust_round_trips_through_local_store() -> Result<(), String> {
        let root = TempDirGuard::new("trust_roundtrip")?;
        let data_dir = root.path().to_path_buf();
        let mut store = LocalStore::open(data_dir.clone());
        let path = std::env::temp_dir()
            .join("openagent_trust_store_test")
            .join(format!("ws_{}", std::process::id()));
        let workspace_root = openagent_protocol::policy::WorkspaceRoot::new(&path)?;
        let key = workspace_root.as_str().to_owned();
        store.data_mut().workspace_trust.insert(
            key.clone(),
            WorkspaceTrust::trusted_with_note(1234, "manual grant"),
        );
        store.save()?;

        let saved =
            std::fs::read_to_string(root.path().join(STORE_FILE)).map_err(|e| e.to_string())?;
        assert!(
            saved.contains("\"workspaceTrust\""),
            "expected camelCase workspaceTrust field on disk"
        );

        let reopened = LocalStore::open(data_dir);
        assert_eq!(reopened.startup_warnings(), [] as [std::string::String; 0]);
        let record = reopened
            .data()
            .workspace_trust
            .get(&key)
            .ok_or_else(|| "missing trust record after reopen".to_owned())?;
        assert!(record.is_trusted());
        match record {
            WorkspaceTrust::Trusted {
                granted_at_ms,
                note,
            } => {
                assert_eq!(*granted_at_ms, 1234);
                assert_eq!(note.as_deref(), Some("manual grant"));
            }
            WorkspaceTrust::Untrusted => return Err("expected a trusted record".to_owned()),
        }
        Ok(())
    }

    #[test]
    fn legacy_store_without_workspace_trust_loads_empty() -> Result<(), String> {
        let legacy = r#"{"allowRules": ["bash:cargo*"], "sessions": []}"#;
        let parsed: PersistedData = serde_json::from_str(legacy).map_err(|e| e.to_string())?;
        assert!(parsed.workspace_trust.is_empty());

        let root = TempDirGuard::new("legacy_trust")?;
        std::fs::write(root.path().join(STORE_FILE), legacy).map_err(|e| e.to_string())?;
        let store = LocalStore::open(root.path().to_path_buf());
        assert_eq!(store.startup_warnings(), [] as [std::string::String; 0]);
        assert!(store.data().workspace_trust.is_empty());
        Ok(())
    }

    #[test]
    fn corrupt_workspace_trust_entry_fails_closed() -> Result<(), String> {
        let root = TempDirGuard::new("corrupt_trust")?;
        let corrupt = r#"{"workspaceTrust": {"C:\\repo": {"level": "not-a-level"}}}"#;
        std::fs::write(root.path().join(STORE_FILE), corrupt).map_err(|e| e.to_string())?;

        let store = LocalStore::open(root.path().to_path_buf());
        assert!(
            !store.startup_warnings().is_empty(),
            "corrupt trust entry must record a startup warning"
        );
        assert!(
            store.data().workspace_trust.is_empty(),
            "corrupt trust entries must not load any record"
        );
        Ok(())
    }
}
