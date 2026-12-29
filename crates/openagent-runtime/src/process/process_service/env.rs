use super::{ProcessError, ProcessOutcome, ProcessRequest};
use openagent_protocol::policy::{EffectivePolicy, EnvPolicy, WorkspaceRoot};
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::path::{Component, Path};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Builds a child environment from an [`EnvPolicy`] allowlist and parent values.
///
/// For every variable name the policy allows, the parent map value is copied
/// if it exists. Variables not named by the allowlist are never included, so
/// the full parent environment is never inherited implicitly. Name matching is
/// ASCII case-insensitive on Windows (via [`EnvPolicy`] platform semantics)
/// and exact elsewhere. The returned map is keyed by the allowlisted spelling.
pub fn build_env(
    policy: &EnvPolicy,
    parent: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    for name in policy.names() {
        if let Some(value) = lookup_parent_value(parent, name) {
            env.insert(name.clone(), value.clone());
        }
    }
    env
}

/// Builds a child environment from the current process environment, filtered
/// through the policy's [`EnvPolicy`] allowlist.
///
/// Non-Unicode parent variables are skipped rather than panicking.
pub fn build_process_env(policy: &EnvPolicy) -> BTreeMap<String, String> {
    let parent: BTreeMap<String, String> = std::env::vars_os()
        .filter_map(|(name, value)| {
            let name = name.into_string().ok()?;
            let value = value.into_string().ok()?;
            Some((name, value))
        })
        .collect();
    build_env(policy, &parent)
}

fn lookup_parent_value<'a>(parent: &'a BTreeMap<String, String>, name: &str) -> Option<&'a String> {
    if let Some(value) = parent.get(name) {
        return Some(value);
    }
    if cfg!(windows) {
        parent
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value)
    } else {
        None
    }
}

fn contains_nul(value: &OsStr) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt as _;
        value.encode_wide().any(|unit| unit == 0)
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt as _;
        value.as_bytes().contains(&0)
    }
    #[cfg(not(any(windows, unix)))]
    {
        value.to_string_lossy().contains('\0')
    }
}

pub(super) fn validate_request(
    request: &ProcessRequest,
    policy: &EffectivePolicy,
) -> Result<(), ProcessError> {
    if request.program.trim().is_empty() {
        return Err(ProcessError::InvalidRequest {
            reason: "program must not be empty".to_owned(),
        });
    }
    if contains_nul(OsStr::new(&request.program)) {
        return Err(ProcessError::InvalidRequest {
            reason: "program must not contain embedded NUL bytes".to_owned(),
        });
    }
    if request.args.iter().any(|arg| contains_nul(OsStr::new(arg))) {
        return Err(ProcessError::InvalidRequest {
            reason: "arguments must not contain embedded NUL bytes".to_owned(),
        });
    }
    if contains_nul(request.cwd.as_os_str()) {
        return Err(ProcessError::InvalidRequest {
            reason: "working directory must not contain embedded NUL bytes".to_owned(),
        });
    }
    if !request.cwd.is_absolute() {
        return Err(ProcessError::InvalidRequest {
            reason: format!(
                "working directory must be absolute: {}",
                request.cwd.display()
            ),
        });
    }
    if request
        .cwd
        .components()
        .any(|component| matches!(component, Component::ParentDir))
    {
        return Err(ProcessError::InvalidRequest {
            reason: format!(
                "working directory must not contain `..` components: {}",
                request.cwd.display()
            ),
        });
    }
    if !cwd_within_read_roots(&request.cwd, &policy.fs_read_roots) {
        return Err(ProcessError::Denied {
            reason: format!(
                "working directory {} is outside the policy's fs_read_roots; host execution \
                 does not mount or enforce filesystem roots",
                request.cwd.display()
            ),
        });
    }
    Ok(())
}

/// Cheap lexical check that `cwd` sits under at least one read root.
///
/// Returns `true` when the policy declares no read roots. Components are
/// compared case-insensitively on Windows and exactly elsewhere. This is a
/// lexical prefix check only; symlinks and reparse points are not resolved
/// because real confinement belongs to the sandbox backend.
fn cwd_within_read_roots(cwd: &Path, roots: &[WorkspaceRoot]) -> bool {
    if roots.is_empty() {
        return true;
    }
    let cwd_parts = lexical_components(cwd);
    roots.iter().any(|root| {
        let root_parts = lexical_components(root.as_path());
        cwd_parts.len() >= root_parts.len() && cwd_parts.starts_with(&root_parts)
    })
}

fn lexical_components(path: &Path) -> Vec<String> {
    path.components()
        .filter(|component| !matches!(component, Component::CurDir))
        .map(|component| {
            let text = component.as_os_str().to_string_lossy();
            if cfg!(windows) {
                text.to_ascii_lowercase()
            } else {
                text.into_owned()
            }
        })
        .collect()
}

pub(super) fn is_cancelled(cancel: Option<&AtomicBool>) -> bool {
    cancel.is_some_and(|flag| flag.load(Ordering::Relaxed))
}

/// Builds the final child environment for `request` under `policy`.
///
/// Starts from the pure policy-allowlisted parent environment
/// ([`build_process_env`]) and then inserts every `request.extra_env` entry
/// verbatim. `extra_env` values are never resolved from the parent process;
/// they override same-named allowlisted values, including case-variant
/// spellings on Windows where environment names are case-insensitive.
pub(super) fn child_env(
    policy: &EnvPolicy,
    extra: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    let mut env = build_process_env(policy);
    for (name, value) in extra {
        if cfg!(windows) {
            env.retain(|existing, _| !existing.eq_ignore_ascii_case(name));
        }
        env.insert(name.clone(), value.clone());
    }
    env
}

pub(super) fn cancelled_outcome(elapsed: Duration) -> ProcessOutcome {
    ProcessOutcome {
        exit_code: None,
        stdout: String::new(),
        stderr: String::new(),
        truncated: false,
        timed_out: false,
        cancelled: true,
        elapsed,
    }
}
