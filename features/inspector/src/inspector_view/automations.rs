//! Workspace automations sub-view.

use super::InspectorViewPanel;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    Context, CursorStyle, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, div, px,
};
use openagent_protocol::AutomationKind;
use openagent_theme::TypeRole;
use openagent_theme::TypographyExt;

impl InspectorViewPanel {
    pub(super) fn render_automations_view(&self, cx: &Context<Self>) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted;
        let muted_fg = cx.theme().muted_foreground;
        let primary = cx.theme().primary;
        let primary_fg = cx.theme().primary_foreground;
        let border = cx.theme().border;
        let on_run = self.on_run_automation.clone();

        v_flex()
            .flex_1()
            .min_h_0()
            .p_3()
            .gap_3()
            .child(div().typography(TypeRole::Compact).text_color(muted_fg).child(
                "One-click workspace automations for verification, review, and repeated prompts.",
            ))
            .child(
                v_flex()
                    .id("inspector-automations-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .gap_2()
                    .children(self.automations.iter().map(|task| {
                        let tid = task.id.as_str().to_owned();
                        let cb = on_run.clone();
                        let kind_label = match task.kind {
                            AutomationKind::Command => "CMD",
                            AutomationKind::Prompt => "PROMPT",
                            _ => "TASK",
                        };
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
                                        h_flex()
                                            .gap_1p5()
                                            .items_center()
                                            .child(
                                                div()
                                                    .px_1p5()
                                                    .py_0p5()
                                                    .rounded(px(4.))
                                                    .bg(muted)
                                                    .typography(TypeRole::Micro)
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(muted_fg)
                                                    .child(kind_label),
                                            )
                                            .child(
                                                div()
                                                    .typography(TypeRole::Compact)
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(fg)
                                                    .child(task.name.clone()),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id(ElementId::from(format!("auto-run-{tid}")))
                                            .px_2p5()
                                            .py_0p5()
                                            .rounded(px(5.))
                                            .bg(primary)
                                            .text_color(primary_fg)
                                            .typography(TypeRole::Metadata)
                                            .font_weight(FontWeight::MEDIUM)
                                            .cursor(CursorStyle::PointingHand)
                                            .child("Run")
                                            .on_click(move |_, window, cx| {
                                                if let Some(handler) = &cb {
                                                    handler(&tid, window, cx);
                                                }
                                            }),
                                    ),
                            )
                            .child(
                                div()
                                    .typography(TypeRole::Metadata)
                                    .text_color(muted_fg)
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .child(task.payload.clone()),
                            )
                    })),
            )
    }
}
