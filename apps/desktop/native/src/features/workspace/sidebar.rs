//! Application sidebar: navigation, conversation status, and the Settings and
//! Shortcuts entries.

use super::{SettingsPage, WorkspaceView};
use gpui_kit::component::{
    ActiveTheme as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    sidebar::{Sidebar, SidebarMenu, SidebarToggleButton},
    v_flex,
};
use gpui_kit::prelude::*;
use gpui_kit::{Context, FontWeight, IntoElement, TestSupportExt as _, div};

use crate::features::providers;

impl WorkspaceView {
    pub(super) fn render_sidebar(&self, narrow: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let compact = narrow || self.sidebar_collapsed;
        let theme = cx.theme();
        let count = self.message_count(cx);
        let title = self
            .chat
            .read(cx)
            .session()
            .messages()
            .first()
            .map(|message| {
                message
                    .content
                    .lines()
                    .next()
                    .unwrap_or_default()
                    .chars()
                    .take(36)
                    .collect::<String>()
            })
            .filter(|title| !title.is_empty())
            .unwrap_or_else(|| "Chat".to_owned());
        let nav = |id: &'static str, icon: gpui_kit::assets::IconName, label: &'static str| {
            Button::new(id)
                .icon(icon)
                .ghost()
                .accessibility_label(label)
                .when(compact, |button| button.tooltip(label))
                .when(!compact, |button| {
                    button
                        .w_full()
                        .child(div().flex_1().truncate().child(label))
                })
        };
        Sidebar::<SidebarMenu>::new("workspace-sidebar")
            .w(gpui_kit::rems(if compact { 4.0 } else { 14.5 }))
            .bg(theme.muted.opacity(0.42))
            .header(
                v_flex()
                    .w_full()
                    .gap_4()
                    .items_center()
                    .child(
                        h_flex()
                            .w_full()
                            .h_9()
                            .gap_2()
                            .justify_center()
                            .when(!compact || narrow, |row| {
                                row.child(providers::render_openagent_mark(cx))
                            })
                            .when(!compact, |row| {
                                row.px_2().child(
                                    div()
                                        .flex_1()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child("OpenAgent"),
                                )
                            })
                            .when(!narrow, |row| {
                                row.child(
                                    SidebarToggleButton::new()
                                        .collapsed(compact)
                                        .accessibility_label(if compact {
                                            "Expand sidebar"
                                        } else {
                                            "Collapse sidebar"
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.sidebar_collapsed = !this.sidebar_collapsed;
                                            cx.notify();
                                        })),
                                )
                            }),
                    )
                    .child(
                        nav(
                            "new-chat",
                            gpui_kit::assets::IconName::SquarePen,
                            "New chat",
                        )
                        .primary()
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.chat.update(cx, |chat, cx| {
                                chat.new_chat(cx);
                                chat.clear_draft(window, cx);
                                chat.focus_composer(window, cx);
                            });
                        })),
                    )
                    .child(
                        v_flex()
                            .id("status")
                            .role(gpui_kit::Role::Status)
                            .test_support()
                            .aria_label(if count == 0 {
                                "No messages yet".into()
                            } else {
                                format!("{count} message(s) sent")
                            })
                            .w_full()
                            .px_2()
                            .gap_2()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .when(!compact && count > 0, |column| {
                                column.child("Current conversation")
                            }),
                    )
                    .child(
                        Button::new("nav-chat")
                            .icon(gpui_kit::assets::IconName::MessageSquare)
                            .ghost()
                            .accessibility_label("Chat")
                            .when(compact, |button| button.tooltip("Chat"))
                            .when(!compact, |button| {
                                button
                                    .w_full()
                                    .child(div().flex_1().truncate().child(title))
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.chat
                                    .update(cx, |chat, cx| chat.focus_composer(window, cx))
                            })),
                    ),
            )
            .footer(
                v_flex()
                    .w_full()
                    .items_center()
                    .gap_1()
                    .child(
                        nav(
                            "nav-shortcuts",
                            gpui_kit::assets::IconName::Keyboard,
                            "Shortcuts",
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_settings(SettingsPage::Shortcuts, window, cx)
                        })),
                    )
                    .child(
                        nav(
                            "nav-settings",
                            gpui_kit::assets::IconName::Settings,
                            "Settings",
                        )
                        .track_focus(&self.settings_nav_focus)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_settings(SettingsPage::General, window, cx)
                        })),
                    ),
            )
    }
}
