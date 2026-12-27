//! Reusable title bar controls, drag spacers, and left/center/right section builders.

use super::TitleBarProps;
use gpui_kit::assets::IconName;
use gpui_kit::base::InteractiveElementExt as _;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, CursorStyle, ElementId, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    px,
};
use openagent_theme::TypeRole;
use openagent_theme::TypographyExt;
use openagent_theme::{ButtonVariant, ControlSize, agent_state_pill, button, openagent_mark};
use std::rc::Rc;

pub(super) type ClickAction = Rc<dyn Fn(&mut Window, &mut App)>;

pub(super) fn ghost_icon_btn(
    id: impl Into<ElementId>,
    icon: IconName,
    active: bool,
    cx: &App,
    on_click: Option<ClickAction>,
) -> impl IntoElement {
    let fg = cx.theme().foreground;
    let active_bg = cx.theme().list_active;
    let hover_bg = cx.theme().list_hover;

    div()
        .id(id.into())
        .flex()
        .items_center()
        .justify_center()
        .size(px(32.))
        .rounded(px(6.))
        .cursor(CursorStyle::PointingHand)
        .text_color(fg)
        .when(active, |el| el.bg(active_bg))
        .hover(move |s| s.bg(hover_bg))
        .child(Icon::new(icon).size(px(16.)))
        .on_mouse_down(MouseButton::Left, |_, window, cx| {
            window.prevent_default();
            cx.stop_propagation();
        })
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            if let Some(cb) = &on_click {
                cb(window, cx);
            }
        })
}

pub(super) fn drag_spacer(id: impl Into<ElementId>) -> impl IntoElement {
    div()
        .id(id.into())
        .flex_1()
        .h_full()
        .on_mouse_down(MouseButton::Left, |_, window, _| {
            window.start_window_move();
        })
        .on_double_click(|_, window, _| {
            window.zoom_window();
        })
}

pub(super) fn render_left_group(
    workspace_name: SharedString,
    branch_name: Option<SharedString>,
    changed_files: usize,
    on_sidebar: Option<ClickAction>,
    on_home: Option<ClickAction>,
    on_folder: Option<ClickAction>,
    cx: &App,
) -> impl IntoElement {
    let fg = cx.theme().foreground;
    let muted_fg = cx.theme().muted_foreground;
    let border = cx.theme().border;
    let muted = cx.theme().muted;
    let hover_bg = cx.theme().list_hover;

    h_flex()
        .gap_1p5()
        .items_center()
        .flex_shrink_0()
        .child(ghost_icon_btn(
            "title-toggle-sidebar",
            IconName::PanelLeft,
            false,
            cx,
            on_sidebar,
        ))
        .child(
            h_flex()
                .id("title-brand-home")
                .gap_2()
                .items_center()
                .px_2()
                .py_1p5()
                .rounded(px(6.))
                .cursor(CursorStyle::PointingHand)
                .text_color(fg)
                .hover(move |s| s.bg(hover_bg))
                .child(openagent_mark(px(16.), fg))
                .child(
                    div()
                        .typography(TypeRole::BodyLarge)
                        .font_weight(gpui_kit::FontWeight::MEDIUM)
                        .child("openagent"),
                )
                .on_mouse_down(MouseButton::Left, |_, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                })
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    if let Some(cb) = &on_home {
                        cb(window, cx);
                    }
                }),
        )
        .child(div().w_px().h_4().mx_1().bg(border))
        .child(
            h_flex()
                .id("title-open-folder")
                .gap_1p5()
                .items_center()
                .px_2p5()
                .py_1p5()
                .rounded(px(6.))
                .cursor(CursorStyle::PointingHand)
                .text_color(muted_fg)
                .hover(move |s| s.bg(hover_bg).text_color(fg))
                .child(Icon::new(IconName::FolderOpen).size(px(14.)))
                .child(
                    div()
                        .typography(TypeRole::ChatMessage)
                        .font_weight(gpui_kit::FontWeight::MEDIUM)
                        .max_w(px(180.))
                        .overflow_hidden()
                        .text_ellipsis()
                        .child(workspace_name),
                )
                .on_mouse_down(MouseButton::Left, |_, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                })
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    if let Some(cb) = &on_folder {
                        cb(window, cx);
                    }
                }),
        )
        .when_some(branch_name, |row, branch| {
            row.child(
                h_flex()
                    .gap_1p5()
                    .items_center()
                    .px_2p5()
                    .py_1()
                    .rounded_full()
                    .text_color(muted_fg)
                    .child(Icon::new(IconName::GitBranch).size(px(13.)))
                    .child(div().typography(TypeRole::Navigation).child(branch))
                    .when(changed_files > 0, |pill| {
                        pill.child(
                            div()
                                .px_1p5()
                                .py_0p5()
                                .rounded_full()
                                .bg(muted)
                                .typography(TypeRole::Metadata)
                                .font_weight(gpui_kit::FontWeight::MEDIUM)
                                .text_color(fg)
                                .child(changed_files.to_string()),
                        )
                    }),
            )
        })
}

