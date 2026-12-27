//! Left navigation sidebar styled to match the Kestrel Studio Stitch workspace chrome.

mod footer;
mod header;
mod helpers;
mod sections;
mod session_rows;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window, px,
};
use helpers::{
    SessionCallback, SessionRenameCallback, SidebarColors, SimpleCallback, WorkspaceCallback,
    current_epoch_ms,
};
use openagent_protocol::{
    AgentExecutionState, ExecutionEnv, Session, SessionId, Workspace, WorkspaceId,
};
use std::collections::BTreeSet;
use std::rc::Rc;

/// Stateful sidebar view holding search, inline rename, folder expansion, and run status card.
pub struct SidebarView {
    search_input: Entity<InputState>,
    rename_input: Entity<InputState>,
    search_query: String,
    env_filter: ExecutionEnv,
    show_archived: bool,
    status_card_dismissed: bool,
    expanded_workspaces: BTreeSet<WorkspaceId>,
    workspaces: Vec<Workspace>,
    active_workspace: Option<WorkspaceId>,
    sessions: Vec<Session>,
    active_session: Option<SessionId>,
    renaming_session: Option<SessionId>,
    rename_original_title: String,
    confirm_delete_session: Option<SessionId>,
    hovered_session: Option<SessionId>,
    provider_label: SharedString,
    provider_connected: bool,
    on_toggle_sidebar: Option<SimpleCallback>,
    on_open_palette: Option<SimpleCallback>,
    on_open_integrations: Option<SimpleCallback>,
    on_new_session: Option<SimpleCallback>,
    on_select_session: Option<SessionCallback>,
    on_rename_session: Option<SessionRenameCallback>,
    on_toggle_pin_session: Option<SessionCallback>,
    on_toggle_archive_session: Option<SessionCallback>,
    on_delete_session: Option<SessionCallback>,
    on_select_workspace: Option<WorkspaceCallback>,
    on_open_folder: Option<SimpleCallback>,
    on_open_providers: Option<SimpleCallback>,
    on_open_settings: Option<SimpleCallback>,
    on_open_shortcuts: Option<SimpleCallback>,
    _subscriptions: Vec<Subscription>,
}

