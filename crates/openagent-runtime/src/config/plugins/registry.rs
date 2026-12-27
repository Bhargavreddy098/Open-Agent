//! Atomic plugin swap and store registration for MCP servers, skills, and hooks.

use super::staging::{copy_dir_no_symlinks, list_skill_folders};
use super::{plugins_root, validate_plugin_id};
use crate::store::{LocalStore, new_id, now_ms};
use openagent_protocol::{
    HookConfig, HookId, HookTrigger, InstalledPlugin, McpServerConfig, PluginManifest, PluginSource,
};
use std::collections::BTreeMap;
use std::path::Path;

pub(crate) fn install_staged_from_dir(
    store: &mut LocalStore,
    source_dir: &Path,
    manifest: &PluginManifest,
    source: PluginSource,
) -> Result<InstalledPlugin, String> {
    validate_plugin_id(&manifest.id)?;
    let root = plugins_root(store.data_dir());
    std::fs::create_dir_all(&root)
        .map_err(|e| format!("Failed creating plugins directory: {e}"))?;
    let target = root.join(&manifest.id);
    let staging = root.join(format!(".staging-{}-{}", manifest.id, new_id("stg")));
    let backup = root.join(format!(".backup-{}-{}", manifest.id, new_id("bak")));

    copy_dir_no_symlinks(source_dir, &staging)?;

    // Atomic swap with rollback if target replacement fails.
    let had_old = target.exists();
    if had_old && let Err(e) = std::fs::rename(&target, &backup) {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(format!("Failed preparing plugin update swap: {e}"));
    }
    if let Err(e) = std::fs::rename(&staging, &target) {
        if had_old {
            let _ = std::fs::rename(&backup, &target);
        }
        let _ = std::fs::remove_dir_all(&staging);
        return Err(format!("Failed activating plugin install: {e}"));
    }
    if had_old {
        let _ = std::fs::remove_dir_all(&backup);
    }

    let skill_rel = manifest.skills_dir.as_deref().unwrap_or("skills");
    let skill_ids = list_skill_folders(&target.join(skill_rel));
    register_plugin_in_store(store, manifest, source, &target, skill_ids)
}

pub(super) fn register_plugin_in_store(
    store: &mut LocalStore,
    manifest: &PluginManifest,
    source: PluginSource,
    target: &Path,
    skill_ids: Vec<String>,
) -> Result<InstalledPlugin, String> {
    let now = now_ms();
    let existing = store
        .data()
        .installed_plugins
        .iter()
        .find(|p| p.id == manifest.id)
        .cloned();
    let enabled = existing.as_ref().is_none_or(|p| p.enabled);
    let installed_at = existing.as_ref().map_or(now, |p| p.installed_at);

    // Preserve user-edited MCP server URLs/env/policy when updating an existing plugin.
    let prev_servers: BTreeMap<String, McpServerConfig> = store
        .data()
        .mcp_servers
        .iter()
        .filter(|s| s.plugin_id.as_deref() == Some(&manifest.id))
        .map(|s| (s.id.clone(), s.clone()))
        .collect();
    store
        .data_mut()
        .mcp_servers
        .retain(|s| s.plugin_id.as_deref() != Some(&manifest.id));

    let mut mcp_server_ids = Vec::new();
    for spec in &manifest.mcp_servers {
        let prev = prev_servers.get(&spec.id);
        let cfg = McpServerConfig {
            id: spec.id.clone(),
            name: spec.name.clone(),
            transport: spec.transport,
            command: spec.command.clone(),
            args: spec.args.clone(),
            env: prev.map_or_else(|| spec.env.clone(), |p| p.env.clone()),
            headers: prev.map_or_else(|| spec.headers.clone(), |p| p.headers.clone()),
            secret_env_refs: spec.secret_env_refs.clone(),
            url: prev
                .filter(|p| !p.url.trim().is_empty())
                .map_or_else(|| spec.url.clone(), |p| p.url.clone()),
            enabled: prev.map_or(enabled, |p| p.enabled && enabled),
            timeout_ms: prev.map_or(spec.timeout_ms, |p| p.timeout_ms),
            plugin_id: Some(manifest.id.clone()),
            default_policy: prev.map_or(spec.default_policy, |p| p.default_policy),
            cached_tools: prev.map_or_else(Vec::new, |p| p.cached_tools.clone()),
        };
        mcp_server_ids.push(cfg.id.clone());
        store.data_mut().mcp_servers.push(cfg);
    }

    store
        .data_mut()
        .hooks
        .retain(|h| h.plugin_id.as_deref() != Some(&manifest.id));
    let mut hook_ids = Vec::new();
    let allow_hooks = store
        .data()
        .plugin_permissions
        .get(&manifest.id)
        .is_some_and(|p| p.allow_shell_hooks);
    for (idx, h) in manifest.hooks.iter().enumerate() {
        let hid = if h.id.as_str().trim().is_empty() {
            HookId::new(format!("{}_hook_{idx}", manifest.id))
        } else {
            h.id.clone()
        };
        hook_ids.push(hid.as_str().to_owned());
        store.data_mut().hooks.push(HookConfig {
            id: hid,
            name: h.name.clone(),
            trigger: if matches!(
                h.trigger,
                HookTrigger::PreToolUse
                    | HookTrigger::PostToolUse
                    | HookTrigger::OnSessionStart
                    | HookTrigger::OnTurnEnd
            ) {
                h.trigger
            } else {
                HookTrigger::PostToolUse
            },
            matcher: h.matcher.clone(),
            command: h.command.clone(),
            enabled: h.enabled && enabled && allow_hooks,
            plugin_id: Some(manifest.id.clone()),
        });
    }

    store
        .data_mut()
        .plugin_permissions
        .entry(manifest.id.clone())
        .or_insert_with(|| manifest.permissions.clone());

    let record = InstalledPlugin {
        id: manifest.id.clone(),
        name: manifest.name.clone(),
        version: manifest.version.clone(),
        description: manifest.description.clone(),
        category: manifest.category.clone(),
        author: manifest.author.clone(),
        license: manifest.license.clone(),
        repository: manifest.repository.clone(),
        source,
        install_path: target.display().to_string(),
        enabled,
        installed_at,
        updated_at: now,
        mcp_server_ids,
        skill_ids,
        hook_ids,
        credentials: manifest.credentials.clone(),
    };

    store
        .data_mut()
        .installed_plugins
        .retain(|p| p.id != record.id);
    store.data_mut().installed_plugins.push(record.clone());
    store
        .data_mut()
        .installed_plugins
        .sort_by(|a, b| a.name.cmp(&b.name));
    store.save()?;
    Ok(record)
}
