use super::shell_parse::{
    command_basename, has_unsafe_redirection, skip_command_wrappers, split_unquoted_segments,
    tokenize_segment,
};

/// Conservatively checks whether a bash command is likely to mutate repository files or git state.
///
/// Intended strictly as a guard for [`openagent_protocol::SubagentMode::ReadOnly`] subagents.
/// Top-level Freehand `bash` calls are not restricted by this helper.
///
/// Allows common read-only inspection commands (such as `ls`, `dir`, `cat`, `head`, `tail`,
/// `Get-Content`, `rg`, `grep`, `find`, `sed -n`, `git status`, `git diff`, `git log`,
/// `cargo check`, and `cargo test`) as well as safe redirections to `/dev/null`, `nul`, `$null`,
/// or standard descriptors (`2>&1`, `1>&2`, `>&2`).
#[must_use]
pub fn is_likely_mutating_bash_command(command: &str) -> bool {
    is_likely_mutating_bash_command_depth(command, 0)
}

fn is_likely_mutating_bash_command_depth(command: &str, depth: usize) -> bool {
    if command.trim().is_empty() {
        return false;
    }
    if has_unsafe_redirection(command) {
        return true;
    }
    split_unquoted_segments(command)
        .iter()
        .any(|seg| is_mutating_segment(seg, depth))
}

fn is_direct_mutating_command(cmd: &str) -> bool {
    matches!(
        cmd,
        "rm" | "rmdir"
            | "unlink"
            | "mv"
            | "cp"
            | "mkdir"
            | "touch"
            | "chmod"
            | "chown"
            | "chgrp"
            | "ln"
            | "install"
            | "truncate"
            | "dd"
            | "tee"
            | "patch"
            | "shred"
            | "mktemp"
            | "rsync"
            | "scp"
            | "unzip"
            | "set-content"
            | "add-content"
            | "out-file"
            | "remove-item"
            | "new-item"
            | "move-item"
            | "copy-item"
            | "rename-item"
            | "clear-content"
            | "expand-archive"
            | "compress-archive"
    )
}

fn contains_any_needle(text: &str, needles: &[&str]) -> bool {
    let lower = text.to_ascii_lowercase();
    needles.iter().any(|needle| lower.contains(needle))
}

fn is_mutating_segment(segment: &str, depth: usize) -> bool {
    const PS_WRITE_NEEDLES: &[&str] = &[
        "writealltext",
        "writeallbytes",
        "writealllines",
        "appendalltext",
        "appendalllines",
        "set-content",
        "add-content",
        "out-file",
        "remove-item",
        "new-item",
        "move-item",
        "copy-item",
        "rename-item",
        "clear-content",
    ];
    const NODE_WRITE_NEEDLES: &[&str] = &[
        "writefilesync",
        "appendfilesync",
        "unlinksync",
        "rmsync",
        "rmdirsync",
        "mkdirsync",
        "renamesync",
        "writefile(",
        "appendfile(",
    ];

    let tokens = tokenize_segment(segment);
    let effective = skip_command_wrappers(&tokens);
    let Some(cmd_tok) = effective.first() else {
        return false;
    };
    let args = effective.get(1..).unwrap_or(&[]);
    let cmd = command_basename(cmd_tok);

    if is_direct_mutating_command(&cmd) {
        return true;
    }

    match cmd.as_str() {
        "sed" => args
            .iter()
            .any(|a| a == "--in-place" || a.starts_with("--in-place=") || a.starts_with("-i")),
        "perl" => args.iter().any(|a| {
            a.strip_prefix('-')
                .is_some_and(|rest| !rest.starts_with('-') && rest.contains('i'))
        }),
        "awk" | "gawk" => {
            args.windows(2).any(|w| w[0] == "-i" && w[1] == "inplace")
                || args.iter().any(|a| a == "-iinplace")
        }
        "find" => args.iter().any(|a| {
            matches!(
                a.as_str(),
                "-delete" | "-ok" | "-okdir" | "-fprint" | "-fprint0" | "-fprintf" | "-fls"
            )
        }),
        "git" => is_mutating_git_subcommand(args),
        "cargo" => is_mutating_cargo_subcommand(args),
        "npm" | "pnpm" | "yarn" | "bun" => is_mutating_pkg_subcommand(args),
        "pip" | "pip3" | "uv" => args.iter().find(|a| !a.starts_with('-')).is_some_and(|s| {
            matches!(
                s.to_ascii_lowercase().as_str(),
                "install" | "uninstall" | "sync"
            )
        }),
        "bash" | "sh" | "zsh" => is_mutating_nested_shell(args, false, depth),
        "pwsh" | "powershell" => {
            contains_any_needle(segment, PS_WRITE_NEEDLES)
                || is_mutating_nested_shell(args, true, depth)
        }
        "node" => contains_any_needle(segment, NODE_WRITE_NEEDLES),
        _ => false,
    }
}

