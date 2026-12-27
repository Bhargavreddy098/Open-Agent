//! Official `OpenAI` plugins marketplace sync and installation (`openai/plugins`).

use crate::plugins::{install_staged_from_dir, load_plugin_manifest, validate_plugin_id};
use crate::policy::baseline_host_env_allowlist;
use crate::process_service::{ProcessError, ProcessRequest, ProcessService};
use crate::store::LocalStore;
use openagent_protocol::policy::{
    EffectivePolicy, HostExecution, NetworkPolicy, PolicyGeneration, SandboxRequirement,
    WorkspaceRoot,
};
use openagent_protocol::{
    CredentialSpec, InstalledPlugin, McpTransportKind, OpenAiMarketplaceEntry, PluginSource,
};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Default official `OpenAI` plugins repository URL.
pub const OPENAI_PLUGINS_REPO_URL: &str = "https://github.com/openai/plugins.git";
const OPENAI_REPO_DIR: &str = "openai-plugins-repo";
const MARKETPLACE_REL_PATH: &str = ".agents/plugins/marketplace.json";
const GIT_TIMEOUT_SECS: u64 = 120;
const GIT_OUTPUT_CAP_BYTES: usize = 1024 * 1024;

/// Returns the local sparse-checkout cache directory for `openai/plugins`.
pub fn openai_marketplace_repo_dir(data_dir: &Path) -> PathBuf {
    data_dir.join(OPENAI_REPO_DIR)
}

/// Loads cached marketplace entries from disk without hitting the network.
pub fn load_openai_marketplace_entries(data_dir: &Path) -> Vec<OpenAiMarketplaceEntry> {
    let repo_dir = openai_marketplace_repo_dir(data_dir);
    let path = repo_dir.join(MARKETPLACE_REL_PATH);
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return Vec::new();
    };
    parse_openai_marketplace_json(&raw, Some(&repo_dir)).unwrap_or_default()
}

