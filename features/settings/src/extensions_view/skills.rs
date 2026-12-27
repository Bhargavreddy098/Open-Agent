//! Agent Skills discovery, filtering, pinning, and detail inspection tab.

use crate::settings_view::SettingsView;
use gpui_kit::assets::IconName;
use gpui_kit::component::input::Input;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, CursorStyle, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, div, px,
};
use openagent_protocol::SkillMode;
use openagent_theme::TypeRole;
use openagent_theme::TypographyExt;
use openagent_theme::card_surface;

impl SettingsView {
    pub(super) fn render_skills_tab(&self, cx: &Context<Self>) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted;
        let muted_fg = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let bg = card_surface(cx);
        let hover_bg = cx.theme().list_hover;
        let primary = cx.theme().primary;
        let primary_fg = cx.theme().primary_foreground;
        let on_toggle = self.on_toggle_skill.clone();
        let on_activate = self.on_activate_skill.clone();
        let on_refresh = self.on_refresh_skills.clone();

        let needle = self.extensions.skills_query.trim().to_lowercase();
        let scope_filter = self.extensions.skills_scope.as_deref();
        let filtered: Vec<_> = self
            .skills
            .iter()
            .filter(|skill| {
                if let Some(sc) = scope_filter
                    && skill.scope != sc
                {
                    return false;
                }
                needle.is_empty()
                    || skill.id.to_lowercase().contains(&needle)
                    || skill.name.to_lowercase().contains(&needle)
                    || skill.description.to_lowercase().contains(&needle)
            })
            .collect();

