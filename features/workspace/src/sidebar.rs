//! Left navigation sidebar styled to match the Kestrel Studio Stitch workspace chrome.

use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, CursorStyle, ElementId, Entity, Focusable as _, FontWeight,
    Hsla, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Render,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, px,
};
use openagent_protocol::{
    AgentExecutionState, ExecutionEnv, Session, SessionId, Workspace, WorkspaceId,
};
use openagent_theme::{card_shadow, motion_slide_x, openagent_mark, pulse_dot};
use std::collections::BTreeSet;
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

type SessionCallback = Rc<dyn Fn(&SessionId, &mut Window, &mut App)>;
type SessionRenameCallback = Rc<dyn Fn(&SessionId, &str, &mut Window, &mut App)>;
type WorkspaceCallback = Rc<dyn Fn(&WorkspaceId, &mut Window, &mut App)>;
type SimpleCallback = Rc<dyn Fn(&mut Window, &mut App)>;

#[derive(Clone, Copy)]
struct SidebarColors {
    fg: Hsla,
    muted_fg: Hsla,
    border: Hsla,
    bg: Hsla,
    hover_bg: Hsla,
    active_bg: Hsla,
    primary: Hsla,
    primary_fg: Hsla,
    success: Hsla,
    warning: Hsla,
    info: Hsla,
    danger: Hsla,
}

fn current_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| u64::try_from(d.as_millis()).ok())
        .unwrap_or(0)
}

fn format_relative_time(updated_at_ms: u64, now_ms: u64) -> String {
    if updated_at_ms == 0 || now_ms <= updated_at_ms {
        return "now".to_owned();
    }
    let secs = (now_ms - updated_at_ms) / 1000;
    if secs < 60 {
        "now".to_owned()
    } else if secs < 3600 {
        format!("{}m", secs / 60)
    } else if secs < 86_400 {
        format!("{}h", secs / 3600)
    } else {
        format!("{}d", secs / 86_400)
    }
}

fn action_icon_btn(
    id: ElementId,
    icon: IconName,
    color: Hsla,
    hover_color: Hsla,
    hover_bg: Hsla,
    on_click: SimpleCallback,
) -> impl IntoElement {
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .size(px(19.))
        .rounded(px(4.))
        .flex_shrink_0()
        .cursor(CursorStyle::PointingHand)
        .text_color(color)
        .hover(move |s| s.bg(hover_bg).text_color(hover_color))
        .child(Icon::new(icon).size(px(11.5)))
        .on_mouse_down(MouseButton::Left, |_, window, cx| {
            window.prevent_default();
            cx.stop_propagation();
        })
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            on_click(window, cx);
        })
}

