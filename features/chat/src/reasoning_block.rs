//! Collapsible reasoning/thought block with active shimmer state, duration
//! counter, and optional stop action.

use gpui_kit::assets::IconName;
use gpui_kit::component::shimmer::ShimmerText;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, CursorStyle, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, RenderOnce, SharedString, StatefulInteractiveElement as _, Styled as _,
    Window, div, px,
};
use openagent_theme::fade_reveal;
use std::rc::Rc;

/// Lifecycle state displayed by a [`ReasoningBlock`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ReasoningStatus {
    /// Actively generating reasoning tokens.
    Thinking,
    /// Reasoning finished cleanly.
    #[default]
    Completed,
    /// Reasoning was aborted by the user.
    Stopped,
    /// Reasoning terminated with an error.
    Failed,
}

impl ReasoningStatus {
    /// Parses a status label such as `"thinking"`, `"completed"`, `"stopped"`, or `"failed"`.
    pub fn from_label(label: &str) -> Self {
        match label.trim().to_ascii_lowercase().as_str() {
            "thinking" | "running" | "active" => Self::Thinking,
            "stopped" | "aborted" | "cancelled" | "canceled" => Self::Stopped,
            "failed" | "error" => Self::Failed,
            _ => Self::Completed,
        }
    }

    /// Formats the concise header text incorporating optional elapsed seconds.
    pub fn headline(self, seconds: Option<u64>) -> String {
        match (self, seconds) {
            (Self::Thinking, Some(s)) => format!("Thinking… {s}s"),
            (Self::Thinking, None) => "Thinking…".to_owned(),
            (Self::Completed, Some(s)) => format!("Thought for {s}s"),
            (Self::Completed, None) => "Thought process".to_owned(),
            (Self::Stopped, Some(s)) => format!("Stopped after {s}s"),
            (Self::Stopped, None) => "Thinking stopped".to_owned(),
            (Self::Failed, Some(s)) => format!("Thought failed ({s}s)"),
            (Self::Failed, None) => "Thought failed".to_owned(),
        }
    }
}

type VoidCallback = Rc<dyn Fn(&mut Window, &mut App)>;

/// Collapsible reasoning panel displaying model thought traces with optional abort button.
#[derive(IntoElement)]
pub struct ReasoningBlock {
    id: ElementId,
    reasoning: SharedString,
    status: ReasoningStatus,
    seconds: Option<u64>,
    expanded: bool,
    on_toggle: Option<VoidCallback>,
    on_stop: Option<VoidCallback>,
}

