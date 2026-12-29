//! Content-addressed artifact store, ownership binding, head/tail excerpts,
//! reference-aware GC, and authorized `read_artifact` access (`G1`, `G3`, `GRB-6`, `GRC-3`,
//! `GRC-7`, `GRA-6`, `GRE-2..4`, Audit C).
//!
//! Layout: `<data_dir>/artifacts/<sha2[0..2]>/<sha2>` with ownership index at
//! `<data_dir>/artifacts/index.json` (zero extra `SQLite` migration). On Unix, directories use
//! mode `0o700` and files use mode `0o600`. On Windows, `%APPDATA%\openagent\artifacts` inherits
//! the per-user profile ACL; symlinks and reparse points (including NTFS junctions) are rejected
//! via `symlink_metadata` + `FILE_ATTRIBUTE_REPARSE_POINT` before every open, write, or delete.

mod gc;
mod types;

use types::OwnershipIndex;
#[cfg(test)]
pub(crate) use types::READ_ARTIFACT_LIVE_ENABLED;
pub use types::{
    ArtifactError, ArtifactExcerpt, ArtifactMeta, ArtifactQuotas, ArtifactReadResult,
    ArtifactScope, EXCERPT_HEAD_BYTES, EXCERPT_TAIL_BYTES, EXCERPT_TOTAL_BYTES, GcReport,
    MAX_APP_ARTIFACT_BYTES, MAX_ARTIFACT_BYTES, MAX_READ_ARTIFACT_BYTES, MAX_RUN_ARTIFACT_BYTES,
    MAX_SESSION_ARTIFACT_BYTES,
};

use super::policy_gate::PolicyEpochGate;
use crate::db::ArtifactExists;
use crate::gateway::handle::CancelObserver;
use crate::store::{now_ms, retry_windows_rename};
use cap_std::ambient_authority;
use cap_std::fs::{Dir, OpenOptions};
use openagent_protocol::policy::PolicyGeneration;
use sha2::{Digest as _, Sha256};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

const ARTIFACTS_DIR: &str = "artifacts";
const INDEX_FILE: &str = "index.json";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// Validates that `id` is exactly 64 lowercase ASCII hex characters.
#[must_use]
pub fn is_valid_artifact_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    bytes.len() == 64 && bytes.iter().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub(super) fn is_valid_shard(shard: &str) -> bool {
    let bytes = shard.as_bytes();
    bytes.len() == 2 && bytes.iter().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub(super) fn is_symlink_or_reparse(meta: &std::fs::Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt as _;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
            return true;
        }
    }
    false
}

#[cfg(unix)]
fn set_private_dir_mode(path: &Path) {
    use std::os::unix::fs::PermissionsExt as _;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700));
}

#[cfg(not(unix))]
fn set_private_dir_mode(_path: &Path) {}

#[cfg(unix)]
fn set_private_file_mode(file: &cap_std::fs::File) {
    use std::os::unix::fs::PermissionsExt as _;
    if let Ok(cloned) = file.try_clone() {
        let _ = cloned
            .into_std()
            .set_permissions(std::fs::Permissions::from_mode(0o600));
    }
}

#[cfg(not(unix))]
fn set_private_file_mode(_file: &cap_std::fs::File) {}

