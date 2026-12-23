//! Frameless top navigation bar matching Electron's `TitleBar.tsx` 1:1.
//!
//! Uses direct `window.start_window_move()` on the drag spacers and explicit
//! `stop_propagation()` + `prevent_default()` on every interactive button so
//! minimize, maximize/restore, and close work reliably on Windows without
//! `HTCAPTION` hit-testing swallowing clicks.

use gpui_kit::assets::IconName;
use gpui_kit::base::InteractiveElementExt as _;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, CursorStyle, ElementId, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, RenderOnce, SharedString, StatefulInteractiveElement as _, Styled as _,
    Window, div, px,
};
use openagent_protocol::AgentExecutionState;
use openagent_theme::{agent_state_pill, openagent_mark};
use std::rc::Rc;

type ClickAction = Rc<dyn Fn(&mut Window, &mut App)>;

/// Read-only display properties for [`TitleBar`].
#[derive(Clone)]
pub struct TitleBarProps {
    /// Active workspace folder label.
    workspace_name: SharedString,
    /// Active git branch, if inside a repository.
    branch_name: Option<SharedString>,
    /// Number of modified git files.
    changed_files: usize,
    /// Center command bar label.
    command_label: SharedString,
    /// Whether the active theme is dark mode.
    dark_mode: bool,
    /// Whether a provider and default model are configured.
    provider_configured: bool,
    /// Whether the right inspector panel is visible.
    inspector_open: bool,
    /// Whether the Settings screen is active.
    settings_open: bool,
    /// Live agent execution state shown as a morphing pill.
    agent_state: AgentExecutionState,
}

impl TitleBarProps {
    /// Creates default props for an unconfigured workspace.
    pub fn new(
        workspace_name: impl Into<SharedString>,
        command_label: impl Into<SharedString>,
    ) -> Self {
        Self {
            workspace_name: workspace_name.into(),
            branch_name: None,
            changed_files: 0,
            command_label: command_label.into(),
            dark_mode: false,
            provider_configured: false,
            inspector_open: true,
            settings_open: false,
            agent_state: AgentExecutionState::Idle,
        }
    }

    /// Sets the active git branch and modified file count.
    #[must_use]
    pub fn with_git(mut self, branch: impl Into<SharedString>, changed_files: usize) -> Self {
        self.branch_name = Some(branch.into());
        self.changed_files = changed_files;
        self
    }

    /// Sets whether dark mode is currently active.
    #[must_use]
    pub const fn dark_mode(mut self, enabled: bool) -> Self {
        self.dark_mode = enabled;
        self
    }

    /// Sets whether at least one provider and model are configured.
    #[must_use]
    pub const fn provider_configured(mut self, configured: bool) -> Self {
        self.provider_configured = configured;
        self
    }

    /// Sets whether the right inspector panel is open.
    #[must_use]
    pub const fn inspector_open(mut self, open: bool) -> Self {
        self.inspector_open = open;
        self
    }

    /// Sets whether the Settings screen is currently active.
    #[must_use]
    pub const fn settings_open(mut self, open: bool) -> Self {
        self.settings_open = open;
        self
    }

    /// Sets the active agent execution state displayed in the title bar.
    #[must_use]
    pub const fn agent_state(mut self, state: AgentExecutionState) -> Self {
        self.agent_state = state;
        self
    }
}

/// Custom frameless title bar matching Electron's layout, typography, icons, and window controls.
#[derive(IntoElement)]
pub struct TitleBar {
    id: ElementId,
    props: TitleBarProps,
    on_toggle_sidebar: Option<ClickAction>,
    on_home: Option<ClickAction>,
    on_open_folder: Option<ClickAction>,
    on_open_palette: Option<ClickAction>,
    on_toggle_theme: Option<ClickAction>,
    on_open_settings: Option<ClickAction>,
    on_toggle_inspector: Option<ClickAction>,
    on_add_provider: Option<ClickAction>,
}

impl TitleBar {
    /// Creates a new [`TitleBar`] with a stable element identity.
    pub fn new(id: impl Into<ElementId>, props: TitleBarProps) -> Self {
        Self {
            id: id.into(),
            props,
            on_toggle_sidebar: None,
            on_home: None,
            on_open_folder: None,
            on_open_palette: None,
            on_toggle_theme: None,
            on_open_settings: None,
            on_toggle_inspector: None,
            on_add_provider: None,
        }
    }

    /// Registers the sidebar collapse toggle handler.
    #[must_use]
    pub fn on_toggle_sidebar(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_toggle_sidebar = Some(Rc::new(handler));
        self
    }

    /// Registers the brand wordmark click handler.
    #[must_use]
    pub fn on_home(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_home = Some(Rc::new(handler));
        self
    }

    /// Registers the open folder handler.
    #[must_use]
    pub fn on_open_folder(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_open_folder = Some(Rc::new(handler));
        self
    }

    /// Registers the command palette trigger handler.
    #[must_use]
    pub fn on_open_palette(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_open_palette = Some(Rc::new(handler));
        self
    }

    /// Registers the light/dark theme toggle handler.
    #[must_use]
    pub fn on_toggle_theme(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_toggle_theme = Some(Rc::new(handler));
        self
    }

