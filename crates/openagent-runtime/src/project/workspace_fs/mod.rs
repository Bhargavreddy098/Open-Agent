//! Capability-handle workspace filesystem: handle-relative containment built
//! on `cap-std` per the Phase 0.3 GO decision (`spikes/fs-containment`).
//!
//! [`WorkspaceFs`] opens the workspace root directory **once** as a
//! `cap_std::fs::Dir` handle and performs every operation relative to that
//! handle or a handle derived from it. No path is canonicalized and then
//! reopened by name, so a symlink, junction, or reparse point planted between
//! validation and use cannot redirect an operation outside the root.
//!
//! Caller-side validation closes the spike's two recorded gaps before a path
//! ever reaches `cap-std`:
//!
//! - Empty paths, NUL bytes, absolute / rooted / drive-prefixed / UNC and
//!   `\\?\` paths, `.` and `..` components, Windows-invalid characters, ADS
//!   colons, trailing dots or spaces, and Windows reserved device names are
//!   rejected outright ([`validate_relative`]).
//! - Writes never truncate an existing file in place. They hash-check the
//!   current bytes when an expected version is supplied, refuse targets with
//!   more than one hard link, then write a unique temp file inside the same
//!   parent directory handle and rename it over the target. Renaming breaks any
//!   hard link inside the root that aliased an outside file instead of
//!   rewriting the shared bytes.
//!
//! Reads of hard links inside the root remain a documented limitation of the
//! handle model: workspace content is untrusted input, so callers must treat
//! bytes read from a workspace as untrusted data.

mod ops;
mod path;

use cap_std::ambient_authority;
use cap_std::fs::Dir;
use openagent_protocol::policy::WorkspaceRoot;
use sha2::{Digest, Sha256};
use std::fmt;
use std::sync::atomic::AtomicU64;

use ops::{entries_in, list_in, read_in, read_in_bounded, write_in};
use path::join_components;
pub use path::validate_relative;

/// Maximum number of bytes a single [`WorkspaceFs::read`] call will return.
pub const MAX_READ_BYTES: u64 = 8 * 1024 * 1024;

/// Monotonic suffix for temp file names so concurrent writers never collide.
pub(super) static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Content version of a workspace file: its SHA-256 digest and byte length.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileVersion {
    /// Lowercase hex SHA-256 digest of the file bytes.
    pub sha256: String,
    /// Length of the file in bytes.
    pub len: u64,
}

/// Classification of a directory entry reported by [`WorkspaceFs::list_entries`]
/// and [`WorkspaceFs::list_root_entries`].
///
/// Classification comes from the parent directory handle's own enumeration and
/// never follows a link. Symlinks, junctions, and other reparse points are
/// reported as [`WorkspaceEntryKind::Symlink`] so callers can skip them instead
/// of traversing or reading them as ordinary workspace entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceEntryKind {
    /// A regular file.
    File,
    /// A directory that is not a symlink or reparse point.
    Directory,
    /// A symbolic link, junction, or other reparse point.
    Symlink,
    /// Any other entry type (FIFO, socket, device, or unknown).
    Other,
}

/// One classified entry returned by [`WorkspaceFs::list_entries`] or
/// [`WorkspaceFs::list_root_entries`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceEntry {
    /// Bare file name relative to its parent directory.
    pub name: String,
    /// Entry classification taken from the parent handle without following links.
    pub kind: WorkspaceEntryKind,
}

/// Failure modes of [`WorkspaceFs`] operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FsError {
    /// The workspace root could not be opened as a directory handle.
    RootUnavailable(String),
    /// A caller-supplied relative path was rejected by validation.
    InvalidPath(String),
    /// The parent directory does not exist or is not a directory.
    ParentMissing(String),
    /// The target exists but is a directory where a file was expected.
    IsDirectory(String),
    /// The target has more than one hard link; in-place replacement is refused.
    HardLinkRefused(String),
    /// The expected content hash did not match the bytes currently on disk.
    VersionMismatch {
        /// Hash the caller expected, or `"<missing>"` when the file was absent.
        expected: String,
        /// Hash actually observed, or `"<missing>"` when the file was absent.
        observed: String,
    },
    /// The file exceeds [`MAX_READ_BYTES`].
    TooLarge {
        /// The configured byte cap.
        limit: u64,
    },
    /// Any other filesystem error reported by the handle layer.
    Io(String),
}

impl fmt::Display for FsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::RootUnavailable(m) => write!(f, "workspace root unavailable: {m}"),
            Self::InvalidPath(m) => write!(f, "invalid workspace path: {m}"),
            Self::ParentMissing(m) => write!(f, "parent directory missing: {m}"),
            Self::IsDirectory(m) => write!(f, "target is a directory: {m}"),
            Self::HardLinkRefused(m) => write!(f, "refusing to replace hard-linked file: {m}"),
            Self::VersionMismatch { expected, observed } => {
                write!(
                    f,
                    "file version mismatch: expected {expected}, observed {observed}"
                )
            }
            Self::TooLarge { limit } => write!(f, "file exceeds read limit of {limit} bytes"),
            Self::Io(m) => write!(f, "workspace io error: {m}"),
        }
    }
}