fn floor_char_boundary(s: &str, index: usize) -> usize {
    let mut i = index.min(s.len());
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn ceil_char_boundary(s: &str, index: usize) -> usize {
    let mut i = index.min(s.len());
    while i < s.len() && !s.is_char_boundary(i) {
        i += 1;
    }
    i
}

fn scrub_str(msg: &str, data_dir: &Path, root_path: &Path) -> String {
    let mut out = msg.to_owned();
    for (needle, replacement) in [
        (root_path.to_string_lossy().into_owned(), "<artifact-store>"),
        (
            root_path.to_string_lossy().replace('\\', "/"),
            "<artifact-store>",
        ),
        (data_dir.to_string_lossy().into_owned(), "<data-dir>"),
        (data_dir.to_string_lossy().replace('\\', "/"), "<data-dir>"),
    ] {
        if !needle.is_empty() {
            out = out.replace(&needle, replacement);
        }
    }
    out
}

/// Builds a deterministic UTF-8-safe head/tail excerpt capped to [`EXCERPT_TOTAL_BYTES`].
#[must_use]
pub fn build_head_tail_excerpt(artifact_id: &str, content: &str) -> ArtifactExcerpt {
    let original_bytes = u64::try_from(content.len()).unwrap_or(u64::MAX);
    if content.len() <= EXCERPT_TOTAL_BYTES {
        return ArtifactExcerpt {
            artifact_id: artifact_id.to_owned(),
            original_bytes,
            truncated: false,
            content: content.to_owned(),
        };
    }
    let marker = format!(
        "\n\n[artifact truncated: original_bytes={original_bytes}, truncated=true, artifact_id={artifact_id}]\n\n"
    );
    let remaining = EXCERPT_TOTAL_BYTES.saturating_sub(marker.len());
    let head_budget = (remaining / 2).min(EXCERPT_HEAD_BYTES);
    let tail_budget = (remaining - head_budget).min(EXCERPT_TAIL_BYTES);
    let head_end = floor_char_boundary(content, head_budget);
    let tail_start = ceil_char_boundary(content, content.len().saturating_sub(tail_budget));
    let mut out = String::with_capacity(head_end + marker.len() + (content.len() - tail_start));
    out.push_str(&content[..head_end]);
    out.push_str(&marker);
    out.push_str(&content[tail_start..]);
    ArtifactExcerpt {
        artifact_id: artifact_id.to_owned(),
        original_bytes,
        truncated: true,
        content: out,
    }
}

/// Handle-based content-addressed artifact store rooted at `<data_dir>/artifacts`.
pub struct ArtifactStore {
    pub(super) data_dir: PathBuf,
    pub(super) root_path: PathBuf,
    pub(super) root_dir: Dir,
    quotas: ArtifactQuotas,
    pub(super) index_lock: Mutex<()>,
}

impl ArtifactStore {
    /// Opens `<data_dir>/artifacts` with default quotas.
    ///
    /// # Errors
    ///
    /// Returns [`ArtifactError`] if the root directory is a symlink or cannot be opened.
    pub fn open(data_dir: &Path) -> Result<Self, ArtifactError> {
        Self::with_quotas(data_dir, ArtifactQuotas::default())
    }

    /// Opens `<data_dir>/artifacts` with custom quotas.
    ///
    /// # Errors
    ///
    /// Returns [`ArtifactError`] if the root directory is a symlink or cannot be opened.
    pub fn with_quotas(data_dir: &Path, quotas: ArtifactQuotas) -> Result<Self, ArtifactError> {
        let root_path = data_dir.join(ARTIFACTS_DIR);
        if let Ok(meta) = std::fs::symlink_metadata(&root_path)
            && (is_symlink_or_reparse(&meta) || !meta.is_dir())
        {
            return Err(ArtifactError::SymlinkRejected);
        }
        std::fs::create_dir_all(&root_path)
            .map_err(|e| ArtifactError::Io(scrub_str(&e.to_string(), data_dir, &root_path)))?;
        set_private_dir_mode(&root_path);
        let root_dir = Dir::open_ambient_dir(&root_path, ambient_authority())
            .map_err(|e| ArtifactError::Io(scrub_str(&e.to_string(), data_dir, &root_path)))?;
        Ok(Self {
            data_dir: data_dir.to_path_buf(),
            root_path,
            root_dir,
            quotas,
            index_lock: Mutex::new(()),
        })
    }

    fn scrub(&self, msg: &str) -> String {
        scrub_str(msg, &self.data_dir, &self.root_path)
    }

    fn io_err(&self, err: &std::io::Error) -> ArtifactError {
        ArtifactError::Io(self.scrub(&err.to_string()))
    }

    fn check_gate(
        cancel: &CancelObserver,
        policy_gate: Option<(&PolicyEpochGate, PolicyGeneration)>,
    ) -> Result<(), ArtifactError> {
        if cancel.is_cancelled() {
            return Err(ArtifactError::Cancelled);
        }
        if let Some((gate, pinned)) = policy_gate
            && gate.live_generation() != pinned
        {
            return Err(ArtifactError::PolicyRevoked);
        }
        Ok(())
    }

    pub(super) fn open_shard(
        &self,
        shard: &str,
        create: bool,
    ) -> Result<Option<Dir>, ArtifactError> {
        if !is_valid_shard(shard) {
            return Err(ArtifactError::InvalidId);
        }
        let shard_path = self.root_path.join(shard);
        match std::fs::symlink_metadata(&shard_path) {
            Ok(meta) if is_symlink_or_reparse(&meta) => {
                return Err(ArtifactError::SymlinkRejected);
            }
            Ok(meta) if !meta.is_dir() => {
                return Err(ArtifactError::Io(
                    "artifact shard is not a directory".to_owned(),
                ));
            }
            Ok(_) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                if !create {
                    return Ok(None);
                }
                self.root_dir
                    .create_dir(shard)
                    .map_err(|e| self.io_err(&e))?;
                set_private_dir_mode(&shard_path);
            }
            Err(err) => return Err(self.io_err(&err)),
        }
        let dir = self.root_dir.open_dir(shard).map_err(|e| self.io_err(&e))?;
        Ok(Some(dir))
    }

    fn atomic_write_in_dir(
        &self,
        dir: &Dir,
        name: &str,
        bytes: &[u8],
    ) -> Result<(), ArtifactError> {
        let pid = std::process::id();
        let (tmp_name, mut file) = loop {
            let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let candidate = format!(".tmp-{pid}-{seq}");
            let mut opts = OpenOptions::new();
            opts.write(true).create_new(true);
            match dir.open_with(&candidate, &opts) {
                Ok(file) => break (candidate, file),
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(err) => return Err(self.io_err(&err)),
            }
        };
        set_private_file_mode(&file);
        let write_res = file.write_all(bytes).and_then(|()| file.sync_all());
        drop(file);
        if let Err(err) = write_res {
            let _ = dir.remove_file(&tmp_name);
            return Err(self.io_err(&err));
        }
        if let Err(err) =
            retry_windows_rename(|| dir.rename(&tmp_name, dir, name), std::thread::sleep)
        {
            let _ = dir.remove_file(&tmp_name);
            return Err(self.io_err(&err));
        }
        Ok(())
    }

    fn read_blob_verified(&self, artifact_id: &str) -> Result<Vec<u8>, ArtifactError> {
        if !is_valid_artifact_id(artifact_id) {
            return Err(ArtifactError::InvalidId);
        }
        let shard = &artifact_id[..2];
        let Some(shard_dir) = self.open_shard(shard, false)? else {
            return Err(ArtifactError::NotFound);
        };
        let blob_path = self.root_path.join(shard).join(artifact_id);
        let meta = match std::fs::symlink_metadata(&blob_path) {
            Ok(meta) => meta,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return Err(ArtifactError::NotFound);
            }
            Err(err) => return Err(self.io_err(&err)),
        };
        if is_symlink_or_reparse(&meta) {
            return Err(ArtifactError::SymlinkRejected);
        }
        if !meta.is_file() {
            return Err(ArtifactError::Io(
                "artifact entry is not a regular file".to_owned(),
            ));
        }
        let limit = self.quotas.artifact_bytes.saturating_add(1);
        let file = shard_dir.open(artifact_id).map_err(|e| self.io_err(&e))?;
        let mut bytes = Vec::new();
        file.take(limit)
            .read_to_end(&mut bytes)
            .map_err(|e| self.io_err(&e))?;
        if sha256_hex(&bytes) != artifact_id {
            return Err(ArtifactError::CorruptIntegrity);
        }
        Ok(bytes)
    }

    pub(in crate::session::freehand::artifacts) fn load_index(
        &self,
    ) -> Result<OwnershipIndex, ArtifactError> {
        let index_path = self.root_path.join(INDEX_FILE);
        match std::fs::symlink_metadata(&index_path) {
            Ok(meta) if is_symlink_or_reparse(&meta) => {
                return Err(ArtifactError::SymlinkRejected);
            }
            Ok(_) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return Ok(OwnershipIndex::default());
            }
            Err(err) => return Err(self.io_err(&err)),
        }
        let mut file = self
            .root_dir
            .open(INDEX_FILE)
            .map_err(|e| self.io_err(&e))?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes).map_err(|e| self.io_err(&e))?;
        serde_json::from_slice(&bytes)
            .map_err(|e| ArtifactError::Io(self.scrub(&format!("invalid index: {e}"))))
    }

    pub(in crate::session::freehand::artifacts) fn save_index(
        &self,
        index: &OwnershipIndex,
    ) -> Result<(), ArtifactError> {
        let bytes =
            serde_json::to_vec(index).map_err(|e| ArtifactError::Io(self.scrub(&e.to_string())))?;
        self.atomic_write_in_dir(&self.root_dir, INDEX_FILE, &bytes)
    }

    fn check_quotas(
        &self,
        index: &OwnershipIndex,
        scope: &ArtifactScope,
        run_id: &str,
        artifact_id: &str,
        byte_len: u64,
        blob_exists: bool,
    ) -> Result<(), ArtifactError> {
        let mut app_sizes: BTreeMap<&str, u64> = BTreeMap::new();
        let mut sess_sizes: BTreeMap<&str, u64> = BTreeMap::new();
        let mut run_sizes: BTreeMap<&str, u64> = BTreeMap::new();
        for (id, owners) in &index.entries {
            if let Some(first) = owners.first() {
                app_sizes.entry(id.as_str()).or_insert(first.byte_len);
            }
            for meta in owners {
                if meta.workspace == scope.workspace && meta.session_id == scope.session_id {
                    sess_sizes.entry(id.as_str()).or_insert(meta.byte_len);
                    if meta.agent_scope == scope.agent_scope && meta.run_id == run_id {
                        run_sizes.entry(id.as_str()).or_insert(meta.byte_len);
                    }
                }
            }
        }
        let app_used: u64 = app_sizes.values().sum();
        let sess_used: u64 = sess_sizes.values().sum();
        let run_used: u64 = run_sizes.values().sum();
        if !blob_exists
            && !app_sizes.contains_key(artifact_id)
            && app_used.saturating_add(byte_len) > self.quotas.app_bytes
        {
            return Err(ArtifactError::QuotaExceeded {
                scope: "app",
                used: app_used,
                requested: byte_len,
                limit: self.quotas.app_bytes,
            });
        }
        if !sess_sizes.contains_key(artifact_id)
            && sess_used.saturating_add(byte_len) > self.quotas.session_bytes
        {
            return Err(ArtifactError::QuotaExceeded {
                scope: "session",
                used: sess_used,
                requested: byte_len,
                limit: self.quotas.session_bytes,
            });
        }
        if !run_sizes.contains_key(artifact_id)
            && run_used.saturating_add(byte_len) > self.quotas.run_bytes
        {
            return Err(ArtifactError::QuotaExceeded {
                scope: "run",
                used: run_used,
                requested: byte_len,
                limit: self.quotas.run_bytes,
            });
        }
        Ok(())
    }

    /// Stores `bytes` content-addressed under `<data_dir>/artifacts/<sha2[0..2]>/<sha2>`.
    ///
    /// Writes blob + `sync_all()` + rename strictly before updating `index.json` (Audit C).
    ///
    /// # Errors
    ///
    /// Returns [`ArtifactError`] on quota, symlink, integrity, or I/O failure.
    pub fn put(
        &self,
        scope: &ArtifactScope,
        run_id: &str,
        bytes: &[u8],
        mime_type: &str,
        is_binary: bool,
        extra_secrets: &[String],
    ) -> Result<ArtifactMeta, ArtifactError> {
        let scrubbed_storage;
        let effective_bytes = if !is_binary && let Ok(text) = std::str::from_utf8(bytes) {
            scrubbed_storage = crate::secrets::scrub_text_with_registry(text, extra_secrets);
            scrubbed_storage.as_bytes()
        } else {
            bytes
        };
        let byte_len = u64::try_from(effective_bytes.len()).unwrap_or(u64::MAX);
        if byte_len > self.quotas.artifact_bytes {
            return Err(ArtifactError::QuotaExceeded {
                scope: "artifact",
                used: 0,
                requested: byte_len,
                limit: self.quotas.artifact_bytes,
            });
        }
        let artifact_id = sha256_hex(effective_bytes);
        let _guard = self
            .index_lock
            .lock()
            .map_err(|_| ArtifactError::Io("artifact index lock poisoned".to_owned()))?;
        let shard_dir = self
            .open_shard(&artifact_id[..2], true)?
            .ok_or_else(|| ArtifactError::Io("failed to open artifact shard".to_owned()))?;
        let blob_exists = match self.read_blob_verified(&artifact_id) {
            Ok(_) => true,
            Err(ArtifactError::NotFound) => false,
            Err(err) => return Err(err),
        };
        let mut index = self.load_index()?;
        if let Some(existing) = index
            .entries
            .get(&artifact_id)
            .and_then(|list| list.iter().find(|m| scope.matches(m) && m.run_id == run_id))
            && blob_exists
        {
            return Ok(existing.clone());
        }
        self.check_quotas(&index, scope, run_id, &artifact_id, byte_len, blob_exists)?;
        if !blob_exists {
            self.atomic_write_in_dir(&shard_dir, &artifact_id, effective_bytes)?;
        }
        let meta = ArtifactMeta {
            artifact_id: artifact_id.clone(),
            workspace: scope.workspace.clone(),
            session_id: scope.session_id.clone(),
            agent_scope: scope.agent_scope.clone(),
            run_id: run_id.to_owned(),
            byte_len,
            mime_type: mime_type.to_owned(),
            is_binary,
            created_at_ms: now_ms(),
        };
        index
            .entries
            .entry(artifact_id)
            .or_default()
            .push(meta.clone());
        self.save_index(&index)?;
        Ok(meta)
    }

    /// Authorized range read enforcing scope ownership, text-only check, integrity check,
    /// cancellation, and policy epoch gate.
    ///
    /// # Errors
    ///
    /// Returns [`ArtifactError`] on denial, cancellation, revocation, corruption, or I/O failure.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn read_text_range(
        &self,
        scope: &ArtifactScope,
        artifact_id: &str,
        offset: u64,
        max_bytes: usize,
        cancel: &CancelObserver,
        policy_gate: Option<(&PolicyEpochGate, PolicyGeneration)>,
        extra_secrets: &[String],
    ) -> Result<ArtifactReadResult, ArtifactError> {
        Self::check_gate(cancel, policy_gate)?;
        if !is_valid_artifact_id(artifact_id) {
            return Err(ArtifactError::InvalidId);
        }
        let meta = {
            let _guard = self
                .index_lock
                .lock()
                .map_err(|_| ArtifactError::Io("artifact index lock poisoned".to_owned()))?;
            let index = self.load_index()?;
            let owners = index
                .entries
                .get(artifact_id)
                .ok_or(ArtifactError::NotFound)?;
            owners
                .iter()
                .find(|m| scope.matches(m))
                .cloned()
                .ok_or(ArtifactError::AccessDenied)?
        };
        if meta.is_binary {
            return Err(ArtifactError::BinaryArtifact);
        }
        let bytes = self.read_blob_verified(artifact_id)?;
        Self::check_gate(cancel, policy_gate)?;
        let text = std::str::from_utf8(&bytes).map_err(|_| ArtifactError::BinaryArtifact)?;
        let total_bytes = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        let cap = max_bytes.min(MAX_READ_ARTIFACT_BYTES);
        let raw_start = usize::try_from(offset)
            .unwrap_or(bytes.len())
            .min(bytes.len());
        let start = ceil_char_boundary(text, raw_start);
        let raw_end = start.saturating_add(cap).min(bytes.len());
        let end = floor_char_boundary(text, raw_end);
        let slice = &text[start..end];
        let scrubbed_slice = crate::secrets::scrub_text_with_registry(slice, extra_secrets);
        Ok(ArtifactReadResult {
            artifact_id: artifact_id.to_owned(),
            offset: u64::try_from(start).unwrap_or(u64::MAX),
            byte_len: u64::try_from(scrubbed_slice.len()).unwrap_or(u64::MAX),
            total_bytes,
            has_more: end < bytes.len(),
            content: scrubbed_slice,
        })
    }
}