impl SidebarView {
    /// Creates a new sidebar view bound to the given window.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search_input = cx.new(|cx| InputState::new(window, cx).placeholder("Search"));
        let rename_input = cx.new(|cx| InputState::new(window, cx).placeholder("Chat title"));
        let search_sub = cx.subscribe_in(&search_input, window, |this, state, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.search_query = state.read(cx).value().to_string();
                cx.notify();
            }
        });
        let rename_sub =
            cx.subscribe_in(
                &rename_input,
                window,
                |this, _, event, window, cx| match event {
                    InputEvent::PressEnter { .. } => {
                        this.commit_rename(window, cx);
                    }
                    InputEvent::Blur => {
                        this.cancel_rename(cx);
                    }
                    InputEvent::Change | InputEvent::Focus => {}
                },
            );
        Self {
            search_input,
            rename_input,
            search_query: String::new(),
            env_filter: ExecutionEnv::Local,
            show_archived: false,
            status_card_dismissed: false,
            expanded_workspaces: BTreeSet::new(),
            workspaces: Vec::new(),
            active_workspace: None,
            sessions: Vec::new(),
            active_session: None,
            renaming_session: None,
            rename_original_title: String::new(),
            confirm_delete_session: None,
            hovered_session: None,
            provider_label: "Add LLM provider".into(),
            provider_connected: false,
            on_toggle_sidebar: None,
            on_open_palette: None,
            on_open_integrations: None,
            on_new_session: None,
            on_select_session: None,
            on_rename_session: None,
            on_toggle_pin_session: None,
            on_toggle_archive_session: None,
            on_delete_session: None,
            on_select_workspace: None,
            on_open_folder: None,
            on_open_providers: None,
            on_open_settings: None,
            on_open_shortcuts: None,
            _subscriptions: vec![search_sub, rename_sub],
        }
    }

    /// Updates displayed workspaces and expands the active project by default.
    pub fn set_workspaces(
        &mut self,
        workspaces: Vec<Workspace>,
        active: Option<WorkspaceId>,
        cx: &mut Context<Self>,
    ) {
        if self.workspaces.is_empty() {
            if let Some(id) = active
                .clone()
                .or_else(|| workspaces.first().map(|w| w.id.clone()))
            {
                self.expanded_workspaces.insert(id);
            }
        }
        self.workspaces = workspaces;
        self.active_workspace = active;
        cx.notify();
    }

    /// Updates displayed sessions and notifies observers.
    pub fn set_sessions(
        &mut self,
        sessions: Vec<Session>,
        active: Option<SessionId>,
        cx: &mut Context<Self>,
    ) {
        self.sessions = sessions;
        self.active_session = active;
        let show_archived = self.show_archived;
        let is_visible = |id: &SessionId| {
            self.sessions
                .iter()
                .any(|s| &s.id == id && s.archived == show_archived)
        };
        if self
            .renaming_session
            .as_ref()
            .is_some_and(|id| !is_visible(id))
        {
            self.renaming_session = None;
            self.rename_original_title.clear();
        }
        if self
            .confirm_delete_session
            .as_ref()
            .is_some_and(|id| !is_visible(id))
        {
            self.confirm_delete_session = None;
        }
        if self
            .hovered_session
            .as_ref()
            .is_some_and(|id| !is_visible(id))
        {
            self.hovered_session = None;
        }
        cx.notify();
    }

    /// Updates the footer provider status label.
    pub fn set_provider_label(&mut self, label: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.provider_label = label.into();
        cx.notify();
    }

    /// Marks whether a provider and default model are connected.
    pub fn set_provider_connected(&mut self, connected: bool, cx: &mut Context<Self>) {
        self.provider_connected = connected;
        cx.notify();
    }

    /// Registers the sidebar collapse toggle handler.
    pub fn set_on_toggle_sidebar(&mut self, handler: impl Fn(&mut Window, &mut App) + 'static) {
        self.on_toggle_sidebar = Some(Rc::new(handler));
    }

    /// Registers the command palette trigger handler for the search shortcut badge.
    pub fn set_on_open_palette(&mut self, handler: impl Fn(&mut Window, &mut App) + 'static) {
        self.on_open_palette = Some(Rc::new(handler));
    }

    /// Registers the Integrations navigation handler.
    pub fn set_on_open_integrations(&mut self, handler: impl Fn(&mut Window, &mut App) + 'static) {
        self.on_open_integrations = Some(Rc::new(handler));
    }

    /// Registers the new chat callback.
    pub fn set_on_new_session(&mut self, handler: impl Fn(&mut Window, &mut App) + 'static) {
        self.on_new_session = Some(Rc::new(handler));
    }

    /// Registers session selection callback.
    pub fn set_on_select_session(
        &mut self,
        handler: impl Fn(&SessionId, &mut Window, &mut App) + 'static,
    ) {
        self.on_select_session = Some(Rc::new(handler));
    }

    /// Registers session rename callback receiving `(session_id, trimmed_title)`.
    pub fn set_on_rename_session(
        &mut self,
        handler: impl Fn(&SessionId, &str, &mut Window, &mut App) + 'static,
    ) {
        self.on_rename_session = Some(Rc::new(handler));
    }

    /// Registers session pin toggle callback.
    pub fn set_on_toggle_pin_session(
        &mut self,
        handler: impl Fn(&SessionId, &mut Window, &mut App) + 'static,
    ) {
        self.on_toggle_pin_session = Some(Rc::new(handler));
    }

    /// Registers session archive/unarchive toggle callback.
    pub fn set_on_toggle_archive_session(
        &mut self,
        handler: impl Fn(&SessionId, &mut Window, &mut App) + 'static,
    ) {
        self.on_toggle_archive_session = Some(Rc::new(handler));
    }

    /// Registers session deletion callback.
    pub fn set_on_delete_session(
        &mut self,
        handler: impl Fn(&SessionId, &mut Window, &mut App) + 'static,
    ) {
        self.on_delete_session = Some(Rc::new(handler));
    }

    /// Registers workspace selection callback.
    pub fn set_on_select_workspace(
        &mut self,
        handler: impl Fn(&WorkspaceId, &mut Window, &mut App) + 'static,
    ) {
        self.on_select_workspace = Some(Rc::new(handler));
    }

    /// Registers folder picker callback.
    pub fn set_on_open_folder(&mut self, handler: impl Fn(&mut Window, &mut App) + 'static) {
        self.on_open_folder = Some(Rc::new(handler));
    }

    /// Registers providers settings shortcut callback.
    pub fn set_on_open_providers(&mut self, handler: impl Fn(&mut Window, &mut App) + 'static) {
        self.on_open_providers = Some(Rc::new(handler));
    }

    /// Registers general settings shortcut callback.
    pub fn set_on_open_settings(&mut self, handler: impl Fn(&mut Window, &mut App) + 'static) {
        self.on_open_settings = Some(Rc::new(handler));
    }

    /// Registers keyboard shortcuts settings callback.
    pub fn set_on_open_shortcuts(&mut self, handler: impl Fn(&mut Window, &mut App) + 'static) {
        self.on_open_shortcuts = Some(Rc::new(handler));
    }

    fn matches_search(&self, session: &Session) -> bool {
        let needle = self.search_query.trim().to_lowercase();
        let matches_query = needle.is_empty()
            || session.title.to_lowercase().contains(&needle)
            || session.model.to_lowercase().contains(&needle);
        let matches_env = match self.env_filter {
            ExecutionEnv::Cloud => session.env == ExecutionEnv::Cloud,
            _ => session.env != ExecutionEnv::Cloud,
        };
        matches_query && matches_env
    }

    fn run_counts(&self) -> (usize, usize, Option<SessionId>) {
        let mut running = 0_usize;
        let mut needs_you = 0_usize;
        let mut first_active = None;
        for session in &self.sessions {
            if session.archived {
                continue;
            }
            if session.last_state.is_active() {
                running += 1;
                if first_active.is_none() {
                    first_active = Some(session.id.clone());
                }
            }
            if session.last_state == AgentExecutionState::ToolPendingApproval {
                needs_you += 1;
            }
        }
        (running, needs_you, first_active)
    }
}

