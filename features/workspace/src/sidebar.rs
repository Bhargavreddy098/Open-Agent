//! Left navigation sidebar matching Electron's `Sidebar.tsx` 1:1.

use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, CursorStyle, ElementId, Entity, Focusable as _, FontWeight,
    Hsla, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Render,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, px,
};
use openagent_protocol::{AgentExecutionState, Session, SessionId, Workspace, WorkspaceId};
use std::rc::Rc;

type SessionCallback = Rc<dyn Fn(&SessionId, &mut Window, &mut App)>;
type SessionRenameCallback = Rc<dyn Fn(&SessionId, &str, &mut Window, &mut App)>;
type WorkspaceCallback = Rc<dyn Fn(&WorkspaceId, &mut Window, &mut App)>;
type SimpleCallback = Rc<dyn Fn(&mut Window, &mut App)>;

#[derive(Clone, Copy)]
struct SessionRowColors {
    fg: Hsla,
    muted_fg: Hsla,
    border: Hsla,
    bg: Hsla,
    hover_bg: Hsla,
    active_bg: Hsla,
    warning: Hsla,
    danger: Hsla,
    info: Hsla,
}

fn action_icon_btn(
    id: ElementId,
    icon: IconName,
    color: Hsla,
    hover_color: Hsla,
    hover_bg: Hsla,
    on_click: Rc<dyn Fn(&mut Window, &mut App)>,
) -> impl IntoElement {
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .size(px(20.))
        .rounded(px(4.))
        .flex_shrink_0()
        .cursor(CursorStyle::PointingHand)
        .text_color(color)
        .hover(move |s| s.bg(hover_bg).text_color(hover_color))
        .child(Icon::new(icon).size(px(12.)))
        .on_mouse_down(MouseButton::Left, |_, window, cx| {
            window.prevent_default();
            cx.stop_propagation();
        })
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            on_click(window, cx);
        })
}

fn session_status_color(
    state: AgentExecutionState,
    active: bool,
    colors: SessionRowColors,
) -> Hsla {
    match state {
        AgentExecutionState::Interrupted => colors.warning,
        AgentExecutionState::Error => colors.danger,
        s if s.is_active() => colors.info,
        _ if active => colors.fg,
        _ => colors.border,
    }
}

/// Stateful sidebar view holding the retained session filter and inline rename [`InputState`]s.
pub struct SidebarView {
    search_input: Entity<InputState>,
    rename_input: Entity<InputState>,
    search_query: String,
    show_archived: bool,
    workspaces_expanded: bool,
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
        let search_input = cx.new(|cx| InputState::new(window, cx).placeholder("Search sessions"));
        let rename_input = cx.new(|cx| InputState::new(window, cx).placeholder("Session title"));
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
            show_archived: false,
            workspaces_expanded: true,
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

