//! Sub-view header chrome and view dispatch.

use super::InspectorViewPanel;
use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, CursorStyle, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use openagent_protocol::InspectorView;
use openagent_theme::TypeRole;
use openagent_theme::TypographyExt;

impl InspectorViewPanel {
    pub(super) fn render_sub_view(&self, cx: &Context<Self>) -> impl IntoElement {
        let view = self.active_view;
        let show_review_toggle = matches!(view, InspectorView::Changes | InspectorView::Review);
        let show_file_toggle = matches!(view, InspectorView::Files | InspectorView::Editor);
        let fg = cx.theme().foreground;
        let muted_fg = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let active_bg = cx.theme().list_active;
        let hover_bg = cx.theme().list_hover;

        v_flex()
            .flex_1()
            .min_h_0()
            .child(
                h_flex()
                    .h(px(48.))
                    .px_3()
                    .justify_between()
                    .items_center()
                    .border_b_1()
                    .border_color(border)
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .id("inspector-back")
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .size(px(28.))
                                    .rounded_full()
                                    .cursor(CursorStyle::PointingHand)
                                    .text_color(fg)
                                    .hover(move |s| s.bg(hover_bg))
                                    .child(Icon::new(IconName::ArrowLeft).size(px(15.)))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.active_view = InspectorView::Overview;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .typography(TypeRole::BodyLarge)
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(fg)
                                    .child(view.title()),
                            ),
                    )
                    .when(show_review_toggle, |row| {
                        row.child(
                            h_flex()
                                .gap_1()
                                .child(
                                    div()
                                        .id("inspector-toggle-diff")
                                        .px_2p5()
                                        .py_1()
                                        .rounded_full()
                                        .typography(TypeRole::Compact)
                                        .font_weight(FontWeight::MEDIUM)
                                        .cursor(CursorStyle::PointingHand)
                                        .when(view == InspectorView::Changes, |el| {
                                            el.bg(active_bg).text_color(fg)
                                        })
                                        .when(view != InspectorView::Changes, |el| {
                                            el.text_color(muted_fg).hover(move |s| s.bg(hover_bg))
                                        })
                                        .child("Diff")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.set_view(InspectorView::Changes, cx);
                                        })),
                                )
                                .child(
                                    div()
                                        .id("inspector-toggle-summary")
                                        .px_2p5()
                                        .py_1()
                                        .rounded_full()
                                        .typography(TypeRole::Compact)
                                        .font_weight(FontWeight::MEDIUM)
                                        .cursor(CursorStyle::PointingHand)
                                        .when(view == InspectorView::Review, |el| {
                                            el.bg(active_bg).text_color(fg)
                                        })
                                        .when(view != InspectorView::Review, |el| {
                                            el.text_color(muted_fg).hover(move |s| s.bg(hover_bg))
                                        })
                                        .child("Summary")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.set_view(InspectorView::Review, cx);
                                        })),
                                ),
                        )
                    })
                    .when(show_file_toggle, |row| {
                        row.child(
                            h_flex()
                                .gap_1()
                                .child(
                                    div()
                                        .id("inspector-toggle-files")
                                        .px_2p5()
                                        .py_1()
                                        .rounded_full()
                                        .typography(TypeRole::Compact)
                                        .font_weight(FontWeight::MEDIUM)
                                        .cursor(CursorStyle::PointingHand)
                                        .when(view == InspectorView::Files, |el| {
                                            el.bg(active_bg).text_color(fg)
                                        })
                                        .when(view != InspectorView::Files, |el| {
                                            el.text_color(muted_fg).hover(move |s| s.bg(hover_bg))
                                        })
                                        .child("Files")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.set_view(InspectorView::Files, cx);
                                        })),
                                )
                                .child(
                                    div()
                                        .id("inspector-toggle-editor")
                                        .px_2p5()
                                        .py_1()
                                        .rounded_full()
                                        .typography(TypeRole::Compact)
                                        .font_weight(FontWeight::MEDIUM)
                                        .cursor(CursorStyle::PointingHand)
                                        .when(view == InspectorView::Editor, |el| {
                                            el.bg(active_bg).text_color(fg)
                                        })
                                        .when(view != InspectorView::Editor, |el| {
                                            el.text_color(muted_fg).hover(move |s| s.bg(hover_bg))
                                        })
                                        .child("Editor")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.set_view(InspectorView::Editor, cx);
                                        })),
                                ),
                        )
                    }),
            )
            .child(self.render_sub_view_body(view, cx))
    }

    pub(super) fn render_sub_view_body(
        &self,
        view: InspectorView,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        match view {
            InspectorView::Files => self.render_files_view(cx).into_any_element(),
            InspectorView::Editor => self.render_editor_view(cx).into_any_element(),
            InspectorView::Changes | InspectorView::Review => {
                self.render_changes_view(view, cx).into_any_element()
            }
            InspectorView::Terminal => self.render_terminal_view(cx).into_any_element(),
            InspectorView::Worktrees => self.render_worktrees_view(cx).into_any_element(),
            InspectorView::Checkpoints => self.render_checkpoints_view(cx).into_any_element(),
            InspectorView::Automations => self.render_automations_view(cx).into_any_element(),
            InspectorView::Preview => self.render_preview_view(cx).into_any_element(),
            InspectorView::SideQuestion | _ => {
                self.render_side_question_view(cx).into_any_element()
            }
        }
    }
}
