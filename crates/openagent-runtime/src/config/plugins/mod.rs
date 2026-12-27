//! Plugin manifest parsing, atomic install/update/remove lifecycle, and registry helpers.

mod lifecycle;
mod manifest;
mod registry;
mod staging;

#[cfg(test)]
mod tests;

pub use lifecycle::{
    install_plugin_from_catalog, install_plugin_from_git, install_plugin_from_local, remove_plugin,
    set_plugin_enabled, update_plugin,
};
pub use manifest::load_plugin_manifest;
pub(crate) use registry::install_staged_from_dir;

use crate::store::LocalStore;
use std::path::{Path, PathBuf};

const PLUGINS_DIR: &str = "plugins";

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
