//! Session checkpoints sub-view.

use super::InspectorViewPanel;
use gpui_kit::component::input::Input;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, CursorStyle, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, div, px,
};
use openagent_theme::TypeRole;
use openagent_theme::TypographyExt;

impl InspectorViewPanel {
    pub(super) fn render_checkpoints_view(&self, cx: &Context<Self>) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted;
        let muted_fg = cx.theme().muted_foreground;
        let primary = cx.theme().primary;
        let primary_fg = cx.theme().primary_foreground;
        let border = cx.theme().border;
        let hover_bg = cx.theme().list_hover;
        let on_create = self.on_create_checkpoint.clone();
        let on_restore = self.on_restore_checkpoint.clone();

        v_flex()
            .flex_1()
            .min_h_0()
            .p_3()
            .gap_3()
            .child(div().typography(TypeRole::Compact).text_color(muted_fg).child(
                "Snapshot transcript messages, plan state, and git HEAD for instant rollback.",
            ))
            .child(
                h_flex()
                    .gap_1p5()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .px_2p5()
                            .py_1()
                            .rounded(px(6.))
                            .border_1()
                            .border_color(border)
                            .child(Input::new(&self.checkpoint_label_input).appearance(false)),
                    )
                    .child(
                        div()
                            .id("inspector-checkpoint-save")
                            .px_3()
                            .py_1p5()
                            .rounded(px(6.))
                            .bg(primary)
                            .text_color(primary_fg)
                            .typography(TypeRole::Metadata)
                            .font_weight(FontWeight::MEDIUM)
                            .cursor(CursorStyle::PointingHand)
                            .child("Save")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let label = this
                                    .checkpoint_label_input
                                    .read(cx)
                                    .value()
                                    .trim()
                                    .to_owned();
                                let effective = if label.is_empty() {
                                    "Manual snapshot".to_owned()
                                } else {
                                    label
                                };
                                this.checkpoint_label_input.update(cx, |i, cx| {
                                    i.set_value("", window, cx);
                                });
                                if let Some(cb) = on_create.clone() {
                                    window.defer(cx, move |window, cx| {
                                        cb(&effective, window, cx);
                                    });
                                }
                            })),
                    ),
            )
            .child(
                v_flex()
                    .id("inspector-checkpoints-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .gap_2()
                    .when(self.checkpoints.is_empty(), |col| {
                        col.child(
                            div()
                                .typography(TypeRole::Compact)
                                .text_color(muted_fg)
                                .child("No checkpoints saved in this session yet."),
                        )
                    })
                    .children(self.checkpoints.iter().map(|cp| {
                        let cp_id = cp.id.as_str().to_owned();
                        let cb = on_restore.clone();
                        v_flex()
                            .p_2p5()
                            .gap_1p5()
                            .rounded(px(8.))
                            .border_1()
                            .border_color(border)
                            .bg(muted.opacity(0.45))
                            .child(
                                h_flex()
                                    .justify_between()
                                    .items_center()
                                    .child(
                                        div()
                                            .typography(TypeRole::Compact)
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(fg)
                                            .child(cp.label.clone()),
                                    )
                                    .when_some(cp.git_head.clone(), |r, sha| {
                                        r.child(
                                            div()
                                                .typography(TypeRole::Micro)
                                                .text_color(cx.theme().colors.info)
                                                .child(sha),
                                        )
                                    }),
                            )
                            .child(
                                h_flex()
                                    .justify_between()
                                    .items_center()
                                    .child(div().typography(TypeRole::Metadata).text_color(muted_fg).child(
                                        format!(
                                            "{} msg(s) · {} step(s)",
                                            cp.messages.len(),
                                            cp.plan.len()
                                        ),
                                    ))
                                    .child(
                                        div()
                                            .id(ElementId::from(format!("cp-restore-{cp_id}")))
                                            .px_2()
                                            .py_0p5()
                                            .rounded(px(5.))
                                            .border_1()
                                            .border_color(border)
                                            .typography(TypeRole::Metadata)
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(fg)
                                            .cursor(CursorStyle::PointingHand)
                                            .hover(move |s| s.bg(hover_bg))
                                            .child("Restore")
                                            .on_click(move |_, window, cx| {
                                                if let Some(handler) = &cb {
                                                    handler(&cp_id, window, cx);
                                                }
                                            }),
                                    ),
                            )
                    })),
            )
    }
}