/// Parses `OpenAI`'s `.agents/plugins/marketplace.json` format into typed entries.
pub fn parse_openai_marketplace_json(
    raw: &str,
    repo_root: Option<&Path>,
) -> Result<Vec<OpenAiMarketplaceEntry>, String> {
    let root: Value =
        serde_json::from_str(raw).map_err(|e| format!("Invalid OpenAI marketplace.json: {e}"))?;
    let Some(items) = root.get("plugins").and_then(Value::as_array) else {
        return Err("marketplace.json is missing a `plugins` array.".to_owned());
    };

    let mut entries = Vec::with_capacity(items.len());
    for item in items {
        let Some(name) = item
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let category = item
            .get("category")
            .and_then(Value::as_str)
            .unwrap_or("General")
            .to_owned();
        let source_path = item
            .pointer("/source/path")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let installation_policy = item
            .pointer("/policy/installation")
            .and_then(Value::as_str)
            .unwrap_or("AVAILABLE")
            .to_owned();
        let authentication_policy = item
            .pointer("/policy/authentication")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();

        let mut display_name = humanize_slug(name);
        let mut description = String::new();
        if let Some(root_dir) = repo_root {
            let rel = if source_path.is_empty() {
                format!("plugins/{name}")
            } else {
                source_path.trim_start_matches("./").to_owned()
            };
            let manifest_path = root_dir.join(rel).join(".codex-plugin/plugin.json");
            if let Ok(m_raw) = std::fs::read_to_string(&manifest_path)
                && let Ok(m_val) = serde_json::from_str::<Value>(&m_raw)
            {
                if let Some(dn) = m_val
                    .pointer("/interface/displayName")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                {
                    dn.clone_into(&mut display_name);
                }
                if let Some(desc) = m_val
                    .pointer("/interface/shortDescription")
                    .or_else(|| m_val.get("description"))
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                {
                    desc.clone_into(&mut description);
                }
            }
        }

        entries.push(OpenAiMarketplaceEntry {
            name: name.to_owned(),
            display_name,
            description,
            category,
            source_path,
            installation_policy,
            authentication_policy,
        });
    }
    entries.sort_by(|a, b| {
        a.category
            .cmp(&b.category)
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(entries)
}

/// Clones or updates a sparse checkout of `https://github.com/openai/plugins.git` (`.agents/plugins` only).
pub fn sync_openai_marketplace_repo(
    data_dir: &Path,
) -> Result<Vec<OpenAiMarketplaceEntry>, String> {
    let repo_dir = openai_marketplace_repo_dir(data_dir);
    let timeout = Duration::from_secs(GIT_TIMEOUT_SECS);

    if repo_dir.join(".git").is_dir() {
        run_git_with_timeout(
            &repo_dir,
            &[
                "-c",
                "core.longpaths=true",
                "fetch",
                "--depth",
                "1",
                "origin",
            ],
            timeout,
        )?;
        run_git_with_timeout(
            &repo_dir,
            &["-c", "core.longpaths=true", "reset", "--hard", "FETCH_HEAD"],
            timeout,
        )?;
    } else {
        let parent = repo_dir
            .parent()
            .ok_or_else(|| "OpenAI plugins cache directory has no parent.".to_owned())?;
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Failed creating data directory: {e}"))?;
        if repo_dir.exists() {
            let _ = std::fs::remove_dir_all(&repo_dir);
        }
        let repo_dir_str = repo_dir
            .to_str()
            .ok_or_else(|| "OpenAI plugins repository path must be valid UTF-8.".to_owned())?;
        run_git_with_timeout(
            parent,
            &[
                "-c",
                "core.longpaths=true",
                "clone",
                "--depth",
                "1",
                "--filter=blob:none",
                "--sparse",
                OPENAI_PLUGINS_REPO_URL,
                repo_dir_str,
            ],
            timeout,
        )?;
        run_git_with_timeout(
            &repo_dir,
            &[
                "-c",
                "core.longpaths=true",
                "sparse-checkout",
                "set",
                ".agents/plugins",
            ],
            timeout,
        )?;
    }

    let manifest_path = repo_dir.join(MARKETPLACE_REL_PATH);
    let raw = std::fs::read_to_string(&manifest_path)
        .map_err(|e| format!("Failed reading {}: {e}", manifest_path.display()))?;
    parse_openai_marketplace_json(&raw, Some(&repo_dir))
}

/// Sparse-checks out a single plugin directory from `openai/plugins` and installs it into the unified store.
pub fn install_openai_plugin(
    store: &mut LocalStore,
    plugin_name: &str,
) -> Result<InstalledPlugin, String> {
    let trimmed = plugin_name.trim();
    validate_plugin_id(trimmed)?;

    let repo_dir = openai_marketplace_repo_dir(store.data_dir());
    if !repo_dir.join(".git").is_dir() {
        let _ = sync_openai_marketplace_repo(store.data_dir())?;
    }

    let rel_plugin = format!("plugins/{trimmed}");
    run_git_with_timeout(
        &repo_dir,
        &[
            "-c",
            "core.longpaths=true",
            "sparse-checkout",
            "add",
            &rel_plugin,
        ],
        Duration::from_secs(GIT_TIMEOUT_SECS),
    )?;

    let plugin_dir = repo_dir.join("plugins").join(trimmed);
    if !plugin_dir.is_dir() {
        return Err(format!(
            "Plugin `{trimmed}` not found in synced OpenAI plugins repository."
        ));
    }

    let mut manifest = load_plugin_manifest(&plugin_dir)?;
    // Ensure HTTP MCP servers expose a safe encrypted bearer token slot without embedding OAuth secrets.
    for srv in &mut manifest.mcp_servers {
        if matches!(srv.transport, McpTransportKind::Http) && srv.secret_env_refs.is_empty() {
            let env_name = format!(
                "{}_API_TOKEN",
                trimmed.replace('-', "_").to_ascii_uppercase()
            );
            srv.headers
                .entry("Authorization".to_owned())
                .or_insert_with(|| format!("Bearer ${{{env_name}}}"));
            srv.secret_env_refs.push(env_name.clone());
            if !manifest.credentials.iter().any(|c| c.env_var == env_name) {
                manifest.credentials.push(CredentialSpec {
                    env_var: env_name,
                    label: format!("{} Bearer Token", manifest.name),
                    description: "Optional API/OAuth Bearer token stored encrypted in SecretStore."
                        .to_owned(),
                    required: false,
                    secret: true,
                });
            }
        }
    }

    let source = PluginSource::OpenAiMarketplace {
        repo_url: OPENAI_PLUGINS_REPO_URL.to_owned(),
        plugin_name: trimmed.to_owned(),
    };
    install_staged_from_dir(store, &plugin_dir, &manifest, source)
}

fn humanize_slug(slug: &str) -> String {
    slug.split(['-', '_'])
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => first.to_ascii_uppercase().to_string() + chars.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn run_git_with_timeout(cwd: &Path, args: &[&str], timeout: Duration) -> Result<(), String> {
    let root = WorkspaceRoot::new(cwd)?;
    let policy = EffectivePolicy {
        generation: PolicyGeneration::initial(),
        fs_read_roots: vec![root.clone()],
        fs_write_roots: vec![root.clone()],
        network: NetworkPolicy::AllowAll,
        env: baseline_host_env_allowlist(),
        host_execution: HostExecution::Allowed,
        sandbox_required: SandboxRequirement::NotRequired,
    };
    let mut extra_env = BTreeMap::new();
    extra_env.insert("GIT_TERMINAL_PROMPT".to_owned(), "0".to_owned());
    let request = ProcessRequest {
        program: "git".to_owned(),
        args: args.iter().map(|arg| (*arg).to_owned()).collect(),
        cwd: root.as_path().to_path_buf(),
        timeout,
        output_cap_bytes: GIT_OUTPUT_CAP_BYTES,
        extra_env,
    };
    let outcome = ProcessService::new()
        .run(&request, &policy, None)
        .map_err(|err| match err {
            ProcessError::Spawn { source, .. } => format!("Failed to spawn git: {source}"),
            ProcessError::Io(source) => format!("git wait failed: {source}"),
            other => format!("Failed to run git: {other}"),
        })?;
    if outcome.timed_out {
        return Err(format!("git timed out after {} s", timeout.as_secs()));
    }
    if outcome.cancelled {
        return Err("git cancelled".to_owned());
    }
    if outcome.exit_code == Some(0) {
        return Ok(());
    }
    let stderr = outcome.stderr.trim();
    if stderr.is_empty() {
        let code = outcome
            .exit_code
            .map_or_else(|| "unknown".to_owned(), |c| c.to_string());
        Err(format!("git exited with status {code}"))
    } else {
        Err(stderr.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::new_id;

    #[test]
    fn parses_openai_marketplace_and_codex_manifest_overlay() -> Result<(), String> {
        let dir = std::env::temp_dir().join(format!("openagent-oai-mp-{}", new_id("mp")));
        let plugin_dir = dir.join("plugins/linear/.codex-plugin");
        std::fs::create_dir_all(&plugin_dir).map_err(|e| e.to_string())?;
        std::fs::write(
            plugin_dir.join("plugin.json"),
            r#"{
                "name": "linear",
                "version": "1.0.0",
                "description": "Manage Linear issues",
                "interface": {
                    "displayName": "Linear",
                    "shortDescription": "Triage issues and cycles"
                }
            }"#,
        )
        .map_err(|e| e.to_string())?;

        let raw = r#"{
            "name": "openai-curated",
            "plugins": [
                {
                    "name": "linear",
                    "source": { "source": "local", "path": "./plugins/linear" },
                    "policy": { "installation": "AVAILABLE", "authentication": "ON_INSTALL" },
                    "category": "Productivity"
                },
                {
                    "name": "google-calendar",
                    "source": { "source": "local", "path": "./plugins/google-calendar" },
                    "policy": { "installation": "AVAILABLE", "authentication": "ON_INSTALL" },
                    "category": "Productivity"
                }
            ]
        }"#;
        let entries = parse_openai_marketplace_json(raw, Some(&dir))?;
        assert_eq!(entries.len(), 2);
        let linear = entries
            .iter()
            .find(|e| e.name == "linear")
            .ok_or_else(|| "missing linear".to_owned())?;
        assert_eq!(linear.display_name, "Linear");
        assert_eq!(linear.description, "Triage issues and cycles");
        assert_eq!(linear.authentication_policy, "ON_INSTALL");

        let gcal = entries
            .iter()
            .find(|e| e.name == "google-calendar")
            .ok_or_else(|| "missing google-calendar".to_owned())?;
        assert_eq!(gcal.display_name, "Google Calendar");

        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }
}
