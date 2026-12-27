#[cfg(windows)]
use super::create_junction;
use super::{Fixture, create_symlink};
use crate::project::workspace_fs::FsError;
use crate::project::workspace_fs::ops::write_in;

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
    if let Err(err) = create_symlink(&fx.root.join("dirlink"), &fx.outside.join("outdir"), true) {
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
