//! Plugin install, update, enable/disable cascade, and removal entry points.

use super::manifest::load_plugin_manifest;
use super::registry::{install_staged_from_dir, register_plugin_in_store};
use super::staging::{GIT_CLONE_TIMEOUT_SECS, run_git_with_timeout};
use super::{plugins_root, validate_plugin_id};
use crate::mcp::McpConnectionPool;
use crate::store::{LocalStore, atomic_write_file, new_id};
use openagent_protocol::{InstalledPlugin, PluginCatalogEntry, PluginManifest, PluginSource};
use std::path::Path;
use std::time::Duration;

/// Installs a plugin from a local directory into `<data_dir>/plugins/<id>/` atomically.
pub fn install_plugin_from_local(
    store: &mut LocalStore,
    source_dir: &Path,
) -> Result<InstalledPlugin, String> {
    let manifest = load_plugin_manifest(source_dir)?;
    let source = PluginSource::Local {
        path: source_dir
            .canonicalize()
            .unwrap_or_else(|_| source_dir.to_path_buf())
            .display()
            .to_string(),
    };
    install_staged_from_dir(store, source_dir, &manifest, source)
}

/// Installs a plugin by cloning a Git repository into a temporary staging dir and validating it.
pub fn install_plugin_from_git(
    store: &mut LocalStore,
    url: &str,
    git_ref: Option<&str>,
) -> Result<InstalledPlugin, String> {
    let trimmed_url = url.trim();
    if trimmed_url.is_empty() {
        return Err("Git repository URL must not be empty.".to_owned());
    }
    if !(trimmed_url.starts_with("https://")
        || trimmed_url.starts_with("http://")
        || trimmed_url.starts_with("git@")
        || trimmed_url.starts_with("file://"))
    {
        return Err("Unsupported Git URL scheme.".to_owned());
    }
    let stage = std::env::temp_dir().join(format!("openagent-plugin-git-{}", new_id("clone")));
    let stage_parent = stage
        .parent()
        .ok_or_else(|| "Git clone staging directory has no parent.".to_owned())?;
    let Some(stage_str) = stage.to_str() else {
        return Err("Git clone staging directory path must be valid UTF-8.".to_owned());
    };
    let mut args = vec!["clone", "--depth", "1"];
    let trimmed_ref = git_ref.map(str::trim).filter(|s| !s.is_empty());
    if let Some(r) = trimmed_ref {
        args.push("--branch");
        args.push(r);
    }
    args.push(trimmed_url);
    args.push(stage_str);

    let clone_res = run_git_with_timeout(
        stage_parent,
        &args,
        Duration::from_secs(GIT_CLONE_TIMEOUT_SECS),
    );
    if let Err(err) = clone_res {
        let _ = std::fs::remove_dir_all(&stage);
        return Err(format!("Git clone failed: {err}"));
    }
    let manifest_res = load_plugin_manifest(&stage);
    let manifest = match manifest_res {
        Ok(m) => m,
        Err(err) => {
            let _ = std::fs::remove_dir_all(&stage);
            return Err(err);
        }
    };
    let source = PluginSource::Git {
        url: trimmed_url.to_owned(),
        git_ref: git_ref
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
    };
    let installed = install_staged_from_dir(store, &stage, &manifest, source);
    let _ = std::fs::remove_dir_all(&stage);
    installed
}

/// Installs a curated catalog entry into `<data_dir>/plugins/<id>/` and registers its MCP servers.
pub fn install_plugin_from_catalog(
    store: &mut LocalStore,
    entry: &PluginCatalogEntry,
) -> Result<InstalledPlugin, String> {
    validate_plugin_id(&entry.id)?;
    let root = plugins_root(store.data_dir());
    let target = root.join(&entry.id);
    std::fs::create_dir_all(target.join(".openagent-plugin"))
        .map_err(|e| format!("Failed creating plugin directory: {e}"))?;

    let manifest = PluginManifest {
        id: entry.id.clone(),
        name: entry.name.clone(),
        version: entry.version.clone(),
        description: entry.description.clone(),
        author: entry.author.clone(),
        repository: entry.repository.clone(),
        license: entry.license.clone(),
        category: entry.category.clone(),
        keywords: entry.tags.clone(),
        mcp_servers: entry.mcp_servers.clone(),
        skills_dir: None,
        hooks: Vec::new(),
        credentials: entry.credentials.clone(),
        permissions: entry.permissions.clone(),
    };
    let json = serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())?;
    atomic_write_file(
        &target.join(".openagent-plugin").join("plugin.json"),
        json.as_bytes(),
    )?;

    let source = PluginSource::Catalog {
        catalog_id: entry.id.clone(),
    };
    register_plugin_in_store(store, &manifest, source, &target, Vec::new())
}

