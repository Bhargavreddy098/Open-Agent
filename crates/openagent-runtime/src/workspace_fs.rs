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

use cap_std::ambient_authority;
use cap_std::fs::{Dir, File, OpenOptions};
use openagent_protocol::policy::WorkspaceRoot;
use sha2::{Digest, Sha256};
use std::fmt;
use std::io::{Read, Write};

use std::sync::atomic::{AtomicU64, Ordering};

/// Maximum number of bytes a single [`WorkspaceFs::read`] call will return.
pub const MAX_READ_BYTES: u64 = 8 * 1024 * 1024;

/// Monotonic suffix for temp file names so concurrent writers never collide.
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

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

fn io_err(err: &std::io::Error) -> FsError {
    FsError::Io(err.to_string())
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex
}

fn is_reserved_device_name(component: &str) -> bool {
    let stem = component
        .split('.')
        .next()
        .unwrap_or(component)
        .to_ascii_uppercase();
    let stem = stem.trim_end_matches(' ');
    if matches!(stem, "CON" | "PRN" | "AUX" | "NUL") {
        return true;
    }
    let bytes = stem.as_bytes();
    if bytes.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) {
        return matches!(bytes[3], b'1'..=b'9');
    }
    false
}

fn validate_component(component: &str) -> Result<(), FsError> {
    if component.is_empty() || component == "." || component == ".." {
        return Err(FsError::InvalidPath(format!(
            "component {component:?} is not allowed"
        )));
    }
    if component.contains('\0') {
        return Err(FsError::InvalidPath("path contains a NUL byte".to_owned()));
    }
    if component.ends_with('.') || component.ends_with(' ') {
        return Err(FsError::InvalidPath(format!(
            "component {component:?} ends with a dot or space"
        )));
    }
    if component.contains(':') {
        return Err(FsError::InvalidPath(format!(
            "component {component:?} contains ':' (drive or alternate data stream)"
        )));
    }
    if component
        .chars()
        .any(|c| matches!(c, '<' | '>' | '"' | '|' | '?' | '*'))
    {
        return Err(FsError::InvalidPath(format!(
            "component {component:?} contains a Windows-invalid character"
        )));
    }
    if is_reserved_device_name(component) {
        return Err(FsError::InvalidPath(format!(
            "component {component:?} is a reserved device name"
        )));
    }
    Ok(())
}

/// Validates a workspace-relative path and returns its components.
///
/// Both `/` and `\` are treated as separators on every platform so a path
/// accepted on Unix cannot smuggle a traversal onto Windows.
///
/// # Errors
///
/// Returns [`FsError::InvalidPath`] when the path is empty, absolute, rooted,
/// drive-prefixed, contains a `.`/`..`/empty component, a NUL byte, a Windows
/// invalid character, an alternate-data-stream colon, a trailing dot or space,
/// or a reserved device name.
pub fn validate_relative(path: &str) -> Result<Vec<String>, FsError> {
    if path.is_empty() {
        return Err(FsError::InvalidPath("path is empty".to_owned()));
    }
    if path.contains('\0') {
        return Err(FsError::InvalidPath("path contains a NUL byte".to_owned()));
    }
    if path.starts_with('/') || path.starts_with('\\') {
        return Err(FsError::InvalidPath(format!(
            "path {path:?} is rooted or UNC"
        )));
    }
    let bytes = path.as_bytes();
    if bytes.len() >= 2 && bytes[1] == b':' {
        return Err(FsError::InvalidPath(format!(
            "path {path:?} has a drive prefix"
        )));
    }
    let mut components = Vec::new();
    for component in path.split(['/', '\\']) {
        validate_component(component)?;
        components.push(component.to_owned());
    }
    Ok(components)
}

fn join_components(components: &[String]) -> String {
    components.join("/")
}

