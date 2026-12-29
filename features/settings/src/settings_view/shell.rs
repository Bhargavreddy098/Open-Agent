use super::widgets::section_icon;
use super::{SETTINGS_GROUPS, SettingsView};
use gpui_kit::assets::IconName;
use gpui_kit::base::InteractiveElementExt as _;
use gpui_kit::component::input::Input;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, CursorStyle, ElementId, FontWeight, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use openagent_protocol::SettingsSection;
use openagent_theme::TypeRole;
use openagent_theme::TypographyExt;
use openagent_theme::{card_shadow, motion_fade_up};

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.project_memory_dirty {
            self.project_memory_dirty = false;
            let project = self.workspace_agents_md.clone();
            if &*self.project_memory_input.read(cx).value() != project.as_str() {
                self.project_memory_input.update(cx, |t, cx| {
                    t.set_value(&project, window, cx);
                });
            }
        }
        let on_back = self.on_back.clone();
        let on_back_crumb = self.on_back.clone();
        let fg = cx.theme().foreground;
        let muted_fg = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let bg = cx.theme().background;
        let sidebar_bg = cx.theme().sidebar;
        let hover_bg = cx.theme().list_hover;
        let active_bg = cx.theme().list_active;
        let is_maximized = window.is_maximized();
        let needle = self.search_query.trim().to_lowercase();

        h_flex()
            .items_stretch()
            .size_full()
            .p_3()
            .gap_3()
            .bg(sidebar_bg)
            // Left Settings Navigation Sidebar (matches Stitch Screen 3)
            .child(
                v_flex()
                    .w(px(240.))
                    .h_full()
                    .flex_shrink_0()
                    .py_1()
                    .px_1()
                    .justify_between()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_h_0()
                            .gap_3()
                            .child(
                                h_flex()
                                    .id("settings-back")
                                    .px_1()
                                    .py_1()
                                    .gap_1()
                                    .items_center()
                                    .rounded(px(8.))
                                    .cursor(CursorStyle::PointingHand)
                                    .text_color(muted_fg)
                                    .hover(move |s| s.text_color(fg))
                                    .child(Icon::new(IconName::ChevronLeft).size(px(14.)))
                                    .child(
                                        div()
                                            .typography(TypeRole::Compact)
                                            .font_weight(FontWeight::MEDIUM)
                                            .child("Back to app"),
                                    )
                                    .on_click(move |_, window, cx| {
                                        if let Some(cb) = &on_back {
                                            cb(window, cx);
                                        }
                                    }),
                            )
                            .child(
                                div()
                                    .px_1()
                                    .typography(TypeRole::BodyLarge)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(fg)
                                    .child("Settings"),
                            )
                            .child(
                                h_flex()
                                    .h(px(32.))
                                    .px_2()
                                    .gap_2()
                                    .items_center()
                                    .rounded(px(8.))
                                    .bg(bg)
                                    .border_1()
                                    .border_color(border)
                                    .child(
                                        Icon::new(IconName::Search)
                                            .size(px(14.))
                                            .text_color(muted_fg),
                                    )
                                    .child(
                                        div().flex_1().min_w_0().child(
                                            Input::new(&self.search_input).appearance(false),
                                        ),
                                    ),
                            )
                            .child(
                                v_flex()
                                    .id("settings-nav-scroll")
                                    .flex_1()
                                    .min_h_0()
                                    .overflow_y_scroll()
                                    .gap_3()
                                    .children(SETTINGS_GROUPS.iter().filter_map(
                                        |(group_label, sections)| {
                                            let visible: Vec<SettingsSection> = sections
                                                .iter()
                                                .copied()
                                                .filter(|s| {
                                                    needle.is_empty()
                                                        || s.label()
                                                            .to_lowercase()
                                                            .contains(&needle)
                                                })
                                                .collect();
                                            if visible.is_empty() {
                                                return None;
                                            }
                                            Some(
                                                v_flex()
                                                    .gap_0p5()
                                                    .child(
                                                        div()
                                                            .px_2()
                                                            .pb_0p5()
                                                            .typography(TypeRole::Compact)
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(muted_fg)
                                                            .child(*group_label),
                                                    )
                                                    .children(visible.into_iter().map(|section| {
                                                        let active = section == self.active_section;
                                                        h_flex()
                                                            .id(ElementId::from(format!(
                                                                "settings-nav-{}",
                                                                section.label()
                                                            )))
                                                            .w_full()
                                                            .px_2()
                                                            .py_1p5()
                                                            .gap_2()
                                                            .items_center()
                                                            .rounded(px(8.))
                                                            .cursor(CursorStyle::PointingHand)
                                                            .when(active, |el| {
                                                                el.bg(active_bg).text_color(fg)
                                                            })
                                                            .when(!active, |el| {
                                                                el.text_color(fg)
                                                                    .hover(move |s| s.bg(active_bg))
                                                            })
                                                            .child(
                                                                Icon::new(section_icon(section))
                                                                    .size(px(14.5))
                                                                    .text_color(if active {
                                                                        fg
                                                                    } else {
                                                                        muted_fg
                                                                    }),
                                                            )
                                                            .child(
                                                                div()
                                                                    .typography(
                                                                        TypeRole::ChatMessage,
                                                                    )
                                                                    .font_weight(if active {
                                                                        FontWeight::MEDIUM
                                                                    } else {
                                                                        FontWeight::NORMAL
                                                                    })
                                                                    .child(section.label()),
                                                            )
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    this.active_section = section;
                                                                    cx.notify();
                                                                },
                                                            ))
                                                    })),
                                            )
                                        },
                                    )),
                            ),
                    )
                    // Bottom identity row matching Stitch Screen 3
                    .child(
                        h_flex()
                            .pt_3()
                            .px_1()
                            .gap_2()
                            .items_center()
                            .border_t_1()
                            .border_color(border)
                            .child(
                                div()
                                    .size(px(28.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .flex_shrink_0()
                                    .rounded_full()
                                    .bg(active_bg)
                                    .typography(TypeRole::Metadata)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(fg)
                                    .child("OA"),
                            )
                            .child(
                                div()
                                    .typography(TypeRole::ChatMessage)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(fg)
                                    .child("openagent"),
                            )
                            .child(
                                div()
                                    .typography(TypeRole::Compact)
                                    .text_color(muted_fg)
                                    .child(format!("v{}", self.app_version)),
                            ),
                    ),
            )
            // Floating Main Settings Content Panel (matches Stitch Screen 3)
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
                    // Breadcrumb header + frameless drag spacer + window controls
                    .child(
                        h_flex()
                            .w_full()
                            .h(px(46.))
                            .px_4()
                            .gap_2()
                            .items_center()
                            .flex_shrink_0()
                            .border_b_1()
                            .border_color(border)
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .items_center()
                                    .child(
                                        div()
                                            .id("settings-crumb-root")
                                            .typography(TypeRole::ChatMessage)
                                            .text_color(muted_fg)
                                            .cursor(CursorStyle::PointingHand)
                                            .hover(move |s| s.text_color(fg))
                                            .child("Settings")
                                            .on_click(move |_, window, cx| {
                                                if let Some(cb) = &on_back_crumb {
                                                    cb(window, cx);
                                                }
                                            }),
                                    )
                                    .child(
                                        div()
                                            .typography(TypeRole::ChatMessage)
                                            .text_color(muted_fg)
                                            .child("/"),
                                    )
                                    .child(
                                        div()
                                            .typography(TypeRole::ChatMessage)
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(fg)
                                            .child(self.active_section.label()),
                                    ),
                            )
                            .child(
                                div()
                                    .id("settings-drag-spacer")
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
                                h_flex()
                                    .gap_0p5()
                                    .items_center()
                                    .child(
                                        div()
                                            .id("settings-win-minimize")
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .size(px(26.))
                                            .rounded(px(6.))
                                            .cursor(CursorStyle::PointingHand)
                                            .text_color(muted_fg)
                                            .hover(move |s| s.bg(hover_bg).text_color(fg))
                                            .child(Icon::new(IconName::Minus).size(px(13.)))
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
                                            .id("settings-win-maximize")
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .size(px(26.))
                                            .rounded(px(6.))
                                            .cursor(CursorStyle::PointingHand)
                                            .text_color(muted_fg)
                                            .hover(move |s| s.bg(hover_bg).text_color(fg))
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
                                            .id("settings-win-close")
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .size(px(26.))
                                            .rounded(px(6.))
                                            .cursor(CursorStyle::PointingHand)
                                            .text_color(muted_fg)
                                            .hover(move |s| s.bg(active_bg).text_color(fg))
                                            .child(Icon::new(IconName::X).size(px(13.)))
                                            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                                                window.prevent_default();
                                                cx.stop_propagation();
                                            })
                                            .on_click(|_, window, cx| {
                                                cx.stop_propagation();
                                                window.remove_window();
                                            }),
                                    ),
                            ),
                    )
                    // Centered scrollable settings form body
                    .child(
                        v_flex()
                            .id("settings-content-scroll")
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .overflow_y_scroll()
                            .items_center()
                            .px_6()
                            .py_8()
                            .child(div().w_full().max_w(px(600.)).child(motion_fade_up(
                                format!("settings-section-{:?}", self.active_section),
                                0,
                                self.render_section_content(cx),
                            ))),
                    ),
            )
    }
}
