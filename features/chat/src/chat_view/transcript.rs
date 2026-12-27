//! Scrollable chat transcript container aligned on a shared reading spine,
//! with task plan rail and floating composer dock.

use super::ChatWorkspaceView;
use crate::tool_cards::render_plan_timeline;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};

impl ChatWorkspaceView {
    pub(super) fn render_transcript(&self, cx: &Context<Self>) -> impl IntoElement {
        let gutter = openagent_theme::tokens::COMPOSER_GUTTER;
        let total_messages = self.messages.len();
        v_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(
                v_flex()
                    .id("chat-transcript-scroll")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.transcript_scroll)
                    .child(
                        v_flex().w_full().items_center().px(gutter).py_6().child(
                            v_flex()
                                .w_full()
                                .max_w(px(self.current_column))
                                .gap_6()
                                .children(self.messages.iter().enumerate().map(|(idx, msg)| {
                                    self.render_message_row(msg, idx, total_messages, cx)
                                }))
                                .when_some(
                                    self.render_agents_working_strip(cx),
                                    gpui_kit::ParentElement::child,
                                ),
                        ),
                    ),
            )
            .when(!self.active_plan.is_empty(), |col| {
                let weak_plan = cx.entity().downgrade();
                col.child(
                    v_flex().w_full().items_center().px(gutter).pb_2().child(
                        div()
                            .w_full()
                            .max_w(px(self.current_column))
                            .child(render_plan_timeline(
                                &self.active_plan,
                                self.plan_collapsed,
                                cx,
                                move |_, cx| {
                                    if let Some(view) = weak_plan.upgrade() {
                                        view.update(cx, |this, cx| {
                                            this.plan_collapsed = !this.plan_collapsed;
                                            cx.notify();
                                        });
                                    }
                                },
                            )),
                    ),
                )
            })
            .child(
                v_flex()
                    .w_full()
                    .items_center()
                    .px(gutter)
                    .pb_4()
                    .pt_1()
                    .child(
                        div()
                            .w_full()
                            .max_w(px(self.current_column))
                            .child(self.render_composer(true, cx)),
                    ),
            )
    }
}
