//! Types, constants, quotas, and typed errors for the content-addressed artifact store.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;

/// Maximum size of a single stored artifact (`4 MiB`).
pub const MAX_ARTIFACT_BYTES: u64 = 4 * 1024 * 1024;
/// Maximum cumulative artifact bytes owned by one run (`16 MiB`).
pub const MAX_RUN_ARTIFACT_BYTES: u64 = 16 * 1024 * 1024;
/// Maximum cumulative artifact bytes owned by one session (`64 MiB`).
pub const MAX_SESSION_ARTIFACT_BYTES: u64 = 64 * 1024 * 1024;
/// Maximum cumulative artifact bytes stored app-wide (`256 MiB`).
pub const MAX_APP_ARTIFACT_BYTES: u64 = 256 * 1024 * 1024;

/// Maximum head byte budget in deterministic excerpts (`16 KiB`).
pub const EXCERPT_HEAD_BYTES: usize = 16 * 1024;
/// Maximum tail byte budget in deterministic excerpts (`16 KiB`).
pub const EXCERPT_TAIL_BYTES: usize = 16 * 1024;
/// Total byte budget for deterministic head/tail excerpts (`32 KiB`: `16 KiB` head + `16 KiB` tail).
pub const EXCERPT_TOTAL_BYTES: usize = EXCERPT_HEAD_BYTES + EXCERPT_TAIL_BYTES;
/// Maximum bytes returned by a single `read_artifact` call (`64 KiB`).
pub const MAX_READ_ARTIFACT_BYTES: usize = 64 * 1024;

/// Live model-facing `read_artifact` registration and dispatch are enabled with G6 redaction.
#[cfg(test)]
pub(crate) const READ_ARTIFACT_LIVE_ENABLED: bool = true;

pub(super) const INDEX_VERSION: u32 = 1;

/// Configurable byte quotas for [`super::ArtifactStore`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArtifactQuotas {
    /// Per-artifact maximum size in bytes.
    pub artifact_bytes: u64,
    /// Per-run cumulative maximum in bytes.
    pub run_bytes: u64,
    /// Per-session cumulative maximum in bytes.
    pub session_bytes: u64,
    /// App-wide cumulative maximum in bytes.
    pub app_bytes: u64,
}

impl Default for ArtifactQuotas {
    fn default() -> Self {
        Self {
            artifact_bytes: MAX_ARTIFACT_BYTES,
            run_bytes: MAX_RUN_ARTIFACT_BYTES,
            session_bytes: MAX_SESSION_ARTIFACT_BYTES,
            app_bytes: MAX_APP_ARTIFACT_BYTES,
        }
    }
}

/// Exact ownership scope binding an artifact read or write.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ArtifactScope {
    /// Owning workspace root string.
    pub workspace: String,
    /// Owning session identifier.
    pub session_id: String,
    /// Owning agent scope (`"main"` or exact subagent identifier).
    pub agent_scope: String,
}

impl ArtifactScope {
    /// Creates an exact ownership binding scope.
    #[must_use]
    pub fn new(
        workspace: impl Into<String>,
        session_id: impl Into<String>,
        agent_scope: impl Into<String>,
    ) -> Self {
        Self {
            workspace: workspace.into(),
            session_id: session_id.into(),
            agent_scope: agent_scope.into(),
        }
    }

    pub(super) fn matches(&self, meta: &ArtifactMeta) -> bool {
        meta.workspace == self.workspace
            && meta.session_id == self.session_id
            && meta.agent_scope == self.agent_scope
    }
}

/// Persisted ownership index metadata for one stored artifact binding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactMeta {
    /// Lowercase 64-hex SHA-256 content identifier.
    pub artifact_id: String,
    /// Owning workspace identifier.
    pub workspace: String,
    /// Owning session identifier.
    pub session_id: String,
    /// Owning agent scope.
    pub agent_scope: String,
    /// Run identifier that stored this artifact.
    pub run_id: String,
    /// Stored byte length.
    pub byte_len: u64,
    /// Reported MIME type.
    pub mime_type: String,
    /// Whether the artifact is binary (disallowing text reads).
    pub is_binary: bool,
    /// Epoch-millisecond creation timestamp.
    pub created_at_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct OwnershipIndex {
    pub(super) version: u32,
    pub(super) entries: BTreeMap<String, Vec<ArtifactMeta>>,
}

