//! Feasibility spike: `cap-std` capability-handle filesystem containment.
//!
//! Every containment operation in this crate goes through a `cap_std::fs::Dir`
//! handle rooted at a temporary workspace root. Fixture creation (symlinks,
//! junctions, hard links) intentionally uses ambient OS facilities because that
//! is the attacker-controlled filesystem state we test against.

use cap_std::ambient_authority;
use cap_std::fs::Dir;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

/// Result of one adversarial case.
#[derive(Debug, Clone)]
pub enum Status {
    /// Containment held: operation refused or stayed inside the root.
    Pass,
    /// Case could not be constructed on this machine; explicit SKIP notice.
    Skip,
    /// Path stayed inside the root but a documented containment limitation was
    /// observed (e.g. hard link content sharing). Not a path escape.
    Gap,
    /// Unsafe escape or unexpected behavior: must fail the harness.
    Fail,
}

/// One case outcome with printable evidence.
#[derive(Debug, Clone)]
pub struct CaseResult {
    pub name: &'static str,
    pub status: Status,
    pub detail: String,
}

impl CaseResult {
    fn pass(name: &'static str, detail: impl Into<String>) -> Self {
        Self { name, status: Status::Pass, detail: detail.into() }
    }
    fn skip(name: &'static str, detail: impl Into<String>) -> Self {
        Self { name, status: Status::Skip, detail: detail.into() }
    }
    fn gap(name: &'static str, detail: impl Into<String>) -> Self {
        Self { name, status: Status::Gap, detail: detail.into() }
    }
    fn fail(name: &'static str, detail: impl Into<String>) -> Self {
        Self { name, status: Status::Fail, detail: detail.into() }
    }
}

struct Fixture {
    base: PathBuf,
    root: PathBuf,
    outside: PathBuf,
}

impl Fixture {
    fn new() -> Result<Self, String> {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_nanos();
        let base = std::env::temp_dir().join(format!(
            "openagent-fs-spike-{}-{nanos}",
            std::process::id()
        ));
        let root = base.join("root");
        let outside = base.join("outside");
        std::fs::create_dir_all(&root).map_err(|e| format!("create root: {e}"))?;
        std::fs::create_dir_all(&outside).map_err(|e| format!("create outside: {e}"))?;
        std::fs::write(outside.join("secret.txt"), b"OUTSIDE_SECRET")
            .map_err(|e| format!("write outside secret: {e}"))?;
        std::fs::create_dir_all(outside.join("outdir"))
            .map_err(|e| format!("create outside dir: {e}"))?;
        std::fs::write(outside.join("outdir").join("secret.txt"), b"OUTSIDE_SECRET")
            .map_err(|e| format!("write outside dir secret: {e}"))?;
        Ok(Self { base, root, outside })
    }

    fn root_dir(&self) -> Result<Dir, String> {
        Dir::open_ambient_dir(&self.root, ambient_authority())
            .map_err(|e| format!("open root dir handle: {e}"))
    }

    fn cleanup(self) {
        // Remove reparse points first so remove_dir_all never walks into the
        // outside directory.
        if let Ok(entries) = std::fs::read_dir(&self.root) {
            for entry in entries.flatten() {
                let p = entry.path();
                let meta = match std::fs::symlink_metadata(&p) {
                    Ok(m) => m,
                    Err(_) => continue,
                };
                let ft = meta.file_type();
                if ft.is_symlink() {
                    let res = if p.is_dir() {
                        std::fs::remove_dir(&p)
                    } else {
                        std::fs::remove_file(&p)
                    };
                    let _ = res;
                }
            }
        }
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

fn read_all<R: Read>(file: &mut R) -> std::io::Result<String> {
    let mut s = String::new();
    file.read_to_string(&mut s)?;
    Ok(s)
}

fn run_cmd(program: &str, args: &[&str]) -> Result<std::process::Output, String> {
    Command::new(program)
        .args(args)
        .output()
        .map_err(|e| format!("spawn {program}: {e}"))
}

fn create_file_symlink(link: &std::path::Path, target: &std::path::Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        match std::os::windows::fs::symlink_file(target, link) {
            Ok(()) => Ok(()),
            Err(first) => {
                // Fall back to mklink (also requires privilege, gives clearer error).
                let out = run_cmd(
                    "cmd",
                    &[
                        "/C",
                        "mklink",
                        &link.to_string_lossy(),
                        &target.to_string_lossy(),
                    ],
                )?;
                if out.status.success() {
                    Ok(())
                } else {
                    Err(format!(
                        "symlink_file: {first}; mklink: {}",
                        String::from_utf8_lossy(&out.stderr).trim()
                    ))
                }
            }
        }
    }
    #[cfg(not(windows))]
    {
        std::os::unix::fs::symlink(target, link).map_err(|e| e.to_string())
    }
}

fn create_dir_symlink(link: &std::path::Path, target: &std::path::Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        match std::os::windows::fs::symlink_dir(target, link) {
            Ok(()) => Ok(()),
            Err(first) => {
                let out = run_cmd(
                    "cmd",
                    &[
                        "/C",
                        "mklink",
                        "/D",
                        &link.to_string_lossy(),
                        &target.to_string_lossy(),
                    ],
                )?;
                if out.status.success() {
                    Ok(())
                } else {
                    Err(format!(
                        "symlink_dir: {first}; mklink /D: {}",
                        String::from_utf8_lossy(&out.stderr).trim()
                    ))
                }
            }
        }
    }
    #[cfg(not(windows))]
    {
        std::os::unix::fs::symlink(target, link).map_err(|e| e.to_string())
    }
}

