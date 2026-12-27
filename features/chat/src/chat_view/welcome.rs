//! Welcome screen with coding-focused starter cards and keyboard shortcut hints.

use super::{ChatWorkspaceView, SendCallback};
use gpui_kit::assets::IconName;
use gpui_kit::component::kbd::Kbd;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, ElementId, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use openagent_theme::TypeRole;
use openagent_theme::TypographyExt;
use openagent_theme::{
    MotionDuration, composer_surface, motion_div, motion_fade_up, openagent_mark,
};

const STARTER_CARDS: &[(IconName, &str, &str, &str)] = &[
    (
        IconName::BookOpen,
        "Explain codebase",
        "Map architecture, entry points, and data flow",
        "Map out the architecture, main entry points, and key data flows in this workspace.",
    ),
    (
        IconName::CircleAlert,
        "Find & fix bugs",
        "Inspect failing tests or errors and fix root cause",
        "Inspect the codebase for failing tests, warnings, or bugs, explain the root cause, and propose a minimal fix.",
    ),
    (
        IconName::FileDiff,
        "Review changes",
        "Summarize git diff, risks, and missing coverage",
        "Review the current git diff, highlight any bugs or risks, and note missing test coverage.",
    ),
    (
        IconName::FileCheck,
        "Write tests",
        "Add focused unit and integration test cases",
        "Suggest and write focused unit and integration tests for the most recent or critical changes.",
    ),
];

pub(super) fn is_workspace_selected(label: &str) -> bool {
    !matches!(label.trim(), "" | "No folder selected" | "Open folder")
}

impl ChatWorkspaceView {
    fn render_starter_grid(on_send: Option<&SendCallback>, cx: &Context<Self>) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted_fg = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let strong_border = cx.theme().colors.ring;
        let card_bg = composer_surface(cx);
        let hover_bg = cx.theme().list_hover;

        v_flex()
            .w_full()
            .gap_2p5()
            .children(STARTER_CARDS.chunks(2).map(|pair| {
                h_flex().w_full().gap_2p5().children(pair.iter().map(
                    |(icon, title, subtitle, prompt)| {
                        let cb = on_send.cloned();
                        let text = (*prompt).to_owned();
                        h_flex()
                            .id(ElementId::from(format!("quick-prompt-{title}")))
                            .flex_1()
                            .min_w_0()
                            .px_3p5()
                            .py_2p5()
                            .gap_3()
                            .items_center()
                            .rounded(px(10.))
                            .border_1()
                            .border_color(border)
                            .bg(card_bg)
                            .hover(move |s| s.bg(hover_bg).border_color(strong_border))
                            .active(|s| s.opacity(0.85))
                            .child(
                                div()
                                    .size(px(30.))
                                    .flex()
                                    .flex_shrink_0()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(7.))
                                    .bg(cx.theme().muted)
                                    .text_color(muted_fg)
                                    .child(Icon::new(*icon).size(px(14.5))),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap_0p5()
                                    .child(
                                        div()
                                            .typography(TypeRole::ChatMessage)
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(fg)
                                            .child(*title),
                                    )
                                    .child(
                                        div()
                                            .typography(TypeRole::Compact)
                                            .text_color(muted_fg)
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .child(*subtitle),
                                    ),
                            )
                            .on_click(move |_, window, cx| {
                                if let Some(handler) = &cb {
                                    handler(&text, window, cx);
                                }
                            })
                    },
                ))
            }))
    }

    pub(super) fn render_welcome(&self, cx: &Context<Self>) -> impl IntoElement {
        let on_send = self.on_send.clone();
        let fg = cx.theme().foreground;
        let muted_fg = cx.theme().muted_foreground;
        let has_folder = is_workspace_selected(self.workspace_label.as_ref());
        let subtitle = if has_folder {
            format!("Working in {}", self.workspace_label)
        } else {
            "Select a project folder or ask a question to get started.".to_owned()
        };

        v_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .items_center()
            .justify_center()
            .gap_5()
            .px(openagent_theme::tokens::COMPOSER_GUTTER)
            .pb_10()
            .child(motion_fade_up(
                "welcome-title",
                0,
                v_flex()
                    .items_center()
                    .gap_2()
                    .child(openagent_mark(px(28.), fg))
                    .child(
                        div()
                            .typography(TypeRole::Heading)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(fg)
                            .text_center()
                            .child("What are we building?"),
                    )
                    .child(
                        div()
                            .typography(TypeRole::ChatMessage)
                            .text_color(muted_fg)
                            .text_center()
                            .child(subtitle),
                    ),
            ))
            .when(!self.provider_configured, |col| {
                col.child(
                    div().w_full().max_w(px(self.current_column)).child(
                        motion_div("welcome-provider-banner")
                            .w_full()
                            .initial_opacity(0.0)
                            .initial_y(10.0)
                            .tier(MotionDuration::Panel)
                            .stagger(1)
                            .child(self.render_onboarding_banner(cx)),
                    ),
                )
            })
            .child(
                div().w_full().max_w(px(self.current_column)).child(
                    motion_div("welcome-composer")
                        .w_full()
                        .initial_opacity(0.0)
                        .initial_y(12.0)
                        .tier(MotionDuration::Panel)
                        .stagger(1)
                        .child(self.render_composer(false, cx)),
                ),
            )
            .child(
                div().w_full().max_w(px(self.current_column)).child(
                    motion_div("welcome-starters")
                        .w_full()
                        .initial_opacity(0.0)
                        .initial_y(10.0)
                        .tier(MotionDuration::Panel)
                        .stagger(2)
                        .child(Self::render_starter_grid(on_send.as_ref(), cx)),
                ),
            )
            .child(motion_fade_up(
                "welcome-hints",
                3,
                h_flex()
                    .pt_1()
                    .gap_4()
                    .items_center()
                    .typography(TypeRole::Compact)
                    .text_color(muted_fg)
                    .child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .child(Kbd::label("Enter"))
                            .child("Send"),
                    )
                    .child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .child(Kbd::label("Shift+Enter"))
                            .child("New line"),
                    ),
            ))
    }
}