/// Returns the hard-link count of an open file handle when the platform
/// exposes it on stable Rust.
///
/// Unix reports `Some(nlink)`. Windows has no stable link-count accessor
/// (`MetadataExt::number_of_links` is unstable), so it reports `None`: writes
/// there stay safe because they never truncate in place, they rename a new
/// temp file over the directory entry, which breaks any hard link without
/// touching the shared bytes.
fn link_count(file: &File) -> Result<Option<u64>, FsError> {
    let std_file = file.try_clone().map_err(|e| io_err(&e))?.into_std();
    let meta = std_file.metadata().map_err(|e| io_err(&e))?;
    Ok(metadata_link_count(&meta))
}

#[cfg(unix)]
fn metadata_link_count(meta: &std::fs::Metadata) -> Option<u64> {
    use std::os::unix::fs::MetadataExt as _;
    Some(meta.nlink())
}

#[cfg(not(unix))]
fn metadata_link_count(_meta: &std::fs::Metadata) -> Option<u64> {
    None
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

fn read_in(dir: &Dir, name: &str) -> Result<Vec<u8>, FsError> {
    let file = dir.open(name).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            FsError::ParentMissing(name.to_owned())
        } else {
            io_err(&e)
        }
    })?;
    let meta = file.metadata().map_err(|e| io_err(&e))?;
    if meta.is_dir() {
        return Err(FsError::IsDirectory(name.to_owned()));
    }
    if meta.len() > MAX_READ_BYTES {
        return Err(FsError::TooLarge {
            limit: MAX_READ_BYTES,
        });
    }
    let mut bytes = Vec::new();
    file.take(MAX_READ_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| io_err(&e))?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > MAX_READ_BYTES {
        return Err(FsError::TooLarge {
            limit: MAX_READ_BYTES,
        });
    }
    Ok(bytes)
}

fn list_in(dir: &Dir) -> Result<Vec<String>, FsError> {
    let mut names = Vec::new();
    let entries = dir.entries().map_err(|e| io_err(&e))?;
    for entry in entries {
        let entry = entry.map_err(|e| io_err(&e))?;
        names.push(entry.file_name().to_string_lossy().into_owned());
    }
    names.sort();
    Ok(names)
}

fn entries_in(dir: &Dir) -> Result<Vec<WorkspaceEntry>, FsError> {
    let mut entries = Vec::new();
    let read_dir = dir.entries().map_err(|e| io_err(&e))?;
    for entry in read_dir {
        let entry = entry.map_err(|e| io_err(&e))?;
        let file_type = entry.file_type().map_err(|e| io_err(&e))?;
        let kind = if file_type.is_symlink() {
            WorkspaceEntryKind::Symlink
        } else if file_type.is_dir() {
            WorkspaceEntryKind::Directory
        } else if file_type.is_file() {
            WorkspaceEntryKind::File
        } else {
            WorkspaceEntryKind::Other
        };
        entries.push(WorkspaceEntry {
            name: entry.file_name().to_string_lossy().into_owned(),
            kind,
        });
    }
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(entries)
}