/// Re-applies an updated source for an already installed plugin (atomic swap with rollback).
pub fn update_plugin(
    store: &mut LocalStore,
    plugin_id: &str,
    catalog: &[PluginCatalogEntry],
) -> Result<InstalledPlugin, String> {
    validate_plugin_id(plugin_id)?;
    let existing = store
        .data()
        .installed_plugins
        .iter()
        .find(|p| p.id == plugin_id)
        .cloned()
        .ok_or_else(|| format!("Plugin `{plugin_id}` is not installed."))?;

    match existing.source {
        PluginSource::Local { ref path } => install_plugin_from_local(store, Path::new(path)),
        PluginSource::Git {
            ref url,
            ref git_ref,
        } => install_plugin_from_git(store, url, git_ref.as_deref()),
        PluginSource::Catalog { ref catalog_id } => {
            let entry = catalog
                .iter()
                .find(|c| c.id == *catalog_id)
                .ok_or_else(|| format!("Catalog entry `{catalog_id}` not found."))?;
            install_plugin_from_catalog(store, entry)
        }
        PluginSource::OpenAiMarketplace {
            ref plugin_name, ..
        } => crate::openai_plugins::install_openai_plugin(store, plugin_name),
        _ => Err("Unsupported plugin source kind.".to_owned()),
    }
}

/// Cascades enable/disable state to all MCP servers and hooks owned by `plugin_id`.
pub fn set_plugin_enabled(
    store: &mut LocalStore,
    mcp_pool: &McpConnectionPool,
    plugin_id: &str,
    enabled: bool,
) -> Result<bool, String> {
    let mut found = false;
    let mut owned_servers = Vec::new();
    if let Some(plugin) = store
        .data_mut()
        .installed_plugins
        .iter_mut()
        .find(|p| p.id == plugin_id)
    {
        plugin.enabled = enabled;
        owned_servers.clone_from(&plugin.mcp_server_ids);
        found = true;
    }
    if !found {
        return Ok(false);
    }

    for srv in &mut store.data_mut().mcp_servers {
        if srv.plugin_id.as_deref() == Some(plugin_id) {
            srv.enabled = enabled;
            if !enabled {
                mcp_pool.shutdown_server(&srv.id);
            }
        }
    }
    if !enabled {
        for sid in &owned_servers {
            mcp_pool.shutdown_server(sid);
        }
    }
    for hook in &mut store.data_mut().hooks {
        if hook.plugin_id.as_deref() == Some(plugin_id) {
            hook.enabled = enabled;
        }
    }
    store.save()?;
    Ok(true)
}

/// Removes an installed plugin, its owned MCP servers/hooks, and its managed directory.
pub fn remove_plugin(
    store: &mut LocalStore,
    mcp_pool: &McpConnectionPool,
    plugin_id: &str,
) -> Result<bool, String> {
    validate_plugin_id(plugin_id)?;
    let root = plugins_root(store.data_dir());
    let target = root.join(plugin_id);

    let owned_servers: Vec<String> = store
        .data()
        .mcp_servers
        .iter()
        .filter(|s| s.plugin_id.as_deref() == Some(plugin_id))
        .map(|s| s.id.clone())
        .collect();
    for sid in &owned_servers {
        mcp_pool.shutdown_server(sid);
    }

    let before = store.data().installed_plugins.len();
    store
        .data_mut()
        .installed_plugins
        .retain(|p| p.id != plugin_id);
    store
        .data_mut()
        .mcp_servers
        .retain(|s| s.plugin_id.as_deref() != Some(plugin_id));
    store
        .data_mut()
        .hooks
        .retain(|h| h.plugin_id.as_deref() != Some(plugin_id));
    store.data_mut().plugin_permissions.remove(plugin_id);
    let removed_record = store.data().installed_plugins.len() != before;

    let mut removed_dir = false;
    if target.exists() {
        let canon_root = root
            .canonicalize()
            .map_err(|e| format!("Failed resolving plugins root: {e}"))?;
        let canon_target = target
            .canonicalize()
            .map_err(|e| format!("Failed resolving plugin path: {e}"))?;
        if !canon_target.starts_with(&canon_root) || canon_target == canon_root {
            return Err("Refusing to remove plugin path outside managed directory.".to_owned());
        }
        std::fs::remove_dir_all(&canon_target)
            .map_err(|e| format!("Failed removing plugin directory: {e}"))?;
        removed_dir = true;
    }

    if removed_record {
        store.save()?;
    }
    Ok(removed_record || removed_dir)
}
