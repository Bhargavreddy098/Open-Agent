//! Validated, non-secret user preferences.
//!
//! Only two things persist: the appearance mode and provider display aliases.
//! No credential, token, or connection detail ever reaches this file. A corrupt
//! or unreadable file falls back to defaults instead of failing startup, and a
//! failed write is reported to the caller so the UI can warn.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Directory name under the user's data root.
const PREFERENCES_DIR: &str = "openagent";
/// File name for the preferences document.
const PREFERENCES_FILE: &str = "preferences.json";
/// Environment override for the data root, matching the sidecar's own.
const ENV_DATA_DIR: &str = "OPENAGENT_DATA_DIR";

/// Appearance choice. `System` follows the OS appearance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AppearanceMode {
    Light,
    Dark,
    #[default]
    System,
}

impl AppearanceMode {
    /// Parses a stored value, falling back to `System` for anything unknown.
    pub fn parse(value: &str) -> Self {
        match value {
            "light" => Self::Light,
            "dark" => Self::Dark,
            _ => Self::System,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
            Self::System => "system",
        }
    }
}

/// Reduced-motion preference. `System` follows the OS setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReduceMotionMode {
    #[default]
    System,
    Reduce,
    Allow,
}

impl ReduceMotionMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Reduce => "reduce",
            Self::Allow => "allow",
        }
    }
}

/// Allowed text zoom percentages (percentage of the 16 px base font size).
pub const ALLOWED_TEXT_SCALES: &[u16] = &[100, 125, 150, 200];

/// Normalizes persisted text zoom values onto `ALLOWED_TEXT_SCALES`.
pub fn sanitize_text_scale(percent: u16) -> u16 {
    if ALLOWED_TEXT_SCALES.contains(&percent) {
        percent
    } else {
        100
    }
}

fn default_text_scale() -> u16 {
    100
}

/// The persisted document. Every field has a default so a partial file loads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Preferences {
    #[serde(default)]
    pub appearance: AppearanceMode,
    #[serde(default = "default_text_scale")]
    pub text_scale_percent: u16,
    #[serde(default)]
    pub reduce_motion: ReduceMotionMode,
    /// Provider id → user-chosen display alias.
    #[serde(default)]
    pub provider_aliases: BTreeMap<String, String>,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            appearance: AppearanceMode::System,
            text_scale_percent: 100,
            reduce_motion: ReduceMotionMode::System,
            provider_aliases: BTreeMap::new(),
        }
    }
}

/// Failure writing preferences. Reading never fails: a bad file yields defaults.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreferencesWriteError {
    pub message: String,
}

impl std::fmt::Display for PreferencesWriteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for PreferencesWriteError {}

/// Loads and saves preferences at a fixed path.
#[derive(Debug, Clone)]
pub struct PreferencesStore {
    path: PathBuf,
}

impl PreferencesStore {
    /// Builds a store at an explicit path. Used by tests.
    pub fn at(path: PathBuf) -> Self {
        Self { path }
    }

    /// Resolves the default location from the environment.
    ///
    /// `OPENAGENT_DATA_DIR` wins when set (the same override the sidecar uses),
    /// otherwise the OS user data directory, otherwise the current directory.
    pub fn default_location() -> Self {
        let root = std::env::var_os(ENV_DATA_DIR)
            .map(PathBuf::from)
            .or_else(user_data_dir)
            .unwrap_or_else(|| PathBuf::from("."));
        Self::at(root.join(PREFERENCES_DIR).join(PREFERENCES_FILE))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Loads preferences, returning defaults for a missing, corrupt, or
    /// unreadable file. Never fails startup.
    pub fn load(&self) -> Preferences {
        let Ok(text) = fs::read_to_string(&self.path) else {
            return Preferences::default();
        };
        let Ok(mut parsed) = serde_json::from_str::<Preferences>(&text) else {
            return Preferences::default();
        };
        sanitize(&mut parsed);
        parsed
    }

    /// Writes preferences atomically: a temp file in the same directory is
    /// written first, then renamed over the target so a crash cannot leave a
    /// half-written document.
    pub fn save(&self, preferences: &Preferences) -> Result<(), PreferencesWriteError> {
        let mut clean = preferences.clone();
        sanitize(&mut clean);

        let Some(parent) = self.path.parent() else {
            return Err(PreferencesWriteError {
                message: "Preferences path has no parent directory".to_owned(),
            });
        };

        fs::create_dir_all(parent).map_err(|error| PreferencesWriteError {
            message: format!("Could not create the preferences directory: {error}"),
        })?;

        let text = serde_json::to_string_pretty(&clean).map_err(|error| PreferencesWriteError {
            message: format!("Could not serialize preferences: {error}"),
        })?;

        let temp = self.path.with_extension("json.tmp");
        fs::write(&temp, text).map_err(|error| PreferencesWriteError {
            message: format!("Could not write preferences: {error}"),
        })?;
        fs::rename(&temp, &self.path).map_err(|error| {
            let _ = fs::remove_file(&temp);
            PreferencesWriteError {
                message: format!("Could not replace preferences: {error}"),
            }
        })?;
        Ok(())
    }
}

/// Drops aliases that are empty, too long, or contain control characters, so a
/// hand-edited file cannot inject garbage into the UI.
fn sanitize(preferences: &mut Preferences) {
    preferences.text_scale_percent = sanitize_text_scale(preferences.text_scale_percent);
    preferences
        .provider_aliases
        .retain(|provider_id, alias| is_valid_provider_id(provider_id) && is_valid_alias(alias));
    for alias in preferences.provider_aliases.values_mut() {
        *alias = alias.trim().to_owned();
    }
}

/// True when `alias` is a short, printable, non-empty display name.
pub fn is_valid_alias(alias: &str) -> bool {
    let trimmed = alias.trim();
    !trimmed.is_empty()
        && trimmed.chars().count() <= 100
        && !trimmed.chars().any(|character| character.is_control())
}

/// True when `id` matches `^[a-z0-9_-]{1,64}$`.
pub fn is_valid_provider_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id.chars().all(|character| {
            character.is_ascii_lowercase()
                || character.is_ascii_digit()
                || character == '_'
                || character == '-'
        })
}

/// Best-effort OS user data directory without pulling in a crate.
fn user_data_dir() -> Option<PathBuf> {
    if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        std::env::var_os("HOME").map(|home| {
            PathBuf::from(home)
                .join("Library")
                .join("Application Support")
        })
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME")
                    .map(|home| PathBuf::from(home).join(".local").join("share"))
            })
    }
}