    /// Updates displayed workspaces and notifies observers.
    pub fn set_workspaces(
        &mut self,
        workspaces: Vec<Workspace>,
        active: Option<WorkspaceId>,
        cx: &mut Context<Self>,
    ) {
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

    /// Updates the footer provider status label and indicator dot.
    pub fn set_provider_label(&mut self, label: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.provider_label = label.into();
        cx.notify();
    }

    /// Marks whether a provider and default model are connected.
    pub fn set_provider_connected(&mut self, connected: bool, cx: &mut Context<Self>) {
        self.provider_connected = connected;
        cx.notify();
    }

    /// Registers callbacks invoked by sidebar controls.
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
        self.rename_original_title = current_title.to_owned();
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

    fn filtered_sessions(&self) -> Vec<&Session> {
        let needle = self.search_query.trim().to_lowercase();
        let mut sessions: Vec<&Session> = self
            .sessions
            .iter()
            .filter(|session| session.archived == self.show_archived)
            .filter(|session| {
                needle.is_empty()
                    || session.title.to_lowercase().contains(&needle)
                    || session.model.to_lowercase().contains(&needle)
            })
            .collect();
        sessions.sort_by_key(|session| !session.pinned);
        sessions
    }

    fn workspace_name_for(&self, session: &Session) -> Option<&str> {
        let target = session.workspace_id.as_ref()?;
        self.workspaces
            .iter()
            .find(|w| &w.id == target)
            .map(|w| w.name.as_str())
    }

    fn subtitle_for(&self, session: &Session) -> String {
        self.workspace_name_for(session)
            .map(str::to_owned)
            .or_else(|| {
                if session.model.is_empty() {
                    None
                } else {
                    Some(session.model.clone())
                }
            })
            .unwrap_or_else(|| "Local session".to_owned())
    }

    fn render_rename_row(
        &self,
        session: &Session,
        colors: SessionRowColors,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let commit_cb: Rc<dyn Fn(&mut Window, &mut App)> = Rc::new({
            let view = cx.entity().downgrade();
            move |window, cx| {
                if let Some(entity) = view.upgrade() {
                    entity.update(cx, |this, cx| {
                        this.commit_rename(window, cx);
                    });
                }
            }
        });
        let cancel_cb: Rc<dyn Fn(&mut Window, &mut App)> = Rc::new({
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
            .py_1p5()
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
        colors: SessionRowColors,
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
            .py_2()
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
                    .child("Delete session?"),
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
        colors: SessionRowColors,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let sid_rename = session.id.clone();
        let title_rename = session.title.clone();
        let rename_view = cx.entity().downgrade();
        let on_rename_btn: Rc<dyn Fn(&mut Window, &mut App)> = Rc::new(move |window, cx| {
            if let Some(entity) = rename_view.upgrade() {
                entity.update(cx, |this, cx| {
                    this.start_rename_session(&sid_rename, &title_rename, window, cx);
                });
            }
        });

        let sid_pin = session.id.clone();
        let on_pin = self.on_toggle_pin_session.clone();
        let on_pin_btn: Rc<dyn Fn(&mut Window, &mut App)> = Rc::new(move |window, cx| {
            if let Some(handler) = &on_pin {
                handler(&sid_pin, window, cx);
            }
        });

        let sid_archive = session.id.clone();
        let on_archive = self.on_toggle_archive_session.clone();
        let on_archive_btn: Rc<dyn Fn(&mut Window, &mut App)> = Rc::new(move |window, cx| {
            if let Some(handler) = &on_archive {
                handler(&sid_archive, window, cx);
            }
        });

        let sid_delete = session.id.clone();
        let delete_view = cx.entity().downgrade();
        let on_delete_btn: Rc<dyn Fn(&mut Window, &mut App)> = Rc::new(move |_, cx| {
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

    fn render_session_row(
        &self,
        session: &Session,
        colors: SessionRowColors,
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
        let interrupted = session.last_state == AgentExecutionState::Interrupted;
        let show_actions = active || hovered;
        let cb = self.on_select_session.clone();
        let subtitle = self.subtitle_for(session);
        let dot_color = session_status_color(session.last_state, active, colors);
        let hover_view = cx.entity().downgrade();

        let actions = show_actions.then(|| self.render_session_actions(session, colors, cx));

        h_flex()
            .id(ElementId::from(format!(
                "session-row-{}",
                session.id.as_str()
            )))
            .w_full()
            .px_2()
            .py_2()
            .gap_2()
            .items_center()
            .rounded(px(6.))
            .cursor(CursorStyle::PointingHand)
            .when(active, |r| r.bg(colors.active_bg).text_color(colors.fg))
            .when(!active, |r| r.text_color(colors.muted_fg))
            .hover(move |s| s.bg(colors.hover_bg).text_color(colors.fg))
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
            .child(
                div()
                    .size(px(6.))
                    .rounded_full()
                    .flex_shrink_0()
                    .bg(dot_color),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_0p5()
                    .child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .min_w_0()
                            .when(session.pinned, |row| {
                                row.child(
                                    Icon::new(IconName::Pin)
                                        .size(px(11.))
                                        .flex_shrink_0()
                                        .text_color(if active {
                                            colors.fg
                                        } else {
                                            colors.muted_fg
                                        }),
                                )
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if active { colors.fg } else { colors.muted_fg })
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .child(session.title.clone()),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .min_w_0()
                            .when(interrupted, |row| {
                                row.child(
                                    h_flex()
                                        .gap_0p5()
                                        .items_center()
                                        .flex_shrink_0()
                                        .text_color(colors.warning)
                                        .child(Icon::new(IconName::Pause).size(px(10.)))
                                        .child(
                                            div()
                                                .text_size(px(10.))
                                                .font_weight(FontWeight::MEDIUM)
                                                .child("Interrupted"),
                                        ),
                                )
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(px(11.))
                                    .text_color(colors.muted_fg)
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .child(subtitle),
                            ),
                    ),
            )
            .when_some(actions, gpui_kit::ParentElement::child)
            .on_click(move |_, window, cx| {
                if let Some(handler) = &cb {
                    handler(&sid, window, cx);
                }
            })
            .into_any_element()
    }
}

impl Render for SidebarView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let on_new = self.on_new_session.clone();
        let on_folder = self.on_open_folder.clone();
        let on_folder_add = on_folder.clone();
        let on_providers = self.on_open_providers.clone();
        let on_settings = self.on_open_settings.clone();
        let on_shortcuts = self.on_open_shortcuts.clone();
        let on_select_ws = self.on_select_workspace.clone();

        let fg = cx.theme().foreground;
        let muted_fg = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let bg = cx.theme().background;
        let hover_bg = cx.theme().list_hover;
        let active_bg = cx.theme().list_active;
        let sidebar_bg = cx.theme().sidebar;
        let sidebar_border = cx.theme().sidebar_border;
        let row_colors = SessionRowColors {
            fg,
            muted_fg,
            border,
            bg,
            hover_bg,
            active_bg,
            warning: cx.theme().colors.warning,
            danger: cx.theme().colors.danger,
            info: cx.theme().colors.info,
        };

        let filtered = self.filtered_sessions();
        let ws_chevron = if self.workspaces_expanded {
            IconName::ChevronDown
        } else {
            IconName::ChevronRight
        };

        v_flex()
            .w(px(268.))
            .h_full()
            .min_h_0()
            .flex_shrink_0()
            .bg(sidebar_bg)
            .border_r_1()
            .border_color(sidebar_border)
            // Top section: full-width pill New session + pill Search sessions
            .child(
                v_flex()
                    .px_3()
                    .pt_2()
                    .pb_3()
                    .gap_2p5()
                    .child(
                        h_flex()
                            .id("sidebar-new-session")
                            .w_full()
                            .h(px(38.))
                            .px_5()
                            .gap_2()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .border_1()
                            .border_color(border)
                            .text_color(fg)
                            .cursor(CursorStyle::PointingHand)
                            .hover(move |s| s.bg(hover_bg))
                            .child(Icon::new(IconName::Plus).size(px(15.)))
                            .child(
                                div()
                                    .text_size(px(14.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .child("New session"),
                            )
                            .on_click(move |_, window, cx| {
                                if let Some(cb) = &on_new {
                                    cb(window, cx);
                                }
                            }),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .h(px(36.))
                            .px_3p5()
                            .gap_2()
                            .items_center()
                            .rounded_full()
                            .border_1()
                            .border_color(border)
                            .child(Icon::new(IconName::Search).size(px(14.)).text_color(fg))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(Input::new(&self.search_input).appearance(false)),
                            ),
                    ),
            )
            // Scrollable middle: Workspaces + Sessions
            .child(
                v_flex()
                    .id("sidebar-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px_2()
                    .pb_2()
                    .gap_3()
                    // WORKSPACES section
                    .child(
                        v_flex()
                            .gap_1()
                            .child(
                                h_flex()
                                    .justify_between()
                                    .items_center()
                                    .px_1p5()
                                    .py_1()
                                    .child(
                                        h_flex()
                                            .id("sidebar-toggle-workspaces")
                                            .gap_1()
                                            .items_center()
                                            .cursor(CursorStyle::PointingHand)
                                            .text_color(muted_fg)
                                            .hover(move |s| s.text_color(fg))
                                            .child(Icon::new(ws_chevron).size(px(12.)))
                                            .child(
                                                div()
                                                    .text_size(px(11.))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child("WORKSPACES"),
                                            )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.workspaces_expanded = !this.workspaces_expanded;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        div()
                                            .id("sidebar-add-workspace")
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .p_1()
                                            .rounded(px(6.))
                                            .cursor(CursorStyle::PointingHand)
                                            .text_color(muted_fg)
                                            .hover(move |s| s.bg(hover_bg).text_color(fg))
                                            .child(Icon::new(IconName::FolderPlus).size(px(14.)))
                                            .on_click(move |_, window, cx| {
                                                if let Some(cb) = &on_folder_add {
                                                    cb(window, cx);
                                                }
                                            }),
                                    ),
                            )
                            .when(self.workspaces_expanded, |col| {
                                if self.workspaces.is_empty() {
                                    let on_folder_empty = on_folder.clone();
                                    col.child(
                                        h_flex()
                                            .id("sidebar-empty-workspace")
                                            .w_full()
                                            .px_2p5()
                                            .py_2()
                                            .gap_2()
                                            .items_center()
                                            .rounded(px(8.))
                                            .border_1()
                                            .border_color(border)
                                            .border_dashed()
                                            .cursor(CursorStyle::PointingHand)
                                            .text_color(muted_fg)
                                            .hover(move |s| s.text_color(fg).bg(hover_bg))
                                            .child(Icon::new(IconName::FolderOpen).size(px(14.)))
                                            .child(
                                                div()
                                                    .text_size(px(12.))
                                                    .child("Open a project folder..."),
                                            )
                                            .on_click(move |_, window, cx| {
                                                if let Some(cb) = &on_folder_empty {
                                                    cb(window, cx);
                                                }
                                            }),
                                    )
                                } else {
                                    let mut list = col.gap_0p5();
                                    for ws in &self.workspaces {
                                        let ws_id = ws.id.clone();
                                        let active = self.active_workspace.as_ref() == Some(&ws.id);
                                        let cb = on_select_ws.clone();
                                        list = list.child(
                                            h_flex()
                                                .id(ElementId::from(format!(
                                                    "workspace-row-{}",
                                                    ws.id.as_str()
                                                )))
                                                .w_full()
                                                .px_2()
                                                .py_1p5()
                                                .gap_2()
                                                .items_center()
                                                .rounded(px(8.))
                                                .cursor(CursorStyle::PointingHand)
                                                .when(active, |r| {
                                                    r.bg(sidebar_bg).text_color(fg)
                                                })
                                                .when(!active, |r| r.text_color(muted_fg))
                                                .hover(move |s| s.bg(hover_bg).text_color(fg))
                                                .child(
                                                    Icon::new(IconName::FolderOpen)
                                                        .size(px(14.))
                                                        .text_color(if active {
                                                            fg
                                                        } else {
                                                            muted_fg
                                                        }),
                                                )
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .text_size(px(12.))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .overflow_hidden()
                                                        .text_ellipsis()
                                                        .child(ws.name.clone()),
                                                )
                                                .when_some(ws.default_branch.clone(), |r, branch| {
                                                    r.child(
                                                        h_flex()
                                                            .gap_0p5()
                                                            .items_center()
                                                            .text_color(muted_fg)
                                                            .child(
                                                                Icon::new(IconName::GitBranch)
                                                                    .size(px(11.)),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(px(10.))
                                                                    .child(branch),
                                                            ),
                                                    )
                                                })
                                                .on_click(move |_, window, cx| {
                                                    if let Some(handler) = &cb {
                                                        handler(&ws_id, window, cx);
                                                    }
                                                }),
                                        );
                                    }
                                    list
                                }
                            }),
                    )
                    // SESSIONS section
                    .child(
                        v_flex()
                            .gap_1()
                            .child(
                                h_flex()
                                    .justify_between()
                                    .items_center()
                                    .px_1p5()
                                    .py_1()
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(muted_fg)
                                            .child(if self.show_archived {
                                                "ARCHIVED"
                                            } else {
                                                "SESSIONS"
                                            }),
                                    )
                                    .child(
                                        div()
                                            .id("sidebar-toggle-archived")
                                            .text_size(px(11.))
                                            .text_color(muted_fg)
                                            .cursor(CursorStyle::PointingHand)
                                            .hover(move |s| s.text_color(fg))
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
                            .when(filtered.is_empty(), |col| {
                                col.child(
                                    div()
                                        .w_full()
                                        .px_2p5()
                                        .py_4()
                                        .text_center()
                                        .text_size(px(12.))
                                        .text_color(muted_fg)
                                        .child(if self.show_archived {
                                            "No archived sessions."
                                        } else {
                                            "No sessions yet. Start coding above!"
                                        }),
                                )
                            })
                            .children(filtered.into_iter().map(|session| {
                                self.render_session_row(session, row_colors, cx)
                            })),
                    ),
            )
            // Bottom footer: KeyRound provider status + Settings & Keyboard icon
            .child(
                v_flex()
                    .p_2p5()
                    .gap_1()
                    .child(
                        h_flex()
                            .id("sidebar-provider-status")
                            .w_full()
                            .px_3()
                            .py_1p5()
                            .justify_between()
                            .items_center()
                            .rounded_full()
                            .cursor(CursorStyle::PointingHand)
                            .hover(move |s| s.bg(hover_bg))
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .min_w_0()
                                    .child(
                                        Icon::new(IconName::KeyRound)
                                            .size(px(14.))
                                            .text_color(fg),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(13.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(muted_fg)
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .child(self.provider_label.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .size(px(6.))
                                    .rounded_full()
                                    .flex_shrink_0()
                                    .bg(if self.provider_connected { fg } else { border }),
                            )
                            .on_click(move |_, window, cx| {
                                if let Some(cb) = &on_providers {
                                    cb(window, cx);
                                }
                            }),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .child(
                                h_flex()
                                    .id("sidebar-settings")
                                    .flex_1()
                                    .px_3()
                                    .py_1p5()
                                    .gap_2()
                                    .items_center()
                                    .rounded_full()
                                    .cursor(CursorStyle::PointingHand)
                                    .text_color(muted_fg)
                                    .hover(move |s| s.bg(hover_bg).text_color(fg))
                                    .child(Icon::new(IconName::Settings).size(px(14.)))
                                    .child(
                                        div()
                                            .text_size(px(13.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .child("Settings"),
                                    )
                                    .on_click(move |_, window, cx| {
                                        if let Some(cb) = &on_settings {
                                            cb(window, cx);
                                        }
                                    }),
                            )
                            .child(
                                div()
                                    .id("sidebar-shortcuts")
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .p_1p5()
                                    .rounded_full()
                                    .cursor(CursorStyle::PointingHand)
                                    .text_color(muted_fg)
                                    .hover(move |s| s.bg(hover_bg).text_color(fg))
                                    .child(Icon::new(IconName::Keyboard).size(px(14.)))
                                    .on_click(move |_, window, cx| {
                                        if let Some(cb) = &on_shortcuts {
                                            cb(window, cx);
                                        }
                                    }),
                            ),
                    ),
            )
    }
}