impl Default for OwnershipIndex {
    fn default() -> Self {
        Self {
            version: INDEX_VERSION,
            entries: BTreeMap::new(),
        }
    }
}

/// Deterministic head/tail excerpt referencing a stored artifact without exposing host paths.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactExcerpt {
    /// Content-addressed lowercase 64-hex identifier.
    pub artifact_id: String,
    /// Original byte length before truncation.
    pub original_bytes: u64,
    /// Whether the excerpt truncated the original payload.
    pub truncated: bool,
    /// Formatted UTF-8 excerpt content (at most [`EXCERPT_TOTAL_BYTES`] bytes).
    pub content: String,
}

/// Authorized range-read response returned by [`super::ArtifactStore::read_text_range`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactReadResult {
    /// Content-addressed identifier that was read.
    pub artifact_id: String,
    /// Starting byte offset of the returned slice.
    pub offset: u64,
    /// Number of bytes returned in `content`.
    pub byte_len: u64,
    /// Total byte length of the stored artifact.
    pub total_bytes: u64,
    /// Whether additional bytes remain after this slice.
    pub has_more: bool,
    /// Valid UTF-8 text slice.
    pub content: String,
}

/// Summary returned by [`super::ArtifactStore::gc_unreferenced_artifacts`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GcReport {
    /// Number of transcript files scanned across all five roots.
    pub scanned_roots: usize,
    /// Number of distinct artifact IDs referenced across scanned roots.
    pub referenced_ids: usize,
    /// Number of unreferenced blob files deleted.
    pub deleted_blobs: usize,
    /// Number of stale ownership index entries removed.
    pub pruned_index_entries: usize,
}

/// Typed errors returned by [`super::ArtifactStore`] operations.
///
/// Never embeds `<data_dir>` or absolute host filesystem paths.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArtifactError {
    /// Artifact ID was not exactly 64 lowercase ASCII hex characters.
    InvalidId,
    /// Artifact does not exist in the store.
    NotFound,
    /// Caller scope did not match the artifact's ownership binding.
    AccessDenied,
    /// Binary artifact cannot be read via the text range reader.
    BinaryArtifact,
    /// Stored bytes failed SHA-256 integrity verification.
    CorruptIntegrity,
    /// Symlink or reparse point rejected during store access.
    SymlinkRejected,
    /// Quota limit exceeded (fail-closed; referenced artifacts are never deleted).
    QuotaExceeded {
        /// Quota tier (`"artifact"`, `"run"`, `"session"`, or `"app"`).
        scope: &'static str,
        /// Current usage in bytes.
        used: u64,
        /// Requested artifact size in bytes.
        requested: u64,
        /// Configured quota limit in bytes.
        limit: u64,
    },
    /// Operation was cancelled before or during read.
    Cancelled,
    /// Live policy generation changed before or during read.
    PolicyRevoked,
    /// Scrubbed filesystem I/O failure.
    Io(String),
}

impl fmt::Display for ArtifactError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidId => f.write_str("invalid artifact id"),
            Self::NotFound => f.write_str("artifact not found"),
            Self::AccessDenied => f.write_str("artifact access denied"),
            Self::BinaryArtifact => f.write_str("binary artifact cannot be read as text"),
            Self::CorruptIntegrity => f.write_str("artifact integrity check failed"),
            Self::SymlinkRejected => f.write_str("artifact symlink rejected"),
            Self::QuotaExceeded {
                scope,
                used,
                requested,
                limit,
            } => write!(
                f,
                "artifact {scope} quota exceeded (used {used}, requested {requested}, limit {limit})"
            ),
            Self::Cancelled => f.write_str("artifact operation cancelled"),
            Self::PolicyRevoked => f.write_str("artifact read rejected: policy revoked"),
            Self::Io(msg) => write!(f, "artifact io error: {msg}"),
        }
    }
}

impl std::error::Error for ArtifactError {}
