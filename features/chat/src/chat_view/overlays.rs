//! Attachment chips, unified model picker popover, approval card slot,
//! and inline agents-working activity strip.

use super::ChatWorkspaceView;
use crate::approval_card::{ApprovalCard, ApprovalCardState};
use crate::composer::format_bytes;
use crate::model_picker::{ModelPicker, ModelSelection};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::Input;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::{
    Context, ElementId, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};
use openagent_protocol::PermissionDecision;
use openagent_theme::TypeRole;
use openagent_theme::TypographyExt;
use openagent_theme::{elevated_shadow, file_icon_for, pulse_dot, well_header_surface};
use std::time::Instant;

impl ChatWorkspaceView {
    pub(super) fn render_attachment_chips(&self, cx: &Context<Self>) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted;
        let muted_fg = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let danger = cx.theme().colors.danger;
        let mono = cx.theme().mono_font_family.clone();

        h_flex()
            .flex_wrap()
            .gap_1p5()
            .px_3p5()
            .pt_3()
            .children(self.attached_files.iter().map(|att| {
                let remove_path = att.path().clone();
                let size_label = format_bytes(att.size_bytes());
                let (icon, tone) = file_icon_for(&att.path().display().to_string());
                h_flex()
                    .id(ElementId::from(format!(
                        "att-chip-{}",
                        att.path().display()
                    )))
                    .gap_1p5()
                    .items_center()
                    .pl_2()
                    .pr_1p5()
                    .py_1()
                    .rounded(px(7.))
                    .border_1()
                    .border_color(border)
                    .bg(muted.opacity(0.65))
                    .typography(TypeRole::Compact)
                    .text_color(fg)
                    .child(Icon::new(icon).size(px(13.)).text_color(tone.color(cx)))
                    .child(
                        div()
                            .max_w(px(168.))
                            .overflow_hidden()
                            .text_ellipsis()
                            .font_weight(FontWeight::MEDIUM)
                            .child(att.name().clone()),
                    )
                    .child(
                        div()
                            .font_family(mono.clone())
                            .typography(TypeRole::ToolOutput)
                            .text_color(muted_fg)
                            .child(size_label),
                    )
                    .child(
                        div()
                            .id(ElementId::from(format!(
                                "att-remove-{}",
                                att.path().display()
                            )))
                            .p_0p5()
                            .rounded(px(4.))
                            .text_color(muted_fg)
                            .hover(move |s| s.text_color(danger).bg(danger.opacity(0.1)))
                            .child(Icon::new(IconName::X).size(px(11.5)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.attached_files.retain(|f| f.path() != &remove_path);
                                cx.notify();
                            })),
                    )
            }))
    }

    pub(super) fn render_model_picker_popover(&self, cx: &Context<Self>) -> impl IntoElement {
        let muted_fg = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let popover_bg = cx.theme().popover;
        let header_bg = well_header_surface(cx);

        let on_select = self.on_select_model.clone();
        let on_select_target = self.on_select_model_target.clone();
        let on_providers = self.on_open_providers.clone();
        let weak_pick = cx.entity().downgrade();
        let weak_target = cx.entity().downgrade();
        let weak_fav = cx.entity().downgrade();
        let selected = if self.model_label.as_ref() == "Select model"
            || self.model_label.as_ref() == "Auto"
            || self.model_label.as_ref().is_empty()
        {
            ModelSelection::Auto
        } else {
            ModelSelection::Model(self.model_label.to_string())
        };
        let favorites = self.model_picker.favorites().clone();
        let mut picker_view = ModelPicker::new(
            self.available_models.clone(),
            selected,
            self.model_picker.clone(),
        )
        .favorites(favorites)
        .now(Instant::now())
        .on_choose(move |sel, window, cx| {
            if let Some(view) = weak_pick.upgrade() {
                view.update(cx, |this, cx| {
                    this.model_picker.close();
                    this.model_label = sel.label();
                    this.model_search_input.update(cx, |inp, cx| {
                        inp.set_value("", window, cx);
                    });
                    cx.notify();
                });
            }
            if let (Some(mid), Some(handler)) = (sel.model_id(), on_select.clone()) {
                let mid = mid.to_owned();
                window.defer(cx, move |window, cx| {
                    handler(&mid, window, cx);
                });
            }
        })
        .on_toggle_favorite(move |mid, _, cx| {
            if let Some(view) = weak_fav.upgrade() {
                view.update(cx, |this, cx| {
                    this.model_picker.toggle_favorite(mid);
                    cx.notify();
                });
            }
        });
        if let Some(handler) = on_select_target {
            picker_view = picker_view.on_choose_target(move |pid, mid, window, cx| {
                let (pid, mid) = (pid.to_owned(), mid.to_owned());
                if let Some(view) = weak_target.upgrade() {
                    view.update(cx, |this, cx| {
                        this.model_picker.close();
                        this.model_label = mid.clone().into();
                        this.model_search_input.update(cx, |inp, cx| {
                            inp.set_value("", window, cx);
                        });
                        cx.notify();
                    });
                }
                let cb = handler.clone();
                window.defer(cx, move |window, cx| {
                    cb(&pid, &mid, window, cx);
                });
            });
        }
        if let Some(cb) = on_providers {
            picker_view = picker_view.on_open_providers(move |w, cx| cb(w, cx));
        }

        // Single unified popover frame containing search header and scrollable model rows
        v_flex()
            .w_full()
            .rounded(px(12.))
            .border_1()
            .border_color(border)
            .bg(popover_bg)
            .shadow(elevated_shadow(cx))
            .overflow_hidden()
            .child(
                h_flex()
                    .px_3()
                    .py_2()
                    .gap_2()
                    .items_center()
                    .bg(header_bg)
                    .border_b_1()
                    .border_color(border)
                    .child(
                        Icon::new(IconName::Search)
                            .size(px(13.5))
                            .text_color(muted_fg),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&self.model_search_input).appearance(false)),
                    )
                    .child(
                        div()
                            .id("model-picker-close")
                            .p_0p5()
                            .rounded(px(5.))
                            .text_color(muted_fg)
                            .hover(move |s| s.text_color(cx.theme().foreground))
                            .child(Icon::new(IconName::X).size(px(13.)))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.model_picker.close();
                                this.model_search_input.update(cx, |inp, cx| {
                                    inp.set_value("", window, cx);
                                });
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .id("model-picker-body-scroll")
                    .w_full()
                    .max_h(px(280.))
                    .overflow_y_scroll()
                    .child(picker_view.render_popover_body(cx)),
            )
    }

    pub(super) fn render_approval_card(
        &self,
        card_state: ApprovalCardState,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let on_resolve = self.on_resolve_permission.clone();
        let weak_card = cx.entity().downgrade();
        let weak_hover = cx.entity().downgrade();
        ApprovalCard::new(card_state, Instant::now())
            .on_hover_change(move |hovered, _, cx| {
                if let Some(view) = weak_hover.upgrade() {
                    view.update(cx, |this, cx| {
                        if let Some(state) = this.approval_card.as_mut() {
                            state.set_hovered(hovered, Instant::now());
                            cx.notify();
                        }
                    });
                }
            })
            .on_decide(move |decision, window, cx| {
                if let Some(view) = weak_card.upgrade() {
                    view.update(cx, |this, cx| {
                        if let Some(state) = this.approval_card.as_mut() {
                            state.resolve(decision, Instant::now());
                        }
                        cx.notify();
                    });
                }
                if let Some(cb) = &on_resolve {
                    cb(PermissionDecision::from(decision), window, cx);
                }
            })
    }

    pub(super) fn render_agents_working_strip(
        &self,
        cx: &Context<Self>,
    ) -> Option<impl IntoElement> {
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted;
        let muted_fg = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let info = cx.theme().colors.info;

        // Only surface actively running subagents here. Individual tool calls
        // already render as inline cards inside their owning assistant message,
        // so mirroring completed tools from earlier turns produces stale noise.
        let chips: Vec<(IconName, SharedString)> = self
            .subagents
            .iter()
            .filter(|(_, _, running)| *running)
            .map(|(role, _, _)| (IconName::Bot, role.clone()))
            .collect();

        if chips.is_empty() {
            return None;
        }

        Some(
            h_flex()
                .w_full()
                .flex_wrap()
                .gap_2()
                .items_center()
                .child(
                    h_flex()
                        .gap_1p5()
                        .items_center()
                        .typography(TypeRole::Compact)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(muted_fg)
                        .child(pulse_dot("agents-strip-dot", info, 5.5, true))
                        .child(if chips.len() == 1 {
                            "Agent running"
                        } else {
                            "Agents running"
                        }),
                )
                .children(chips.into_iter().map(|(icon, name)| {
                    h_flex()
                        .px_2()
                        .py_0p5()
                        .gap_1p5()
                        .items_center()
                        .rounded(px(6.))
                        .border_1()
                        .border_color(border)
                        .bg(muted.opacity(0.55))
                        .typography(TypeRole::Compact)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(fg)
                        .child(Icon::new(icon).size(px(11.5)).text_color(muted_fg))
                        .child(name)
                })),
        )
    }
}
