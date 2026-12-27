//! Compact model picker trigger and popover with provider grouping,
//! search, favorites, capability badges, and `Auto` routing selection.

mod state;

pub use state::{ModelPickerState, ModelSelection};

use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, ElementId, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    RenderOnce, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use openagent_protocol::ModelConfig;
use openagent_theme::TypeRole;
use openagent_theme::TypographyExt;
use openagent_theme::{dropdown_trigger, menu_surface};
use std::collections::BTreeSet;
use std::rc::Rc;

type ChooseCallback = Rc<dyn Fn(ModelSelection, &mut Window, &mut App)>;
type ToggleCallback = Rc<dyn Fn(&mut Window, &mut App)>;
type FavoriteCallback = Rc<dyn Fn(&str, &mut Window, &mut App)>;
type TargetCallback = Rc<dyn Fn(&str, &str, &mut Window, &mut App)>;
type OpenProvidersCallback = Rc<dyn Fn(&mut Window, &mut App)>;

/// Trigger and popover for choosing an LLM model from the discovered catalog.
#[derive(IntoElement)]
pub struct ModelPicker {
    pub(super) catalog: Vec<ModelConfig>,
    pub(super) selected: ModelSelection,
    pub(super) picker: ModelPickerState,
    pub(super) favorites: BTreeSet<String>,
    now_instant: Option<std::time::Instant>,
    show_popover: bool,
    on_toggle: Option<ToggleCallback>,
    pub(super) on_choose: Option<ChooseCallback>,
    pub(super) on_choose_target: Option<TargetCallback>,
    pub(super) on_toggle_favorite: Option<FavoriteCallback>,
    pub(super) on_open_providers: Option<OpenProvidersCallback>,
}

