//! Selection target and retained popover state for [`super::ModelPicker`].

use gpui_kit::SharedString;
use openagent_protocol::ModelConfig;
use std::collections::{BTreeSet, HashMap};

/// Chosen model routing target emitted by [`super::ModelPicker`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum ModelSelection {
    /// Let the runtime orchestrator pick the best model automatically.
    #[default]
    Auto,
    /// Pin a specific model identifier (optionally paired with its provider id).
    Model(String),
}

impl ModelSelection {
    /// Creates a pinned model selection from a model identifier.
    pub fn model(id: impl Into<String>) -> Self {
        let trimmed = id.into();
        if trimmed.trim().is_empty() {
            Self::Auto
        } else {
            Self::Model(trimmed)
        }
    }

    /// Returns the selected model id, or `None` for [`Self::Auto`].
    pub fn model_id(&self) -> Option<&str> {
        match self {
            Self::Auto => None,
            Self::Model(id) => Some(id.as_str()),
        }
    }

    /// Returns a concise display label for triggers and badges.
    pub fn label(&self) -> SharedString {
        match self {
            Self::Auto => SharedString::from("Auto"),
            Self::Model(id) => SharedString::from(id.clone()),
        }
    }
}

/// Retained popover state for [`super::ModelPicker`]: open flag, search query,
/// highlighted index, favorites, recent models, and disabled models.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModelPickerState {
    open: bool,
    query: String,
    highlight: usize,
    favorites: BTreeSet<String>,
    recent_models: Vec<String>,
    disabled_models: BTreeSet<String>,
}

const MAX_RECENT_MODELS: usize = 20;

impl ModelPickerState {
    /// Creates a closed picker state with empty search query.
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns whether the popover is currently open.
    pub const fn is_open(&self) -> bool {
        self.open
    }

    /// Opens the popover and resets highlight to the top result.
    pub fn open(&mut self) {
        self.open = true;
        self.highlight = 0;
    }

    /// Closes the popover and clears the transient search query.
    pub fn close(&mut self) {
        self.open = false;
        self.query.clear();
        self.highlight = 0;
    }

    /// Toggles the popover open/closed.
    pub fn toggle(&mut self) {
        if self.open {
            self.close();
        } else {
            self.open();
        }
    }

    /// Returns the current search query.
    pub fn query(&self) -> &str {
        &self.query
    }

    /// Updates the search query and resets highlight to the first matching row.
    pub fn set_query(&mut self, query: impl Into<String>) {
        self.query = query.into();
        self.highlight = 0;
    }

    /// Returns the currently highlighted row index.
    pub const fn highlight(&self) -> usize {
        self.highlight
    }

    /// Moves the highlight index by `delta` with wrap-around across `len` items.
    pub fn move_highlight(&mut self, delta: isize, len: usize) {
        if len == 0 {
            self.highlight = 0;
            return;
        }
        let current = self.highlight % len;
        #[allow(clippy::cast_possible_wrap, clippy::cast_sign_loss)]
        let step = delta.rem_euclid(len as isize) as usize;
        self.highlight = (current + step) % len;
    }

    /// Returns the pinned favorite model IDs.
    pub fn favorites(&self) -> &BTreeSet<String> {
        &self.favorites
    }

    /// Replaces the favorite set.
    pub fn set_favorites(&mut self, favorites: BTreeSet<String>) {
        self.favorites = favorites;
    }

    /// Toggles whether `model_id` is pinned as a favorite and returns its new state.
    pub fn toggle_favorite(&mut self, model_id: &str) -> bool {
        if self.favorites.remove(model_id) {
            false
        } else {
            self.favorites.insert(model_id.to_owned());
            true
        }
    }

    /// Returns `true` when `model_id` is favorited.
    pub fn is_favorite(&self, model_id: &str) -> bool {
        self.favorites.contains(model_id)
    }

    /// Returns the recently used model IDs, most recent first.
    pub fn recent_models(&self) -> &[String] {
        &self.recent_models
    }

