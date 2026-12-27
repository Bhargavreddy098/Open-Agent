use super::{Fixture, create_symlink};
use crate::project::workspace_fs::{
    FsError, WorkspaceEntry, WorkspaceEntryKind, validate_relative,
};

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
