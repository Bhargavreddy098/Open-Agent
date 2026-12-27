//! Browser preview and side question sub-views.

use super::InspectorViewPanel;
use super::helpers::normalize_url;
use gpui_kit::assets::IconName;
use gpui_kit::component::input::Input;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, CursorStyle, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use openagent_theme::TypeRole;
use openagent_theme::TypographyExt;

impl InspectorViewPanel {
    pub(super) fn render_preview_view(&self, cx: &Context<Self>) -> impl IntoElement {
        let muted_fg = cx.theme().muted_foreground;
        let primary = cx.theme().primary;
        let primary_fg = cx.theme().primary_foreground;
        let border = cx.theme().border;

        v_flex()
            .flex_1()
            .p_4()
            .gap_3()
            .child(
                div()
                    .typography(TypeRole::Compact)
                    .text_color(muted_fg)
                    .child("Enter a URL to open it in your default browser."),
            )
            .child(
                div()
                    .px_3()
                    .py_1()
                    .rounded_full()
                    .border_1()
                    .border_color(border)
                    .child(Input::new(&self.browser_url_input).appearance(false)),
            )
            .child(
                h_flex().gap_2().child(
                    h_flex()
                        .id("inspector-browser-open")
                        .px_4()
                        .py_1p5()
                        .gap_1p5()
                        .items_center()
                        .rounded_full()
                        .bg(primary)
                        .text_color(primary_fg)
                        .typography(TypeRole::Compact)
                        .font_weight(FontWeight::MEDIUM)
                        .cursor(CursorStyle::PointingHand)
                        .child(Icon::new(IconName::ExternalLink).size(px(13.)))
                        .child("Open in browser")
                        .on_click(cx.listener(|this, _, _, cx| {
                            let raw = this.preview_url.to_string();
                            if !raw.trim().is_empty() {
                                let url = normalize_url(&raw);
                                this.preview_url = url.clone().into();
                                cx.open_url(&url);
                                this.browser_status =
                                    Some(format!("Opened {url} in your default browser."));
                                cx.notify();
                            }
                        })),
                ),
            )
            .when_some(self.browser_status.clone(), |col, msg| {
                col.child(
                    div()
                        .typography(TypeRole::Compact)
                        .text_color(muted_fg)
                        .child(msg),
                )
            })
    }

    pub(super) fn render_side_question_view(&self, cx: &Context<Self>) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted;
        let muted_fg = cx.theme().muted_foreground;
        let primary = cx.theme().primary;
        let primary_fg = cx.theme().primary_foreground;
        let border = cx.theme().border;

        v_flex()
            .flex_1()
            .min_h_0()
            .p_4()
            .gap_3()
            .child(
                div()
                    .typography(TypeRole::ChatMessage)
                    .text_color(muted_fg)
                    .child("Ask a quick side question without losing your place in the workspace."),
            )
            .child(
                div()
                    .px_3()
                    .py_1()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(border)
                    .child(Input::new(&self.side_question_input).appearance(false)),
            )
            .child(
                h_flex().justify_end().child(
                    h_flex()
                        .id("inspector-send-side-question")
                        .px_4()
                        .py_1p5()
                        .gap_1p5()
                        .items_center()
                        .rounded_full()
                        .bg(if self.side_question_draft.trim().is_empty() {
                            border
                        } else {
                            primary
                        })
                        .text_color(primary_fg)
                        .typography(TypeRole::ChatMessage)
                        .font_weight(FontWeight::MEDIUM)
                        .cursor(CursorStyle::PointingHand)
                        .child(Icon::new(IconName::ArrowUp).size(px(14.)))
                        .child("Ask")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.submit_side_question(window, cx);
                        })),
                ),
            )
            .when(!self.side_questions.is_empty(), |col| {
                col.child(
                    v_flex()
                        .id("inspector-side-history")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .gap_2()
                        .children(self.side_questions.iter().rev().map(|q| {
                            div()
                                .p_2p5()
                                .rounded(px(8.))
                                .bg(muted)
                                .typography(TypeRole::Compact)
                                .text_color(fg)
                                .child(q.clone())
                        })),
                )
            })
    }
}
