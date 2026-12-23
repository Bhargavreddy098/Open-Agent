//! Searchable model picker popover with favorites pinning, keyboard highlight,
//! capability badges, and `Auto` routing selection.

use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, CursorStyle, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, RenderOnce, SharedString, StatefulInteractiveElement as _, Styled as _,
    Window, div, px,
};
use openagent_protocol::ModelConfig;
use openagent_theme::{format_tokens, subtle_shadow};
use std::collections::BTreeSet;
use std::rc::Rc;
use std::time::Instant;

/// Chosen model routing target emitted by [`ModelPicker`].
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

/// Retained popover state for [`ModelPicker`]: open flag, search query, and highlighted index.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModelPickerState {
    open: bool,
    query: String,
    highlight: usize,
    favorites: BTreeSet<String>,
}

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

    /// Filters and orders `catalog` with favorites pinned first.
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
}

fn matches_query(model: &ModelConfig, lower_needle: &str) -> bool {
    model.id.to_ascii_lowercase().contains(lower_needle)
        || model.name.to_ascii_lowercase().contains(lower_needle)
        || model.provider.to_ascii_lowercase().contains(lower_needle)
}

type ChooseCallback = Rc<dyn Fn(ModelSelection, &mut Window, &mut App)>;
type ToggleCallback = Rc<dyn Fn(&mut Window, &mut App)>;
type FavoriteCallback = Rc<dyn Fn(&str, &mut Window, &mut App)>;
type TargetCallback = Rc<dyn Fn(&str, &str, &mut Window, &mut App)>;
type OpenProvidersCallback = Rc<dyn Fn(&mut Window, &mut App)>;

/// Trigger and popover for choosing an LLM model from the discovered catalog.
#[derive(IntoElement)]
pub struct ModelPicker {
    catalog: Vec<ModelConfig>,
    selected: ModelSelection,
    picker: ModelPickerState,
    favorites: BTreeSet<String>,
    now: Option<Instant>,
    show_popover: bool,
    on_toggle: Option<ToggleCallback>,
    on_choose: Option<ChooseCallback>,
    on_choose_target: Option<TargetCallback>,
    on_toggle_favorite: Option<FavoriteCallback>,
    on_open_providers: Option<OpenProvidersCallback>,
}

impl ModelPicker {
    /// Creates a new model picker for the supplied catalog, selection, and popover state.
    pub fn new(
        catalog: Vec<ModelConfig>,
        selected: ModelSelection,
        picker: ModelPickerState,
    ) -> Self {
        Self {
            catalog,
            selected,
            picker,
            favorites: BTreeSet::new(),
            now: None,
            show_popover: true,
            on_toggle: None,
            on_choose: None,
            on_choose_target: None,
            on_toggle_favorite: None,
            on_open_providers: None,
        }
    }

    /// Supplies additional pinned favorite model identifiers.
    #[must_use]
    pub fn favorites(mut self, favorites: BTreeSet<String>) -> Self {
        self.favorites = favorites;
        self
    }

    /// Supplies the current frame clock instant.
    #[must_use]
    pub fn now(mut self, now: Instant) -> Self {
        self.now = Some(now);
        self
    }

    /// Controls whether the open popover renders inline beneath the trigger (`true` by default).
    #[must_use]
    pub fn show_popover(mut self, show: bool) -> Self {
        self.show_popover = show;
        self
    }

    /// Registers the trigger click callback that toggles popover open state.
    #[must_use]
    pub fn on_toggle(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_toggle = Some(Rc::new(handler));
        self
    }