impl ArtifactExists for ArtifactStore {
    fn exists(&self, artifact_id: &str) -> bool {
        self.read_blob_verified(artifact_id).is_ok()
    }
}

/// Oversized scrubbed tool output awaiting durable artifact publication before T4 commit.
#[derive(Debug, Clone)]
pub(crate) struct PendingToolArtifact {
    /// Scrubbed full UTF-8 output bytes to store in [`ArtifactStore`].
    pub(crate) content: String,
    /// MIME type (`"text/plain"` or `"application/json"` for valid structured JSON per `GRA-6`).
    pub(crate) mime_type: &'static str,
    /// Trailing harness notice/footer appended after the bounded excerpt.
    pub(crate) suffix: String,
    /// Bounded fallback content committed if `ArtifactStore::open` or `put` fails.
    pub(crate) fallback_content: String,
}

/// Returns `true` when `text` trims to a valid structured JSON object or array (`GRA-6`).
pub(crate) fn is_valid_json_container(text: &str) -> bool {
    let trimmed = text.trim();
    (trimmed.starts_with('{') || trimmed.starts_with('['))
        && serde_json::from_str::<serde_json::Value>(trimmed).is_ok()
}

/// Audit C publication order: publishes artifact durably before invoking T4 transcript commit.
///
/// # Errors
///
/// Returns [`ArtifactError`] if publishing or the T4 commit fails.
#[allow(clippy::too_many_arguments)]
pub(crate) fn persist_artifact_then_commit<F>(
    store: &ArtifactStore,
    scope: &ArtifactScope,
    run_id: &str,
    bytes: &[u8],
    mime_type: &str,
    is_binary: bool,
    extra_secrets: &[String],
    commit_t4: F,
) -> Result<ArtifactMeta, ArtifactError>
where
    F: FnOnce(&ArtifactMeta) -> Result<(), String>,
{
    let meta = store.put(scope, run_id, bytes, mime_type, is_binary, extra_secrets)?;
    commit_t4(&meta).map_err(|e| ArtifactError::Io(store.scrub(&e)))?;
    Ok(meta)
}