        v_flex()
            .gap_3()
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .child(Input::new(&self.extensions.skills_search_input)),
                    )
                    .child(
                        h_flex()
                            .id("settings-refresh-skills")
                            .px_3()
                            .py_1p5()
                            .gap_1p5()
                            .items_center()
                            .rounded_full()
                            .border_1()
                            .border_color(border)
                            .typography(TypeRole::Compact)
                            .text_color(fg)
                            .cursor(CursorStyle::PointingHand)
                            .hover(move |s| s.bg(hover_bg))
                            .child(Icon::new(IconName::RefreshCw).size(px(12.)))
                            .child("Rescan")
                            .on_click(move |_, window, cx| {
                                if let Some(cb) = &on_refresh {
                                    cb(window, cx);
                                }
                            }),
                    ),
            )
            .child(
                h_flex()
                    .gap_1p5()
                    .items_center()
                    .children(
                        [None, Some("workspace"), Some("plugin"), Some("global")]
                            .into_iter()
                            .map(|sc| {
                                let label = sc.unwrap_or("All");
                                let sel = scope_filter == sc;
                                let sc_owned = sc.map(str::to_owned);
                                div()
                                    .id(ElementId::from(format!("sk-scope-{label}")))
                                    .px_2p5()
                                    .py_0p5()
                                    .rounded_full()
                                    .bg(if sel { primary } else { muted })
                                    .text_color(if sel { primary_fg } else { fg })
                                    .typography(TypeRole::Metadata)
                                    .cursor(CursorStyle::PointingHand)
                                    .child(label)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.extensions.skills_scope.clone_from(&sc_owned);
                                        cx.notify();
                                    }))
                            }),
                    )
                    .child(
                        div()
                            .ml_auto()
                            .typography(TypeRole::Metadata)
                            .text_color(muted_fg)
                            .child(format!(
                                "Showing {} of {}",
                                filtered.len(),
                                self.skills.len()
                            )),
                    ),
            )
            .when(filtered.is_empty(), |col| {
                col.child(
                    div()
                        .p_4()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(border)
                        .typography(TypeRole::Compact)
                        .text_color(muted_fg)
                        .child("No matching SKILL.md files found."),
                )
            })
            .children(filtered.into_iter().map(|skill| {
                let id_toggle = skill.id.clone();
                let id_act = skill.id.clone();
                let cb_t = on_toggle.clone();
                let cb_a = on_activate.clone();
                let is_pinned = skill.active || matches!(skill.mode, SkillMode::Pinned);
                let is_selected =
                    self.extensions.selected_skill_id.as_deref() == Some(skill.id.as_str());
                let id_sel = skill.id.clone();
                let mut res_tags = Vec::new();
                if skill.has_references {
                    res_tags.push("refs");
                }
                if skill.has_scripts {
                    res_tags.push("scripts");
                }
                if skill.has_assets {
                    res_tags.push("assets");
                }

                v_flex()
                    .p_3()
                    .gap_2()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(if is_pinned || is_selected { fg } else { border })
                    .bg(bg)
                    .child(
                        h_flex()
                            .gap_3()
                            .justify_between()
                            .items_center()
                            .child(
                                v_flex()
                                    .id(ElementId::from(format!("skill-row-{}", skill.id)))
                                    .flex_1()
                                    .min_w_0()
                                    .gap_0p5()
                                    .cursor(CursorStyle::PointingHand)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if this.extensions.selected_skill_id.as_deref()
                                            == Some(id_sel.as_str())
                                        {
                                            this.extensions.selected_skill_id = None;
                                        } else {
                                            this.extensions.selected_skill_id =
                                                Some(id_sel.clone());
                                        }
                                        cx.notify();
                                    }))
                                    .child(
                                        h_flex()
                                            .gap_1p5()
                                            .items_center()
                                            .flex_wrap()
                                            .child(
                                                div()
                                                    .typography(TypeRole::Compact)
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(fg)
                                                    .child(skill.name.clone()),
                                            )
                                            .child(
                                                div()
                                                    .px_1p5()
                                                    .py_0p5()
                                                    .rounded(px(4.))
                                                    .bg(muted)
                                                    .typography(TypeRole::Micro)
                                                    .text_color(muted_fg)
                                                    .child(skill.scope.clone()),
                                            )
                                            .when(!res_tags.is_empty(), |r| {
                                                r.child(
                                                    div()
                                                        .px_1p5()
                                                        .py_0p5()
                                                        .rounded(px(4.))
                                                        .bg(muted.opacity(0.6))
                                                        .typography(TypeRole::Micro)
                                                        .text_color(muted_fg)
                                                        .child(res_tags.join(", ")),
                                                )
                                            }),
                                    )
                                    .when(!skill.description.is_empty(), |inner| {
                                        inner.child(
                                            div()
                                                .typography(TypeRole::Metadata)
                                                .text_color(muted_fg)
                                                .child(skill.description.clone()),
                                        )
                                    }),
                            )
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .flex_shrink_0()
                                    .child(
                                        div()
                                            .id(ElementId::from(format!("skill-act-{}", skill.id)))
                                            .px_2p5()
                                            .py_1()
                                            .rounded_full()
                                            .bg(if is_pinned { primary } else { muted })
                                            .text_color(if is_pinned { primary_fg } else { fg })
                                            .typography(TypeRole::Metadata)
                                            .font_weight(FontWeight::MEDIUM)
                                            .cursor(CursorStyle::PointingHand)
                                            .child(if is_pinned { "Pinned" } else { "Auto" })
                                            .on_click(move |_, window, cx| {
                                                if let Some(cb) = &cb_a {
                                                    cb(&id_act, window, cx);
                                                }
                                            }),
                                    )
                                    .child(
                                        div()
                                            .id(ElementId::from(format!("skill-en-{}", skill.id)))
                                            .px_2()
                                            .py_1()
                                            .rounded_full()
                                            .border_1()
                                            .border_color(border)
                                            .typography(TypeRole::Metadata)
                                            .text_color(muted_fg)
                                            .cursor(CursorStyle::PointingHand)
                                            .hover(move |s| s.bg(hover_bg).text_color(fg))
                                            .child(if skill.enabled {
                                                "Enabled"
                                            } else {
                                                "Disabled"
                                            })
                                            .on_click(move |_, window, cx| {
                                                if let Some(cb) = &cb_t {
                                                    cb(&id_toggle, window, cx);
                                                }
                                            }),
                                    ),
                            ),
                    )
                    .when(is_selected, |col| {
                        let mut details = vec![format!("Path: {}", skill.path)];
                        if let Some(pid) = &skill.plugin_id {
                            details.push(format!("Plugin: {pid}"));
                        }
                        if let Some(lic) = &skill.license {
                            details.push(format!("License: {lic}"));
                        }
                        if let Some(compat) = &skill.compatibility {
                            details.push(format!("Compatibility: {compat}"));
                        }
                        if !skill.allowed_tools.is_empty() {
                            details
                                .push(format!("Allowed tools: {}", skill.allowed_tools.join(", ")));
                        }
                        col.child(
                            v_flex()
                                .pt_2()
                                .gap_1()
                                .border_t_1()
                                .border_color(border)
                                .children(details.into_iter().map(|line| {
                                    div()
                                        .typography(TypeRole::Metadata)
                                        .text_color(muted_fg)
                                        .child(line)
                                })),
                        )
                    })
            }))
    }
}