impl ReasoningBlock {
    /// Creates a new reasoning block with the given thought text and id.
    pub fn new(id: impl Into<ElementId>, reasoning: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            reasoning: reasoning.into(),
            status: ReasoningStatus::Completed,
            seconds: None,
            expanded: false,
            on_toggle: None,
            on_stop: None,
        }
    }

    /// Sets the lifecycle [`ReasoningStatus`].
    #[must_use]
    pub fn status(mut self, status: ReasoningStatus) -> Self {
        self.status = status;
        self
    }

    /// Sets the lifecycle status from a string label (e.g. `"thinking"`).
    #[must_use]
    pub fn status_name(mut self, label: &str) -> Self {
        self.status = ReasoningStatus::from_label(label);
        self
    }

    /// Sets the elapsed reasoning duration in whole seconds.
    #[must_use]
    pub fn seconds(mut self, seconds: Option<u64>) -> Self {
        self.seconds = seconds;
        self
    }

    /// Controls whether the reasoning body is expanded.
    #[must_use]
    pub fn expanded(mut self, expanded: bool) -> Self {
        self.expanded = expanded;
        self
    }

    /// Registers a toggle callback invoked when the header is clicked.
    #[must_use]
    pub fn on_toggle(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_toggle = Some(Rc::new(handler));
        self
    }

    /// Registers a stop callback shown while status is [`ReasoningStatus::Thinking`].
    #[must_use]
    pub fn on_stop(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_stop = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for ReasoningBlock {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted;
        let muted_fg = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let hover_bg = cx.theme().list_hover;
        let danger = cx.theme().colors.danger;
        let info = cx.theme().colors.info;

        let is_thinking = matches!(self.status, ReasoningStatus::Thinking);
        let is_failed = matches!(self.status, ReasoningStatus::Failed);
        let show_body = self.expanded || is_thinking;
        let headline = self.status.headline(self.seconds);
        let on_toggle = self.on_toggle;
        let on_stop = self.on_stop;
        let hdr_id = ElementId::from(format!("reason-hdr-{}", self.id));
        let body_id = format!("reason-body-{}", self.id);
        let shimmer_id = format!("think-shim-{}", self.id);
        let stop_id = ElementId::from(format!("reason-stop-{}", self.id));

        v_flex()
            .w_full()
            .rounded(px(8.))
            .border_1()
            .border_color(if is_failed {
                danger.opacity(0.35)
            } else if is_thinking {
                info.opacity(0.35)
            } else {
                border
            })
            .bg(muted.opacity(0.55))
            .overflow_hidden()
            .child(
                h_flex()
                    .id(hdr_id)
                    .w_full()
                    .px_2p5()
                    .py_1p5()
                    .gap_1p5()
                    .items_center()
                    .justify_between()
                    .cursor(CursorStyle::PointingHand)
                    .hover(move |s| s.bg(hover_bg))
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_1p5()
                            .items_center()
                            .child(
                                Icon::new(if show_body {
                                    IconName::ChevronDown
                                } else {
                                    IconName::ChevronRight
                                })
                                .size(px(11.))
                                .text_color(muted_fg),
                            )
                            .child(Icon::new(IconName::BrainCircuit).size(px(12.5)).text_color(
                                if is_thinking {
                                    info
                                } else if is_failed {
                                    danger
                                } else {
                                    muted_fg
                                },
                            ))
                            .child(if is_thinking {
                                ShimmerText::new(headline)
                                    .id(shimmer_id)
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(info)
                                    .into_any_element()
                            } else {
                                div()
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if is_failed { danger } else { muted_fg })
                                    .child(headline)
                                    .into_any_element()
                            }),
                    )
                    .when(is_thinking && on_stop.is_some(), |row| {
                        let stop_cb = on_stop.clone();
                        row.child(
                            h_flex()
                                .id(stop_id)
                                .flex_shrink_0()
                                .gap_1()
                                .px_1p5()
                                .py_0p5()
                                .rounded(px(4.))
                                .border_1()
                                .border_color(border)
                                .bg(cx.theme().background)
                                .items_center()
                                .text_size(px(10.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(fg)
                                .cursor(CursorStyle::PointingHand)
                                .hover(move |s| {
                                    s.bg(danger.opacity(0.1))
                                        .border_color(danger.opacity(0.4))
                                        .text_color(danger)
                                })
                                .child(Icon::new(IconName::SquareStop).size(px(10.5)))
                                .child("Stop")
                                .on_click(move |_, window, cx| {
                                    cx.stop_propagation();
                                    if let Some(cb) = &stop_cb {
                                        cb(window, cx);
                                    }
                                }),
                        )
                    })
                    .on_click(move |_, window, cx| {
                        if let Some(cb) = &on_toggle {
                            cb(window, cx);
                        }
                    }),
            )
            .when(show_body, |col| {
                col.child(fade_reveal(
                    body_id,
                    div()
                        .w_full()
                        .px_3()
                        .pb_2p5()
                        .pt_1p5()
                        .border_t_1()
                        .border_color(border)
                        .text_size(px(12.))
                        .text_color(muted_fg)
                        .child(self.reasoning),
                ))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_headlines_for_each_status() {
        assert_eq!(
            ReasoningStatus::from_label("thinking").headline(Some(7)),
            "Thinking… 7s"
        );
        assert_eq!(
            ReasoningStatus::Completed.headline(Some(12)),
            "Thought for 12s"
        );
        assert_eq!(
            ReasoningStatus::Stopped.headline(Some(3)),
            "Stopped after 3s"
        );
        assert_eq!(ReasoningStatus::Failed.headline(None), "Thought failed");
    }
}
