//! Sidebar bottom run status card, profile link, settings switcher, and notifications bell.

use super::SidebarView;
use super::helpers::SidebarColors;
use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, CursorStyle, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use openagent_theme::TypeRole;
use openagent_theme::TypographyExt;
use openagent_theme::card_shadow;

impl SidebarView {
    pub(super) fn render_bottom_cards(
        &self,
        colors: SidebarColors,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let on_providers = self.on_open_providers.clone();
        let on_settings = self.on_open_settings.clone();
        let on_settings_bell = self.on_open_settings.clone();
        let on_select_session = self.on_select_session.clone();
        let (running, needs_you, first_active) = self.run_counts();
        let total_chats = self.sessions.iter().filter(|s| !s.archived).count();

        let (dot_color, headline, subtitle, action_label, has_active) = if running > 0 {
            let head = if needs_you > 0 {
                format!("{running} running · {needs_you} needs you")
            } else {
                format!("{running} running")
            };
            (
                colors.info,
                head,
                "Agents keep going while you work.".to_owned(),
                "Open runs",
                true,
            )
        } else if !self.provider_connected {
            (
                colors.warning,
                "Setup needed".to_owned(),
                "Add an LLM provider to start chatting.".to_owned(),
                "Add provider",
                false,
            )
        } else {
            (
                colors.success,
                format!("{total_chats} chats · Ready"),
                self.provider_label.to_string(),
                "Open settings",
                false,
            )
        };

        v_flex()
            .px_1()
            .pt_3()
            .gap_3()
            .when(!self.status_card_dismissed, |col| {
                col.child(
                    v_flex()
                        .w_full()
                        .p_3()
                        .gap_1()
                        .rounded(px(12.))
                        .border_1()
                        .border_color(colors.border)
                        .bg(colors.bg)
                        .shadow(card_shadow())
                        .child(
                            h_flex()
                                .justify_between()
                                .items_center()
                                .gap_2()
                                .child(
                                    h_flex()
                                        .gap_2()
                                        .items_center()
                                        .min_w_0()
                                        .child(
                                            div()
                                                .size(px(8.))
                                                .rounded_full()
                                                .flex_shrink_0()
                                                .bg(dot_color),
                                        )
                                        .child(
                                            div()
                                                .typography(TypeRole::ChatMessage)
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(colors.fg)
                                                .overflow_hidden()
                                                .text_ellipsis()
                                                .child(headline),
                                        ),
                                )
                                .child(
                                    div()
                                        .id("sidebar-status-dismiss")
                                        .cursor(CursorStyle::PointingHand)
                                        .text_color(colors.muted_fg)
                                        .hover(move |s| s.text_color(colors.fg))
                                        .child(Icon::new(IconName::X).size(px(13.)))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.status_card_dismissed = true;
                                            cx.notify();
                                        })),
                                ),
                        )
                        .child(
                            div()
                                .typography(TypeRole::Navigation)
                                .text_color(colors.muted_fg)
                                .overflow_hidden()
                                .text_ellipsis()
                                .child(subtitle),
                        )
                        .child(
                            h_flex()
                                .id("sidebar-status-action")
                                .pt_1()
                                .gap_0p5()
                                .items_center()
                                .cursor(CursorStyle::PointingHand)
                                .typography(TypeRole::Navigation)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(colors.fg)
                                .hover(move |s| s.text_color(colors.info))
                                .child(action_label)
                                .child(Icon::new(IconName::ChevronRight).size(px(13.)))
                                .on_click(move |_, window, cx| {
                                    if has_active {
                                        if let (Some(sid), Some(cb)) =
                                            (&first_active, &on_select_session)
                                        {
                                            cb(sid, window, cx);
                                            return;
                                        }
                                    }
                                    if let Some(cb) = &on_providers {
                                        cb(window, cx);
                                    }
                                }),
                        ),
                )
            })
            // Profile & notifications row matching Stitch
            .child(
                h_flex()
                    .w_full()
                    .px_1()
                    .justify_between()
                    .items_center()
                    .child(
                        h_flex()
                            .id("sidebar-settings")
                            .gap_2()
                            .items_center()
                            .min_w_0()
                            .flex_1()
                            .cursor(CursorStyle::PointingHand)
                            .rounded(px(8.))
                            .py_1()
                            .px_1()
                            .hover(move |s| s.bg(colors.active_bg))
                            .child(
                                div()
                                    .size(px(32.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .flex_shrink_0()
                                    .rounded_full()
                                    .bg(colors.active_bg)
                                    .typography(TypeRole::Navigation)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(colors.fg)
                                    .child("OA"),
                            )
                            .child(
                                v_flex()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .typography(TypeRole::ChatMessage)
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(colors.fg)
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .child("openagent"),
                                    )
                                    .child(
                                        div()
                                            .typography(TypeRole::Navigation)
                                            .text_color(colors.muted_fg)
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .child(if self.provider_connected {
                                                "Connected"
                                            } else {
                                                "Local workspace"
                                            }),
                                    ),
                            )
                            .on_click(move |_, window, cx| {
                                if let Some(cb) = &on_settings {
                                    cb(window, cx);
                                }
                            }),
                    )
                    .child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .flex_shrink_0()
                            .child(
                                div()
                                    .id("sidebar-settings-switch")
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .size(px(26.))
                                    .rounded(px(6.))
                                    .cursor(CursorStyle::PointingHand)
                                    .text_color(colors.muted_fg)
                                    .hover(move |s| s.bg(colors.active_bg).text_color(colors.fg))
                                    .child(Icon::new(IconName::ChevronsUpDown).size(px(14.)))
                                    .on_click(move |_, window, cx| {
                                        if let Some(cb) = &on_settings_bell {
                                            cb(window, cx);
                                        }
                                    }),
                            )
                            .child(
                                div()
                                    .id("sidebar-notifications")
                                    .relative()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .size(px(26.))
                                    .rounded(px(6.))
                                    .cursor(CursorStyle::PointingHand)
                                    .text_color(colors.muted_fg)
                                    .hover(move |s| s.bg(colors.active_bg).text_color(colors.fg))
                                    .child(Icon::new(IconName::Bell).size(px(15.)))
                                    .when(needs_you > 0, |el| {
                                        el.child(
                                            div()
                                                .absolute()
                                                .top(px(-2.))
                                                .right(px(-2.))
                                                .min_w(px(15.))
                                                .h(px(15.))
                                                .px_1()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .rounded_full()
                                                .bg(colors.danger)
                                                .typography(TypeRole::Micro)
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(colors.bg)
                                                .child(needs_you.to_string()),
                                        )
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.status_card_dismissed = false;
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
    }
}
