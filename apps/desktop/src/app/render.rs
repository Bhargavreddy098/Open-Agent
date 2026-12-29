//! Top-level `Render` implementation for `OpenAgentShell`.

use super::{
    ActiveScreen, CloseOverlay, NewSession, OpenAgentShell, ToggleInspector, TogglePalette,
    ToggleSettings, ToggleSidebar,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, CursorStyle, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use openagent_theme::TypeRole;
use openagent_theme::TypographyExt;
use openagent_theme::card_shadow;

impl Render for OpenAgentShell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let has_messages = !self.active_messages.is_empty();
        let active_session_title = self
            .active_session_id
            .as_ref()
            .and_then(|id| self.store.data().sessions.iter().find(|s| &s.id == id))
            .map_or_else(|| "New chat".to_owned(), |s| s.title.clone());

        let weak = cx.entity().downgrade();
        let notice_banner = self.store_notice.clone();
        let weak_dismiss_notice = weak;
        let border = cx.theme().border;
        let fg = cx.theme().foreground;
        let bg = cx.theme().background;
        let sidebar_bg = cx.theme().sidebar;
        let show_status = self.store.data().settings.show_status_bar
            && self.screen == ActiveScreen::Workspace
            && (has_messages || self.run_coord.execution_state.is_active());

        v_flex()
            .relative()
            .size_full()
            .bg(sidebar_bg)
            .text_color(fg)
            .on_action(cx.listener(|this, _: &TogglePalette, window, cx| {
                if this.palette_open {
                    this.palette_open = false;
                    cx.notify();
                } else {
                    this.open_palette(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &CloseOverlay, _, cx| {
                if this.palette_open {
                    this.palette_open = false;
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| {
                this.sidebar_open = !this.sidebar_open;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToggleInspector, _, cx| {
                this.inspector_open = !this.inspector_open;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToggleSettings, _, cx| {
                this.screen = match this.screen {
                    ActiveScreen::Workspace => ActiveScreen::Settings,
                    ActiveScreen::Settings => ActiveScreen::Workspace,
                };
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &NewSession, _, cx| {
                this.create_new_session(cx);
            }))
            .when_some(notice_banner, |col, (text, is_error)| {
                let accent = if is_error {
                    cx.theme().colors.danger
                } else {
                    cx.theme().colors.warning
                };
                let bg = accent.opacity(0.12);
                let border = accent.opacity(0.45);
                let fg = cx.theme().foreground;
                let hover = cx.theme().list_hover;
                col.child(
                    h_flex()
                        .id("store-notice-banner")
                        .w_full()
                        .px_3()
                        .py_1p5()
                        .gap_2()
                        .items_center()
                        .bg(bg)
                        .border_b_1()
                        .border_color(border)
                        .typography(TypeRole::Compact)
                        .text_color(fg)
                        .child(
                            Icon::new(if is_error {
                                IconName::CircleX
                            } else {
                                IconName::ShieldAlert
                            })
                            .size(px(13.))
                            .text_color(accent),
                        )
                        .child(div().flex_1().min_w_0().child(text))
                        .child(
                            h_flex()
                                .id("store-notice-dismiss")
                                .px_1()
                                .py_0p5()
                                .rounded(px(4.))
                                .cursor(CursorStyle::PointingHand)
                                .hover(move |s| s.bg(hover))
                                .child(Icon::new(IconName::X).size(px(12.)))
                                .on_click(move |_, _, cx| {
                                    if let Some(shell) = weak_dismiss_notice.upgrade() {
                                        shell.update(cx, |this, cx| {
                                            this.store_notice = None;
                                            cx.notify();
                                        });
                                    }
                                }),
                        ),
                )
            })
            .child(match self.screen {
                ActiveScreen::Settings => self.settings_view.clone().into_any_element(),
                ActiveScreen::Workspace => h_flex()
                    .items_stretch()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .p_3()
                    .gap_3()
                    .when(self.sidebar_open, |row| row.child(self.sidebar.clone()))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .h_full()
                            .rounded(px(12.))
                            .border_1()
                            .border_color(border)
                            .bg(bg)
                            .shadow(card_shadow())
                            .overflow_hidden()
                            .child(self.render_canvas_header(
                                window,
                                has_messages,
                                active_session_title,
                                cx,
                            ))
                            .child(
                                h_flex()
                                    .items_stretch()
                                    .flex_1()
                                    .min_h_0()
                                    .w_full()
                                    .child(self.chat.clone()),
                            ),
                    )
                    .when(self.inspector_open, |row| row.child(self.inspector.clone()))
                    .into_any_element(),
            })
            .when(show_status, |col| col.child(self.render_status_bar(cx)))
            .when(self.palette_open, |col| col.child(self.palette.clone()))
    }
}
