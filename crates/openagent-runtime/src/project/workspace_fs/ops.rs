use super::{
    FileVersion, FsError, MAX_READ_BYTES, TEMP_COUNTER, WorkspaceEntry, WorkspaceEntryKind, io_err,
    sha256_hex,
};
use cap_std::fs::{Dir, File, OpenOptions};
use std::io::{Read, Write};
use std::sync::atomic::Ordering;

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

pub(super) fn read_in(dir: &Dir, name: &str) -> Result<Vec<u8>, FsError> {
    read_in_bounded(dir, name, MAX_READ_BYTES)
}

pub(super) fn read_in_bounded(dir: &Dir, name: &str, max_bytes: u64) -> Result<Vec<u8>, FsError> {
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
    if meta.len() > max_bytes {
        return Err(FsError::TooLarge { limit: max_bytes });
    }
    let mut bytes = Vec::new();
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|e| io_err(&e))?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > max_bytes {
        return Err(FsError::TooLarge { limit: max_bytes });
    }
    Ok(bytes)
}

pub(super) fn list_in(dir: &Dir) -> Result<Vec<String>, FsError> {
    let mut names = Vec::new();
    let entries = dir.entries().map_err(|e| io_err(&e))?;
    for entry in entries {
        let entry = entry.map_err(|e| io_err(&e))?;
        names.push(entry.file_name().to_string_lossy().into_owned());
    }
    names.sort();
    Ok(names)
}

pub(super) fn entries_in(dir: &Dir) -> Result<Vec<WorkspaceEntry>, FsError> {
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

pub(super) fn write_in(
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
    if let Err(err) = crate::store::retry_windows_rename(
        || parent.rename(&tmp_name, parent, name),
        std::thread::sleep,
    ) {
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