    /// Records `model_id` as recently used, moving it to the front if already
    /// present. The list is capped at [`MAX_RECENT_MODELS`].
    pub fn add_recent(&mut self, model_id: &str) {
        if let Some(pos) = self.recent_models.iter().position(|m| m == model_id) {
            self.recent_models.remove(pos);
        }
        self.recent_models.insert(0, model_id.to_owned());
        self.recent_models.truncate(MAX_RECENT_MODELS);
    }

    /// Replaces the recent models list.
    pub fn set_recent(&mut self, models: Vec<String>) {
        self.recent_models = models;
        self.recent_models.truncate(MAX_RECENT_MODELS);
    }

    /// Clears all recently used models.
    pub fn clear_recent(&mut self) {
        self.recent_models.clear();
    }

    /// Returns `true` when `model_id` is in the recent models list.
    pub fn is_recent(&self, model_id: &str) -> bool {
        self.recent_models.iter().any(|m| m == model_id)
    }

    /// Returns the set of disabled (unavailable) model IDs.
    pub fn disabled_models(&self) -> &BTreeSet<String> {
        &self.disabled_models
    }

    /// Replaces the disabled model set.
    pub fn set_disabled(&mut self, models: BTreeSet<String>) {
        self.disabled_models = models;
    }

    /// Marks `model_id` as disabled/unavailable.
    pub fn disable_model(&mut self, model_id: &str) {
        self.disabled_models.insert(model_id.to_owned());
    }

    /// Marks `model_id` as enabled/available again.
    pub fn enable_model(&mut self, model_id: &str) {
        self.disabled_models.remove(model_id);
    }

    /// Returns `true` when `model_id` is disabled/unavailable.
    pub fn is_disabled(&self, model_id: &str) -> bool {
        self.disabled_models.contains(model_id)
    }

    /// Groups `catalog` by provider, returning `(provider_name, models)` pairs.
    /// Models with an empty provider name are grouped under `""`.
    /// Within each group, models preserve their catalog order.
    pub fn models_by_provider<'a>(
        &self,
        catalog: &'a [ModelConfig],
    ) -> Vec<(&'a str, Vec<&'a ModelConfig>)> {
        let mut groups: Vec<(&'a str, Vec<&'a ModelConfig>)> = Vec::new();
        let mut provider_index: HashMap<&'a str, usize> = HashMap::new();

        for model in catalog {
            let provider = model.provider.as_str();
            if let Some(&idx) = provider_index.get(provider) {
                groups[idx].1.push(model);
            } else {
                let idx = groups.len();
                provider_index.insert(provider, idx);
                groups.push((provider, vec![model]));
            }
        }

        groups
    }

    /// Filters and orders `catalog` with favorites pinned first. Disabled
    /// models are included (call [`is_disabled`] to check each one).
    pub fn filtered_models<'a>(
        &self,
        catalog: &'a [ModelConfig],
        extra_favorites: &BTreeSet<String>,
    ) -> Vec<&'a ModelConfig> {
        let needle = self.query.trim().to_ascii_lowercase();
        let mut favs = Vec::new();
        let mut rest = Vec::new();
        for model in catalog {
            if !needle.is_empty() && !matches_query(model, &needle) {
                continue;
            }
            let pinned = model.is_favorite
                || self.favorites.contains(&model.id)
                || extra_favorites.contains(&model.id);
            if pinned {
                favs.push(model);
            } else {
                rest.push(model);
            }
        }
        favs.extend(rest);
        favs
    }

    /// Returns `true` when the current search query matches at least one model
    /// in `catalog`. Useful for rendering an "empty results" state.
    pub fn has_results(&self, catalog: &[ModelConfig], extra_favorites: &BTreeSet<String>) -> bool {
        !self.filtered_models(catalog, extra_favorites).is_empty()
    }
}

fn matches_query(model: &ModelConfig, lower_needle: &str) -> bool {
    model.id.to_ascii_lowercase().contains(lower_needle)
        || model.name.to_ascii_lowercase().contains(lower_needle)
        || model.provider.to_ascii_lowercase().contains(lower_needle)
}
