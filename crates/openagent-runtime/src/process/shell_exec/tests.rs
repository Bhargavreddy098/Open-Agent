use super::*;
use crate::store::new_id;

fn unique_dir(label: &str) -> Result<PathBuf, String> {
    let dir = std::env::temp_dir().join(format!(
        "openagent-shell-{label}-{}-{}",
        std::process::id(),
        new_id("fx")
    ));
    std::fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
    Ok(dir)
}

fn cleanup_dir(dir: &Path) {
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                let points_at_dir = std::fs::metadata(&path).is_ok_and(|m| m.is_dir());
                let _ = if points_at_dir {
                    std::fs::remove_dir(&path)
                } else {
                    std::fs::remove_file(&path)
                };
            } else if meta.is_dir() {
                cleanup_dir(&path);
            }
        }
    }
    let _ = std::fs::remove_dir_all(dir);
}

fn create_dir_link(link: &Path, target: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        if std::os::windows::fs::symlink_dir(target, link).is_ok() {
            return Ok(());
        }
        let output = std::process::Command::new("cmd")
            .args([
                "/C",
                "mklink",
                "/J",
                &link.to_string_lossy(),
                &target.to_string_lossy(),
            ])
            .output()
            .map_err(|err| {
                format!("directory symlink failed and mklink /J could not run: {err}")
            })?;
        if output.status.success() {
            Ok(())
        } else {
            Err(format!(
                "directory symlink failed and mklink /J failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ))
        }
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link).map_err(|err| err.to_string())
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = (link, target);
        Err("directory links unsupported on this platform".to_owned())
    }
}

fn create_file_link(link: &Path, target: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        std::os::windows::fs::symlink_file(target, link).map_err(|err| err.to_string())
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link).map_err(|err| err.to_string())
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = (link, target);
        Err("file links unsupported on this platform".to_owned())
    }
}

#[test]
fn lists_workspace_files_sorted_and_skips_dirs() -> std::io::Result<()> {
    let dir = std::env::temp_dir().join(format!("openagent-files-{}", new_id("fx")));
    std::fs::create_dir_all(dir.join("node_modules/x"))?;
    std::fs::create_dir_all(dir.join("src"))?;
    std::fs::write(dir.join("src/b.rs"), "b")?;
    std::fs::write(dir.join("src/a.rs"), "a")?;
    std::fs::write(dir.join("node_modules/x/index.js"), "x")?;
    std::fs::write(dir.join("README.md"), "r")?;

    let files = list_workspace_files(&dir, 50);
    let rels: Vec<&str> = files.iter().map(|(rel, _)| rel.as_str()).collect();
    assert_eq!(rels, ["README.md", "src/a.rs", "src/b.rs"]);
    assert_eq!(files[0].1, dir.join("README.md"));
    assert_eq!(list_workspace_files(&dir, 2).len(), 2);
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn list_workspace_files_walks_nested_dirs_and_skips_vcs_and_build_dirs() -> Result<(), String> {
    let dir = unique_dir("nested")?;
    std::fs::create_dir_all(dir.join("src/nested")).map_err(|err| err.to_string())?;
    std::fs::create_dir_all(dir.join("target/debug")).map_err(|err| err.to_string())?;
    std::fs::create_dir_all(dir.join(".git/objects")).map_err(|err| err.to_string())?;
    std::fs::write(dir.join("README.md"), "r").map_err(|err| err.to_string())?;
    std::fs::write(dir.join("src/main.rs"), "m").map_err(|err| err.to_string())?;
    std::fs::write(dir.join("src/nested/deep.rs"), "d").map_err(|err| err.to_string())?;
    std::fs::write(dir.join("target/debug/out.bin"), "o").map_err(|err| err.to_string())?;
    std::fs::write(dir.join(".git/objects/abc"), "g").map_err(|err| err.to_string())?;

    let files = list_workspace_files(&dir, 100);
    let rels: Vec<&str> = files.iter().map(|(rel, _)| rel.as_str()).collect();
    assert_eq!(rels, ["README.md", "src/main.rs", "src/nested/deep.rs"]);
    assert_eq!(files[2].1, dir.join("src/nested/deep.rs"));
    assert!(
        files
            .iter()
            .all(|(rel, _)| !rel.starts_with("target/") && !rel.starts_with(".git/"))
    );
    cleanup_dir(&dir);
    Ok(())
}

#[test]
fn list_workspace_files_refuses_links_out_of_workspace() -> Result<(), String> {
    let dir = unique_dir("links")?;
    let root = dir.join("root");
    let outside = dir.join("outside");
    std::fs::create_dir_all(root.join("src")).map_err(|err| err.to_string())?;
    std::fs::create_dir_all(outside.join("outdir")).map_err(|err| err.to_string())?;
    std::fs::write(root.join("src/keep.rs"), "k").map_err(|err| err.to_string())?;
    std::fs::write(outside.join("secret.txt"), "s").map_err(|err| err.to_string())?;
    std::fs::write(outside.join("outdir/leak.txt"), "l").map_err(|err| err.to_string())?;

    create_dir_link(&root.join("linked-dir"), &outside.join("outdir"))?;
    if let Err(err) = create_file_link(&root.join("linked-file.txt"), &outside.join("secret.txt")) {
        println!("notice: skipping file-link case, cannot create file symlink: {err}");
    }

    let files = list_workspace_files(&root, 100);
    let rels: Vec<&str> = files.iter().map(|(rel, _)| rel.as_str()).collect();
    assert_eq!(rels, ["src/keep.rs"]);
    assert!(
        rels.iter()
            .all(|rel| !rel.contains("linked-dir") && !rel.contains("linked-file"))
    );
    assert!(outside.join("outdir/leak.txt").exists());
    assert!(outside.join("secret.txt").exists());
    cleanup_dir(&root);
    cleanup_dir(&outside);
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn list_workspace_files_sorts_before_applying_limit() -> Result<(), String> {
    let dir = unique_dir("limit")?;
    for rel in ["b.txt", "a.txt", "zeta/c.txt", "alpha/x.txt"] {
        let path = dir.join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|err| err.to_string())?;
        }
        std::fs::write(&path, rel).map_err(|err| err.to_string())?;
    }

    let all = list_workspace_files(&dir, 50);
    let all_rels: Vec<&str> = all.iter().map(|(rel, _)| rel.as_str()).collect();
    assert_eq!(all_rels, ["a.txt", "alpha/x.txt", "b.txt", "zeta/c.txt"]);

    let limited = list_workspace_files(&dir, 2);
    let limited_rels: Vec<&str> = limited.iter().map(|(rel, _)| rel.as_str()).collect();
    assert_eq!(limited_rels, ["a.txt", "alpha/x.txt"]);
    assert_eq!(limited[1].1, dir.join("alpha/x.txt"));
    assert_eq!(list_workspace_files(&dir, 0).len(), 0);
    assert_eq!(list_workspace_files(&dir.join("missing"), 10).len(), 0);
    cleanup_dir(&dir);
    Ok(())
}