    /// Registers the selection callback receiving the chosen [`ModelSelection`].
    #[must_use]
    pub fn on_choose(
        mut self,
        handler: impl Fn(ModelSelection, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_choose = Some(Rc::new(handler));
        self
    }

    /// Registers a provider-aware selection callback `(provider_id, model_id)`.
    #[must_use]
    pub fn on_choose_target(
        mut self,
        handler: impl Fn(&str, &str, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_choose_target = Some(Rc::new(handler));
        self
    }

    /// Registers the pin/favorite toggle callback receiving the model id.
    #[must_use]
    pub fn on_toggle_favorite(
        mut self,
        handler: impl Fn(&str, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_toggle_favorite = Some(Rc::new(handler));
        self
    }

    /// Registers the empty-state link callback to open Settings → Providers.
    #[must_use]
    pub fn on_open_providers(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_open_providers = Some(Rc::new(handler));
        self
    }

    /// Renders just the compact trigger button without its popover list.
    pub fn render_trigger(&self, cx: &App) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted_fg = cx.theme().muted_foreground;
        let hover_bg = cx.theme().list_hover;
        let on_toggle = self.on_toggle.clone();
        let display = self.display_label();
        let is_auto = matches!(self.selected, ModelSelection::Auto);

        h_flex()
            .id("composer-model-picker")
            .px_2()
            .py_1()
            .gap_1()
            .items_center()
            .rounded(px(7.))
            .cursor(CursorStyle::PointingHand)
            .text_color(fg)
            .hover(move |s| s.bg(hover_bg))
            .when(is_auto, |row| {
                row.child(
                    Icon::new(IconName::Sparkles)
                        .size(px(12.))
                        .text_color(muted_fg),
                )
            })
            .child(
                div()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .max_w(px(150.))
                    .overflow_hidden()
                    .text_ellipsis()
                    .child(display),
            )
            .child(
                Icon::new(IconName::ChevronDown)
                    .size(px(12.))
                    .text_color(muted_fg),
            )
            .on_click(move |_, window, cx| {
                if let Some(cb) = &on_toggle {
                    cb(window, cx);
                }
            })
    }

    /// Renders the searchable popover list for the current [`ModelPickerState`].
    pub fn render_popover(&self, cx: &App) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted;
        let muted_fg = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let bg = cx.theme().popover;
        let hover_bg = cx.theme().list_hover;
        let active_bg = cx.theme().list_active;
        let info = cx.theme().colors.info;
        let warning = cx.theme().colors.warning;

        let filtered = self.picker.filtered_models(&self.catalog, &self.favorites);
        let selected_id = self.selected.model_id().map(str::to_owned);
        let on_choose = self.on_choose.clone();
        let on_choose_target = self.on_choose_target.clone();
        let on_fav = self.on_toggle_favorite.clone();
        let on_providers = self.on_open_providers.clone();
        let has_query = !self.picker.query().trim().is_empty();
        let fav_count = filtered
            .iter()
            .filter(|m| {
                m.is_favorite || self.picker.is_favorite(&m.id) || self.favorites.contains(&m.id)
            })
            .count();

        v_flex()
            .id("composer-model-picker-list")
            .w_full()
            .max_h(px(280.))
            .overflow_y_scroll()
            .p_2()
            .gap_1()
            .rounded(px(12.))
            .border_1()
            .border_color(border)
            .bg(bg)
            .shadow(subtle_shadow())
            // Auto routing option
            .when(!has_query, |list| {
                let is_auto_selected = selected_id.is_none();
                let cb = on_choose.clone();
                list.child(
                    h_flex()
                        .id("comp-model-auto")
                        .px_2p5()
                        .py_1p5()
                        .rounded(px(6.))
                        .justify_between()
                        .items_center()
                        .cursor(CursorStyle::PointingHand)
                        .when(is_auto_selected, |el| el.bg(active_bg))
                        .hover(move |s| s.bg(hover_bg))
                        .child(
                            h_flex()
                                .gap_1p5()
                                .items_center()
                                .child(
                                    Icon::new(IconName::Sparkles)
                                        .size(px(12.5))
                                        .text_color(info),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(fg)
                                        .child("Auto"),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(muted_fg)
                                        .child("Best available model"),
                                ),
                        )
                        .when(is_auto_selected, |r| {
                            r.child(Icon::new(IconName::Check).size(px(12.5)).text_color(fg))
                        })
                        .on_click(move |_, window, cx| {
                            if let Some(handler) = &cb {
                                handler(ModelSelection::Auto, window, cx);
                            }
                        }),
                )
            })
            // Empty catalog state
            .when(filtered.is_empty(), |list| {
                list.child(
                    h_flex()
                        .id("model-picker-empty")
                        .p_2()
                        .justify_between()
                        .items_center()
                        .cursor(CursorStyle::PointingHand)
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(muted_fg)
                                .child(if self.catalog.is_empty() {
                                    "No models yet. Add a provider in Settings."
                                } else {
                                    "No models match your search."
                                }),
                        )
                        .when(self.catalog.is_empty(), |row| {
                            row.child(
                                div()
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(fg)
                                    .child("Open Settings →"),
                            )
                        })
                        .on_click(move |_, window, cx| {
                            if let Some(cb) = &on_providers {
                                cb(window, cx);
                            }
                        }),
                )
            })
            .when(fav_count > 0, |list| {
                list.child(
                    div()
                        .px_2p5()
                        .pt_1()
                        .text_size(px(10.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(muted_fg)
                        .child("FAVORITES"),
                )
            })
            .children(filtered.into_iter().take(60).enumerate().map(|(idx, m)| {
                let is_selected = selected_id.as_deref() == Some(m.id.as_str());
                let is_highlighted = idx == self.picker.highlight();
                let is_pinned = m.is_favorite
                    || self.picker.is_favorite(&m.id)
                    || self.favorites.contains(&m.id);
                let show_all_header = fav_count > 0 && idx == fav_count;
                let mid = m.id.clone();
                let mid_fav = m.id.clone();
                let pid = m.provider_id.as_str().to_owned();
                let prov_label = m.provider.clone();
                let cb = on_choose.clone();
                let cb_target = on_choose_target.clone();
                let cb_fav = on_fav.clone();
                let ctx_label = m.context_length.filter(|c| *c > 0).map(format_tokens);
                let has_reasoning = m.capabilities.reasoning;
                let has_vision = m.capabilities.vision_input;

                v_flex()
                    .w_full()
                    .when(show_all_header, |col| {
                        col.child(
                            div()
                                .px_2p5()
                                .pt_1p5()
                                .pb_0p5()
                                .text_size(px(10.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(muted_fg)
                                .child("ALL MODELS"),
                        )
                    })
                    .child(
                        h_flex()
                            .id(ElementId::from(format!(
                                "comp-model-{}-{}",
                                m.provider_id.as_str(),
                                m.id
                            )))
                            .px_2p5()
                            .py_1p5()
                            .rounded(px(6.))
                            .justify_between()
                            .items_center()
                            .gap_2()
                            .cursor(CursorStyle::PointingHand)
                            .when(is_selected || is_highlighted, |el| el.bg(active_bg))
                            .hover(move |s| s.bg(hover_bg))
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .items_center()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(fg)
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .child(m.name.clone()),
                                    )
                                    .when(!prov_label.is_empty(), |r| {
                                        r.child(
                                            div()
                                                .flex_shrink_0()
                                                .px_1p5()
                                                .py_0p5()
                                                .rounded_full()
                                                .bg(muted)
                                                .text_size(px(10.))
                                                .text_color(muted_fg)
                                                .child(prov_label),
                                        )
                                    })
                                    .when(has_reasoning, |r| {
                                        r.child(
                                            Icon::new(IconName::BrainCircuit)
                                                .size(px(11.))
                                                .text_color(info),
                                        )
                                    })
                                    .when(has_vision, |r| {
                                        r.child(
                                            Icon::new(IconName::Image)
                                                .size(px(11.))
                                                .text_color(muted_fg),
                                        )
                                    }),
                            )
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .items_center()
                                    .flex_shrink_0()
                                    .when_some(ctx_label, |r, ctx_str| {
                                        r.child(
                                            div()
                                                .text_size(px(10.5))
                                                .text_color(muted_fg)
                                                .child(ctx_str),
                                        )
                                    })
                                    .when(cb_fav.is_some(), |r| {
                                        let fav_handler = cb_fav.clone();
                                        let id_for_fav = mid_fav.clone();
                                        r.child(
                                            div()
                                                .id(ElementId::from(format!(
                                                    "comp-model-fav-{}-{}",
                                                    m.provider_id.as_str(),
                                                    m.id
                                                )))
                                                .p_0p5()
                                                .rounded(px(4.))
                                                .cursor(CursorStyle::PointingHand)
                                                .text_color(if is_pinned {
                                                    warning
                                                } else {
                                                    muted_fg
                                                })
                                                .hover(move |s| s.bg(hover_bg).text_color(fg))
                                                .child(
                                                    Icon::new(if is_pinned {
                                                        IconName::Pin
                                                    } else {
                                                        IconName::PinOff
                                                    })
                                                    .size(px(11.5)),
                                                )
                                                .on_click(move |_, window, cx| {
                                                    cx.stop_propagation();
                                                    if let Some(h) = &fav_handler {
                                                        h(&id_for_fav, window, cx);
                                                    }
                                                }),
                                        )
                                    })
                                    .when(is_selected, |r| {
                                        r.child(
                                            Icon::new(IconName::Check)
                                                .size(px(12.))
                                                .text_color(fg),
                                        )
                                    }),
                            )
                            .on_click(move |_, window, cx| {
                                if let Some(handler) = &cb_target {
                                    handler(&pid, &mid, window, cx);
                                } else if let Some(handler) = &cb {
                                    handler(ModelSelection::Model(mid.clone()), window, cx);
                                }
                            }),
                    )
            }))
    }

    fn display_label(&self) -> SharedString {
        if let Some(id) = self.selected.model_id() {
            if let Some(found) = self.catalog.iter().find(|m| m.id == id) {
                return SharedString::from(found.name.clone());
            }
            return SharedString::from(id.to_owned());
        }
        SharedString::from("Auto")
    }
}

impl RenderOnce for ModelPicker {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let open = self.picker.is_open() && self.show_popover;
        v_flex()
            .gap_1p5()
            .child(self.render_trigger(cx))
            .when(open, |col| col.child(self.render_popover(cx)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openagent_protocol::{ModelCapabilities, ProviderId};

    fn sample_model(id: &str, name: &str, provider: &str) -> ModelConfig {
        ModelConfig {
            id: id.to_owned(),
            name: name.to_owned(),
            provider: provider.to_owned(),
            provider_id: ProviderId::new(provider),
            context_length: Some(128_000),
            max_output_tokens: None,
            context_limit_override: None,
            capabilities: ModelCapabilities::default(),
            pricing: None,
            is_favorite: false,
        }
    }

    #[test]
    fn filters_by_query_and_pins_favorites_first() {
        let catalog = vec![
            sample_model("openai/gpt-5", "GPT-5", "OpenAI"),
            sample_model("ember/swift-2", "Ember Swift 2", "Ember"),
            sample_model("anthropic/claude-4", "Claude 4", "Anthropic"),
        ];
        let mut state = ModelPickerState::new();
        assert!(state.toggle_favorite("ember/swift-2"));

        let ordered = state.filtered_models(&catalog, &BTreeSet::new());
        assert_eq!(ordered[0].id, "ember/swift-2");

        state.set_query("openai");
        let filtered = state.filtered_models(&catalog, &BTreeSet::new());
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].id, "openai/gpt-5");
    }

    #[test]
    fn highlight_wraps_in_both_directions() {
        let mut state = ModelPickerState::new();
        state.move_highlight(-1, 3);
        assert_eq!(state.highlight(), 2);
        state.move_highlight(1, 3);
        assert_eq!(state.highlight(), 0);
        state.move_highlight(2, 0);
        assert_eq!(state.highlight(), 0);
    }
}
