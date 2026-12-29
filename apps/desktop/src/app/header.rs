//! Canvas header with breadcrumb navigation, theme/settings toggles, and window controls.

use super::{ActiveScreen, OpenAgentShell};
use gpui_kit::assets::IconName;
use gpui_kit::base::InteractiveElementExt as _;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, CursorStyle, FontWeight, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use openagent_protocol::ThemeAppearance;
use openagent_theme::TypeRole;
use openagent_theme::TypographyExt;
use openagent_theme::{apply_appearance, is_dark};

impl OpenAgentShell {
    pub(super) fn render_canvas_header(
        &self,
        window: &Window,
        has_messages: bool,
        active_session_title: String,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let dark = is_dark(cx);
        let is_maximized = window.is_maximized();
        let weak = cx.entity().downgrade();
        let weak_sidebar_reopen = weak.clone();
        let weak_home = weak.clone();
        let weak_theme = weak.clone();
        let weak_settings = weak.clone();
        let weak_inspector_canvas = weak.clone();
        let weak_close = weak;
        let status_fg = cx.theme().muted_foreground;
        let status_hover = cx.theme().list_hover;
        let active_bg = cx.theme().list_active;
        let border = cx.theme().border;
        let fg = cx.theme().foreground;
        let bg = cx.theme().background;
        let inspector_open = self.inspector_open;
        let theme_icon = if dark { IconName::Sun } else { IconName::Moon };

        // Breadcrumb header (Conversation) or slim frameless header (Home)
        h_flex()
            .w_full()
            .h(if has_messages { px(46.) } else { px(40.) })
            .px_4()
            .gap_2()
            .items_center()
            .flex_shrink_0()
            .when(has_messages, |bar| bar.border_b_1().border_color(border))
            .when(!self.sidebar_open, |bar| {
                bar.child(
                    div()
                        .id("canvas-reopen-sidebar")
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(28.))
                        .rounded(px(8.))
                        .cursor(CursorStyle::PointingHand)
                        .text_color(status_fg)
                        .hover(move |s| s.bg(status_hover).text_color(fg))
                        .child(Icon::new(IconName::PanelLeft).size(px(15.)))
                        .on_mouse_down(MouseButton::Left, |_, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                        })
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            if let Some(shell) = weak_sidebar_reopen.upgrade() {
                                shell.update(cx, |this, cx| {
                                    this.sidebar_open = true;
                                    cx.notify();
                                });
                            }
                        }),
                )
            })
            .when(has_messages, |bar| {
                bar.child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .min_w_0()
                        .child(
                            Icon::new(IconName::Pencil)
                                .size(px(14.))
                                .text_color(status_fg)
                                .flex_shrink_0(),
                        )
                        .child(
                            div()
                                .id("canvas-breadcrumb-home")
                                .typography(TypeRole::ChatMessage)
                                .text_color(status_fg)
                                .cursor(CursorStyle::PointingHand)
                                .hover(move |s| s.text_color(fg))
                                .child("Home")
                                .on_mouse_down(MouseButton::Left, |_, window, cx| {
                                    window.prevent_default();
                                    cx.stop_propagation();
                                })
                                .on_click(move |_, _, cx| {
                                    cx.stop_propagation();
                                    if let Some(shell) = weak_home.upgrade() {
                                        shell.update(cx, |this, cx| {
                                            this.create_new_session(cx);
                                        });
                                    }
                                }),
                        )
                        .child(
                            div()
                                .typography(TypeRole::ChatMessage)
                                .text_color(status_fg)
                                .child("/"),
                        )
                        .child(
                            div()
                                .typography(TypeRole::ChatMessage)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(fg)
                                .max_w(px(320.))
                                .overflow_hidden()
                                .text_ellipsis()
                                .child(active_session_title),
                        ),
                )
            })
            .child(
                div()
                    .id("canvas-drag-spacer")
                    .flex_1()
                    .h_full()
                    .on_mouse_down(MouseButton::Left, |_, window, _| {
                        window.start_window_move();
                    })
                    .on_double_click(|_, window, _| {
                        window.zoom_window();
                    }),
            )
            .child(
                div()
                    .id("canvas-toggle-theme")
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(28.))
                    .rounded(px(8.))
                    .cursor(CursorStyle::PointingHand)
                    .text_color(status_fg)
                    .hover(move |s| s.bg(status_hover).text_color(fg))
                    .child(Icon::new(theme_icon).size(px(14.5)))
                    .on_mouse_down(MouseButton::Left, |_, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                    })
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        let next = if is_dark(cx) {
                            ThemeAppearance::Light
                        } else {
                            ThemeAppearance::Dark
                        };
                        apply_appearance(next, cx);
                        if let Some(shell) = weak_theme.upgrade() {
                            shell.update(cx, |this, cx| {
                                this.store.data_mut().settings.theme = next;
                                this.save_store(cx);
                                cx.notify();
                            });
                        }
                    }),
            )
            .child(
                div()
                    .id("canvas-open-settings")
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(28.))
                    .rounded(px(8.))
                    .cursor(CursorStyle::PointingHand)
                    .text_color(status_fg)
                    .hover(move |s| s.bg(status_hover).text_color(fg))
                    .child(Icon::new(IconName::Settings).size(px(14.5)))
                    .on_mouse_down(MouseButton::Left, |_, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                    })
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        if let Some(shell) = weak_settings.upgrade() {
                            shell.update(cx, |this, cx| {
                                this.screen = ActiveScreen::Settings;
                                cx.notify();
                            });
                        }
                    }),
            )
            .child(
                div()
                    .id("canvas-toggle-inspector")
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(28.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(border)
                    .cursor(CursorStyle::PointingHand)
                    .text_color(if inspector_open { fg } else { status_fg })
                    .bg(if inspector_open { status_hover } else { bg })
                    .hover(move |s| s.bg(active_bg).text_color(fg))
                    .child(Icon::new(IconName::PanelRight).size(px(14.5)))
                    .on_mouse_down(MouseButton::Left, |_, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                    })
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        if let Some(shell) = weak_inspector_canvas.upgrade() {
                            shell.update(cx, |this, cx| {
                                this.inspector_open = !this.inspector_open;
                                cx.notify();
                            });
                        }
                    }),
            )
            .child(
                h_flex()
                    .ml_1()
                    .pl_1p5()
                    .gap_0p5()
                    .items_center()
                    .border_l_1()
                    .border_color(border)
                    .child(
                        div()
                            .id("canvas-win-minimize")
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(24.))
                            .rounded(px(6.))
                            .cursor(CursorStyle::PointingHand)
                            .text_color(status_fg.opacity(0.65))
                            .hover(move |s| s.bg(status_hover).text_color(fg))
                            .child(Icon::new(IconName::Minus).size(px(12.5)))
                            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                                window.prevent_default();
                                cx.stop_propagation();
                            })
                            .on_click(|_, window, cx| {
                                cx.stop_propagation();
                                window.minimize_window();
                            }),
                    )
                    .child(
                        div()
                            .id("canvas-win-maximize")
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(24.))
                            .rounded(px(6.))
                            .cursor(CursorStyle::PointingHand)
                            .text_color(status_fg.opacity(0.65))
                            .hover(move |s| s.bg(status_hover).text_color(fg))
                            .child(
                                Icon::new(if is_maximized {
                                    IconName::Copy
                                } else {
                                    IconName::Square
                                })
                                .size(px(11.)),
                            )
                            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                                window.prevent_default();
                                cx.stop_propagation();
                            })
                            .on_click(|_, window, cx| {
                                cx.stop_propagation();
                                window.zoom_window();
                            }),
                    )
                    .child(
                        div()
                            .id("canvas-win-close")
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(24.))
                            .rounded(px(6.))
                            .cursor(CursorStyle::PointingHand)
                            .text_color(status_fg.opacity(0.65))
                            .hover(move |s| s.bg(active_bg).text_color(fg))
                            .child(Icon::new(IconName::X).size(px(12.5)))
                            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                                window.prevent_default();
                                cx.stop_propagation();
                            })
                            .on_click(move |_, window, cx| {
                                cx.stop_propagation();
                                if let Some(shell) = weak_close.upgrade() {
                                    shell.update(cx, |this, _cx| {
                                        this.ordered_shutdown();
                                    });
                                }
                                window.remove_window();
                            }),
                    ),
            )
    }
}
