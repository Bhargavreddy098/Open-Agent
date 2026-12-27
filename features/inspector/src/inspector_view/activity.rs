use super::InspectorViewPanel;
use super::helpers::task_label;
use gpui_kit::assets::IconName;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, CursorStyle, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use openagent_protocol::ToolStatus;
use openagent_theme::TypeRole;
use openagent_theme::TypographyExt;
use openagent_theme::{format_duration_ms, pulse_dot};

impl InspectorViewPanel {
    pub(super) fn render_subagents_section(&self, cx: &Context<Self>) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted;
        let muted_fg = cx.theme().muted_foreground;
        let hover_bg = cx.theme().list_hover;

        v_flex()
            .gap_2()
            .child(
                h_flex()
                    .gap_2()
                    .px_1()
                    .items_center()
                    .child(
                        div()
                            .typography(TypeRole::Compact)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(muted_fg)
                            .child("Subagents"),
                    )
                    .child(Self::render_count_pill(self.subagents.len(), cx)),
            )
            .when(self.subagents.is_empty(), |col| {
                col.child(
                    div()
                        .px_1()
                        .typography(TypeRole::Compact)
                        .text_color(muted_fg)
                        .child("No active subagents"),
                )
            })
            .children(self.subagents.iter().map(|entry| {
                let running = entry.is_running();
                let dot_color = if running {
                    cx.theme().colors.info
                } else {
                    cx.theme().colors.success
                };
                let initial = entry
                    .title()
                    .chars()
                    .next()
                    .map_or('A', |c| c.to_ascii_uppercase())
                    .to_string();
                h_flex()
                    .px_1()
                    .py_1()
                    .gap_2p5()
                    .items_center()
                    .rounded(px(8.))
                    .hover(move |s| s.bg(hover_bg))
                    .child(
                        div()
                            .size(px(28.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .flex_shrink_0()
                            .rounded(px(8.))
                            .bg(muted)
                            .typography(TypeRole::Compact)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(fg)
                            .child(if running {
                                Spinner::new()
                                    .icon(Icon::new(IconName::LoaderCircle))
                                    .color(dot_color)
                                    .into_any_element()
                            } else {
                                div().child(initial).into_any_element()
                            }),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .typography(TypeRole::ChatMessage)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(fg)
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .child(entry.title().clone()),
                            )
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .items_center()
                                    .child(pulse_dot(
                                        format!("sub-dot-{}", entry.id()),
                                        dot_color,
                                        6.,
                                        running,
                                    ))
                                    .child(
                                        div()
                                            .typography(TypeRole::Compact)
                                            .text_color(muted_fg)
                                            .child(if running { "Running" } else { "Completed" }),
                                    ),
                            ),
                    )
            }))
    }

    pub(super) fn render_background_tasks_section(&self, cx: &Context<Self>) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted;
        let muted_fg = cx.theme().muted_foreground;
        let hover_bg = cx.theme().list_hover;
        let visible_tasks = if self.show_all_tasks {
            &self.background_tasks[..]
        } else {
            let end = self.background_tasks.len().min(4);
            &self.background_tasks[..end]
        };

        v_flex()
            .gap_2()
            .child(
                h_flex()
                    .gap_2()
                    .px_1()
                    .items_center()
                    .child(
                        div()
                            .typography(TypeRole::Compact)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(muted_fg)
                            .child("Background Tasks"),
                    )
                    .child(Self::render_count_pill(self.background_tasks.len(), cx)),
            )
            .when(self.background_tasks.is_empty(), |col| {
                col.child(
                    div()
                        .px_1()
                        .typography(TypeRole::Compact)
                        .text_color(muted_fg)
                        .child("No background tasks yet"),
                )
            })
            .children(visible_tasks.iter().map(|task| {
                let running = matches!(task.status, ToolStatus::Running);
                let icon = match task.status {
                    ToolStatus::Running => IconName::LoaderCircle,
                    ToolStatus::Error | ToolStatus::Denied | ToolStatus::Cancelled => {
                        IconName::CircleX
                    }
                    ToolStatus::Completed | ToolStatus::PendingApproval | _ => {
                        IconName::SquareTerminal
                    }
                };
                let icon_color = openagent_theme::tool_status_color(task.status, cx);
                let label = task_label(task);
                h_flex()
                    .px_1()
                    .py_1()
                    .gap_2p5()
                    .items_center()
                    .rounded(px(8.))
                    .hover(move |s| s.bg(hover_bg))
                    .child(
                        div()
                            .size(px(28.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .flex_shrink_0()
                            .rounded(px(8.))
                            .bg(muted)
                            .child(if running {
                                Spinner::new()
                                    .icon(Icon::new(icon))
                                    .color(icon_color)
                                    .into_any_element()
                            } else {
                                Icon::new(icon)
                                    .size(px(13.5))
                                    .text_color(icon_color)
                                    .into_any_element()
                            }),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .typography(TypeRole::ChatMessage)
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(fg)
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .child(label),
                            )
                            .child(
                                div()
                                    .typography(TypeRole::Compact)
                                    .text_color(muted_fg)
                                    .child(
                                        task.duration_ms
                                            .map_or_else(|| task.name.clone(), format_duration_ms),
                                    ),
                            ),
                    )
            }))
            .when(self.background_tasks.len() > 4, |col| {
                col.child(
                    div()
                        .id("inspector-toggle-all-tasks")
                        .px_1()
                        .py_1()
                        .typography(TypeRole::Compact)
                        .text_color(muted_fg)
                        .cursor(CursorStyle::PointingHand)
                        .hover(move |s| s.text_color(fg))
                        .child(if self.show_all_tasks {
                            "Show less"
                        } else {
                            "See all"
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.show_all_tasks = !this.show_all_tasks;
                            cx.notify();
                        })),
                )
            })
    }
}