impl std::error::Error for FsError {}

pub(super) fn io_err(err: &std::io::Error) -> FsError {
    FsError::Io(err.to_string())
}

pub(super) fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex
}

/// Capability-handle filesystem rooted at one validated workspace directory.
#[derive(Debug)]
pub struct WorkspaceFs {
    root: WorkspaceRoot,
    dir: Dir,
}

impl WorkspaceFs {
    /// Opens the validated workspace root as a directory handle.
    ///
    /// # Errors
    ///
    /// Returns [`FsError::RootUnavailable`] when the root cannot be opened as a
    /// directory.
    pub fn open(root: WorkspaceRoot) -> Result<Self, FsError> {
        let dir = Dir::open_ambient_dir(root.as_str(), ambient_authority())
            .map_err(|e| FsError::RootUnavailable(format!("{}: {e}", root.as_str())))?;
        Ok(Self { root, dir })
    }

    /// Returns the validated root this handle is bound to.
    pub fn root(&self) -> &WorkspaceRoot {
        &self.root
    }

    /// Resolves the parent directory handle for a validated component list.
    fn parent_dir(&self, components: &[String]) -> Result<(Dir, String), FsError> {
        let (name, parent) = components
            .split_last()
            .ok_or_else(|| FsError::InvalidPath("path has no file name".to_owned()))?;
        let dir = if parent.is_empty() {
            self.dir.try_clone().map_err(|e| io_err(&e))?
        } else {
            let parent_path = join_components(parent);
            self.dir.open_dir(&parent_path).map_err(|e| {
                if e.kind() == std::io::ErrorKind::NotFound {
                    FsError::ParentMissing(parent_path.clone())
                } else {
                    io_err(&e)
                }
            })?
        };
        Ok((dir, name.clone()))
    }

    /// Reads a file's bytes through the handle, bounded by [`MAX_READ_BYTES`].
    ///
    /// # Errors
    ///
    /// Returns [`FsError::InvalidPath`], [`FsError::ParentMissing`],
    /// [`FsError::IsDirectory`], [`FsError::TooLarge`], or [`FsError::Io`].
    pub fn read(&self, rel: &str) -> Result<Vec<u8>, FsError> {
        let components = validate_relative(rel)?;
        let (parent, name) = self.parent_dir(&components)?;
        read_in(&parent, &name)
    }

    /// Reads a file as UTF-8 text, bounded by [`MAX_READ_BYTES`].
    ///
    /// # Errors
    ///
    /// Returns any [`WorkspaceFs::read`] error, or [`FsError::Io`] when the
    /// bytes are not valid UTF-8.
    pub fn read_text(&self, rel: &str) -> Result<String, FsError> {
        let bytes = self.read(rel)?;
        String::from_utf8(bytes).map_err(|e| FsError::Io(format!("non-UTF-8 content: {e}")))
    }

    /// Reads a file as UTF-8 text, bounded by `max_bytes`.
    ///
    /// # Errors
    ///
    /// Returns [`FsError::InvalidPath`], [`FsError::ParentMissing`],
    /// [`FsError::IsDirectory`], [`FsError::TooLarge`], or [`FsError::Io`].
    pub fn read_text_bounded(&self, rel: &str, max_bytes: u64) -> Result<String, FsError> {
        let components = validate_relative(rel)?;
        let (parent, name) = self.parent_dir(&components)?;
        let bytes = read_in_bounded(&parent, &name, max_bytes)?;
        String::from_utf8(bytes).map_err(|e| FsError::Io(format!("non-UTF-8 content: {e}")))
    }

    /// Computes the [`FileVersion`] of an existing file.
    ///
    /// # Errors
    ///
    /// Returns any path, lookup, size, or IO error from reading the file.
    pub fn hash(&self, rel: &str) -> Result<FileVersion, FsError> {
        let bytes = self.read(rel)?;
        Ok(FileVersion {
            len: u64::try_from(bytes.len()).unwrap_or(u64::MAX),
            sha256: sha256_hex(&bytes),
        })
    }

    /// Returns whether `rel` exists (following no symlink escape).
    ///
    /// # Errors
    ///
    /// Returns [`FsError::InvalidPath`] for an invalid path.
    pub fn exists(&self, rel: &str) -> Result<bool, FsError> {
        let components = validate_relative(rel)?;
        let (parent, name) = self.parent_dir(&components)?;
        Ok(parent.metadata(&name).is_ok())
    }

    /// Returns whether `rel` is a directory.
    ///
    /// # Errors
    ///
    /// Returns [`FsError::InvalidPath`] for an invalid path.
    pub fn is_dir(&self, rel: &str) -> Result<bool, FsError> {
        let components = validate_relative(rel)?;
        Ok(self.dir.is_dir(join_components(&components)))
    }

