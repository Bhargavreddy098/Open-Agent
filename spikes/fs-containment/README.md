# Spike: `cap-std` filesystem containment (Phase 0.3)

**Decision: GO for `cap-std` 4.0.3 as the handle-relative traversal layer, with caller-side path validation and a hard-link policy.** All 12 adversarial cases ran on Windows (NTFS, case-insensitive, 8.3 enabled on the temp volume): 10 PASS, 2 GAP (documented limitations, no root escape), 0 SKIP, 0 FAIL.

No path is canonicalized and reopened by name. Every operation in `src/lib.rs` goes through one `cap_std::fs::Dir` handle opened once with `Dir::open_ambient_dir(root, ambient_authority())`. Fixtures (symlinks, junction, hard link) are created outside the handle because that is the attacker-controlled filesystem state under test.

## Measured results

Run `cargo test -j 1 -- --nocapture` (or `cargo run -j 1`) inside this directory. Observed output:

| Case | Result | Evidence |
| --- | --- | --- |
| `symlink_file_escape` | PASS | `Dir::open("link.txt")` refused: `a path led outside of the filesystem` |
| `symlink_dir_escape` | PASS | open and create through directory symlink refused with the same error; outside dir untouched |
| `junction_escape` | PASS | `cmd /C mklink /J` junction: open and create refused; outside dir untouched |
| `hardlink_to_outside` | GAP | inside-root handle read the outside file's bytes; hard links carry no reparse point so `cap-std` cannot detect them |
| `case_variant_path` | PASS | `CASE`, `case`, `CaSe`, `cAsE` all resolved inside root; writes landed in `root/CASE` |
| `short_name_8_3` | PASS | derived alias `PROGRA~1` for `Program Files Test`; read and write resolved to the long dir inside root |
| `unc_and_extended_path` | PASS | `\\localhost\C$\...` and `\\?\C:\...` rejected for open and create |
| `swap_after_check` | PASS | OS blocked renaming the checked directory while the handle was open (`os error 32`); write through the handle landed in the original directory; pre-opened file handle kept writing the original file after its name was replaced with an outside symlink |
| `dotdot_traversal` | PASS | `../outside/secret.txt`, `sub/../../outside/...`, `..`, `..\outside\...` refused; outside fixture untouched |
| `absolute_path_injection` | PASS | drive-absolute, `/etc/passwd`, `C:\Windows\win.ini`, `\Windows\win.ini` refused |
| `nul_empty_path` | GAP | empty path refused; NUL-containing paths accepted and truncated (`sub\0/../outside` created `root/outside`) - stayed inside root, but caller must reject NUL/empty |
| `tempfile_plus_rename` | PASS | create/write `.tmp-spike-001` then `Dir::rename(tmp, &dir, "final.txt")` landed inside root |

Final verification run (`cargo test -j 1 -- --nocapture`): `SUMMARY pass=10 skip=0 gap=2 fail=0 total=12 elapsed_ms=1266`.

## Gaps that need extra code in `WorkspaceFs`

1. **Hard links.** `cap-std` resolves paths, not object identity. A hard link inside the root to an outside file is readable and writable through the handle (`GAP`). Mitigate on the write side: before replacing/truncating an existing file, check link count / reparse tag via handle metadata and refuse files with `nlink > 1` (or refuse replacement and write a new temp file plus rename, which breaks the link); treat workspace content as untrusted for reads.
2. **NUL and empty paths.** `cap-std` truncated `sub\0/../outside` and resolved it inside the root instead of rejecting it. The caller must validate every path component before building handle-relative paths (reject empty, NUL, `.`/`..` segments) so validation and the actual OS target always agree.
3. **Windows reserved names / trailing dots / ADS.** Not covered by this spike; validate components (or reject names Windows normalizes) before use.
4. **Symlink creation.** Creating file/dir symlinks in fixtures needed `SeCreateSymbolicLinkPrivilege` or Developer Mode (this machine allowed it). Junctions need no privilege. The library never creates symlinks today.
5. **Swap-after-check.** The OS blocked directory rename while the `cap-std` handle was open on this machine. Do not rely on that as the primary control: the write landed in the original directory because it went through the open handle. Always keep the directory handle for the whole operation; never reopen by name.

## What `cap-std` gives us for free

- Handle-relative open/create/metadata/rename/read_dir; absolute, rooted, UNC and `\\?\` paths rejected.
- Symlink and junction target resolution with escape detection (`a path led outside of the filesystem`) for both files and intermediate directories.
- 8.3 short names and case variants resolve normally inside the root; no path normalization needed.
- Temp-file-plus-rename inside the same directory handle works (`Dir::rename`), which matches the Phase 1 write pattern.
- No admin privileges required for the library; only symlink fixture creation needs privilege (junction does not).

## Reproduce

```powershell
cd spikes/fs-containment
cargo test -j 1 -- --nocapture
cargo run -j 1
```

Exit code is 0 unless any case reports `FAIL`.

## Versions and environment

- `cap-std = "4.0.3"` (resolved `4.0.3`), Rust 1.100.1, Windows NTFS temp directory, no elevated shell.
- Standalone workspace (`[workspace]` in `Cargo.toml`); never joined to the root workspace.