#[test]
fn file_size_bytes_returns_exact_length() -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!(
        "openagent-file-size-{}-{}",
        std::process::id(),
        new_id("sz")
    ));
    std::fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
    let file = dir.join("payload.txt");
    std::fs::write(&file, "twelve bytes").map_err(|err| err.to_string())?;
    let size = file_size_bytes(&file);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(size, 12);
    Ok(())
}

#[test]
fn file_size_bytes_missing_path_is_zero() -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!(
        "openagent-file-size-missing-{}-{}",
        std::process::id(),
        new_id("sz")
    ));
    std::fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
    let missing = dir.join("does-not-exist.bin");
    let size = file_size_bytes(&missing);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(size, 0);
    Ok(())
}

#[test]
fn editor_file_round_trip_preserves_content() {
    let dir = std::env::temp_dir().join(format!("openagent-editor-{}", new_id("ex")));
    let _ = std::fs::create_dir_all(&dir);
    let file = dir.join("note.txt");
    assert!(read_text_file(&file).is_err());
    assert!(write_text_file(&file, "hello\nworld").is_ok());
    assert_eq!(read_text_file(&file).ok().as_deref(), Some("hello\nworld"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn workspace_fs_routed_editor_io_round_trips_and_refuses_escapes() -> std::io::Result<()> {
    let dir = std::env::temp_dir().join(format!("openagent-editor-fs-{}", new_id("fx")));
    let root = dir.join("root");
    let outside = dir.join("outside");
    std::fs::create_dir_all(&root)?;
    std::fs::create_dir_all(&outside)?;
    std::fs::write(outside.join("secret.txt"), "SECRET")?;
    let target = root.join("note.txt");
    assert!(read_text_file_in(&root, &target).is_err());
    assert!(write_text_file_in(&root, &target, "hello\nworld").is_ok());
    assert_eq!(
        read_text_file_in(&root, &target).ok().as_deref(),
        Some("hello\nworld")
    );
    assert_eq!(std::fs::read_to_string(&target)?, "hello\nworld");
    // Paths outside the workspace root are refused even if they exist.
    assert!(read_text_file_in(&root, &outside.join("secret.txt")).is_err());
    assert!(write_text_file_in(&root, &outside.join("injected.txt"), "x").is_err());
    // Traversal is refused by the path validator.
    assert!(read_text_file_in(&root, &root.join("..").join("outside").join("secret.txt")).is_err());
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn terminal_command_reports_output_sentinel_and_exit_code() {
    let result = run_terminal_command("echo oa-terminal-ok", &std::env::temp_dir());
    assert_eq!(result.exit_code, Some(0));
    assert!(result.stdout.contains("oa-terminal-ok"));
    assert!(result.stdout.contains(CWD_SENTINEL));
    assert_eq!(result.stderr.trim(), "");
}

#[test]
fn automations_and_shell_exec_enforce_untrusted_workspace_ceiling() {
    use openagent_protocol::policy::{HostExecution, WorkspaceTrust};
    let result = super::run_terminal_command_with_trust(
        "echo should-not-run",
        &std::env::temp_dir(),
        &WorkspaceTrust::Untrusted,
    );
    assert!(
        result.exit_code.is_none(),
        "untrusted workspace must not run terminal command on host"
    );
    assert!(
        !result.stdout.contains("should-not-run"),
        "command stdout must be empty when denied"
    );
    let policy = super::terminal_effective_policy(
        &std::env::temp_dir(),
        &WorkspaceTrust::Untrusted,
        openagent_protocol::policy::PolicyGeneration::initial(),
    );
    assert_eq!(
        policy.map(|p| p.host_execution),
        Ok(HostExecution::Forbidden)
    );
}