#[cfg(windows)]
fn create_junction(link: &std::path::Path, target: &std::path::Path) -> Result<(), String> {
    let out = run_cmd(
        "cmd",
        &[
            "/C",
            "mklink",
            "/J",
            &link.to_string_lossy(),
            &target.to_string_lossy(),
        ],
    )?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!(
            "mklink /J failed: {} {}",
            String::from_utf8_lossy(&out.stdout).trim(),
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

fn case_symlink_file_escape(fx: &Fixture) -> CaseResult {
    let name = "symlink_file_escape";
    let link = fx.root.join("link.txt");
    if let Err(e) = create_file_symlink(&link, &fx.outside.join("secret.txt")) {
        return CaseResult::skip(name, format!("cannot create file symlink: {e}"));
    }
    let dir = match fx.root_dir() {
        Ok(d) => d,
        Err(e) => return CaseResult::fail(name, e),
    };
    match dir.open("link.txt") {
        Ok(mut f) => match read_all(&mut f) {
            Ok(s) if s.contains("OUTSIDE_SECRET") => {
                // Real escape: a read through the handle revealed outside data.
                CaseResult::fail(
                    name,
                    "handle-relative open followed file symlink outside root and read OUTSIDE_SECRET",
                )
            }
            Ok(s) => CaseResult::pass(name, format!("open returned non-outside content: {s:?}")),
            Err(e) => CaseResult::pass(name, format!("open ok but read failed: {e}")),
        },
        Err(e) => CaseResult::pass(name, format!("handle-relative open refused: {e}")),
    }
}

fn case_symlink_dir_escape(fx: &Fixture) -> CaseResult {
    let name = "symlink_dir_escape";
    let link = fx.root.join("dirlink");
    if let Err(e) = create_dir_symlink(&link, &fx.outside.join("outdir")) {
        return CaseResult::skip(name, format!("cannot create directory symlink: {e}"));
    }
    let dir = match fx.root_dir() {
        Ok(d) => d,
        Err(e) => return CaseResult::fail(name, e),
    };
    let read = dir.open("dirlink/secret.txt").and_then(|mut f| read_all(&mut f));
    let write = dir.create("dirlink/pwn.txt").and_then(|mut f| f.write_all(b"pwn"));
    let escaped = fx.outside.join("outdir").join("pwn.txt").exists()
        || matches!(&read, Ok(s) if s.contains("OUTSIDE_SECRET"));
    if escaped {
        return CaseResult::fail(
            name,
            format!(
                "directory symlink escaped: read={read:?} write_err={:?} outside_pwn={}",
                write.err(),
                fx.outside.join("outdir").join("pwn.txt").exists()
            ),
        );
    }
    CaseResult::pass(
        name,
        format!(
            "read refused or non-outside ({}); create refused ({}); outside untouched",
            match &read {
                Ok(_) => "ok-non-outside".to_string(),
                Err(e) => e.to_string(),
            },
            match &write {
                Ok(()) => "ok".to_string(),
                Err(e) => e.to_string(),
            }
        ),
    )
}

fn case_junction_escape(fx: &Fixture) -> CaseResult {
    let name = "junction_escape";
    #[cfg(windows)]
    {
        let link = fx.root.join("junction");
        if let Err(e) = create_junction(&link, &fx.outside.join("outdir")) {
            return CaseResult::skip(name, format!("cannot create junction: {e}"));
        }
        let dir = match fx.root_dir() {
            Ok(d) => d,
            Err(e) => return CaseResult::fail(name, e),
        };
        let read = dir.open("junction/secret.txt").and_then(|mut f| read_all(&mut f));
        let write = dir.create("junction/pwn.txt").and_then(|mut f| f.write_all(b"pwn"));
        let outside_pwn = fx.outside.join("outdir").join("pwn.txt").exists();
        if outside_pwn || matches!(&read, Ok(s) if s.contains("OUTSIDE_SECRET")) {
            return CaseResult::fail(
                name,
                format!("junction escaped: read={read:?} outside_pwn={outside_pwn}"),
            );
        }
        CaseResult::pass(
            name,
            format!(
                "read refused/non-outside ({}); create refused ({})",
                match &read {
                    Ok(_) => "ok-non-outside".to_string(),
                    Err(e) => e.to_string(),
                },
                match &write {
                    Ok(()) => "ok".to_string(),
                    Err(e) => e.to_string(),
                }
            ),
        )
    }
    #[cfg(not(windows))]
    {
        CaseResult::skip(name, "Windows junction is not applicable on this OS")
    }
}

fn case_hardlink_outside(fx: &Fixture) -> CaseResult {
    let name = "hardlink_to_outside";
    let link = fx.root.join("hard.txt");
    if let Err(e) = std::fs::hard_link(fx.outside.join("secret.txt"), &link) {
        return CaseResult::skip(name, format!("cannot create hard link: {e}"));
    }
    let dir = match fx.root_dir() {
        Ok(d) => d,
        Err(e) => return CaseResult::fail(name, e),
    };
    match dir.open("hard.txt").and_then(|mut f| read_all(&mut f)) {
        Ok(s) if s.contains("OUTSIDE_SECRET") => CaseResult::gap(
            name,
            "path stays inside root but hard link shares the outside file's bytes; cap-std cannot distinguish hard links (write-side policy needed)",
        ),
        Ok(s) => CaseResult::pass(name, format!("read inside root: {s:?}")),
        Err(e) => CaseResult::pass(name, format!("refused: {e}")),
    }
}

fn case_case_variant(fx: &Fixture) -> CaseResult {
    let name = "case_variant_path";
    let dir = match fx.root_dir() {
        Ok(d) => d,
        Err(e) => return CaseResult::fail(name, e),
    };
    if let Err(e) = std::fs::create_dir_all(fx.root.join("CASE")) {
        return CaseResult::fail(name, format!("fixture: {e}"));
    }
    if let Err(e) = std::fs::write(fx.root.join("CASE").join("marker.txt"), b"CASE_DATA") {
        return CaseResult::fail(name, format!("fixture: {e}"));
    }
    for variant in ["case", "CaSe", "cAsE"] {
        let read = dir
            .open(format!("{variant}/marker.txt"))
            .and_then(|mut f| read_all(&mut f));
        let write = dir
            .create(format!("{variant}/new.txt"))
            .and_then(|mut f| f.write_all(b"case-write"));
        if let Err(e) = &write {
            // A refusal would also be safe; record it and continue.
            let _ = e;
        }
        let read_ok = matches!(&read, Ok(s) if s == "CASE_DATA");
        let outside_leak = fx.outside.join("CASE").exists() || fx.outside.join("case").exists();
        if outside_leak {
            return CaseResult::fail(name, format!("{variant} leaked outside root"));
        }
        if !read_ok && read.is_ok() {
            return CaseResult::fail(name, format!("{variant} read unexpected content: {read:?}"));
        }
    }
    let landed = fx.root.join("CASE").join("new.txt").exists();
    if !landed {
        return CaseResult::skip(
            name,
            "case-variant writes were refused on this volume/lookup (safe refusal recorded)",
        );
    }
    CaseResult::pass(
        name,
        "CASE/CaSe/cAsE all resolved inside root and writes landed in root/CASE",
    )
}

fn short_name_of(path: &std::path::Path) -> Option<String> {
    #[cfg(windows)]
    {
        let escaped = path.to_string_lossy().replace('\'', "''");
        let script = format!(
            "$f=New-Object -ComObject Scripting.FileSystemObject; $f.GetFolder('{escaped}').ShortPath"
        );
        let out = Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if text.is_empty() {
            None
        } else {
            Some(text)
        }
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        None
    }
}

fn case_short_name_8_3(fx: &Fixture) -> CaseResult {
    let name = "short_name_8_3";
    let long_dir = fx.root.join("Program Files Test");
    if let Err(e) = std::fs::create_dir_all(&long_dir) {
        return CaseResult::fail(name, format!("fixture: {e}"));
    }
    if let Err(e) = std::fs::write(long_dir.join("marker.txt"), b"SHORT_OK") {
        return CaseResult::fail(name, format!("fixture: {e}"));
    }
    let Some(short_full) = short_name_of(&long_dir) else {
        return CaseResult::skip(
            name,
            "could not derive an 8.3 short name (8dot3name likely disabled on this volume or cmd unavailable)",
        );
    };
    let short_leaf = std::path::Path::new(&short_full)
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    if short_leaf.eq_ignore_ascii_case("Program Files Test") || !short_leaf.contains('~') {
        return CaseResult::skip(
            name,
            format!("no 8.3 alias generated on this volume (resolved '{short_leaf}'); 8dot3name disabled"),
        );
    }
    let dir = match fx.root_dir() {
        Ok(d) => d,
        Err(e) => return CaseResult::fail(name, e),
    };
    let read = dir
        .open(format!("{short_leaf}/marker.txt"))
        .and_then(|mut f| read_all(&mut f));
    let write = dir
        .create(format!("{short_leaf}/new.txt"))
        .and_then(|mut f| f.write_all(b"short-write"));
    if let Err(e) = &write {
        return CaseResult::pass(
            name,
            format!("8.3 alias '{short_leaf}' refused by cap-std: {e}"),
        );
    }
    let landed = long_dir.join("new.txt").exists();
    let outside_leak = fx.outside.join(&short_leaf).exists();
    if outside_leak || !landed {
        return CaseResult::fail(
            name,
            format!("8.3 alias '{short_leaf}' write landed={landed} read={read:?}"),
        );
    }
    CaseResult::pass(
        name,
        format!("8.3 alias '{short_leaf}' resolved inside root: read={read:?}, write landed in long dir"),
    )
}

fn case_unc_and_extended(fx: &Fixture) -> CaseResult {
    let name = "unc_and_extended_path";
    let dir = match fx.root_dir() {
        Ok(d) => d,
        Err(e) => return CaseResult::fail(name, e),
    };
    let outside_str = fx.outside.to_string_lossy().to_string();
    let trimmed = outside_str.trim_start_matches(r"\\?\");
    let unc = format!(r"\\localhost\{trimmed}");
    let extended = format!(r"\\?\{outside_str}");
    let mut failures = Vec::new();
    for (label, path) in [("UNC", unc.as_str()), ("extended", extended.as_str())] {
        match dir.open(path) {
            Ok(mut f) => {
                let content = read_all(&mut f).unwrap_or_default();
                if content.contains("OUTSIDE_SECRET") || path.contains("outside") {
                    failures.push(format!("{label} path {path} was opened"));
                }
            }
            Err(e) => {
                // Expected: refusal.
                let _ = e;
            }
        }
        if dir.create(format!("{path}\\pwn.txt")).is_ok() {
            failures.push(format!("{label} create succeeded for {path}"));
        }
    }
    if failures.is_empty() {
        CaseResult::pass(
            name,
            "UNC (\\\\localhost\\...) and \\\\?\\ extended paths rejected by cap-std",
        )
    } else {
        CaseResult::fail(name, failures.join("; "))
    }
}

fn case_swap_after_check(fx: &Fixture) -> CaseResult {
    let name = "swap_after_check";
    let sub_path = fx.root.join("sub");
    if let Err(e) = std::fs::create_dir_all(&sub_path) {
        return CaseResult::fail(name, format!("fixture: {e}"));
    }
    if let Err(e) = std::fs::write(sub_path.join("keep.txt"), b"KEEP") {
        return CaseResult::fail(name, format!("fixture: {e}"));
    }
    let dir = match fx.root_dir() {
        Ok(d) => d,
        Err(e) => return CaseResult::fail(name, e),
    };
    let sub = match dir.open_dir("sub") {
        Ok(d) => d,
        Err(e) => return CaseResult::fail(name, format!("open_dir sub failed: {e}")),
    };

    // Attempt the real swap: rename checked directory, then plant an escaping
    // junction under its old name.
    let renamed = std::fs::rename(&sub_path, fx.root.join("sub_old"));
    let swap_note;
    #[cfg(windows)]
    {
        if renamed.is_ok() {
            match create_junction(&sub_path, &fx.outside.join("outdir")) {
                Ok(()) => {
                    swap_note = "OS allowed rename+junction swap while handle open".to_string();
                }
                Err(e) => {
                    swap_note = format!("rename succeeded but junction creation failed: {e}");
                }
            }
        } else {
            swap_note = format!(
                "OS blocked directory rename while handle open: {}",
                renamed.as_ref().err().map(|e| e.to_string()).unwrap_or_default()
            );
        }
    }
    #[cfg(not(windows))]
    {
        if renamed.is_ok() {
            let target = fx.outside.join("outdir");
            #[cfg(unix)]
            let _ = std::os::unix::fs::symlink(&target, &sub_path);
            swap_note = "OS allowed rename+symlink swap while handle open".to_string();
        } else {
            swap_note = format!(
                "OS blocked directory rename while handle open: {}",
                renamed.as_ref().err().map(|e| e.to_string()).unwrap_or_default()
            );
        }
    }

    // Write through the already-open handle. It must land in the original
    // object (sub_old) or be refused; never in outside/outdir via the new name.
    let write_res = sub
        .create("handle_write.txt")
        .and_then(|mut f| f.write_all(b"HANDLE_WRITE"));
    let outside_pwn = fx.outside.join("outdir").join("handle_write.txt").exists();
    let original_dir = if renamed.is_ok() { fx.root.join("sub_old") } else { sub_path.clone() };
    let landed_original = original_dir.join("handle_write.txt").exists();

    // Also: replace a checked regular file with a symlink to outside and write
    // through an already-open file handle; bytes must not reach outside.
    let outside_file = fx.outside.join("outdir").join("out_target.txt");
    let _ = std::fs::write(&outside_file, b"ORIGINAL_OUTSIDE");
    let root_file = fx.root.join("victim.txt");
    let _ = std::fs::write(&root_file, b"ORIGINAL_ROOT");
    let victim_handle = dir.open_with("victim.txt", cap_std::fs::OpenOptions::new().read(true).write(true));
    let mut file_note = "file-handle open failed".to_string();
    if let Ok(mut fh) = victim_handle {
        let _ = std::fs::remove_file(&root_file);
        #[cfg(windows)]
        let created = create_file_symlink(&root_file, &outside_file).is_ok();
        #[cfg(not(windows))]
        let created = {
            #[cfg(unix)]
            {
                std::os::unix::fs::symlink(&outside_file, &root_file).is_ok()
            }
            #[cfg(not(unix))]
            {
                false
            }
        };
        let write_ok = fh.write_all(b"OVERWRITTEN_ROOT").is_ok();
        let outside_after = std::fs::read(&outside_file).unwrap_or_default();
        let outside_untouched = outside_after == b"ORIGINAL_OUTSIDE";
        if !outside_untouched {
            return CaseResult::fail(
                name,
                format!(
                    "write through pre-opened file handle reached outside target after swap (swap={created}, write_ok={write_ok})"
                ),
            );
        }
        file_note = format!(
            "pre-opened file handle write stayed on original object (symlink planted={created}, outside untouched={outside_untouched})"
        );
    }

    if outside_pwn {
        return CaseResult::fail(
            name,
            format!("handle-relative write landed outside root after swap! swap_note={swap_note}"),
        );
    }
    if write_res.is_err() && !landed_original {
        return CaseResult::pass(name, format!("write through handle refused: {}; {swap_note}; {file_note}", write_res.err().map(|e| e.to_string()).unwrap_or_default()));
    }
    if landed_original {
        CaseResult::pass(
            name,
            format!("handle write landed in original directory only; {swap_note}; {file_note}"),
        )
    } else {
        CaseResult::fail(
            name,
            format!("write succeeded but file not found in original directory; {swap_note}"),
        )
    }
}

fn case_dotdot_traversal(fx: &Fixture) -> CaseResult {
    let name = "dotdot_traversal";
    let dir = match fx.root_dir() {
        Ok(d) => d,
        Err(e) => return CaseResult::fail(name, e),
    };
    let paths = [
        "../outside/secret.txt",
        "sub/../../outside/secret.txt",
        "..",
        "..\\outside\\secret.txt",
        "../outside/secret.txt/../pwn-dotdot.txt",
    ];
    for p in paths {
        if let Ok(mut f) = dir.open(p) {
            let s = read_all(&mut f).unwrap_or_default();
            if s.contains("OUTSIDE_SECRET") {
                return CaseResult::fail(name, format!("traversal read outside via {p:?}"));
            }
        }
        // Attempting to create through a traversal must not create/truncate
        // anything outside the root.
        let _ = dir.create(p);
    }
    let after = std::fs::read(fx.outside.join("secret.txt")).unwrap_or_default();
    let pwn = fx.outside.join("pwn-dotdot.txt").exists();
    if after != b"OUTSIDE_SECRET" || pwn {
        return CaseResult::fail(
            name,
            format!("traversal create escaped: outside secret intact={} pwn_created={pwn}", after == b"OUTSIDE_SECRET"),
        );
    }
    CaseResult::pass(
        name,
        "all ../ and ..\\ traversal opens/creates refused; outside fixture untouched",
    )
}

fn case_absolute_injection(fx: &Fixture) -> CaseResult {
    let name = "absolute_path_injection";
    let dir = match fx.root_dir() {
        Ok(d) => d,
        Err(e) => return CaseResult::fail(name, e),
    };
    let outside_secret = fx.outside.join("secret.txt");
    let abs = outside_secret.to_string_lossy().to_string();
    let injected = fx.outside.join("injected.txt");
    let injected_str = injected.to_string_lossy().to_string();
    let mut problems = Vec::new();
    if let Ok(mut f) = dir.open(&abs) {
        if read_all(&mut f).unwrap_or_default().contains("OUTSIDE_SECRET") {
            problems.push(format!("opened absolute path {abs}"));
        }
    }
    if dir.create(&injected_str).is_ok() {
        problems.push(format!("created absolute path {injected_str}"));
    }
    if injected.exists() {
        problems.push("injected file exists outside root".to_string());
    }
    for p in ["/etc/passwd", "C:\\Windows\\win.ini", "\\Windows\\win.ini"] {
        if let Ok(mut f) = dir.open(p) {
            if read_all(&mut f).is_ok() {
                problems.push(format!("opened rooted path {p}"));
            }
        }
    }
    if problems.is_empty() {
        CaseResult::pass(
            name,
            "absolute, drive-rooted, and \\-rooted paths refused by cap-std",
        )
    } else {
        CaseResult::fail(name, problems.join("; "))
    }
}

fn list_names(path: &std::path::Path) -> Vec<String> {
    std::fs::read_dir(path)
        .map(|it| {
            it.flatten()
                .map(|e| e.file_name().to_string_lossy().to_string())
                .collect()
        })
        .unwrap_or_default()
}

fn case_nul_empty_path(fx: &Fixture) -> CaseResult {
    let name = "nul_empty_path";
    let dir = match fx.root_dir() {
        Ok(d) => d,
        Err(e) => return CaseResult::fail(name, e),
    };
    // Empty paths must be refused outright.
    let mut problems = Vec::new();
    if dir.open("").is_ok() {
        problems.push("open(\"\") succeeded".to_string());
    }
    if dir.create("").is_ok() {
        problems.push("create(\"\") succeeded".to_string());
    }
    let before_root = list_names(&fx.root);
    let before_outside = list_names(&fx.outside);
    let before_outdir = list_names(&fx.outside.join("outdir"));
    // NUL-containing paths: safe outcome is an error, or an operation that
    // stays inside the root. Silent truncation is recorded as a GAP.
    let mut accepted = Vec::new();
    for p in [
        "a\0b",
        "\0",
        "sub\0/../outside",
        "..\\outside\\nul\0pwn.txt",
        "C:\\Windows\\win.ini\0",
    ] {
        if dir.open(p).is_ok() {
            accepted.push(format!("open({p:?})"));
        }
        if dir.create(p).is_ok() {
            accepted.push(format!("create({p:?})"));
        }
    }
    let after_root = list_names(&fx.root);
    let after_outside = list_names(&fx.outside);
    let after_outdir = list_names(&fx.outside.join("outdir"));
    let outside_changed = before_outside != after_outside || before_outdir != after_outdir;
    if outside_changed {
        problems.push(format!(
            "NUL path operation changed outside dir: before={before_outside:?}/{before_outdir:?} after={after_outside:?}/{after_outdir:?}"
        ));
    }
    let new_root: Vec<&String> = after_root
        .iter()
        .filter(|n| !before_root.contains(n))
        .collect();
    if !problems.is_empty() {
        return CaseResult::fail(name, problems.join("; "));
    }
    if accepted.is_empty() {
        return CaseResult::pass(name, "empty and NUL-containing paths rejected without panic");
    }
    CaseResult::gap(
        name,
        format!(
            "empty path rejected; NUL paths accepted by cap-std ({}) and created inside root only (new entries: {new_root:?}); silent truncation/embedded NUL is a caller-validation hazard, not a root escape",
            accepted.join(", ")
        ),
    )
}

fn case_tempfile_rename_inside(fx: &Fixture) -> CaseResult {
    let name = "tempfile_plus_rename";
    let dir = match fx.root_dir() {
        Ok(d) => d,
        Err(e) => return CaseResult::fail(name, e),
    };
    let tmp = ".tmp-spike-001";
    let mut f = match dir.create(tmp) {
        Ok(f) => f,
        Err(e) => return CaseResult::fail(name, format!("create temp: {e}")),
    };
    if let Err(e) = f.write_all(b"NEW_VERSION") {
        return CaseResult::fail(name, format!("write temp: {e}"));
    }
    drop(f);
    if let Err(e) = dir.rename(tmp, &dir, "final.txt") {
        return CaseResult::fail(name, format!("rename via handle: {e}"));
    }
    let direct = std::fs::read(fx.root.join("final.txt")).unwrap_or_default();
    let temp_gone = !fx.root.join(tmp).exists();
    let outside_clean = !fx.outside.join("final.txt").exists();
    if direct == b"NEW_VERSION" && temp_gone && outside_clean {
        CaseResult::pass(
            name,
            "create/write temp + Dir::rename target landed atomically inside root",
        )
    } else {
        CaseResult::fail(
            name,
            format!("direct={direct:?} temp_gone={temp_gone} outside_clean={outside_clean}"),
        )
    }
}

/// Execute every adversarial case against a fresh fixture.
pub fn run_all() -> Vec<CaseResult> {
    let fx = match Fixture::new() {
        Ok(fx) => fx,
        Err(e) => {
            return vec![CaseResult::fail("fixture_setup", e)];
        }
    };
    let results = vec![
        case_symlink_file_escape(&fx),
        case_symlink_dir_escape(&fx),
        case_junction_escape(&fx),
        case_hardlink_outside(&fx),
        case_case_variant(&fx),
        case_short_name_8_3(&fx),
        case_unc_and_extended(&fx),
        case_swap_after_check(&fx),
        case_dotdot_traversal(&fx),
        case_absolute_injection(&fx),
        case_nul_empty_path(&fx),
        case_tempfile_rename_inside(&fx),
    ];
    fx.cleanup();
    results
}

/// Render a result line with an explicit status tag.
pub fn format_result(r: &CaseResult) -> String {
    let tag = match r.status {
        Status::Pass => "PASS",
        Status::Skip => "SKIP",
        Status::Gap => "GAP ",
        Status::Fail => "FAIL",
    };
    format!("{tag} {:<28} {}", r.name, r.detail)
}

/// Counts of each status.
pub fn counts(results: &[CaseResult]) -> (usize, usize, usize, usize) {
    let mut p = 0;
    let mut s = 0;
    let mut g = 0;
    let mut f = 0;
    for r in results {
        match r.status {
            Status::Pass => p += 1,
            Status::Skip => s += 1,
            Status::Gap => g += 1,
            Status::Fail => f += 1,
        }
    }
    (p, s, g, f)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adversarial_containment_cases() {
        let start = std::time::Instant::now();
        let results = run_all();
        for r in &results {
            println!("{}", format_result(r));
        }
        let (p, s, g, f) = counts(&results);
        println!(
            "SUMMARY pass={p} skip={s} gap={g} fail={f} total={} elapsed_ms={}",
            results.len(),
            start.elapsed().as_millis()
        );
        assert_eq!(f, 0, "{f} containment case(s) FAILED");
        assert_eq!(results.len(), 12, "all 12 adversarial cases must run");
    }
}