impl ModelPicker {
    /// Creates a model picker for the given catalog, selection, and retained state.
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
            now_instant: None,
            show_popover: true,
            on_toggle: None,
            on_choose: None,
            on_choose_target: None,
            on_toggle_favorite: None,
            on_open_providers: None,
        }
    }

    /// Sets pinned favorite model IDs.
    #[must_use]
    pub fn favorites(mut self, favorites: BTreeSet<String>) -> Self {
        self.favorites = favorites;
        self
    }

    /// Supplies the current instant for recency ordering.
    #[must_use]
    pub fn now(mut self, now: std::time::Instant) -> Self {
        self.now_instant = Some(now);
        self
    }

    /// Controls whether the popover renders inline beneath the trigger.
    #[must_use]
    pub fn show_popover(mut self, show: bool) -> Self {
        self.show_popover = show;
        self
    }

    /// Registers the trigger toggle callback.
    #[must_use]
    pub fn on_toggle(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_toggle = Some(Rc::new(handler));
        self
    }

    /// Registers the selection callback for model changes.
    #[must_use]
    pub fn on_choose(
        mut self,
        handler: impl Fn(ModelSelection, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_choose = Some(Rc::new(handler));
        self
    }

    /// Registers the callback fired with `(provider_id, model_id)` when a model row is chosen.
    #[must_use]
    pub fn on_choose_target(
        mut self,
        handler: impl Fn(&str, &str, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_choose_target = Some(Rc::new(handler));
        self
    }

    /// Registers the pin/unpin callback for a model ID.
    #[must_use]
    pub fn on_toggle_favorite(
        mut self,
        handler: impl Fn(&str, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_toggle_favorite = Some(Rc::new(handler));
        self
    }

    /// Registers the callback that opens provider settings.
    #[must_use]
    pub fn on_open_providers(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_open_providers = Some(Rc::new(handler));
        self
    }

    /// Renders just the compact trigger button without its popover list.
    ///
    /// Height is `px(28.)` with `px(8.)` horizontal padding.
    pub fn render_trigger(&self, cx: &App) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted_fg = cx.theme().muted_foreground;
        let on_toggle = self.on_toggle.clone();
        let display = self.display_label();
        let is_auto = matches!(self.selected, ModelSelection::Auto);
        let provider_label = self.selected_provider_label();

        dropdown_trigger("composer-model-picker", cx)
            .h(px(28.))
            .px(px(8.))
            .gap_1()
            .text_color(fg)
            .when(self.picker.is_open(), |el| el.bg(cx.theme().list_active))
            .when(is_auto, |row| {
                row.child(
                    Icon::new(IconName::Sparkles)
                        .size(px(12.))
                        .text_color(cx.theme().colors.info),
                )
            })
            .when(!is_auto, |row| {
                row.child(
                    Icon::new(IconName::FileCog)
                        .size(px(12.))
                        .text_color(muted_fg.opacity(0.7)),
                )
            })
            .child(
                div()
                    .typography(TypeRole::Compact)
                    .font_weight(FontWeight::MEDIUM)
                    .max_w(px(140.))
                    .overflow_hidden()
                    .text_ellipsis()
                    .child(display),
            )
            .when(!provider_label.is_empty() && !is_auto, |row| {
                row.child(
                    div()
                        .flex_shrink_0()
                        .px_1p5()
                        .py_0p5()
                        .rounded(px(5.))
                        .bg(cx.theme().muted)
                        .typography(TypeRole::Metadata)
                        .text_color(muted_fg)
                        .child(provider_label),
                )
            })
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

    fn display_label(&self) -> SharedString {
        if let Some(id) = self.selected.model_id() {
            if let Some(found) = self.catalog.iter().find(|m| m.id == id) {
                return SharedString::from(found.name.clone());
            }
            return SharedString::from(id.to_owned());
        }
        SharedString::from("Auto")
    }

    fn selected_provider_label(&self) -> SharedString {
        if matches!(self.selected, ModelSelection::Auto) {
            return SharedString::from("");
        }
        if let Some(id) = self.selected.model_id() {
            if let Some(found) = self.catalog.iter().find(|m| m.id == id) {
                if !found.provider.is_empty() {
                    return SharedString::from(found.provider.clone());
                }
            }
        }
        SharedString::from("")
    }

    /// Renders the model picker popover.
    pub fn render_popover(&self, cx: &App) -> impl IntoElement {
        self.render_popover_body(cx)
    }

    /// Renders the scrollable popover body containing search, recents, and grouped models.
    pub fn render_popover_body(&self, cx: &App) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted_fg = cx.theme().muted_foreground;
        let hover_bg = cx.theme().list_hover;
        let active_bg = cx.theme().list_active;
        let info = cx.theme().colors.info;

        let filtered = self.picker.filtered_models(&self.catalog, &self.favorites);
        let selected_id = self.selected.model_id().map(str::to_owned);
        let highlight = self.picker.highlight();
        let has_query = !self.picker.query().trim().is_empty();
        let recents = self.picker.recent_models();
        let on_choose = self.on_choose.clone();
        let on_providers = self.on_open_providers.clone();
        let mut next_highlight_idx = 0usize;

        menu_surface(cx).w_full().child(
            v_flex()
                .w_full()
                .p_1p5()
                .gap_0p5()
                .when(!recents.is_empty() && !has_query, |list| {
                    list.child(
                        v_flex()
                            .w_full()
                            .gap_0p5()
                            .child(
                                div()
                                    .px_2p5()
                                    .py_0p5()
                                    .typography(TypeRole::Metadata)
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(muted_fg)
                                    .child("Recent"),
                            )
                            .children(
                                recents
                                    .iter()
                                    .take(5)
                                    .filter_map(|rid| {
                                        self.catalog.iter().find(move |m| m.id == *rid)
                                    })
                                    .map(|m| {
                                        let idx = next_highlight_idx;
                                        next_highlight_idx += 1;
                                        self.render_model_row(
                                            cx,
                                            m,
                                            selected_id.as_deref(),
                                            Some(highlight == idx),
                                        )
                                    }),
                            ),
                    )
                })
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
                            .gap_2()
                            .when(is_auto_selected, |el| el.bg(active_bg))
                            .hover(move |s| s.bg(hover_bg))
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        Icon::new(IconName::Sparkles)
                                            .size(px(13.))
                                            .text_color(info),
                                    )
                                    .child(
                                        div()
                                            .typography(TypeRole::Compact)
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(fg)
                                            .child("Auto"),
                                    )
                                    .child(
                                        div()
                                            .typography(TypeRole::Compact)
                                            .text_color(muted_fg)
                                            .child("Best available model"),
                                    ),
                            )
                            .when(is_auto_selected, |r| {
                                r.child(Icon::new(IconName::Check).size(px(13.)).text_color(fg))
                            })
                            .on_click(move |_, window, cx| {
                                if let Some(handler) = &cb {
                                    handler(ModelSelection::Auto, window, cx);
                                }
                            }),
                    )
                })
                .when(filtered.is_empty(), |list| {
                    list.child(
                        h_flex()
                            .id("model-picker-empty")
                            .px_3()
                            .py_3()
                            .gap_2()
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .typography(TypeRole::Compact)
                                    .text_color(muted_fg)
                                    .child(if self.catalog.is_empty() {
                                        "No models configured yet."
                                    } else {
                                        "No models match your search."
                                    }),
                            )
                            .when(self.catalog.is_empty(), |row| {
                                row.child(
                                    h_flex()
                                        .id("model-picker-open-settings")
                                        .gap_1()
                                        .items_center()
                                        .px_2p5()
                                        .py_1()
                                        .rounded(px(6.))
                                        .bg(cx.theme().muted)
                                        .typography(TypeRole::Compact)
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(fg)
                                        .hover(move |s| s.bg(active_bg))
                                        .child("Open Settings…")
                                        .on_click(move |_, window, cx| {
                                            if let Some(cb) = &on_providers {
                                                cb(window, cx);
                                            }
                                        }),
                                )
                            }),
                    )
                })
                .when(!filtered.is_empty(), |list| {
                    list.child(div().id("model-picker-provider-groups").w_full().child(
                        self.render_provider_groups(
                            cx,
                            &filtered,
                            selected_id.as_deref(),
                            highlight,
                            &mut next_highlight_idx,
                        ),
                    ))
                }),
        )
    }

    fn is_model_favorite(&self, m: &ModelConfig) -> bool {
        m.is_favorite || self.picker.is_favorite(&m.id) || self.favorites.contains(&m.id)
    }

    fn render_provider_groups(
        &self,
        cx: &App,
        filtered: &[&ModelConfig],
        selected_id: Option<&str>,
        highlight: usize,
        next_highlight_idx: &mut usize,
    ) -> impl IntoElement {
        let muted_fg = cx.theme().muted_foreground;

        let mut groups: Vec<(SharedString, Vec<&ModelConfig>)> = Vec::new();
        let mut provider_index: std::collections::HashMap<SharedString, usize> =
            std::collections::HashMap::new();
        for model in filtered {
            let key = if model.provider.is_empty() {
                SharedString::from("Other")
            } else {
                SharedString::from(model.provider.clone())
            };
            if let Some(&idx) = provider_index.get(&key) {
                groups[idx].1.push(model);
            } else {
                provider_index.insert(key.clone(), groups.len());
                groups.push((key, vec![model]));
            }
        }

        groups.sort_by_key(|(provider, _)| provider.to_ascii_lowercase());

        v_flex()
            .w_full()
            .gap_0p5()
            .children(groups.into_iter().map(|(provider, models)| {
                let (fav_in_group, non_favs): (Vec<&ModelConfig>, Vec<&ModelConfig>) =
                    models.into_iter().partition(|m| self.is_model_favorite(m));
                let has_favs = !fav_in_group.is_empty();
                let has_non_favs = !non_favs.is_empty();

                v_flex()
                    .w_full()
                    .gap_0p5()
                    .child(
                        div()
                            .id(ElementId::from(format!("comp-provider-header-{provider}")))
                            .px_2p5()
                            .py_1p5()
                            .flex()
                            .items_center()
                            .gap_1()
                            .typography(TypeRole::Metadata)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(muted_fg)
                            .child(
                                Icon::new(IconName::Database)
                                    .size(px(11.))
                                    .text_color(muted_fg.opacity(0.6)),
                            )
                            .child(provider.clone()),
                    )
                    .when(has_favs, |col| {
                        col.child(
                            div()
                                .px_2p5()
                                .pt_1p5()
                                .pb_0p5()
                                .typography(TypeRole::Metadata)
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(muted_fg)
                                .child("Pinned"),
                        )
                    })
                    .children(fav_in_group.into_iter().map(|m| {
                        let idx = *next_highlight_idx;
                        *next_highlight_idx += 1;
                        self.render_model_row(cx, m, selected_id, Some(idx == highlight))
                    }))
                    .when(has_non_favs, |col| {
                        col.child(
                            div()
                                .px_2p5()
                                .pt_1p5()
                                .pb_0p5()
                                .typography(TypeRole::Metadata)
                                .text_color(muted_fg)
                                .child(if has_favs {
                                    SharedString::from("All models")
                                } else {
                                    provider.clone()
                                }),
                        )
                    })
                    .children(non_favs.into_iter().map(|m| {
                        let idx = *next_highlight_idx;
                        *next_highlight_idx += 1;
                        self.render_model_row(cx, m, selected_id, Some(idx == highlight))
                    }))
            }))
    }

    fn render_model_row(
        &self,
        cx: &App,
        m: &ModelConfig,
        selected_id: Option<&str>,
        is_highlighted: Option<bool>,
    ) -> impl IntoElement {
        let active_bg = cx.theme().list_active;
        let hover_bg = cx.theme().list_hover;
        let info = cx.theme().colors.info;
        let warning = cx.theme().colors.warning;
        let cb = self.on_choose.as_ref();
        let cb_target = self.on_choose_target.as_ref();
        let cb_fav = self.on_toggle_favorite.as_ref();
        let is_selected = selected_id == Some(m.id.as_str());
        let is_pinned =
            m.is_favorite || self.picker.is_favorite(&m.id) || self.favorites.contains(&m.id);
        let is_disabled = self.picker.is_disabled(&m.id);
        let mid = m.id.clone();
        let pid = m.provider_id.as_str().to_owned();
        let prov_label = m.provider.clone();
        let ctx_label = m
            .context_length
            .filter(|c| *c > 0)
            .map(openagent_theme::format_tokens);
        let has_reasoning = m.capabilities.reasoning;
        let has_vision = m.capabilities.vision_input;
        let row_active = is_highlighted.unwrap_or(is_selected);

        h_flex()
            .id(ElementId::from(format!("comp-model-{}-{}", pid, m.id)))
            .px_2p5()
            .py_1p5()
            .rounded(px(6.))
            .justify_between()
            .items_center()
            .gap_2()
            .when(row_active, |el| el.bg(active_bg))
            .when(is_disabled, |el| {
                el.text_color(cx.theme().muted_foreground.opacity(0.5))
            })
            .when(!is_disabled, |el| el.hover(move |s| s.bg(hover_bg)))
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .typography(TypeRole::Compact)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if is_disabled {
                                cx.theme().muted_foreground.opacity(0.5)
                            } else {
                                cx.theme().foreground
                            })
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
                                .rounded(px(5.))
                                .bg(cx.theme().muted)
                                .typography(TypeRole::Metadata)
                                .text_color(cx.theme().muted_foreground)
                                .child(prov_label),
                        )
                    })
                    .when(has_reasoning, |r| {
                        r.child(
                            Icon::new(IconName::BrainCircuit)
                                .size(px(11.5))
                                .text_color(info),
                        )
                    })
                    .when(has_vision, |r| {
                        r.child(
                            Icon::new(IconName::Image)
                                .size(px(11.5))
                                .text_color(cx.theme().muted_foreground),
                        )
                    }),
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .flex_shrink_0()
                    .when_some(ctx_label.clone(), |r, ctx_str| {
                        r.child(
                            div()
                                .font_family(cx.theme().mono_font_family.clone())
                                .typography(TypeRole::ToolOutput)
                                .text_color(cx.theme().muted_foreground)
                                .child(ctx_str),
                        )
                    })
                    .when(cb_fav.is_some() && !is_disabled, |r| {
                        let fav_handler = cb_fav.cloned();
                        let id_for_fav = mid.clone();
                        r.child(
                            div()
                                .id(ElementId::from(format!("comp-model-fav-{}-{}", pid, m.id)))
                                .p_0p5()
                                .rounded(px(5.))
                                .text_color(if is_pinned {
                                    warning
                                } else {
                                    cx.theme().muted_foreground.opacity(0.65)
                                })
                                .hover(move |s| s.bg(hover_bg))
                                .child(
                                    Icon::new(if is_pinned {
                                        IconName::Pin
                                    } else {
                                        IconName::PinOff
                                    })
                                    .size(px(12.)),
                                )
                                .on_click(move |_, window, cx| {
                                    cx.stop_propagation();
                                    if let Some(h) = &fav_handler {
                                        h(&id_for_fav, window, cx);
                                    }
                                }),
                        )
                    })
                    .when(is_selected && !is_disabled, |r| {
                        r.child(
                            Icon::new(IconName::Check)
                                .size(px(13.))
                                .text_color(cx.theme().foreground),
                        )
                    }),
            )
            .when(!is_disabled, |el| {
                let cb_target = cb_target.cloned();
                let cb = cb.cloned();
                let mid = mid.clone();
                let pid = pid.clone();
                el.on_click(move |_, window, cx| {
                    if let Some(handler) = &cb_target {
                        handler(&pid, &mid, window, cx);
                    } else if let Some(handler) = &cb {
                        handler(ModelSelection::Model(mid.clone()), window, cx);
                    }
                })
            })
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
    fn trigger_shows_auto_label_when_auto_selected() {
        let picker = ModelPicker::new(vec![], ModelSelection::Auto, ModelPickerState::new());
        let label = picker.display_label();
        assert_eq!(label, "Auto");
    }

    #[test]
    fn trigger_shows_model_name_when_model_selected() {
        let catalog = vec![sample_model("openai/gpt-5", "GPT-5", "OpenAI")];
        let picker = ModelPicker::new(
            catalog,
            ModelSelection::model("openai/gpt-5"),
            ModelPickerState::new(),
        );
        let label = picker.display_label();
        assert_eq!(label, "GPT-5");
    }
}
