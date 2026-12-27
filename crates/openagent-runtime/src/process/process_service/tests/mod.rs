mod admission;
mod env;
mod piped;
mod run;

use super::ProcessRequest;
use openagent_protocol::policy::{
    EffectivePolicy, EnvPolicy, HostExecution, NetworkPolicy, PolicyGeneration, SandboxRequirement,
    WorkspaceRoot,
};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

fn test_dir(label: &str) -> Result<PathBuf, String> {
    let unique = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "openagent-process-service-{label}-{}-{unique}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    Ok(dir)
}

fn cleanup(dir: &Path) {
    let _ = std::fs::remove_dir_all(dir);
}

fn baseline_env_names() -> Vec<&'static str> {
    if cfg!(windows) {
        vec!["PATH", "SystemRoot", "ComSpec", "TEMP", "TMP"]
    } else {
        vec!["PATH", "HOME", "LANG", "LC_ALL"]
    }
}

fn policy_for(
    root: &Path,
    host_execution: HostExecution,
    sandbox_required: SandboxRequirement,
    env_names: &[&str],
) -> Result<EffectivePolicy, String> {
    let workspace_root = WorkspaceRoot::new(root)?;
    Ok(EffectivePolicy {
        generation: PolicyGeneration::initial(),
        fs_read_roots: vec![workspace_root.clone()],
        fs_write_roots: vec![workspace_root],
        network: NetworkPolicy::Deny,
        env: EnvPolicy::new(env_names.iter().copied()),
        host_execution,
        sandbox_required,
    })
}

fn echo_program(text: &str) -> (String, Vec<String>) {
    if cfg!(windows) {
        (
            "cmd".to_owned(),
            vec!["/C".to_owned(), format!("echo {text}")],
        )
    } else {
        (
            "sh".to_owned(),
            vec!["-c".to_owned(), format!("echo {text}")],
        )
    }
}

fn marker_program(marker: &str) -> (String, Vec<String>) {
    if cfg!(windows) {
        (
            "cmd".to_owned(),
            vec!["/C".to_owned(), format!("echo ran > {marker}")],
        )
    } else {
        (
            "sh".to_owned(),
            vec!["-c".to_owned(), format!("echo ran > {marker}")],
        )
    }
}

fn slow_program() -> (String, Vec<String>) {
    if cfg!(windows) {
        (
            "ping".to_owned(),
            vec!["-n".to_owned(), "6".to_owned(), "127.0.0.1".to_owned()],
        )
    } else {
        ("sleep".to_owned(), vec!["5".to_owned()])
    }
}

fn request(
    program: (String, Vec<String>),
    cwd: &Path,
    timeout: Duration,
    output_cap_bytes: usize,
) -> ProcessRequest {
    ProcessRequest {
        program: program.0,
        args: program.1,
        cwd: cwd.to_path_buf(),
        timeout,
        output_cap_bytes,
        extra_env: BTreeMap::new(),
    }
}

fn env_dump_program() -> (String, Vec<String>) {
    if cfg!(windows) {
        ("cmd".to_owned(), vec!["/C".to_owned(), "set".to_owned()])
    } else {
        ("sh".to_owned(), vec!["-c".to_owned(), "env".to_owned()])
    }
}

/// Finds a non-empty parent environment variable that is not part of the
/// baseline allowlist, returning its name and value. The test process
/// cannot set its own variables safely (`set_var` is `unsafe` in edition
/// 2024), so an existing non-allowlisted parent variable serves as the
/// canary.
fn parent_canary() -> Result<(String, String), String> {
    let candidates: &[&str] = if cfg!(windows) {
        &["USERPROFILE", "APPDATA", "USERNAME", "OS"]
    } else {
        &["USER", "PWD", "LOGNAME"]
    };
    let baseline = baseline_env_names();
    for name in candidates {
        if baseline
            .iter()
            .any(|allowed| allowed.eq_ignore_ascii_case(name))
        {
            continue;
        }
        if let Ok(value) = std::env::var(name) {
            if !value.is_empty() {
                return Ok(((*name).to_owned(), value));
            }
        }
    }
    Err("no non-allowlisted parent canary variable is available".to_owned())
}

/// Splits an `env` / `set` dump into `(name, value)` entries.
fn env_entries(stdout: &str) -> Vec<(&str, &str)> {
    stdout
        .lines()
        .filter_map(|line| line.trim_end_matches('\r').split_once('='))
        .collect()
}

fn env_names_match(left: &str, right: &str) -> bool {
    if cfg!(windows) {
        left.eq_ignore_ascii_case(right)
    } else {
        left == right
    }
}

fn has_env_name(stdout: &str, name: &str) -> bool {
    env_entries(stdout)
        .iter()
        .any(|(key, _)| env_names_match(key, name))
}

fn has_env_entry(stdout: &str, name: &str, value: &str) -> bool {
    env_entries(stdout)
        .iter()
        .any(|(key, entry)| env_names_match(key, name) && *entry == value)
}