    /// Registers the settings button handler.
    #[must_use]
    pub fn on_open_settings(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_open_settings = Some(Rc::new(handler));
        self
    }

    /// Registers the right inspector toggle handler.
    #[must_use]
    pub fn on_toggle_inspector(
        mut self,
        handler: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_toggle_inspector = Some(Rc::new(handler));
        self
    }

    /// Registers the primary `Add provider` button handler.
    #[must_use]
    pub fn on_add_provider(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_add_provider = Some(Rc::new(handler));
        self
    }
}

fn ghost_icon_btn(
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
        .rounded_full()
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

fn drag_spacer(id: impl Into<ElementId>) -> impl IntoElement {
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

impl RenderOnce for TitleBar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let on_sidebar = self.on_toggle_sidebar;
        let on_home = self.on_home;
        let on_folder = self.on_open_folder;
        let on_palette = self.on_open_palette;
        let on_theme = self.on_toggle_theme;
        let on_settings = self.on_open_settings;
        let on_inspector = self.on_toggle_inspector;
        let on_add_provider = self.on_add_provider;

        let fg = cx.theme().foreground;
        let muted_fg = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let muted = cx.theme().muted;
        let hover_bg = cx.theme().list_hover;
        let active_bg = cx.theme().list_active;
        let primary = cx.theme().primary;
        let primary_hover = cx.theme().primary_hover;
        let primary_fg = cx.theme().primary_foreground;
        let bg = cx.theme().background;
        let is_maximized = window.is_maximized();

        let theme_icon = if self.props.dark_mode {
            IconName::Sun
        } else {
            IconName::Moon
        };

        let left_group = h_flex()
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
                    .rounded_full()
                    .cursor(CursorStyle::PointingHand)
                    .text_color(fg)
                    .hover(move |s| s.bg(hover_bg))
                    .child(openagent_mark(px(16.), fg))
                    .child(
                        div()
                            .text_size(px(14.))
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
                    .rounded_full()
                    .cursor(CursorStyle::PointingHand)
                    .text_color(muted_fg)
                    .hover(move |s| s.bg(hover_bg).text_color(fg))
                    .child(Icon::new(IconName::FolderOpen).size(px(14.)))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(gpui_kit::FontWeight::MEDIUM)
                            .max_w(px(180.))
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(self.props.workspace_name),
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
            .when_some(self.props.branch_name, |row, branch| {
                row.child(
                    h_flex()
                        .gap_1p5()
                        .items_center()
                        .px_2p5()
                        .py_1()
                        .rounded_full()
                        .text_color(muted_fg)
                        .child(Icon::new(IconName::GitBranch).size(px(13.)))
                        .child(div().text_size(px(12.)).child(branch))
                        .when(self.props.changed_files > 0, |pill| {
                            pill.child(
                                div()
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded_full()
                                    .bg(muted)
                                    .text_size(px(11.))
                                    .font_weight(gpui_kit::FontWeight::MEDIUM)
                                    .text_color(fg)
                                    .child(self.props.changed_files.to_string()),
                            )
                        }),
                )
            });

        let center_pill = h_flex()
            .id("title-command-palette")
            .gap_2p5()
            .items_center()
            .justify_between()
            .px_4()
            .py_1p5()
            .min_w(px(220.))
            .max_w(px(380.))
            .flex_shrink_0()
            .rounded_full()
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
                            .text_size(px(13.))
                            .font_weight(gpui_kit::FontWeight::MEDIUM)
                            .text_color(muted_fg)
                            .overflow_hidden()
                            .text_ellipsis()
                            .max_w(px(240.))
                            .child(self.props.command_label),
                    ),
            )
            .child(
                div()
                    .px_1p5()
                    .py_0p5()
                    .rounded_full()
                    .border_1()
                    .border_color(border)
                    .text_size(px(10.5))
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
            });

        let right_group = h_flex()
            .gap_1()
            .items_center()
            .flex_shrink_0()
            .when(self.props.agent_state.is_active(), |row| {
                row.child(agent_state_pill(
                    "title-agent-state",
                    self.props.agent_state,
                    cx,
                ))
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
                self.props.settings_open,
                cx,
                on_settings,
            ))
            .child(ghost_icon_btn(
                "title-toggle-inspector",
                IconName::PanelRight,
                self.props.inspector_open,
                cx,
                on_inspector,
            ))
            .when(!self.props.provider_configured, |row| {
                row.child(
                    div()
                        .id("title-add-provider")
                        .ml_1()
                        .px_4()
                        .py_1p5()
                        .rounded_full()
                        .bg(primary)
                        .text_color(primary_fg)
                        .text_size(px(13.))
                        .font_weight(gpui_kit::FontWeight::MEDIUM)
                        .cursor(CursorStyle::PointingHand)
                        .hover(move |s| s.bg(primary_hover))
                        .child("Add provider")
                        .on_mouse_down(MouseButton::Left, |_, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                        })
                        .on_click(move |_, window, cx| {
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
            );

        h_flex()
            .id(self.id)
            .w_full()
            .h(px(56.))
            .flex_shrink_0()
            .px_4()
            .items_center()
            .bg(bg)
            .child(left_group)
            .child(drag_spacer("title-drag-left"))
            .child(center_pill)
            .child(drag_spacer("title-drag-right"))
            .child(right_group)
    }
}
