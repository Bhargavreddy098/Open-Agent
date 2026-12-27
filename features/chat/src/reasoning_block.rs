//! Quiet collapsible reasoning disclosure row with subtle spinner,
//! vertical hairline guide rail, scrollable body, and optional stop button.
//! Redesigned for compactness with smooth motion and reduced-motion support.

use gpui_kit::assets::IconName;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, ElementId, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    RenderOnce, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use openagent_theme::TypeRole;
use openagent_theme::TypographyExt;
use openagent_theme::tokens::ICON_XS;
use openagent_theme::{MotionDuration, motion_div, motion_fade_up};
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

/// Collapsible reasoning disclosure displaying model thought traces with optional abort button.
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
        let muted_fg = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let hover_bg = cx.theme().list_hover;
        let danger = cx.theme().colors.danger;

        let is_thinking = matches!(self.status, ReasoningStatus::Thinking);
        let is_failed = matches!(self.status, ReasoningStatus::Failed);
        let show_body = self.expanded || is_thinking;
        let headline = self.status.headline(self.seconds);
        let on_toggle = self.on_toggle;
        let on_stop = self.on_stop;
        let hdr_id = ElementId::from(format!("reason-hdr-{}", self.id));
        let body_id = format!("reason-body-{}", self.id);
        let body_scroll_id = ElementId::from(format!("reason-scroll-{}", self.id));
        let stop_id = ElementId::from(format!("reason-stop-{}", self.id));
        let rail_color = if is_failed {
            danger.opacity(0.4)
        } else if is_thinking {
            muted_fg.opacity(0.35)
        } else {
            border
        };
        let label_color = if is_failed { danger } else { muted_fg };
        let icon_size = px(ICON_XS.as_f32() - 1.0);

        let header = h_flex()
            .id(hdr_id)
            .w_full()
            .py_0p5()
            .gap_1()
            .items_center()
            .justify_between()
            .rounded(px(6.))
            .hover(move |s| s.bg(hover_bg.opacity(0.6)))
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .items_center()
                    .when(is_thinking, |row| {
                        row.child(
                            Spinner::new()
                                .icon(Icon::new(IconName::LoaderCircle).size(icon_size))
                                .color(muted_fg),
                        )
                    })
                    .child(
                        div()
                            .typography(TypeRole::Compact)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(label_color)
                            .child(headline),
                    )
                    .child(
                        Icon::new(if show_body {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        })
                        .size(icon_size)
                        .text_color(muted_fg.opacity(0.7)),
                    ),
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
                        .rounded(px(6.))
                        .border_1()
                        .border_color(border)
                        .bg(cx.theme().background)
                        .items_center()
                        .typography(TypeRole::Metadata)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(fg)
                        .hover(move |s| {
                            s.bg(danger.opacity(0.1))
                                .border_color(danger.opacity(0.4))
                                .text_color(danger)
                        })
                        .child(Icon::new(IconName::SquareStop).size(px(ICON_XS.as_f32() - 2.5)))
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
            });

        v_flex()
            .w_full()
            .gap_1()
            .child(
                motion_div(format!("reason-hdr-{}", self.id))
                    .tier(MotionDuration::Component)
                    .child(header),
            )
            .when(show_body, |col| {
                col.child(motion_fade_up(
                    body_id,
                    0,
                    div().w_full().pl_1().child(
                        div()
                            .id(body_scroll_id)
                            .w_full()
                            .max_h(px(200.))
                            .overflow_y_scroll()
                            .pl_2()
                            .pr_1()
                            .py_0p5()
                            .border_l_2()
                            .border_color(rail_color)
                            .typography(TypeRole::Compact)
                            .line_height(px(17.))
                            .text_color(muted_fg)
                            .child(self.reasoning),
                    ),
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