fn nav_row(
    id: impl Into<ElementId>,
    icon: IconName,
    icon_color: Hsla,
    label: &'static str,
    active: bool,
    colors: SidebarColors,
    on_click: Option<SimpleCallback>,
) -> impl IntoElement {
    h_flex()
        .id(id.into())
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
        .child(
            Icon::new(icon)
                .size(px(14.5))
                .flex_shrink_0()
                .text_color(icon_color),
        )
        .child(
            div()
                .text_size(px(13.))
                .font_weight(if active {
                    FontWeight::MEDIUM
                } else {
                    FontWeight::NORMAL
                })
                .child(label),
        )
        .on_click(move |_, window, cx| {
            if let Some(cb) = &on_click {
                cb(window, cx);
            }
        })
}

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

    fn start_rename_session(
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

    fn commit_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

    fn cancel_rename(&mut self, cx: &mut Context<Self>) {
        if self.renaming_session.is_some() {
            self.renaming_session = None;
            self.rename_original_title.clear();
            cx.notify();
        }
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
                    .text_size(px(12.))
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
                    .text_size(px(11.))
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
                    .text_size(px(11.))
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

    fn render_chat_item(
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
                        .text_size(px(13.))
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
                            .text_size(px(11.5))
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

    fn render_bottom_cards(&self, colors: SidebarColors, cx: &Context<Self>) -> impl IntoElement {
        let on_providers = self.on_open_providers.clone();
        let on_settings = self.on_open_settings.clone();
        let on_settings_bell = self.on_open_settings.clone();
        let on_select_session = self.on_select_session.clone();
        let (running, needs_you, first_active) = self.run_counts();
        let total_chats = self.sessions.iter().filter(|s| !s.archived).count();

        let (dot_color, headline, subtitle, action_label, has_active) = if running > 0 {
            let head = if needs_you > 0 {
                format!("{running} running · {needs_you} needs you")
            } else {
                format!("{running} running")
            };
            (
                colors.info,
                head,
                "Agents keep going while you work.".to_owned(),
                "Open runs",
                true,
            )
        } else if !self.provider_connected {
            (
                colors.warning,
                "Setup needed".to_owned(),
                "Add an LLM provider to start chatting.".to_owned(),
                "Add provider",
                false,
            )
        } else {
            (
                colors.success,
                format!("{total_chats} chats · Ready"),
                self.provider_label.to_string(),
                "Open settings",
                false,
            )
        };

        v_flex()
            .px_1()
            .pt_3()
            .gap_3()
            .when(!self.status_card_dismissed, |col| {
                col.child(
                    v_flex()
                        .w_full()
                        .p_3()
                        .gap_1()
                        .rounded(px(12.))
                        .border_1()
                        .border_color(colors.border)
                        .bg(colors.bg)
                        .shadow(card_shadow())
                        .child(
                            h_flex()
                                .justify_between()
                                .items_center()
                                .gap_2()
                                .child(
                                    h_flex()
                                        .gap_2()
                                        .items_center()
                                        .min_w_0()
                                        .child(
                                            div()
                                                .size(px(8.))
                                                .rounded_full()
                                                .flex_shrink_0()
                                                .bg(dot_color),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(13.))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(colors.fg)
                                                .overflow_hidden()
                                                .text_ellipsis()
                                                .child(headline),
                                        ),
                                )
                                .child(
                                    div()
                                        .id("sidebar-status-dismiss")
                                        .cursor(CursorStyle::PointingHand)
                                        .text_color(colors.muted_fg)
                                        .hover(move |s| s.text_color(colors.fg))
                                        .child(Icon::new(IconName::X).size(px(13.)))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.status_card_dismissed = true;
                                            cx.notify();
                                        })),
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(colors.muted_fg)
                                .overflow_hidden()
                                .text_ellipsis()
                                .child(subtitle),
                        )
                        .child(
                            h_flex()
                                .id("sidebar-status-action")
                                .pt_1()
                                .gap_0p5()
                                .items_center()
                                .cursor(CursorStyle::PointingHand)
                                .text_size(px(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(colors.fg)
                                .hover(move |s| s.text_color(colors.info))
                                .child(action_label)
                                .child(Icon::new(IconName::ChevronRight).size(px(13.)))
                                .on_click(move |_, window, cx| {
                                    if has_active {
                                        if let (Some(sid), Some(cb)) =
                                            (&first_active, &on_select_session)
                                        {
                                            cb(sid, window, cx);
                                            return;
                                        }
                                    }
                                    if let Some(cb) = &on_providers {
                                        cb(window, cx);
                                    }
                                }),
                        ),
                )
            })
            // Profile & notifications row matching Stitch
            .child(
                h_flex()
                    .w_full()
                    .px_1()
                    .justify_between()
                    .items_center()
                    .child(
                        h_flex()
                            .id("sidebar-settings")
                            .gap_2()
                            .items_center()
                            .min_w_0()
                            .flex_1()
                            .cursor(CursorStyle::PointingHand)
                            .rounded(px(8.))
                            .py_1()
                            .px_1()
                            .hover(move |s| s.bg(colors.active_bg))
                            .child(
                                div()
                                    .size(px(32.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .flex_shrink_0()
                                    .rounded_full()
                                    .bg(colors.active_bg)
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(colors.fg)
                                    .child("OA"),
                            )
                            .child(
                                v_flex()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .text_size(px(13.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(colors.fg)
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .child("openagent"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(colors.muted_fg)
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .child(if self.provider_connected {
                                                "Connected"
                                            } else {
                                                "Local workspace"
                                            }),
                                    ),
                            )
                            .on_click(move |_, window, cx| {
                                if let Some(cb) = &on_settings {
                                    cb(window, cx);
                                }
                            }),
                    )
                    .child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .flex_shrink_0()
                            .child(
                                div()
                                    .id("sidebar-settings-switch")
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .size(px(26.))
                                    .rounded(px(6.))
                                    .cursor(CursorStyle::PointingHand)
                                    .text_color(colors.muted_fg)
                                    .hover(move |s| s.bg(colors.active_bg).text_color(colors.fg))
                                    .child(Icon::new(IconName::ChevronsUpDown).size(px(14.)))
                                    .on_click(move |_, window, cx| {
                                        if let Some(cb) = &on_settings_bell {
                                            cb(window, cx);
                                        }
                                    }),
                            )
                            .child(
                                div()
                                    .id("sidebar-notifications")
                                    .relative()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .size(px(26.))
                                    .rounded(px(6.))
                                    .cursor(CursorStyle::PointingHand)
                                    .text_color(colors.muted_fg)
                                    .hover(move |s| s.bg(colors.active_bg).text_color(colors.fg))
                                    .child(Icon::new(IconName::Bell).size(px(15.)))
                                    .when(needs_you > 0, |el| {
                                        el.child(
                                            div()
                                                .absolute()
                                                .top(px(-2.))
                                                .right(px(-2.))
                                                .min_w(px(15.))
                                                .h(px(15.))
                                                .px_1()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .rounded_full()
                                                .bg(colors.danger)
                                                .text_size(px(10.))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(colors.bg)
                                                .child(needs_you.to_string()),
                                        )
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.status_card_dismissed = false;
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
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

        let kbd_hint = if cfg!(target_os = "macos") {
            "⌘K"
        } else {
            "Ctrl+K"
        };

        v_flex()
            .w(px(240.))
            .h_full()
            .min_h_0()
            .flex_shrink_0()
            .py_1()
            .px_1()
            .gap_3()
            .bg(sidebar_bg)
            // Top header: brand mark + name + chevron | sidebar collapse icon
            .child(
                h_flex()
                    .px_1()
                    .justify_between()
                    .items_center()
                    .child(
                        h_flex()
                            .id("sidebar-brand-menu")
                            .gap_2()
                            .px_1()
                            .py_1()
                            .items_center()
                            .rounded(px(8.))
                            .cursor(CursorStyle::PointingHand)
                            .hover(move |s| s.bg(colors.active_bg))
                            .child(
                                div()
                                    .size(px(20.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(6.))
                                    .bg(colors.primary)
                                    .child(openagent_mark(px(12.), colors.primary_fg)),
                            )
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(colors.fg)
                                    .child("openagent"),
                            )
                            .child(
                                Icon::new(IconName::ChevronDown)
                                    .size(px(12.5))
                                    .text_color(colors.muted_fg),
                            )
                            .on_click(move |_, window, cx| {
                                if let Some(cb) = &on_settings_brand {
                                    cb(window, cx);
                                }
                            }),
                    )
                    .child(
                        div()
                            .id("sidebar-collapse-btn")
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(28.))
                            .rounded(px(8.))
                            .cursor(CursorStyle::PointingHand)
                            .text_color(colors.muted_fg)
                            .hover(move |s| s.bg(colors.active_bg).text_color(colors.fg))
                            .child(Icon::new(IconName::PanelLeft).size(px(15.)))
                            .on_click(move |_, window, cx| {
                                if let Some(cb) = &on_toggle_sidebar {
                                    cb(window, cx);
                                }
                            }),
                    ),
            )
            // Search input box with shortcut pill
            .child(
                h_flex()
                    .mx_0p5()
                    .h(px(32.))
                    .px_2()
                    .gap_2()
                    .items_center()
                    .rounded(px(8.))
                    .bg(colors.bg)
                    .border_1()
                    .border_color(colors.border)
                    .child(
                        Icon::new(IconName::Search)
                            .size(px(14.))
                            .text_color(colors.muted_fg),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&self.search_input).appearance(false)),
                    )
                    .child(
                        div()
                            .id("sidebar-search-shortcut")
                            .px_1()
                            .py_0p5()
                            .rounded(px(6.))
                            .bg(colors.hover_bg)
                            .text_size(px(10.5))
                            .text_color(colors.muted_fg)
                            .cursor(CursorStyle::PointingHand)
                            .hover(move |s| s.bg(colors.active_bg).text_color(colors.fg))
                            .child(kbd_hint)
                            .on_click(move |_, window, cx| {
                                cx.stop_propagation();
                                if let Some(cb) = &on_palette {
                                    cb(window, cx);
                                }
                            }),
                    ),
            )
            // Primary navigation
            .child(
                v_flex()
                    .gap_0p5()
                    .child(nav_row(
                        "sidebar-new-session",
                        IconName::Plus,
                        colors.muted_fg,
                        "New chat",
                        self.active_session.is_none(),
                        colors,
                        on_new,
                    ))
                    .child(nav_row(
                        "sidebar-nav-folders",
                        IconName::Folder,
                        colors.info,
                        "Folders",
                        false,
                        colors,
                        on_folder,
                    ))
                    .child(nav_row(
                        "sidebar-nav-integrations",
                        IconName::LayoutGrid,
                        colors.muted_fg,
                        "Integrations",
                        false,
                        colors,
                        on_integrations,
                    )),
            )
            // Local / Cloud segmented toggle
            .child(
                h_flex()
                    .w_full()
                    .p(px(2.))
                    .gap(px(2.))
                    .rounded(px(8.))
                    .bg(colors.active_bg)
                    .child(
                        h_flex()
                            .id("sidebar-env-local")
                            .flex_1()
                            .py_1()
                            .gap_1()
                            .items_center()
                            .justify_center()
                            .rounded(px(6.))
                            .cursor(CursorStyle::PointingHand)
                            .when(!is_cloud, |el| {
                                el.bg(colors.bg).shadow(card_shadow()).text_color(colors.fg)
                            })
                            .when(is_cloud, |el| el.text_color(colors.muted_fg))
                            .child(
                                Icon::new(IconName::Laptop)
                                    .size(px(13.))
                                    .text_color(colors.success),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .child("Local"),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.env_filter = ExecutionEnv::Local;
                                cx.notify();
                            })),
                    )
                    .child(
                        h_flex()
                            .id("sidebar-env-cloud")
                            .flex_1()
                            .py_1()
                            .gap_1()
                            .items_center()
                            .justify_center()
                            .rounded(px(6.))
                            .cursor(CursorStyle::PointingHand)
                            .when(is_cloud, |el| {
                                el.bg(colors.bg).shadow(card_shadow()).text_color(colors.fg)
                            })
                            .when(!is_cloud, |el| el.text_color(colors.muted_fg))
                            .child(
                                Icon::new(IconName::Cloud)
                                    .size(px(13.))
                                    .text_color(colors.info),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .child("Cloud"),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.env_filter = ExecutionEnv::Cloud;
                                cx.notify();
                            })),
                    ),
            )
            // Scrollable sections: Pinned, Projects, Chats
            .child(
                v_flex()
                    .id("sidebar-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .gap_4()
                    // Pinned section
                    .when(!pinned_sessions.is_empty(), |scroll| {
                        scroll.child(
                            v_flex()
                                .gap_0p5()
                                .child(
                                    div()
                                        .px_2()
                                        .pb_0p5()
                                        .text_size(px(11.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(colors.muted_fg)
                                        .child("Pinned"),
                                )
                                .children(
                                    pinned_sessions
                                        .into_iter()
                                        .map(|s| self.render_chat_item(s, false, now_ms, colors, cx)),
                                ),
                        )
                    })
                    // Projects section
                    .when(!is_cloud, |scroll| {
                        scroll.child(
                            v_flex()
                                .gap_0p5()
                                .child(
                                    h_flex()
                                        .justify_between()
                                        .items_center()
                                        .px_2()
                                        .pb_0p5()
                                        .child(
                                            div()
                                                .text_size(px(11.5))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(colors.muted_fg)
                                                .child("Projects"),
                                        )
                                        .child(
                                            div()
                                                .id("sidebar-add-workspace")
                                                .p_0p5()
                                                .rounded(px(4.))
                                                .cursor(CursorStyle::PointingHand)
                                                .text_color(colors.muted_fg)
                                                .hover(move |s| {
                                                    s.bg(colors.active_bg).text_color(colors.fg)
                                                })
                                                .child(Icon::new(IconName::Plus).size(px(12.)))
                                                .on_click(move |_, window, cx| {
                                                    if let Some(cb) = &on_folder_add {
                                                        cb(window, cx);
                                                    }
                                                }),
                                        ),
                                )
                                .when(self.workspaces.is_empty(), |col| {
                                    let on_empty_add = self.on_open_folder.clone();
                                    col.child(
                                        h_flex()
                                            .id("sidebar-empty-workspace")
                                            .w_full()
                                            .h(px(30.))
                                            .px_2()
                                            .gap_2()
                                            .items_center()
                                            .rounded(px(8.))
                                            .cursor(CursorStyle::PointingHand)
                                            .text_color(colors.muted_fg)
                                            .hover(move |s| {
                                                s.bg(colors.active_bg).text_color(colors.fg)
                                            })
                                            .child(Icon::new(IconName::FolderPlus).size(px(14.)))
                                            .child(div().text_size(px(13.)).child("Add folder…"))
                                            .on_click(move |_, window, cx| {
                                                if let Some(cb) = &on_empty_add {
                                                    cb(window, cx);
                                                }
                                            }),
                                    )
                                })
                                .children(self.workspaces.iter().map(|ws| {
                                    let ws_id = ws.id.clone();
                                    let ws_id_toggle = ws.id.clone();
                                    let expanded = self.expanded_workspaces.contains(&ws.id);
                                    let is_active = self.active_workspace.as_ref() == Some(&ws.id);
                                    let cb = on_select_ws.clone();
                                    let folder_icon = if expanded {
                                        IconName::FolderOpen
                                    } else {
                                        IconName::Folder
                                    };
                                    let children: Vec<&Session> = other_sessions
                                        .iter()
                                        .copied()
                                        .filter(|s| s.workspace_id.as_ref() == Some(&ws.id))
                                        .collect();
                                    let child_count = children.len();

                                    v_flex()
                                        .gap_0p5()
                                        .child(
                                            h_flex()
                                                .id(ElementId::from(format!(
                                                    "workspace-row-{}",
                                                    ws.id.as_str()
                                                )))
                                                .w_full()
                                                .h(px(30.))
                                                .px_2()
                                                .gap_2()
                                                .items_center()
                                                .rounded(px(8.))
                                                .cursor(CursorStyle::PointingHand)
                                                .text_color(colors.fg)
                                                .hover(move |s| s.bg(colors.active_bg))
                                                .child(
                                                    Icon::new(folder_icon)
                                                        .size(px(14.5))
                                                        .flex_shrink_0()
                                                        .text_color(colors.info),
                                                )
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .text_size(px(13.))
                                                        .font_weight(if is_active {
                                                            FontWeight::MEDIUM
                                                        } else {
                                                            FontWeight::NORMAL
                                                        })
                                                        .overflow_hidden()
                                                        .text_ellipsis()
                                                        .child(ws.name.clone()),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(11.5))
                                                        .text_color(colors.muted_fg)
                                                        .child(child_count.to_string()),
                                                )
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    if !this
                                                        .expanded_workspaces
                                                        .remove(&ws_id_toggle)
                                                    {
                                                        this.expanded_workspaces
                                                            .insert(ws_id_toggle.clone());
                                                    }
                                                    if let Some(handler) = &cb {
                                                        handler(&ws_id, window, cx);
                                                    }
                                                    cx.notify();
                                                })),
                                        )
                                        .when(expanded && !children.is_empty(), |sub| {
                                            sub.child(
                                                v_flex()
                                                    .ml(px(15.))
                                                    .pl_2p5()
                                                    .border_l_1()
                                                    .border_color(colors.border)
                                                    .gap_0p5()
                                                    .children(children.into_iter().map(|s| {
                                                        self.render_chat_item(
                                                            s, true, now_ms, colors, cx,
                                                        )
                                                    })),
                                            )
                                        })
                                })),
                        )
                    })
                    // Chats section
                    .child(
                        v_flex()
                            .gap_0p5()
                            .child(
                                h_flex()
                                    .justify_between()
                                    .items_center()
                                    .px_2()
                                    .pb_0p5()
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(colors.muted_fg)
                                            .child(if self.show_archived {
                                                "Archived"
                                            } else {
                                                "Chats"
                                            }),
                                    )
                                    .child(
                                        div()
                                            .id("sidebar-toggle-archived")
                                            .text_size(px(11.))
                                            .text_color(colors.muted_fg)
                                            .cursor(CursorStyle::PointingHand)
                                            .hover(move |s| s.text_color(colors.fg))
                                            .child(if self.show_archived {
                                                "Active"
                                            } else {
                                                "Archived"
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.show_archived = !this.show_archived;
                                                this.renaming_session = None;
                                                this.rename_original_title.clear();
                                                this.confirm_delete_session = None;
                                                this.hovered_session = None;
                                                cx.notify();
                                            })),
                                    ),
                            )
                            .when(loose_chats.is_empty(), |col| {
                                col.child(
                                    v_flex()
                                        .w_full()
                                        .px_2()
                                        .py_2()
                                        .gap_1p5()
                                        .child(
                                            div()
                                                .text_size(px(12.))
                                                .text_color(colors.muted_fg)
                                                .child(if is_cloud {
                                                    "Cloud sessions aren't configured yet."
                                                } else if self.show_archived {
                                                    "No archived chats."
                                                } else {
                                                    "No chats yet."
                                                }),
                                        )
                                        .when(is_cloud, |v| {
                                            v.child(
                                                div()
                                                    .id("sidebar-back-to-local")
                                                    .text_size(px(12.))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(colors.info)
                                                    .cursor(CursorStyle::PointingHand)
                                                    .child("Switch to Local")
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.env_filter = ExecutionEnv::Local;
                                                        cx.notify();
                                                    })),
                                            )
                                        }),
                                )
                            })
                            .children(
                                loose_chats
                                    .into_iter()
                                    .map(|s| self.render_chat_item(s, false, now_ms, colors, cx)),
                            ),
                    ),
            )
            // Bottom status card + profile row
            .child(self.render_bottom_cards(colors, cx))
    }
}