    /// Atomically writes `bytes` to `rel` through the parent directory handle.
    ///
    /// When `expected` is supplied, the existing file's SHA-256 must equal it
    /// before any write happens; a missing file or a different hash fails with
    /// [`FsError::VersionMismatch`]. A target with more than one hard link is
    /// refused with [`FsError::HardLinkRefused`]. The bytes are written to a
    /// unique temp file in the same parent directory and renamed over the
    /// target, so the target is never truncated in place.
    ///
    /// # Errors
    ///
    /// Returns [`FsError::InvalidPath`], [`FsError::ParentMissing`],
    /// [`FsError::IsDirectory`], [`FsError::HardLinkRefused`],
    /// [`FsError::VersionMismatch`], or [`FsError::Io`].
    pub fn write(
        &self,
        rel: &str,
        bytes: &[u8],
        expected: Option<&str>,
    ) -> Result<FileVersion, FsError> {
        let components = validate_relative(rel)?;
        let (parent, name) = self.parent_dir(&components)?;
        write_in(&parent, &name, bytes, expected)
    }

    /// Creates every missing directory in `rel` through the root handle.
    ///
    /// # Errors
    ///
    /// Returns [`FsError::InvalidPath`] or [`FsError::Io`].
    pub fn create_dir_all(&self, rel: &str) -> Result<(), FsError> {
        let components = validate_relative(rel)?;
        self.dir
            .create_dir_all(join_components(&components))
            .map_err(|e| io_err(&e))
    }

    /// Lists entry names in the workspace root, sorted ascending.
    ///
    /// # Errors
    ///
    /// Returns [`FsError::Io`] when the directory cannot be listed.
    pub fn list_root(&self) -> Result<Vec<String>, FsError> {
        list_in(&self.dir)
    }

    /// Lists entry names in subdirectory `rel`, sorted ascending.
    ///
    /// # Errors
    ///
    /// Returns [`FsError::InvalidPath`], [`FsError::ParentMissing`], or
    /// [`FsError::Io`].
    pub fn list_dir(&self, rel: &str) -> Result<Vec<String>, FsError> {
        let components = validate_relative(rel)?;
        let path = join_components(&components);
        let dir = self.dir.open_dir(&path).map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                FsError::ParentMissing(path.clone())
            } else {
                io_err(&e)
            }
        })?;
        list_in(&dir)
    }

    /// Lists classified entries in the workspace root, sorted by name.
    ///
    /// Entry kinds come from the already-open root handle's directory
    /// enumeration without reopening any entry by absolute path. Symlinks,
    /// junctions, and other reparse points are reported as
    /// [`WorkspaceEntryKind::Symlink`] and are never followed.
    ///
    /// # Errors
    ///
    /// Returns [`FsError::Io`] when the directory cannot be listed.
    pub fn list_root_entries(&self) -> Result<Vec<WorkspaceEntry>, FsError> {
        entries_in(&self.dir)
    }

    /// Lists classified entries in subdirectory `rel`, sorted by name.
    ///
    /// Entry kinds come from the already-open directory handle's enumeration
    /// without reopening any entry by name. Symlinks, junctions, and other
    /// reparse points are reported as [`WorkspaceEntryKind::Symlink`] and are
    /// never followed.
    ///
    /// # Errors
    ///
    /// Returns [`FsError::InvalidPath`], [`FsError::ParentMissing`], or
    /// [`FsError::Io`].
    pub fn list_entries(&self, rel: &str) -> Result<Vec<WorkspaceEntry>, FsError> {
        let components = validate_relative(rel)?;
        let path = join_components(&components);
        let dir = self.dir.open_dir(&path).map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                FsError::ParentMissing(path.clone())
            } else {
                io_err(&e)
            }
        })?;
        entries_in(&dir)
    }

    /// Renames `from` to `to` inside the root through directory handles.
    ///
    /// # Errors
    ///
    /// Returns path, parent, or IO errors from the rename.
    pub fn rename(&self, from: &str, to: &str) -> Result<(), FsError> {
        let from_components = validate_relative(from)?;
        let to_components = validate_relative(to)?;
        let (from_dir, from_name) = self.parent_dir(&from_components)?;
        let (to_dir, to_name) = self.parent_dir(&to_components)?;
        from_dir
            .rename(&from_name, &to_dir, &to_name)
            .map_err(|e| io_err(&e))
    }

    /// Removes one file inside the root.
    ///
    /// # Errors
    ///
    /// Returns path, parent, or IO errors from the removal.
    pub fn remove_file(&self, rel: &str) -> Result<(), FsError> {
        let components = validate_relative(rel)?;
        let (parent, name) = self.parent_dir(&components)?;
        parent.remove_file(&name).map_err(|e| io_err(&e))
    }
}

#[cfg(test)]
mod tests;
