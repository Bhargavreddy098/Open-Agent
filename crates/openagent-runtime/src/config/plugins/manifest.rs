//! Plugin manifest, `.mcp.json`, and `hooks.json` parsing helpers.

use super::validate_plugin_id;
use openagent_protocol::{
    HookConfig, HookId, HookTrigger, McpTransportKind, PluginManifest, PluginMcpSpec,
    ToolApprovalDefault,
};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;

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
