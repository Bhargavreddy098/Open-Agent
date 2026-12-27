//! Curated offline plugin catalog and host prerequisite verification.

use crate::secrets::SecretStore;
use openagent_protocol::{PluginCatalogEntry, PrerequisiteStatus};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

const EMBEDDED_CATALOG_JSON: &str = include_str!("../../../../plugins/catalog.json");

/// Parses the embedded offline plugin catalog (`plugins/catalog.json`).
pub fn load_bundled_catalog() -> Vec<PluginCatalogEntry> {
    parse_catalog_json(EMBEDDED_CATALOG_JSON).unwrap_or_default()
}

/// Loads catalog entries from a JSON string and rejects invalid or duplicate IDs.
pub fn parse_catalog_json(raw: &str) -> Result<Vec<PluginCatalogEntry>, String> {
    let entries: Vec<PluginCatalogEntry> =
        serde_json::from_str(raw).map_err(|e| format!("Invalid plugin catalog JSON: {e}"))?;
    let mut seen = BTreeSet::new();
    for entry in &entries {
        let id = entry.id.trim();
        if id.is_empty() {
            return Err("Catalog entry has an empty `id`.".to_owned());
        }
        if !seen.insert(id.to_owned()) {
            return Err(format!("Duplicate catalog entry id `{id}`."));
        }
    }
    Ok(entries)
}

/// Checks whether required host binaries and credentials are currently available.
pub fn check_plugin_prerequisites(
    entry: &PluginCatalogEntry,
    secrets: &SecretStore,
) -> PrerequisiteStatus {
    let mut bin_cache = BTreeMap::new();
    check_plugin_prerequisites_cached(entry, secrets, &mut bin_cache)
}

/// Checks prerequisites using a shared `binary -> found` lookup cache across catalog scans.
pub fn check_plugin_prerequisites_cached(
    entry: &PluginCatalogEntry,
    secrets: &SecretStore,
    bin_cache: &mut BTreeMap<String, bool>,
) -> PrerequisiteStatus {
    let mut missing_binaries = Vec::new();
    for bin in &entry.prerequisites {
        let found = *bin_cache
            .entry(bin.clone())
            .or_insert_with(|| binary_on_path(bin));
        if !found {
            missing_binaries.push(bin.clone());
        }
    }

    let mut missing_credentials = Vec::new();
    let mut notes = Vec::new();
    for cred in &entry.credentials {
        let present = secrets.has_scoped_secret_or_env("plugin", &entry.id, &cred.env_var);
        if cred.required && !present {
            missing_credentials.push(cred.env_var.clone());
        } else if !cred.required && !present {
            notes.push(format!("Optional: {}", cred.env_var));
        }
    }

    if entry.mcp_servers.iter().any(|s| {
        matches!(s.transport, openagent_protocol::McpTransportKind::Http) && s.url.trim().is_empty()
    }) {
        notes.push("Configure endpoint URL after install.".to_owned());
    }

    let ready = missing_binaries.is_empty() && missing_credentials.is_empty();
    PrerequisiteStatus {
        ready,
        missing_binaries,
        missing_credentials,
        notes,
    }
}

/// Checks whether an executable name resolves on the current `PATH`.
pub fn binary_on_path(name: &str) -> bool {
    let target = name.trim();
    if target.is_empty() {
        return false;
    }
    let direct = Path::new(target);
    if direct.components().count() > 1 {
        return direct.is_file();
    }
    let Some(path_var) = std::env::var_os("PATH") else {
        return false;
    };
    #[cfg(target_os = "windows")]
    let exts: Vec<String> = std::env::var("PATHEXT")
        .unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".to_owned())
        .split(';')
        .filter(|e| !e.trim().is_empty())
        .map(|e| e.trim().to_ascii_lowercase())
        .collect();

    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(target);
        if candidate.is_file() {
            return true;
        }
        #[cfg(target_os = "windows")]
        for ext in &exts {
            let with_ext = dir.join(format!("{target}{ext}"));
            if with_ext.is_file() {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn bundled_catalog_covers_all_eleven_categories_with_no_duplicates() -> Result<(), String> {
        let entries = parse_catalog_json(EMBEDDED_CATALOG_JSON)?;
        assert!(entries.len() >= 11);
        let categories: BTreeSet<&str> = entries.iter().map(|e| e.category.as_str()).collect();
        for required in [
            "GitHub",
            "GitLab",
            "Web Search",
            "Web Fetch",
            "Browser Automation",
            "Filesystem",
            "Databases",
            "APIs",
            "Docker",
            "Figma",
            "Project Management",
        ] {
            assert!(
                categories.contains(required),
                "catalog missing category `{required}`"
            );
        }
        for entry in &entries {
            assert!(
                !entry.mcp_servers.is_empty(),
                "entry {} has no servers",
                entry.id
            );
            assert_ne!(entry.description.trim(), "");
        }
        Ok(())
    }

    #[test]
    fn prerequisite_check_detects_missing_binary_and_secret_quickly() {
        let dir = std::env::temp_dir().join("openagent-prereq-test");
        let secrets = SecretStore::open(&dir);
        let catalog = load_bundled_catalog();

        let fake = PluginCatalogEntry {
            id: "definitely-missing-test".to_owned(),
            name: "Missing".to_owned(),
            category: "APIs".to_owned(),
            description: "Test".to_owned(),
            version: "1.0.0".to_owned(),
            author: String::new(),
            repository: String::new(),
            license: String::new(),
            tags: Vec::new(),
            prerequisites: vec!["__openagent_nonexistent_bin_999__".to_owned()],
            mcp_servers: Vec::new(),
            credentials: vec![openagent_protocol::CredentialSpec {
                env_var: "__OPENAGENT_MISSING_CRED_999__".to_owned(),
                label: "Missing".to_owned(),
                description: String::new(),
                required: true,
                secret: true,
            }],
            permissions: openagent_protocol::PluginPermissionPolicy::default(),
            docs_url: String::new(),
        };
        let status = check_plugin_prerequisites(&fake, &secrets);
        assert!(!status.ready);
        assert_eq!(
            status.missing_binaries,
            vec!["__openagent_nonexistent_bin_999__"]
        );
        assert_eq!(
            status.missing_credentials,
            vec!["__OPENAGENT_MISSING_CRED_999__"]
        );

        let start = Instant::now();
        let mut cache = BTreeMap::new();
        for entry in &catalog {
            let _ = check_plugin_prerequisites_cached(entry, &secrets, &mut cache);
        }
        assert!(
            start.elapsed().as_millis() < 500,
            "catalog prereq scan took {} ms",
            start.elapsed().as_millis()
        );
    }
}