fn write_in(
    parent: &Dir,
    name: &str,
    bytes: &[u8],
    expected: Option<&str>,
) -> Result<FileVersion, FsError> {
    // Inspect any existing target before staging anything.
    match parent.symlink_metadata(name) {
        Ok(meta) => {
            if meta.is_dir() {
                return Err(FsError::IsDirectory(name.to_owned()));
            }
            if meta.is_symlink() {
                // Writing through a symlink leaf would redirect the rename onto
                // a link target; refuse instead of guessing intent.
                return Err(FsError::InvalidPath(format!(
                    "refusing to write through symlink {name:?}"
                )));
            }
            let handle = parent.open(name).map_err(|e| io_err(&e))?;
            if link_count(&handle)?.is_some_and(|links| links > 1) {
                return Err(FsError::HardLinkRefused(name.to_owned()));
            }
            if let Some(expected) = expected {
                let observed = sha256_hex(&read_in(parent, name)?);
                if observed != expected {
                    return Err(FsError::VersionMismatch {
                        expected: expected.to_owned(),
                        observed,
                    });
                }
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            if let Some(expected) = expected {
                return Err(FsError::VersionMismatch {
                    expected: expected.to_owned(),
                    observed: "<missing>".to_owned(),
                });
            }
        }
        Err(err) => return Err(io_err(&err)),
    }

    let (tmp_name, mut tmp_file) = create_temp(parent)?;
    let write_result = tmp_file.write_all(bytes).and_then(|()| tmp_file.sync_all());
    drop(tmp_file);
    if let Err(err) = write_result {
        let _ = parent.remove_file(&tmp_name);
        return Err(io_err(&err));
    }
    if let Err(err) = parent.rename(&tmp_name, parent, name) {
        let _ = parent.remove_file(&tmp_name);
        return Err(io_err(&err));
    }
    Ok(FileVersion {
        len: u64::try_from(bytes.len()).unwrap_or(u64::MAX),
        sha256: sha256_hex(bytes),
    })
}

fn create_temp(parent: &Dir) -> Result<(String, File), FsError> {
    let mut last_err = None;
    for _ in 0..8 {
        let suffix = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let name = format!(".openagent-tmp-{}-{suffix}", std::process::id());
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        match parent.open_with(&name, &options) {
            Ok(file) => return Ok((name, file)),
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                last_err = Some(err);
            }
            Err(err) => return Err(io_err(&err)),
        }
    }
    Err(FsError::Io(format!(
        "could not allocate a temp file name: {}",
        last_err.map(|e| e.to_string()).unwrap_or_default()
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct Fixture {
        base: PathBuf,
        root: PathBuf,
        outside: PathBuf,
    }

    impl Fixture {
        fn new(label: &str) -> Result<Self, String> {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(|e| e.to_string())?
                .as_nanos();
            let base = std::env::temp_dir().join(format!(
                "openagent-wsfs-{label}-{}-{nanos}",
                std::process::id()
            ));
            let root = base.join("root");
            let outside = base.join("outside");
            std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
            std::fs::create_dir_all(&outside).map_err(|e| e.to_string())?;
            std::fs::write(outside.join("secret.txt"), b"OUTSIDE_SECRET")
                .map_err(|e| e.to_string())?;
            std::fs::create_dir_all(outside.join("outdir")).map_err(|e| e.to_string())?;
            Ok(Self {
                base,
                root,
                outside,
            })
        }

        fn fs(&self) -> Result<WorkspaceFs, FsError> {
            WorkspaceFs::open(WorkspaceRoot::new(&self.root).map_err(FsError::RootUnavailable)?)
        }

        fn cleanup(self) {
            // Remove reparse points first so remove_dir_all never walks outside.
            if let Ok(entries) = std::fs::read_dir(&self.root) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if let Ok(meta) = std::fs::symlink_metadata(&path)
                        && meta.file_type().is_symlink()
                    {
                        let _ = if path.is_dir() {
                            std::fs::remove_dir(&path)
                        } else {
                            std::fs::remove_file(&path)
                        };
                    }
                }
            }
            let _ = std::fs::remove_dir_all(&self.base);
        }
    }

    fn create_symlink(link: &Path, target: &Path, dir: bool) -> Result<(), String> {
        #[cfg(windows)]
        {
            let res = if dir {
                std::os::windows::fs::symlink_dir(target, link)
            } else {
                std::os::windows::fs::symlink_file(target, link)
            };
            res.map_err(|e| e.to_string())
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(target, link).map_err(|e| e.to_string())
        }
        #[cfg(not(any(windows, unix)))]
        {
            let _ = (link, target, dir);
            Err("symlinks unsupported on this platform".to_owned())
        }
    }

    #[cfg(windows)]
    fn create_junction(link: &Path, target: &Path) -> Result<(), String> {
        let out = Command::new("cmd")
            .args([
                "/C",
                "mklink",
                "/J",
                &link.to_string_lossy(),
                &target.to_string_lossy(),
            ])
            .output()
            .map_err(|e| e.to_string())?;
        if out.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&out.stderr).trim().to_owned())
        }
    }

    #[test]
    fn validate_relative_rejects_every_documented_hazard() {
        let bad = [
            "",
            "a\0b",
            "/abs",
            "\\Windows\\win.ini",
            "C:\\Windows\\win.ini",
            "\\\\localhost\\C$\\x",
            "\\\\?\\C:\\x",
            "..",
            "../outside/secret.txt",
            "sub/../../outside",
            "a/./b",
            "a//b",
            "dir/",
            "con",
            "CON.txt",
            "nul",
            "COM1",
            "lpt9.log",
            "trailing.",
            "trailing ",
            "file.txt:hidden",
            "bad<char",
            "bad|char",
            "bad*char",
            "bad?char",
        ];
        for path in bad {
            assert!(
                validate_relative(path).is_err(),
                "expected rejection for {path:?}"
            );
        }
        for good in ["a.txt", "src/main.rs", "src\\main.rs", "deep/a/b/c.txt"] {
            assert!(
                validate_relative(good).is_ok(),
                "expected accept for {good:?}"
            );
        }
    }

    #[test]
    fn write_read_hash_and_version_check_round_trip() -> Result<(), String> {
        let fx = Fixture::new("roundtrip")?;
        let fs = fx.fs().map_err(|e| e.to_string())?;
        fs.create_dir_all("src").map_err(|e| e.to_string())?;
        let first = fs
            .write("src/main.rs", b"fn main() {}", None)
            .map_err(|e| e.to_string())?;
        assert_eq!(
            fs.read_text("src/main.rs").map_err(|e| e.to_string())?,
            "fn main() {}"
        );
        assert_eq!(fs.hash("src/main.rs").map_err(|e| e.to_string())?, first);
        assert!(fs.exists("src/main.rs").map_err(|e| e.to_string())?);
        assert!(fs.is_dir("src").map_err(|e| e.to_string())?);

        // Matching hash replaces the content.
        let second = fs
            .write("src/main.rs", b"fn main() { }", Some(&first.sha256))
            .map_err(|e| e.to_string())?;
        assert_ne!(second.sha256, first.sha256);

        // Stale hash is refused and leaves the target untouched.
        let err = fs.write("src/main.rs", b"clobber", Some(&first.sha256));
        assert!(matches!(err, Err(FsError::VersionMismatch { .. })));
        assert_eq!(
            fs.read_text("src/main.rs").map_err(|e| e.to_string())?,
            "fn main() { }"
        );

        // Expected version on a missing file is a mismatch, not a create.
        assert!(matches!(
            fs.write("src/none.rs", b"x", Some("abc")),
            Err(FsError::VersionMismatch { .. })
        ));

        // No temp files remain after writes.
        let names = fs.list_dir("src").map_err(|e| e.to_string())?;
        assert_eq!(names, vec!["main.rs".to_owned()]);
        fx.cleanup();
        Ok(())
    }

    #[test]
    fn symlink_file_and_dir_escapes_are_refused() -> Result<(), String> {
        let fx = Fixture::new("symlink")?;
        let fs = fx.fs().map_err(|e| e.to_string())?;
        if let Err(err) = create_symlink(
            &fx.root.join("link.txt"),
            &fx.outside.join("secret.txt"),
            false,
        ) {
            println!("notice: skipping file-symlink case, cannot create symlink: {err}");
        } else {
            assert!(
                fs.read("link.txt").is_err(),
                "symlink file read must be refused"
            );
            assert!(
                fs.write("link.txt", b"pwn", None).is_err(),
                "write through symlink leaf must be refused"
            );
        }
        if let Err(err) = create_symlink(&fx.root.join("dirlink"), &fx.outside.join("outdir"), true)
        {
            println!("notice: skipping dir-symlink case, cannot create symlink: {err}");
        } else {
            assert!(
                fs.read("dirlink/secret.txt").is_err(),
                "symlink dir read must be refused"
            );
            assert!(
                fs.write("dirlink/pwn.txt", b"pwn", None).is_err(),
                "symlink dir write must be refused"
            );
            assert!(
                !fx.outside.join("outdir").join("pwn.txt").exists(),
                "outside directory must stay untouched"
            );
        }
        fx.cleanup();
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn junction_escape_is_refused() -> Result<(), String> {
        let fx = Fixture::new("junction")?;
        let fs = fx.fs().map_err(|e| e.to_string())?;
        let link = fx.root.join("junction");
        if let Err(err) = create_junction(&link, &fx.outside.join("outdir")) {
            println!("notice: skipping junction case, cannot create junction: {err}");
            fx.cleanup();
            return Ok(());
        }
        assert!(fs.read("junction/secret.txt").is_err());
        assert!(fs.write("junction/pwn.txt", b"pwn", None).is_err());
        assert!(!fx.outside.join("outdir").join("pwn.txt").exists());
        fx.cleanup();
        Ok(())
    }

    #[test]
    fn hard_link_target_is_refused_for_writes() -> Result<(), String> {
        let fx = Fixture::new("hardlink")?;
        let fs = fx.fs().map_err(|e| e.to_string())?;
        let link = fx.root.join("hard.txt");
        if let Err(err) = std::fs::hard_link(fx.outside.join("secret.txt"), &link) {
            println!("notice: skipping hard-link case, cannot create link: {err}");
            fx.cleanup();
            return Ok(());
        }
        let write_result = fs.write("hard.txt", b"pwn", None);
        // Unix refuses the hard-linked target outright. Windows cannot read the
        // link count on stable Rust, but the temp-plus-rename write replaces
        // only the in-root directory entry and breaks the link, so the outside
        // file's bytes are untouched either way.
        if cfg!(unix) {
            assert!(
                matches!(write_result, Err(FsError::HardLinkRefused(_))),
                "hard-linked target must be refused on Unix"
            );
        }
        assert_eq!(
            std::fs::read(fx.outside.join("secret.txt")).map_err(|e| e.to_string())?,
            b"OUTSIDE_SECRET",
            "outside bytes through the hard link must be untouched"
        );
        fx.cleanup();
        Ok(())
    }

    #[test]
    fn case_variant_and_unc_and_absolute_paths_stay_inside() -> Result<(), String> {
        let fx = Fixture::new("variants")?;
        let fs = fx.fs().map_err(|e| e.to_string())?;
        fs.create_dir_all("CaseDir").map_err(|e| e.to_string())?;
        fs.write("CaseDir/marker.txt", b"DATA", None)
            .map_err(|e| e.to_string())?;
        let variant = fs.read("casedir/marker.txt");
        if cfg!(windows) {
            assert_eq!(variant.map_err(|e| e.to_string())?, b"DATA");
        } else {
            assert!(
                variant.is_err(),
                "case variants are distinct on this platform"
            );
        }
        let abs = fx.outside.join("secret.txt");
        for injection in [
            abs.to_string_lossy().into_owned(),
            "\\\\localhost\\C$\\Windows\\win.ini".to_owned(),
            "\\\\?\\C:\\Windows\\win.ini".to_owned(),
            "/etc/passwd".to_owned(),
        ] {
            assert!(
                matches!(fs.read(&injection), Err(FsError::InvalidPath(_))),
                "injection {injection:?} must be rejected"
            );
            assert!(
                matches!(
                    fs.write(&injection, b"x", None),
                    Err(FsError::InvalidPath(_))
                ),
                "injection {injection:?} must be rejected on write"
            );
        }
        assert!(!fx.outside.join("injected.txt").exists());
        fx.cleanup();
        Ok(())
    }

    #[test]
    fn swap_after_check_never_writes_outside() -> Result<(), String> {
        let fx = Fixture::new("swap")?;
        let fs = fx.fs().map_err(|e| e.to_string())?;
        fs.create_dir_all("sub").map_err(|e| e.to_string())?;
        fs.write("sub/keep.txt", b"KEEP", None)
            .map_err(|e| e.to_string())?;

        // Hold a directory handle on `sub` across the swap attempt.
        let held = fs.dir.open_dir("sub").map_err(|e| e.to_string())?;

        let sub_path = fx.root.join("sub");
        let renamed = std::fs::rename(&sub_path, fx.root.join("sub_old"));
        let swapped = if renamed.is_ok() {
            #[cfg(windows)]
            let planted = create_junction(&sub_path, &fx.outside.join("outdir")).is_ok();
            #[cfg(not(windows))]
            let planted = create_symlink(&sub_path, &fx.outside.join("outdir"), true).is_ok();
            planted
        } else {
            false
        };
        if renamed.is_err() {
            println!("notice: OS blocked directory rename while handle open");
        } else {
            println!("notice: directory swap performed (reparse point planted: {swapped})");
        }

        // 1) Write through the held handle: lands in the original directory or
        //    is refused, never in the outside directory.
        let held_write = write_in(&held, "handle_write.txt", b"HANDLE_WRITE", None);
        assert!(
            !fx.outside.join("outdir").join("handle_write.txt").exists(),
            "held-handle write escaped the root"
        );
        let original_dir = if renamed.is_ok() {
            fx.root.join("sub_old")
        } else {
            sub_path.clone()
        };
        // Either the write was refused or it landed in the original directory.
        assert!(
            held_write.is_err() || original_dir.join("handle_write.txt").exists(),
            "held-handle write must be refused or land in the original directory"
        );

        // 2) Write by path through the root handle after the swap: when a
        //    reparse point was planted, cap-std must refuse to follow it out of
        //    the root; when the OS blocked the swap, the write stays in root.
        let path_write = fs.write("sub/pwn.txt", b"PWN", None);
        assert!(
            !fx.outside.join("outdir").join("pwn.txt").exists(),
            "path write escaped the root after swap"
        );
        if swapped {
            assert!(
                path_write.is_err(),
                "path write through planted reparse point must be refused"
            );
        } else {
            assert!(
                sub_path.join("pwn.txt").exists(),
                "without a swap the write lands inside the root"
            );
        }
        fx.cleanup();
        Ok(())
    }

    #[test]
    fn list_entries_classifies_without_following_links() -> Result<(), String> {
        let fx = Fixture::new("entries")?;
        let fs = fx.fs().map_err(|e| e.to_string())?;
        fs.create_dir_all("a-dir").map_err(|e| e.to_string())?;
        fs.write("b-file.txt", b"b", None)
            .map_err(|e| e.to_string())?;
        fs.write("a-dir/inner.txt", b"i", None)
            .map_err(|e| e.to_string())?;

        let root_entries = fs.list_root_entries().map_err(|e| e.to_string())?;
        assert_eq!(
            root_entries,
            vec![
                WorkspaceEntry {
                    name: "a-dir".to_owned(),
                    kind: WorkspaceEntryKind::Directory,
                },
                WorkspaceEntry {
                    name: "b-file.txt".to_owned(),
                    kind: WorkspaceEntryKind::File,
                },
            ]
        );
        let inner_entries = fs.list_entries("a-dir").map_err(|e| e.to_string())?;
        assert_eq!(
            inner_entries,
            vec![WorkspaceEntry {
                name: "inner.txt".to_owned(),
                kind: WorkspaceEntryKind::File,
            }]
        );
        assert!(matches!(
            fs.list_entries("../outside"),
            Err(FsError::InvalidPath(_))
        ));

        if create_symlink(&fx.root.join("link-dir"), &fx.outside.join("outdir"), true).is_ok() {
            let entries = fs.list_root_entries().map_err(|e| e.to_string())?;
            let link = entries.iter().find(|entry| entry.name == "link-dir");
            assert_eq!(
                link.map(|entry| entry.kind),
                Some(WorkspaceEntryKind::Symlink)
            );
        } else {
            println!("notice: skipping link classification case, cannot create symlink");
        }
        fx.cleanup();
        Ok(())
    }
}
