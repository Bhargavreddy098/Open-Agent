//! Floating prompt composer, compact status/context strip, toolbar controls,
//! and home workspace tray.

use super::ChatWorkspaceView;
use super::welcome::is_workspace_selected;
use crate::composer_bar::AgentModeToolbar;
use gpui_kit::assets::IconName;
use gpui_kit::component::input::Textarea;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use openagent_theme::TypeRole;
use openagent_theme::TypographyExt;
use openagent_theme::{
    ElapsedTimer, VerbCycler, VerbPack, composer_surface, connect_app_badges, elevated_shadow,
    tokens::{
        COMPOSER_MAX_HEIGHT, COMPOSER_MIN_HEIGHT, COMPOSER_PAD_BOTTOM, COMPOSER_PAD_LEFT,
        COMPOSER_PAD_RIGHT, COMPOSER_PAD_TOP, COMPOSER_RADIUS,
    },
    well_header_surface,
};
use std::time::Instant;

impl ChatWorkspaceView {
    pub(super) fn render_composer(
        &self,
        show_footer: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let on_stop = self.on_stop.clone();
        let on_attach = self.on_attach_files.clone();
        let on_folder = self.on_open_folder.clone();
        let on_folder_inline = self.on_open_folder.clone();
        let on_integrations = self.on_open_integrations.clone();
        let on_permission_mode_change = self.on_permission_mode_change.clone();
        let on_effort_change = self.on_effort_change.clone();
        let can_send =
            !self.draft_text.trim().is_empty() || !self.attached_files.is_empty() || self.streaming;
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted;
        let muted_fg = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let ring = cx.theme().colors.ring;
        let surface = composer_surface(cx);
        let tray_bg = well_header_surface(cx);
        let info = cx.theme().colors.info;
        let hover_bg = cx.theme().list_hover;
        let primary = cx.theme().primary;
        let primary_fg = cx.theme().primary_foreground;
        let primary_hover = cx.theme().primary_hover;
        let card_border = if self.composer_focused { ring } else { border };
        let send_bg = if self.streaming {
            cx.theme().colors.danger
        } else if can_send {
            primary
        } else {
            muted
        };
        let submit_icon_color = if can_send { primary_fg } else { muted_fg };
        let picker_open = self.model_picker.is_open();
        let prompt_max_h = COMPOSER_MAX_HEIGHT - COMPOSER_PAD_TOP - COMPOSER_PAD_BOTTOM;
        let entity_id = cx.entity_id();
        let show_status_strip = show_footer
            || self.execution_state.is_active()
            || !self.active_skill_names.is_empty()
            || self.write_lease_owner.is_some();
        let has_folder = is_workspace_selected(self.workspace_label.as_ref());
        let folder_label = if has_folder {
            self.workspace_label.clone()
        } else {
            SharedString::from("Open folder")
        };
        let model_label_clone = self.model_label.clone();
        let model_display = if model_label_clone.as_ref() == "Select model"
            || model_label_clone.as_ref().is_empty()
        {
            SharedString::from("Auto")
        } else {
            model_label_clone.clone()
        };
        let is_auto_model = model_display.as_ref() == "Auto";
        let permission_mode = self.permission_mode;
        let effort = self.effort;
        let reasoning_supported = self.reasoning_supported;
        let session_width = self.session_width;
        let weak_model_picker = cx.entity().downgrade();

        v_flex()
            .w_full()
            .max_w(px(self.current_column))
            .gap_2()
            .when_some(self.approval_card.clone(), |col, card_state| {
                col.child(self.render_approval_card(card_state, cx))
            })
            .when(show_status_strip, |col| {
                col.child(self.render_composer_status_strip(show_footer, cx))
            })
            .child(
                v_flex()
                    .w_full()
                    .rounded(COMPOSER_RADIUS)
                    .border_1()
                    .border_color(card_border)
                    .bg(surface)
                    .shadow(elevated_shadow(cx))
                    .overflow_hidden()
                    // Prompt surface
                    .child(
                        v_flex()
                            .w_full()
                            .bg(surface)
                            .when(!show_footer, |el| el.border_b_1().border_color(border))
                            .when(!self.attached_files.is_empty(), |col| {
                                col.child(self.render_attachment_chips(cx))
                            })
                            .child(
                                div()
                                    .id("chat-composer-prompt-scroll")
                                    .w_full()
                                    .overflow_y_scroll()
                                    .pl(COMPOSER_PAD_LEFT)
                                    .pr(COMPOSER_PAD_RIGHT)
                                    .pt(COMPOSER_PAD_TOP)
                                    .pb(COMPOSER_PAD_BOTTOM)
                                    .min_h(COMPOSER_MIN_HEIGHT)
                                    .max_h(COMPOSER_MAX_HEIGHT)
                                    .child(
                                        Textarea::new(&self.composer_input)
                                            .appearance(false)
                                            .w_full()
                                            // Bound the editor itself so it scrolls its own
                                            // content and keeps the caret in view instead
                                            // of growing past the composer and clipping.
                                            .max_h(prompt_max_h),
                                    ),
                            )
                            // Unified bottom toolbar
                            .child(
                                h_flex()
                                    .px_2p5()
                                    .pb_2p5()
                                    .pt_0p5()
                                    .justify_between()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        h_flex()
                                            .gap_1()
                                            .items_center()
                                            .min_w_0()
                                            .child(
                                                div()
                                                    .id("composer-attach")
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .size(px(28.))
                                                    .rounded(px(7.))
                                                    .text_color(muted_fg)
                                                    .hover(move |s| s.bg(hover_bg).text_color(fg))
                                                    .tooltip(|window, cx| {
                                                        Tooltip::new("Attach files")
                                                            .build(window, cx)
                                                    })
                                                    .child(Icon::new(IconName::Plus).size(px(15.)))
                                                    .on_click(move |_, window, cx| {
                                                        if let Some(cb) = &on_attach {
                                                            cb(window, cx);
                                                        }
                                                    }),
                                            )
                                            .when(show_footer, |row| {
                                                let folder_text = folder_label.clone();
                                                row.child(
                                                    h_flex()
                                                        .id("composer-inline-folder")
                                                        .px_2()
                                                        .py_1()
                                                        .gap_1p5()
                                                        .items_center()
                                                        .rounded(px(7.))
                                                        .text_color(muted_fg)
                                                        .hover(move |s| {
                                                            s.bg(hover_bg).text_color(fg)
                                                        })
                                                        .tooltip(|window, cx| {
                                                            Tooltip::new("Change workspace folder")
                                                                .build(window, cx)
                                                        })
                                                        .child(
                                                            Icon::new(if has_folder {
                                                                IconName::FolderOpen
                                                            } else {
                                                                IconName::Folder
                                                            })
                                                            .size(px(13.))
                                                            .text_color(if has_folder {
                                                                info
                                                            } else {
                                                                muted_fg
                                                            }),
                                                        )
                                                        .child(
                                                            div()
                                                                .typography(TypeRole::Compact)
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .max_w(px(130.))
                                                                .overflow_hidden()
                                                                .text_ellipsis()
                                                                .child(folder_text),
                                                        )
                                                        .on_click(move |_, window, cx| {
                                                            if let Some(cb) = &on_folder_inline {
                                                                cb(window, cx);
                                                            }
                                                        }),
                                                )
                                            })
                                            .child(
                                                AgentModeToolbar::new(
                                                    permission_mode,
                                                    effort,
                                                    reasoning_supported,
                                                    session_width,
                                                    model_label_clone.clone(),
                                                )
                                                .auto_model(is_auto_model)
                                                .on_permission_mode_change(
                                                    move |mode, window, cx| {
                                                        cx.notify(entity_id);
                                                        if let Some(callback) =
                                                            on_permission_mode_change.clone()
                                                        {
                                                            callback(mode, window, cx);
                                                        }
                                                    },
                                                )
                                                .on_effort_change(move |level, window, cx| {
                                                    cx.notify(entity_id);
                                                    if let Some(callback) = on_effort_change.clone()
                                                    {
                                                        callback(level, window, cx);
                                                    }
                                                })
                                                .on_session_width_change({
                                                    let weak_self = weak_model_picker.clone();
                                                    move |width, _, cx| {
                                                        if let Some(view) = weak_self.upgrade() {
                                                            view.update(cx, |this, cx| {
                                                                this.session_width = width;
                                                                cx.notify();
                                                            });
                                                        }
                                                    }
                                                })
                                                .on_model_toggle(move |_, cx| {
                                                    if let Some(view) = weak_model_picker.upgrade()
                                                    {
                                                        view.update(cx, |this, cx| {
                                                            this.model_picker.toggle();
                                                            cx.notify();
                                                        });
                                                    }
                                                }),
                                            )
                                            .child(
                                                div()
                                                    .id("composer-send")
                                                    .ml_0p5()
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .size(px(30.))
                                                    .rounded(px(6.))
                                                    .bg(send_bg)
                                                    .text_color(submit_icon_color)
                                                    .when(can_send, |el| {
                                                        let streaming = self.streaming;
                                                        el.hover(move |s| {
                                                            if streaming {
                                                                s.opacity(0.88)
                                                            } else {
                                                                s.bg(primary_hover)
                                                            }
                                                        })
                                                    })
                                                    .tooltip({
                                                        let streaming = self.streaming;
                                                        move |window, cx| {
                                                            Tooltip::new(if streaming {
                                                                "Stop generation"
                                                            } else {
                                                                "Send message (Enter)"
                                                            })
                                                            .build(window, cx)
                                                        }
                                                    })
                                                    .child(
                                                        Icon::new(if self.streaming {
                                                            IconName::SquareStop
                                                        } else {
                                                            IconName::ArrowUp
                                                        })
                                                        .size(px(14.5)),
                                                    )
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            if this.streaming {
                                                                if let Some(cb) = on_stop.clone() {
                                                                    window.defer(
                                                                        cx,
                                                                        move |window, cx| {
                                                                            cb(window, cx);
                                                                        },
                                                                    );
                                                                }
                                                            } else {
                                                                this.submit_draft(window, cx);
                                                            }
                                                        },
                                                    )),
                                            ),
                                    ),
                            ),
                    )
                    // Integrated Home tray
                    .when(!show_footer, |card| {
                        card.child(
                            h_flex()
                                .bg(tray_bg)
                                .px_3p5()
                                .py_2()
                                .justify_between()
                                .items_center()
                                .gap_2()
                                .child(
                                    h_flex()
                                        .id("composer-work-folder")
                                        .gap_1p5()
                                        .items_center()
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded(px(6.))
                                        .text_color(muted_fg)
                                        .hover(move |s| s.bg(hover_bg).text_color(fg))
                                        .child(
                                            Icon::new(if has_folder {
                                                IconName::FolderOpen
                                            } else {
                                                IconName::Folder
                                            })
                                            .size(px(13.5))
                                            .text_color(if has_folder { info } else { muted_fg }),
                                        )
                                        .child(
                                            div()
                                                .typography(TypeRole::Compact)
                                                .font_weight(FontWeight::MEDIUM)
                                                .max_w(px(220.))
                                                .overflow_hidden()
                                                .text_ellipsis()
                                                .child(folder_label),
                                        )
                                        .on_click(move |_, window, cx| {
                                            if let Some(cb) = &on_folder {
                                                cb(window, cx);
                                            }
                                        }),
                                )
                                .child(
                                    h_flex()
                                        .id("composer-connect-apps")
                                        .gap_1p5()
                                        .items_center()
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded(px(6.))
                                        .text_color(muted_fg)
                                        .hover(move |s| s.bg(hover_bg).text_color(fg))
                                        .child(
                                            div().typography(TypeRole::Compact).child("Link apps"),
                                        )
                                        .child(connect_app_badges())
                                        .on_click(move |_, window, cx| {
                                            if let Some(cb) = &on_integrations {
                                                cb(window, cx);
                                            }
                                        }),
                                ),
                        )
                    }),
            )
            .when(picker_open, |col| {
                col.child(self.render_model_picker_popover(cx))
            })
    }

    fn render_composer_status_strip(
        &self,
        show_context: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let muted = cx.theme().muted;
        let muted_fg = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let info = cx.theme().colors.info;

        h_flex()
            .w_full()
            .px_0p5()
            .justify_between()
            .items_center()
            .gap_2()
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .min_w_0()
                    .when(self.execution_state.is_active(), |row| {
                        let elapsed = self.run_clock.elapsed(Instant::now());
                        row.child(
                            VerbCycler::new(self.execution_state, elapsed)
                                .pack(VerbPack::Coder)
                                .seed(self.run_seed)
                                .size(13.5),
                        )
                        .child(ElapsedTimer::new(self.execution_state, elapsed).size(12.0))
                    })
                    .when(!self.active_skill_names.is_empty(), |row| {
                        row.child(
                            h_flex()
                                .gap_1()
                                .items_center()
                                .px_1p5()
                                .py_0p5()
                                .rounded_full()
                                .bg(info.opacity(0.08))
                                .border_1()
                                .border_color(info.opacity(0.24))
                                .typography(TypeRole::Metadata)
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(info)
                                .child(Icon::new(IconName::Sparkles).size(px(10.)))
                                .child(if self.active_skill_names.len() == 1 {
                                    "1 skill".to_owned()
                                } else {
                                    format!("{} skills", self.active_skill_names.len())
                                }),
                        )
                    })
                    .when_some(self.write_lease_owner.clone(), |row, owner| {
                        row.child(
                            h_flex()
                                .id("composer-write-lease")
                                .gap_1()
                                .items_center()
                                .px_1p5()
                                .py_0p5()
                                .rounded_full()
                                .bg(muted)
                                .border_1()
                                .border_color(border)
                                .typography(TypeRole::Metadata)
                                .text_color(muted_fg)
                                .child(Icon::new(IconName::Lock).size(px(10.)))
                                .child(format!("Write lock: {owner}")),
                        )
                    }),
            )
            .when(show_context, |row| {
                row.child(
                    h_flex()
                        .gap_1p5()
                        .items_center()
                        .flex_shrink_0()
                        .child(self.render_context_footer(cx)),
                )
            })
    }
}
