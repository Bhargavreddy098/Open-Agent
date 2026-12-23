//! Official `OpenAI` plugins marketplace sync and installation (`openai/plugins`).

use crate::plugins::{install_staged_from_dir, load_plugin_manifest, validate_plugin_id};
use crate::store::LocalStore;
use openagent_protocol::{
    CredentialSpec, InstalledPlugin, McpTransportKind, OpenAiMarketplaceEntry, PluginSource,
};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Default official `OpenAI` plugins repository URL.
pub const OPENAI_PLUGINS_REPO_URL: &str = "https://github.com/openai/plugins.git";
const OPENAI_REPO_DIR: &str = "openai-plugins-repo";
const MARKETPLACE_REL_PATH: &str = ".agents/plugins/marketplace.json";
const GIT_TIMEOUT_SECS: u64 = 120;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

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
        let mut fetch = git_cmd();
        fetch.current_dir(&repo_dir).args([
            "-c",
            "core.longpaths=true",
            "fetch",
            "--depth",
            "1",
            "origin",
        ]);
        run_git_with_timeout(fetch, timeout)?;

        let mut reset = git_cmd();
        reset.current_dir(&repo_dir).args([
            "-c",
            "core.longpaths=true",
            "reset",
            "--hard",
            "FETCH_HEAD",
        ]);
        run_git_with_timeout(reset, timeout)?;
    } else {
        if let Some(parent) = repo_dir.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("Failed creating data directory: {e}"))?;
        }
        if repo_dir.exists() {
            let _ = std::fs::remove_dir_all(&repo_dir);
        }
        let mut clone = git_cmd();
        clone.args([
            "-c",
            "core.longpaths=true",
            "clone",
            "--depth",
            "1",
            "--filter=blob:none",
            "--sparse",
            OPENAI_PLUGINS_REPO_URL,
        ]);
        clone.arg(&repo_dir);
        run_git_with_timeout(clone, timeout)?;

        let mut sparse = git_cmd();
        sparse.current_dir(&repo_dir).args([
            "-c",
            "core.longpaths=true",
            "sparse-checkout",
            "set",
            ".agents/plugins",
        ]);
        run_git_with_timeout(sparse, timeout)?;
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
    let mut sparse = git_cmd();
    sparse.current_dir(&repo_dir).args([
        "-c",
        "core.longpaths=true",
        "sparse-checkout",
        "add",
        &rel_plugin,
    ]);
    run_git_with_timeout(sparse, Duration::from_secs(GIT_TIMEOUT_SECS))?;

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

fn git_cmd() -> Command {
    let mut cmd = Command::new("git");
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt as _;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    cmd
}

fn run_git_with_timeout(mut cmd: Command, timeout: Duration) -> Result<(), String> {
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to spawn git: {e}"))?;
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let output = child.wait_with_output();
                if status.success() {
                    return Ok(());
                }
                let stderr = output
                    .map(|o| String::from_utf8_lossy(&o.stderr).trim().to_owned())
                    .unwrap_or_default();
                return Err(if stderr.is_empty() {
                    format!("git exited with status {status}")
                } else {
                    stderr
                });
            }
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!("git timed out after {} s", timeout.as_secs()));
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => return Err(format!("git wait failed: {e}")),
        }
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
