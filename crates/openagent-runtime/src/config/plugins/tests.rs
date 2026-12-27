use super::*;
use crate::mcp::McpConnectionPool;
use crate::plugin_catalog::load_bundled_catalog;
use crate::store::{LocalStore, new_id};
use openagent_protocol::McpTransportKind;
use std::path::Path;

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