fn is_mutating_nested_shell(args: &[String], powershell: bool, depth: usize) -> bool {
    if depth >= 3 {
        return false;
    }
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        let lower = arg.to_ascii_lowercase();
        let is_cmd_flag = if powershell {
            matches!(lower.as_str(), "-c" | "-command")
        } else {
            matches!(lower.as_str(), "-c" | "-lc" | "-ic")
        };
        if is_cmd_flag
            && iter
                .next()
                .is_some_and(|inner| is_likely_mutating_bash_command_depth(inner, depth + 1))
        {
            return true;
        }
    }
    false
}

fn is_mutating_git_subcommand(args: &[String]) -> bool {
    let mut idx = 0;
    while let Some(arg) = args.get(idx) {
        if matches!(
            arg.as_str(),
            "-C" | "-c" | "--git-dir" | "--work-tree" | "--namespace" | "--config-env"
        ) {
            idx += 2;
            continue;
        }
        if arg.starts_with('-') {
            idx += 1;
            continue;
        }
        let subcmd = arg.to_ascii_lowercase();
        let rest = args.get(idx + 1..).unwrap_or(&[]);
        return match subcmd.as_str() {
            "add" | "am" | "apply" | "cherry-pick" | "clean" | "clone" | "commit" | "checkout"
            | "init" | "merge" | "mv" | "pull" | "push" | "rebase" | "reset" | "restore"
            | "revert" | "rm" | "stash" | "switch" => true,
            "worktree" => rest.iter().find(|a| !a.starts_with('-')).is_some_and(|w| {
                matches!(
                    w.to_ascii_lowercase().as_str(),
                    "add" | "remove" | "prune" | "move" | "lock" | "unlock" | "repair"
                )
            }),
            "branch" => rest.iter().any(|a| {
                matches!(
                    a.as_str(),
                    "-d" | "-D" | "-m" | "-M" | "-c" | "-C" | "--delete" | "--move" | "--copy"
                )
            }),
            "tag" => {
                let explicitly_mutating = rest.iter().any(|a| {
                    matches!(
                        a.as_str(),
                        "-d" | "--delete" | "-a" | "-s" | "-f" | "--force"
                    )
                });
                let read_flag = rest
                    .iter()
                    .any(|a| matches!(a.as_str(), "-l" | "--list" | "-v" | "--verify"));
                explicitly_mutating || (!read_flag && rest.iter().any(|a| !a.starts_with('-')))
            }
            _ => false,
        };
    }
    false
}

fn is_mutating_cargo_subcommand(args: &[String]) -> bool {
    let mut idx = 0;
    while let Some(arg) = args.get(idx) {
        if arg.starts_with('+') || arg.starts_with('-') {
            idx += 1;
            continue;
        }
        let subcmd = arg.to_ascii_lowercase();
        let rest = args.get(idx + 1..).unwrap_or(&[]);
        return match subcmd.as_str() {
            "fix" | "add" | "remove" | "rm" | "update" | "publish" | "install" | "uninstall"
            | "new" | "init" | "clean" | "vendor" => true,
            "fmt" => !rest.iter().any(|a| a == "--check"),
            _ => false,
        };
    }
    false
}

fn is_mutating_pkg_subcommand(args: &[String]) -> bool {
    args.iter()
        .find(|a| !a.starts_with('-'))
        .is_some_and(|subcmd| {
            matches!(
                subcmd.to_ascii_lowercase().as_str(),
                "install"
                    | "i"
                    | "add"
                    | "remove"
                    | "rm"
                    | "uninstall"
                    | "update"
                    | "upgrade"
                    | "publish"
                    | "init"
                    | "create"
                    | "link"
                    | "unlink"
            )
        })
}
