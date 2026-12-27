//! Frameless top navigation bar matching Electron's `TitleBar.tsx` 1:1.
//!
//! Uses direct `window.start_window_move()` on the drag spacers and explicit
//! `stop_propagation()` + `prevent_default()` on every interactive button so
//! minimize, maximize/restore, and close work reliably on Windows without
//! `HTCAPTION` hit-testing swallowing clicks.

mod controls;

use controls::{
    ClickAction, drag_spacer, render_center_pill, render_left_group, render_right_group,
};
use gpui_kit::component::{ActiveTheme as _, h_flex};
use gpui_kit::{
    App, ElementId, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce,
    SharedString, Styled as _, Window, px,
};
use openagent_protocol::AgentExecutionState;
use std::rc::Rc;

/// Read-only display properties for [`TitleBar`].
#[derive(Clone)]
pub struct TitleBarProps {
    /// Active workspace folder label.
    pub(super) workspace_name: SharedString,
    /// Active git branch, if inside a repository.
    pub(super) branch_name: Option<SharedString>,
    /// Number of modified git files.
    pub(super) changed_files: usize,
    /// Center command bar label.
    pub(super) command_label: SharedString,
    /// Whether the active theme is dark mode.
    pub(super) dark_mode: bool,
    /// Whether a provider and default model are configured.
    pub(super) provider_configured: bool,
    /// Whether the right inspector panel is visible.
    pub(super) inspector_open: bool,
    /// Whether the Settings screen is active.
    pub(super) settings_open: bool,
    /// Live agent execution state shown as a morphing pill.
    pub(super) agent_state: AgentExecutionState,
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

impl RenderOnce for TitleBar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let bg = cx.theme().background;
        let is_maximized = window.is_maximized();
        let props = self.props;

        let left_group = render_left_group(
            props.workspace_name.clone(),
            props.branch_name.clone(),
            props.changed_files,
            self.on_toggle_sidebar,
            self.on_home,
            self.on_open_folder,
            cx,
        );
        let center_pill = render_center_pill(props.command_label.clone(), self.on_open_palette, cx);
        let right_group = render_right_group(
            &props,
            is_maximized,
            self.on_toggle_theme,
            self.on_open_settings,
            self.on_toggle_inspector,
            self.on_add_provider,
            cx,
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
