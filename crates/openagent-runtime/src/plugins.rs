//! Plugin manifest parsing, atomic install/update/remove lifecycle, and registry helpers.

use crate::mcp::McpConnectionPool;
use crate::policy::baseline_host_env_allowlist;
use crate::process_service::{ProcessError, ProcessRequest, ProcessService};
use crate::store::{LocalStore, atomic_write_file, new_id, now_ms};
use openagent_protocol::policy::{
    EffectivePolicy, HostExecution, NetworkPolicy, PolicyGeneration, SandboxRequirement,
    WorkspaceRoot,
};
use openagent_protocol::{
    HookConfig, HookId, HookTrigger, InstalledPlugin, McpServerConfig, McpTransportKind,
    PluginCatalogEntry, PluginManifest, PluginMcpSpec, PluginSource, ToolApprovalDefault,
};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

const PLUGINS_DIR: &str = "plugins";
const GIT_CLONE_TIMEOUT_SECS: u64 = 120;
const GIT_OUTPUT_CAP_BYTES: usize = 1024 * 1024;

/// Validates that a plugin ID is safe to use as a single directory name under `<data_dir>/plugins/`.
pub fn validate_plugin_id(id: &str) -> Result<(), String> {
    if id.is_empty() || id.trim().is_empty() {
        return Err("Plugin ID must not be empty.".to_owned());
    }
    if id.starts_with('.') || id.ends_with('.') || id.trim() != id {
        return Err("Plugin ID must not start or end with a dot or whitespace.".to_owned());
    }
    if id.contains("..") {
        return Err("Plugin ID must not contain `..`.".to_owned());
    }
    if !id
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return Err(
            "Plugin ID may contain only ASCII letters, digits, `-`, `_`, or `.`.".to_owned(),
        );
    }
    Ok(())
}

/// Returns the root directory storing managed plugin installations.
pub fn plugins_root(data_dir: &Path) -> PathBuf {
    data_dir.join(PLUGINS_DIR)
}

/// Returns `(plugin_id, skills_dir)` roots for every currently enabled installed plugin.
pub fn enabled_plugin_skill_roots(store: &LocalStore) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    for plugin in &store.data().installed_plugins {
        if !plugin.enabled {
            continue;
        }
        let dir = PathBuf::from(&plugin.install_path).join("skills");
        if dir.is_dir() {
            out.push((plugin.id.clone(), dir));
        }
    }
    out
}

/// Parses a plugin manifest from `.openagent-plugin/plugin.json`, `.codex-plugin/plugin.json`,
/// `.claude-plugin/plugin.json`, or a root `plugin.json`, plus optional `.mcp.json` and `hooks.json`.
pub fn load_plugin_manifest(plugin_dir: &Path) -> Result<PluginManifest, String> {
    let candidates = [
        plugin_dir.join(".openagent-plugin").join("plugin.json"),
        plugin_dir.join(".codex-plugin").join("plugin.json"),
        plugin_dir.join(".claude-plugin").join("plugin.json"),
        plugin_dir.join("plugin.json"),
    ];
    let manifest_path = candidates
        .iter()
        .find(|p| p.is_file())
        .ok_or_else(|| {
            format!(
                "No plugin manifest found in {} (expected .openagent-plugin/plugin.json, .codex-plugin/plugin.json, or .claude-plugin/plugin.json).",
                plugin_dir.display()
            )
        })?;
    let raw = std::fs::read_to_string(manifest_path)
        .map_err(|e| format!("Failed reading {}: {e}", manifest_path.display()))?;
    let mut manifest = parse_manifest_json(&raw, plugin_dir)?;

    let mcp_json = plugin_dir.join(".mcp.json");
    if mcp_json.is_file()
        && manifest.mcp_servers.is_empty()
        && let Ok(mcp_raw) = std::fs::read_to_string(&mcp_json)
    {
        manifest
            .mcp_servers
            .extend(parse_dot_mcp_json(&mcp_raw, &manifest.id));
    }

    let hooks_json = plugin_dir.join("hooks.json");
    if hooks_json.is_file()
        && manifest.hooks.is_empty()
        && let Ok(hooks_raw) = std::fs::read_to_string(&hooks_json)
    {
        manifest
            .hooks
            .extend(parse_codex_hooks_json(&hooks_raw, &manifest.id));
    }

    if manifest.id.trim().is_empty() {
        let inferred = plugin_dir
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        manifest.id = sanitize_plugin_id(&inferred);
    }
    validate_plugin_id(&manifest.id)?;
    if manifest.name.trim().is_empty() {
        manifest.name.clone_from(&manifest.id);
    }
    if manifest.version.trim().is_empty() {
        "0.1.0".clone_into(&mut manifest.version);
    }
    Ok(manifest)
}