pub(super) fn render_center_pill(
    command_label: SharedString,
    on_palette: Option<ClickAction>,
    cx: &App,
) -> impl IntoElement {
    let fg = cx.theme().foreground;
    let muted_fg = cx.theme().muted_foreground;
    let border = cx.theme().border;
    let hover_bg = cx.theme().list_hover;

    h_flex()
        .id("title-command-palette")
        .gap_2p5()
        .items_center()
        .justify_between()
        .px_4()
        .py_1p5()
        .min_w(px(220.))
        .max_w(px(380.))
        .flex_shrink_0()
        .rounded(px(6.))
        .border_1()
        .border_color(border)
        .cursor(CursorStyle::PointingHand)
        .hover(move |s| s.bg(hover_bg))
        .child(
            h_flex()
                .gap_2()
                .items_center()
                .min_w_0()
                .child(Icon::new(IconName::Search).size(px(14.)).text_color(fg))
                .child(
                    div()
                        .typography(TypeRole::ChatMessage)
                        .font_weight(gpui_kit::FontWeight::MEDIUM)
                        .text_color(muted_fg)
                        .overflow_hidden()
                        .text_ellipsis()
                        .max_w(px(240.))
                        .child(command_label),
                ),
        )
        .child(
            div()
                .px_1p5()
                .py_0p5()
                .rounded_full()
                .border_1()
                .border_color(border)
                .typography(TypeRole::Metadata)
                .text_color(muted_fg)
                .flex_shrink_0()
                .child(if cfg!(target_os = "macos") {
                    "⌘K"
                } else {
                    "Ctrl+K"
                }),
        )
        .on_mouse_down(MouseButton::Left, |_, window, cx| {
            window.prevent_default();
            cx.stop_propagation();
        })
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            if let Some(cb) = &on_palette {
                cb(window, cx);
            }
        })
}

pub(super) fn render_right_group(
    props: &TitleBarProps,
    is_maximized: bool,
    on_theme: Option<ClickAction>,
    on_settings: Option<ClickAction>,
    on_inspector: Option<ClickAction>,
    on_add_provider: Option<ClickAction>,
    cx: &App,
) -> impl IntoElement {
    let fg = cx.theme().foreground;
    let muted_fg = cx.theme().muted_foreground;
    let border = cx.theme().border;
    let hover_bg = cx.theme().list_hover;
    let active_bg = cx.theme().list_active;

    let theme_icon = if props.dark_mode {
        IconName::Sun
    } else {
        IconName::Moon
    };

    h_flex()
        .gap_1()
        .items_center()
        .flex_shrink_0()
        .when(props.agent_state.is_active(), |row| {
            row.child(agent_state_pill("title-agent-state", props.agent_state, cx))
        })
        .child(ghost_icon_btn(
            "title-toggle-theme",
            theme_icon,
            false,
            cx,
            on_theme,
        ))
        .child(ghost_icon_btn(
            "title-open-settings",
            IconName::Settings,
            props.settings_open,
            cx,
            on_settings,
        ))
        .child(ghost_icon_btn(
            "title-toggle-inspector",
            IconName::PanelRight,
            props.inspector_open,
            cx,
            on_inspector,
        ))
        .when(!props.provider_configured, |row| {
            row.child(
                button(
                    "title-add-provider",
                    "Add provider",
                    ButtonVariant::Primary,
                    ControlSize::Default,
                    cx,
                )
                .ml_1()
                .on_mouse_down(MouseButton::Left, |_, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                })
                .on_click(move |_, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    if let Some(cb) = &on_add_provider {
                        cb(window, cx);
                    }
                }),
            )
        })
        .child(
            h_flex()
                .ml_2()
                .pl_2()
                .gap_0p5()
                .items_center()
                .border_l_1()
                .border_color(border)
                .child(
                    div()
                        .id("win-minimize")
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(28.))
                        .rounded_full()
                        .cursor(CursorStyle::PointingHand)
                        .text_color(muted_fg)
                        .hover(move |s| s.bg(hover_bg).text_color(fg))
                        .active(move |s| s.bg(active_bg))
                        .child(Icon::new(IconName::Minus).size(px(14.)))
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
                        .id("win-maximize")
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(28.))
                        .rounded_full()
                        .cursor(CursorStyle::PointingHand)
                        .text_color(muted_fg)
                        .hover(move |s| s.bg(hover_bg).text_color(fg))
                        .active(move |s| s.bg(active_bg))
                        .child(
                            Icon::new(if is_maximized {
                                IconName::Copy
                            } else {
                                IconName::Square
                            })
                            .size(px(12.)),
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
                        .id("win-close")
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(28.))
                        .rounded_full()
                        .cursor(CursorStyle::PointingHand)
                        .text_color(muted_fg)
                        .hover(move |s| s.bg(active_bg).text_color(fg))
                        .child(Icon::new(IconName::X).size(px(14.)))
                        .on_mouse_down(MouseButton::Left, |_, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                        })
                        .on_click(|_, window, cx| {
                            cx.stop_propagation();
                            window.remove_window();
                        }),
                ),
        )
}