impl Render for SidebarView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let on_toggle_sidebar = self.on_toggle_sidebar.clone();
        let on_palette = self.on_open_palette.clone();
        let on_new = self.on_new_session.clone();
        let on_folder = self.on_open_folder.clone();
        let on_folder_add = on_folder.clone();
        let on_integrations = self.on_open_integrations.clone();
        let on_settings_brand = self.on_open_settings.clone();
        let on_select_ws = self.on_select_workspace.clone();

        let colors = SidebarColors {
            fg: cx.theme().foreground,
            muted_fg: cx.theme().muted_foreground,
            border: cx.theme().border,
            bg: cx.theme().background,
            hover_bg: cx.theme().list_hover,
            active_bg: cx.theme().list_active,
            primary: cx.theme().primary,
            primary_fg: cx.theme().primary_foreground,
            success: cx.theme().colors.success,
            warning: cx.theme().colors.warning,
            info: cx.theme().colors.info,
            danger: cx.theme().colors.danger,
        };
        let sidebar_bg = cx.theme().sidebar;
        let now_ms = current_epoch_ms();
        let is_cloud = self.env_filter == ExecutionEnv::Cloud;

        let pinned_sessions: Vec<&Session> = self
            .sessions
            .iter()
            .filter(|s| s.archived == self.show_archived && s.pinned && self.matches_search(s))
            .collect();

        let other_sessions: Vec<&Session> = self
            .sessions
            .iter()
            .filter(|s| s.archived == self.show_archived && !s.pinned && self.matches_search(s))
            .collect();

        let assigned_to_expanded: BTreeSet<SessionId> = other_sessions
            .iter()
            .filter(|s| {
                s.workspace_id
                    .as_ref()
                    .is_some_and(|wid| self.expanded_workspaces.contains(wid))
            })
            .map(|s| s.id.clone())
            .collect();

        let loose_chats: Vec<&Session> = other_sessions
            .iter()
            .copied()
            .filter(|s| !assigned_to_expanded.contains(&s.id))
            .collect();

        v_flex()
            .w(px(240.))
            .h_full()
            .min_h_0()
            .flex_shrink_0()
            .py_1()
            .px_1()
            .gap_3()
            .bg(sidebar_bg)
            .child(Self::render_header(
                colors,
                on_settings_brand,
                on_toggle_sidebar,
            ))
            .child(self.render_search_box(colors, on_palette))
            .child(self.render_primary_nav(colors, on_new, on_folder, on_integrations))
            .child(Self::render_env_toggle(is_cloud, colors, cx))
            .child(
                v_flex()
                    .id("sidebar-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .gap_4()
                    .when(!pinned_sessions.is_empty(), |scroll| {
                        scroll.child(self.render_pinned_section(
                            pinned_sessions,
                            now_ms,
                            colors,
                            cx,
                        ))
                    })
                    .when(!is_cloud, |scroll| {
                        scroll.child(self.render_projects_section(
                            &other_sessions,
                            now_ms,
                            colors,
                            on_folder_add.as_ref(),
                            on_select_ws.as_ref(),
                            cx,
                        ))
                    })
                    .child(self.render_chats_section(loose_chats, is_cloud, now_ms, colors, cx)),
            )
            .child(self.render_bottom_cards(colors, cx))
    }
}