fn parse_manifest_json(raw: &str, plugin_dir: &Path) -> Result<PluginManifest, String> {
    if let Ok(mut manifest) = serde_json::from_str::<PluginManifest>(raw) {
        if manifest.id.trim().is_empty() && !manifest.name.trim().is_empty() {
            manifest.id = sanitize_plugin_id(&manifest.name);
        }
        return Ok(manifest);
    }
    // Support Claude-style manifests where `mcpServers` is a map or `author` is an object.
    let val: Value = serde_json::from_str(raw).map_err(|e| {
        format!(
            "Invalid plugin manifest JSON in {}: {e}",
            plugin_dir.display()
        )
    })?;
    let name = val
        .pointer("/interface/displayName")
        .or_else(|| val.get("name"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let id = val
        .get("id")
        .or_else(|| val.get("name"))
        .and_then(Value::as_str)
        .map_or_else(|| sanitize_plugin_id(&name), sanitize_plugin_id);
    let author = match val.get("author") {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Object(map)) => map
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
        _ => String::new(),
    };
    let mcp_servers = val
        .get("mcpServers")
        .map(|v| parse_mcp_servers_value(v, &id))
        .unwrap_or_default();

    Ok(PluginManifest {
        id,
        name,
        version: val
            .get("version")
            .and_then(Value::as_str)
            .unwrap_or("0.1.0")
            .to_owned(),
        description: val
            .get("description")
            .or_else(|| val.pointer("/interface/shortDescription"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
        author,
        repository: val
            .get("repository")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
        license: val
            .get("license")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
        category: val
            .pointer("/interface/category")
            .or_else(|| val.get("category"))
            .and_then(Value::as_str)
            .unwrap_or("General")
            .to_owned(),
        keywords: val
            .get("keywords")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default(),
        mcp_servers,
        skills_dir: val
            .get("skillsDir")
            .or_else(|| val.get("skills"))
            .and_then(Value::as_str)
            .map(str::to_owned),
        hooks: Vec::new(),
        credentials: Vec::new(),
        permissions: openagent_protocol::PluginPermissionPolicy::default(),
    })
}

fn parse_codex_hooks_json(raw: &str, plugin_id: &str) -> Vec<HookConfig> {
    let Ok(val) = serde_json::from_str::<Value>(raw) else {
        return Vec::new();
    };
    let Some(hooks_obj) = val.get("hooks").and_then(Value::as_object) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut idx = 0usize;
    for (trigger_key, groups) in hooks_obj {
        let trigger = match trigger_key.as_str() {
            "PreToolUse" => HookTrigger::PreToolUse,
            "PostToolUse" => HookTrigger::PostToolUse,
            "SessionStart" | "OnSessionStart" => HookTrigger::OnSessionStart,
            "Stop" | "OnTurnEnd" => HookTrigger::OnTurnEnd,
            _ => continue,
        };
        let Some(arr) = groups.as_array() else {
            continue;
        };
        for group in arr {
            let matcher = group
                .get("matcher")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let Some(cmds) = group.get("hooks").and_then(Value::as_array) else {
                continue;
            };
            for cmd_obj in cmds {
                let Some(cmd) = cmd_obj
                    .get("command")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                else {
                    continue;
                };
                out.push(HookConfig {
                    id: HookId::new(format!("{plugin_id}_hook_{idx}")),
                    name: format!("{plugin_id} {trigger_key}"),
                    trigger,
                    matcher: matcher.clone(),
                    command: cmd.to_owned(),
                    enabled: false,
                    plugin_id: Some(plugin_id.to_owned()),
                });
                idx += 1;
            }
        }
    }
    out
}

fn parse_dot_mcp_json(raw: &str, plugin_id: &str) -> Vec<PluginMcpSpec> {
    let Ok(val) = serde_json::from_str::<Value>(raw) else {
        return Vec::new();
    };
    val.get("mcpServers")
        .map(|v| parse_mcp_servers_value(v, plugin_id))
        .unwrap_or_default()
}

fn parse_mcp_servers_value(val: &Value, plugin_id: &str) -> Vec<PluginMcpSpec> {
    if let Ok(specs) = serde_json::from_value::<Vec<PluginMcpSpec>>(val.clone()) {
        return specs;
    }
    let Some(map) = val.as_object() else {
        return Vec::new();
    };
    map.iter()
        .map(|(key, entry)| {
            let url = entry
                .get("url")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let command = entry
                .get("command")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let transport = if !url.is_empty() && command.is_empty() {
                McpTransportKind::Http
            } else {
                McpTransportKind::Stdio
            };
            let args = entry
                .get("args")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default();
            let env = str_map_from_value(entry.get("env"));
            let headers = str_map_from_value(entry.get("headers"));
            PluginMcpSpec {
                id: format!(
                    "{}__{}",
                    sanitize_plugin_id(plugin_id),
                    sanitize_plugin_id(key)
                ),
                name: key.clone(),
                transport,
                command,
                args,
                env,
                headers,
                url,
                timeout_ms: 15_000,
                secret_env_refs: Vec::new(),
                default_policy: ToolApprovalDefault::Ask,
            }
        })
        .collect()
}

fn str_map_from_value(val: Option<&Value>) -> BTreeMap<String, String> {
    val.and_then(Value::as_object)
        .map(|m| {
            m.iter()
                .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_owned())))
                .collect()
        })
        .unwrap_or_default()
}

