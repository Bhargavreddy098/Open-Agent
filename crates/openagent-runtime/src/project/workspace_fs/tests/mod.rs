use super::*;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

mod containment;
mod core;

pub(super) struct Fixture {
    pub(super) base: PathBuf,
    pub(super) root: PathBuf,
    pub(super) outside: PathBuf,
}

impl Fixture {
    pub(super) fn new(label: &str) -> Result<Self, String> {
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
        std::fs::write(outside.join("secret.txt"), b"OUTSIDE_SECRET").map_err(|e| e.to_string())?;
        std::fs::create_dir_all(outside.join("outdir")).map_err(|e| e.to_string())?;
        Ok(Self {
            base,
            root,
            outside,
        })
    }

    pub(super) fn fs(&self) -> Result<WorkspaceFs, FsError> {
        WorkspaceFs::open(WorkspaceRoot::new(&self.root).map_err(FsError::RootUnavailable)?)
    }

    pub(super) fn cleanup(self) {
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

pub(super) fn create_symlink(link: &Path, target: &Path, dir: bool) -> Result<(), String> {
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
pub(super) fn create_junction(link: &Path, target: &Path) -> Result<(), String> {
    let out = std::process::Command::new("cmd")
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
