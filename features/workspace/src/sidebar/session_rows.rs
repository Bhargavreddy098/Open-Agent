//! Session list rows, inline rename flow, delete confirmation, and hover actions.

use super::SidebarView;
use super::helpers::{SidebarColors, SimpleCallback, action_icon_btn, format_relative_time};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::Input;
use gpui_kit::component::{Icon, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, CursorStyle, ElementId, Focusable as _, FontWeight, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement as _, StatefulInteractiveElement as _, Styled as _,
    Window, div, px,
};
use openagent_protocol::{Session, SessionId};
use openagent_theme::TypeRole;
use openagent_theme::TypographyExt;
use openagent_theme::{motion_slide_x, pulse_dot};
use std::rc::Rc;

impl SidebarView {
    pub(super) fn start_rename_session(
        &mut self,
        id: &SessionId,
        current_title: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.confirm_delete_session = None;
        self.renaming_session = Some(id.clone());
        current_title.clone_into(&mut self.rename_original_title);
        self.rename_input.update(cx, |input, cx| {
            input.set_value(current_title, window, cx);
        });
        let handle = self.rename_input.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
        cx.notify();
    }

    pub(super) fn commit_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sid) = self.renaming_session.take() else {
            return;
        };
        let original = std::mem::take(&mut self.rename_original_title);
        let value = self.rename_input.read(cx).value().to_string();
        let trimmed = value.trim();
        if !trimmed.is_empty() && trimmed != original {
            if let Some(cb) = self.on_rename_session.clone() {
                cb(&sid, trimmed, window, cx);
            }
        }
        cx.notify();
    }

    pub(super) fn cancel_rename(&mut self, cx: &mut Context<Self>) {
        if self.renaming_session.is_some() {
            self.renaming_session = None;
            self.rename_original_title.clear();
            cx.notify();
        }
    }

    fn render_rename_row(
        &self,
        session: &Session,
        colors: SidebarColors,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let commit_cb: SimpleCallback = Rc::new({
            let view = cx.entity().downgrade();
            move |window, cx| {
                if let Some(entity) = view.upgrade() {
                    entity.update(cx, |this, cx| {
                        this.commit_rename(window, cx);
                    });
                }
            }
        });
        let cancel_cb: SimpleCallback = Rc::new({
            let view = cx.entity().downgrade();
            move |_, cx| {
                if let Some(entity) = view.upgrade() {
                    entity.update(cx, |this, cx| {
                        this.cancel_rename(cx);
                    });
                }
            }
        });

        h_flex()
            .id(ElementId::from(format!(
                "session-rename-row-{}",
                session.id.as_str()
            )))
            .w_full()
            .px_2()
            .py_1()
            .gap_1()
            .items_center()
            .rounded(px(6.))
            .bg(colors.active_bg)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .px_1p5()
                    .py_0p5()
                    .rounded(px(4.))
                    .bg(colors.bg)
                    .border_1()
                    .border_color(colors.border)
                    .child(Input::new(&self.rename_input).appearance(false)),
            )
            .child(action_icon_btn(
                ElementId::from(format!("session-rename-save-{}", session.id.as_str())),
                IconName::Check,
                colors.muted_fg,
                colors.fg,
                colors.hover_bg,
                commit_cb,
            ))
            .child(action_icon_btn(
                ElementId::from(format!("session-rename-cancel-{}", session.id.as_str())),
                IconName::X,
                colors.muted_fg,
                colors.fg,
                colors.hover_bg,
                cancel_cb,
            ))
            .on_click(|_, _, cx| {
                cx.stop_propagation();
            })
    }

    fn render_delete_confirm_row(
        &self,
        session: &Session,
        colors: SidebarColors,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let sid = session.id.clone();
        let on_delete = self.on_delete_session.clone();
        let confirm_view = cx.entity().downgrade();
        let cancel_view = cx.entity().downgrade();

        h_flex()
            .id(ElementId::from(format!(
                "session-delete-confirm-row-{}",
                session.id.as_str()
            )))
            .w_full()
            .px_2()
            .py_1p5()
            .gap_1p5()
            .items_center()
            .rounded(px(6.))
            .bg(colors.active_bg)
            .border_1()
            .border_color(colors.danger)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .typography(TypeRole::Navigation)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(colors.danger)
                    .overflow_hidden()
                    .text_ellipsis()
                    .child("Delete chat?"),
            )
            .child(
                div()
                    .id(ElementId::from(format!(
                        "session-delete-confirm-{}",
                        session.id.as_str()
                    )))
                    .px_2()
                    .py_0p5()
                    .rounded(px(4.))
                    .border_1()
                    .border_color(colors.danger)
                    .typography(TypeRole::Metadata)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(colors.danger)
                    .cursor(CursorStyle::PointingHand)
                    .hover(move |s| s.bg(colors.hover_bg))
                    .child("Delete")
                    .on_mouse_down(MouseButton::Left, |_, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                    })
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        if let Some(entity) = confirm_view.upgrade() {
                            entity.update(cx, |this, cx| {
                                this.confirm_delete_session = None;
                                cx.notify();
                            });
                        }
                        if let Some(handler) = &on_delete {
                            handler(&sid, window, cx);
                        }
                    }),
            )
            .child(
                div()
                    .id(ElementId::from(format!(
                        "session-delete-cancel-{}",
                        session.id.as_str()
                    )))
                    .px_2()
                    .py_0p5()
                    .rounded(px(4.))
                    .border_1()
                    .border_color(colors.border)
                    .typography(TypeRole::Metadata)
                    .text_color(colors.muted_fg)
                    .cursor(CursorStyle::PointingHand)
                    .hover(move |s| s.bg(colors.hover_bg).text_color(colors.fg))
                    .child("Cancel")
                    .on_mouse_down(MouseButton::Left, |_, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                    })
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        if let Some(entity) = cancel_view.upgrade() {
                            entity.update(cx, |this, cx| {
                                this.confirm_delete_session = None;
                                cx.notify();
                            });
                        }
                    }),
            )
            .on_click(|_, _, cx| {
                cx.stop_propagation();
            })
    }

    fn render_session_actions(
        &self,
        session: &Session,
        colors: SidebarColors,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let sid_rename = session.id.clone();
        let title_rename = session.title.clone();
        let rename_view = cx.entity().downgrade();
        let on_rename_btn: SimpleCallback = Rc::new(move |window, cx| {
            if let Some(entity) = rename_view.upgrade() {
                entity.update(cx, |this, cx| {
                    this.start_rename_session(&sid_rename, &title_rename, window, cx);
                });
            }
        });

        let sid_pin = session.id.clone();
        let on_pin = self.on_toggle_pin_session.clone();
        let on_pin_btn: SimpleCallback = Rc::new(move |window, cx| {
            if let Some(handler) = &on_pin {
                handler(&sid_pin, window, cx);
            }
        });

        let sid_archive = session.id.clone();
        let on_archive = self.on_toggle_archive_session.clone();
        let on_archive_btn: SimpleCallback = Rc::new(move |window, cx| {
            if let Some(handler) = &on_archive {
                handler(&sid_archive, window, cx);
            }
        });

        let sid_delete = session.id.clone();
        let delete_view = cx.entity().downgrade();
        let on_delete_btn: SimpleCallback = Rc::new(move |_, cx| {
            if let Some(entity) = delete_view.upgrade() {
                entity.update(cx, |this, cx| {
                    this.renaming_session = None;
                    this.rename_original_title.clear();
                    this.confirm_delete_session = Some(sid_delete.clone());
                    cx.notify();
                });
            }
        });

        let pin_icon = if session.pinned {
            IconName::PinOff
        } else {
            IconName::Pin
        };
        let archive_icon = if session.archived {
            IconName::ArchiveRestore
        } else {
            IconName::Archive
        };

        h_flex()
            .gap_0p5()
            .items_center()
            .flex_shrink_0()
            .child(action_icon_btn(
                ElementId::from(format!("session-rename-{}", session.id.as_str())),
                IconName::Pencil,
                colors.muted_fg,
                colors.fg,
                colors.hover_bg,
                on_rename_btn,
            ))
            .child(action_icon_btn(
                ElementId::from(format!("session-pin-{}", session.id.as_str())),
                pin_icon,
                if session.pinned {
                    colors.fg
                } else {
                    colors.muted_fg
                },
                colors.fg,
                colors.hover_bg,
                on_pin_btn,
            ))
            .child(action_icon_btn(
                ElementId::from(format!("session-archive-{}", session.id.as_str())),
                archive_icon,
                colors.muted_fg,
                colors.fg,
                colors.hover_bg,
                on_archive_btn,
            ))
            .child(action_icon_btn(
                ElementId::from(format!("session-delete-{}", session.id.as_str())),
                IconName::Trash,
                colors.muted_fg,
                colors.danger,
                colors.hover_bg,
                on_delete_btn,
            ))
    }

    pub(super) fn render_chat_item(
        &self,
        session: &Session,
        indented: bool,
        now_ms: u64,
        colors: SidebarColors,
        cx: &Context<Self>,
    ) -> gpui_kit::AnyElement {
        if self.renaming_session.as_ref() == Some(&session.id) {
            return self
                .render_rename_row(session, colors, cx)
                .into_any_element();
        }
        if self.confirm_delete_session.as_ref() == Some(&session.id) {
            return self
                .render_delete_confirm_row(session, colors, cx)
                .into_any_element();
        }

        let sid = session.id.clone();
        let sid_hover = session.id.clone();
        let active = self.active_session.as_ref() == Some(&session.id);
        let hovered = self.hovered_session.as_ref() == Some(&session.id);
        let is_live = session.last_state.is_active();
        let time_label = format_relative_time(session.updated_at, now_ms);
        let cb = self.on_select_session.clone();
        let hover_view = cx.entity().downgrade();
        let actions = hovered.then(|| self.render_session_actions(session, colors, cx));

        motion_slide_x(
            format!("session-reveal-{}", session.id.as_str()),
            -6.0,
            0,
            h_flex()
                .id(ElementId::from(format!(
                    "session-row-{}",
                    session.id.as_str()
                )))
                .w_full()
                .h(px(30.))
                .px_2()
                .gap_2()
                .items_center()
                .rounded(px(8.))
                .cursor(CursorStyle::PointingHand)
                .when(active, |r| r.bg(colors.active_bg).text_color(colors.fg))
                .when(!active, |r| r.text_color(colors.fg))
                .hover(move |s| s.bg(colors.active_bg))
                .on_hover(move |is_hovered, _, cx| {
                    if let Some(entity) = hover_view.upgrade() {
                        entity.update(cx, |this, cx| {
                            if *is_hovered {
                                this.hovered_session = Some(sid_hover.clone());
                                cx.notify();
                            } else if this.hovered_session.as_ref() == Some(&sid_hover) {
                                this.hovered_session = None;
                                cx.notify();
                            }
                        });
                    }
                })
                .when((active || is_live) && !indented, |r| {
                    let dot_id = ElementId::from(format!("session-live-{}", sid.as_str()));
                    let dot_color = if is_live { colors.info } else { colors.primary };
                    r.child(pulse_dot(dot_id, dot_color, 6., is_live))
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .typography(TypeRole::ChatMessage)
                        .font_weight(if active {
                            FontWeight::MEDIUM
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(colors.fg)
                        .overflow_hidden()
                        .text_ellipsis()
                        .child(session.title.clone()),
                )
                .when(!hovered && !indented, |r| {
                    r.child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .flex_shrink_0()
                            .typography(TypeRole::Navigation)
                            .text_color(colors.muted_fg)
                            .child(time_label)
                            .when(session.pinned, |row| {
                                row.child(Icon::new(IconName::Pin).size(px(11.)))
                            }),
                    )
                })
                .when_some(actions, gpui_kit::ParentElement::child)
                .on_click(move |_, window, cx| {
                    if let Some(handler) = &cb {
                        handler(&sid, window, cx);
                    }
                }),
        )
        .into_any_element()
    }
}