fn sanitize_plugin_id(raw: &str) -> String {
    raw.trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect::<String>()
        .trim_matches('-')
        .to_owned()
}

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

fn register_plugin_in_store(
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

fn list_skill_folders(dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut ids = Vec::new();
    for entry in entries.filter_map(Result::ok) {
        let p = entry.path();
        if p.is_dir()
            && p.join("SKILL.md").is_file()
            && let Some(name) = p.file_name().and_then(|n| n.to_str())
        {
            ids.push(name.to_owned());
        }
    }
    ids.sort();
    ids
}

fn copy_dir_no_symlinks(src: &Path, dst: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dst).map_err(|e| format!("Failed creating {}: {e}", dst.display()))?;
    for entry in
        std::fs::read_dir(src).map_err(|e| format!("Failed reading {}: {e}", src.display()))?
    {
        let entry = entry.map_err(|e| e.to_string())?;
        let file_type = entry.file_type().map_err(|e| e.to_string())?;
        if file_type.is_symlink() {
            continue;
        }
        let name = entry.file_name();
        if name == ".git" {
            continue;
        }
        let from = entry.path();
        let to = dst.join(name);
        if file_type.is_dir() {
            copy_dir_no_symlinks(&from, &to)?;
        } else if file_type.is_file() {
            std::fs::copy(&from, &to)
                .map_err(|e| format!("Failed copying {}: {e}", from.display()))?;
        }
    }
    Ok(())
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
            ProcessError::Spawn { source, .. } => format!("spawn failed: {source}"),
            ProcessError::Io(source) => format!("wait failed: {source}"),
            other => other.to_string(),
        })?;
    if outcome.timed_out {
        return Err(format!("timed out after {} s", timeout.as_secs()));
    }
    if outcome.cancelled {
        return Err("cancelled".to_owned());
    }
    if outcome.exit_code == Some(0) {
        return Ok(());
    }
    let detail = outcome.stderr.trim();
    if detail.is_empty() {
        let code = outcome
            .exit_code
            .map_or_else(|| "unknown".to_owned(), |c| c.to_string());
        Err(format!("exited with status {code}"))
    } else {
        Err(detail.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin_catalog::load_bundled_catalog;

    #[test]
    fn validate_plugin_id_blocks_unsafe_names() {
        for bad in ["", "   ", "../x", "a/b", "a\\b", ".hidden", "foo."] {
            assert!(validate_plugin_id(bad).is_err(), "expected reject: {bad}");
        }
        for good in ["github", "my-plugin", "openagent_core", "tool.v2"] {
            assert!(validate_plugin_id(good).is_ok(), "expected accept: {good}");
        }
    }

    #[test]
    fn local_plugin_install_toggle_update_and_remove_roundtrip() -> Result<(), String> {
        let base = std::env::temp_dir().join(format!("openagent-plug-test-{}", new_id("pl")));
        let src = base.join("sample-src");
        let data = base.join("data");
        std::fs::create_dir_all(src.join(".openagent-plugin")).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(src.join("skills/hello-skill")).map_err(|e| e.to_string())?;
        std::fs::write(
            src.join(".openagent-plugin/plugin.json"),
            r#"{
                "id": "demo-plugin",
                "name": "Demo Plugin",
                "version": "1.0.0",
                "description": "Initial release",
                "category": "APIs",
                "mcpServers": [
                    { "id": "demo__srv", "name": "Demo Server", "transport": "stdio", "command": "node", "args": ["s.js"] }
                ]
            }"#,
        )
        .map_err(|e| e.to_string())?;
        std::fs::write(
            src.join("skills/hello-skill/SKILL.md"),
            "---\nname: hello-skill\ndescription: Says hello.\n---\nSay hello concisely.",
        )
        .map_err(|e| e.to_string())?;

        let mut store = LocalStore::open(data);
        let pool = McpConnectionPool::new();
        let installed = install_plugin_from_local(&mut store, &src)?;
        assert_eq!(installed.version, "1.0.0");
        assert_eq!(installed.skill_ids, vec!["hello-skill".to_owned()]);
        assert_eq!(store.data().mcp_servers.len(), 1);
        assert_eq!(enabled_plugin_skill_roots(&store).len(), 1);

        // Disable cascades to MCP server and hides plugin skill root.
        assert!(set_plugin_enabled(&mut store, &pool, "demo-plugin", false)?);
        assert!(!store.data().mcp_servers[0].enabled);
        assert_eq!(
            enabled_plugin_skill_roots(&store),
            [] as [(std::string::String, std::path::PathBuf); 0]
        );

        // Update swaps version atomically.
        std::fs::write(
            src.join(".openagent-plugin/plugin.json"),
            r#"{
                "id": "demo-plugin",
                "name": "Demo Plugin",
                "version": "2.0.0",
                "description": "Updated release",
                "category": "APIs",
                "mcpServers": [
                    { "id": "demo__srv", "name": "Demo Server", "transport": "stdio", "command": "node", "args": ["s.js"] }
                ]
            }"#,
        )
        .map_err(|e| e.to_string())?;
        let updated = update_plugin(&mut store, "demo-plugin", &load_bundled_catalog())?;
        assert_eq!(updated.version, "2.0.0");
        assert_eq!(updated.description, "Updated release");

        // Remove cleans store records and directory.
        assert!(remove_plugin(&mut store, &pool, "demo-plugin")?);
        assert_eq!(
            store.data().installed_plugins,
            [] as [openagent_protocol::InstalledPlugin; 0]
        );
        assert_eq!(
            store.data().mcp_servers,
            [] as [openagent_protocol::McpServerConfig; 0]
        );
        assert!(!Path::new(&updated.install_path).exists());

        let _ = std::fs::remove_dir_all(&base);
        Ok(())
    }

    #[test]
    fn claude_style_plugin_manifest_with_dot_mcp_json_parses() -> Result<(), String> {
        let dir = std::env::temp_dir().join(format!("openagent-claude-plug-{}", new_id("cp")));
        std::fs::create_dir_all(dir.join(".claude-plugin")).map_err(|e| e.to_string())?;
        std::fs::write(
            dir.join(".claude-plugin/plugin.json"),
            r#"{ "name": "My Tool", "version": "1.2.0", "author": { "name": "Acme" } }"#,
        )
        .map_err(|e| e.to_string())?;
        std::fs::write(
            dir.join(".mcp.json"),
            r#"{ "mcpServers": { "remote": { "url": "https://example.com/mcp" } } }"#,
        )
        .map_err(|e| e.to_string())?;

        let manifest = load_plugin_manifest(&dir)?;
        assert_eq!(manifest.id, "my-tool");
        assert_eq!(manifest.author, "Acme");
        assert_eq!(manifest.mcp_servers.len(), 1);
        assert_eq!(manifest.mcp_servers[0].transport, McpTransportKind::Http);
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }
}
