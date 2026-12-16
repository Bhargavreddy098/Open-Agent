//! Workspace shell: navigation, shortcuts, appearance, runtime status,
//! provider settings, and the embedded Chat/Agent view.

pub mod accessibility;

use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IconName, Selectable as _, Theme, ThemeMode,
    WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    scroll::ScrollableElement as _,
    sidebar::{Sidebar, SidebarMenu, SidebarToggleButton},
    v_flex,
};
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Context, Entity, FocusHandle, FontWeight, Hsla, IntoElement, KeyBinding, Render,
    SharedString, Subscription, TestSupportExt as _, Window, actions, div,
};

use crate::contracts::{
    GatewayLifecycleState, GatewayMode, GatewayStatus, HostStatus, ProviderConnectionHealth,
    SidecarLifecycleState, SidecarStatus, VaultState, VaultStatus, sanitize_detail,
};
use crate::features::{chat, providers};
use crate::platform::host::HostRuntime;
use crate::platform::preferences::{
    ALLOWED_TEXT_SCALES, AppearanceMode, Preferences, PreferencesStore, ReduceMotionMode,
    sanitize_text_scale,
};

/// How often the shell re-reads the in-memory host snapshot.
const HOST_POLL_INTERVAL: Duration = Duration::from_millis(400);

/// Key context for workspace-level keyboard shortcuts.
pub const WORKSPACE_CONTEXT: &str = "Workspace";

actions!(workspace, [ToggleSettings, ToggleModelPicker, EscapeAction]);

/// Registers workspace keybindings (`Ctrl+,`, `Ctrl+/`, `Esc`).
///
/// Must be called before opening windows so shortcuts work from any view inside
/// the workspace.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-,", ToggleSettings, Some(WORKSPACE_CONTEXT)),
        KeyBinding::new("cmd-,", ToggleSettings, Some(WORKSPACE_CONTEXT)),
        KeyBinding::new("ctrl-/", ToggleModelPicker, Some(WORKSPACE_CONTEXT)),
        KeyBinding::new("cmd-/", ToggleModelPicker, Some(WORKSPACE_CONTEXT)),
        KeyBinding::new("escape", EscapeAction, Some(WORKSPACE_CONTEXT)),
    ]);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SettingsPage {
    General,
    Providers,
    Connections,
    Shortcuts,
}

impl SettingsPage {
    fn scroll_id(self) -> &'static str {
        match self {
            Self::General => "general-scroll",
            Self::Providers => "catalog-scroll",
            Self::Connections => "connections-scroll",
            Self::Shortcuts => "shortcuts-scroll",
        }
    }
}

/// The single owner of shell navigation, preferences, host snapshot, and the
/// embedded feature views.
pub struct WorkspaceView {
    settings_page: SettingsPage,
    settings_open: bool,
    sidebar_collapsed: bool,
    chat: Entity<chat::ChatView>,
    dark_mode: bool,
    host: Option<Arc<HostRuntime>>,
    host_error: Option<String>,
    host_status: HostStatus,
    was_sidecar_running: bool,
    providers: Option<Entity<providers::ProviderPanel>>,
    preferences_store: PreferencesStore,
    appearance: AppearanceMode,
    text_scale_percent: u16,
    reduce_motion: ReduceMotionMode,
    preferences_warning: Option<String>,
    focus_handle: FocusHandle,
    settings_nav_focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl WorkspaceView {
    /// Builds a workspace without a background host. Used by tests that only
    /// exercise the window.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::with_host(None, window, cx)
    }

    /// Builds the workspace and starts polling the host snapshot.
    pub fn with_host(
        host: Option<Arc<HostRuntime>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::with_host_and_panel(host, None, None, window, cx)
    }

    /// Builds the workspace with an optional host startup error and an optional
    /// providers panel composed by the application shell.
    pub fn with_host_and_panel(
        host: Option<Arc<HostRuntime>>,
        host_error: Option<String>,
        providers: Option<Entity<providers::ProviderPanel>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let chat = cx.new(|cx| chat::ChatView::new(host.clone(), None, window, cx));
        Self::build(
            host,
            host_error,
            providers,
            chat,
            PreferencesStore::default_location(),
            false,
            window,
            cx,
        )
    }

    /// Builds the workspace with an explicit preferences store, loading the
    /// saved appearance and applying it before the first frame.
    pub fn with_preferences(
        host: Option<Arc<HostRuntime>>,
        host_error: Option<String>,
        providers: Option<Entity<providers::ProviderPanel>>,
        store: PreferencesStore,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let chat = cx.new(|cx| chat::ChatView::new(host.clone(), None, window, cx));
        Self::build(host, host_error, providers, chat, store, true, window, cx)
    }

    /// Builds the workspace with an injected `ChatActions` and initial target.
    /// Used by UI integration tests.
    pub fn with_chat_actions(
        actions: Option<Arc<dyn chat::ChatActions>>,
        target: Option<chat::ChatTarget>,
        providers: Option<Entity<providers::ProviderPanel>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let chat = cx.new(|cx| chat::ChatView::with_actions(actions, target, window, cx));
        Self::build(
            None,
            None,
            providers,
            chat,
            PreferencesStore::default_location(),
            false,
            window,
            cx,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn build(
        host: Option<Arc<HostRuntime>>,
        host_error: Option<String>,
        providers: Option<Entity<providers::ProviderPanel>>,
        chat: Entity<chat::ChatView>,
        store: PreferencesStore,
        apply_saved_appearance: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut subscriptions = Vec::new();
        subscriptions.push(cx.subscribe_in(
            &chat,
            window,
            |this, _, _: &chat::OpenProviders, window, cx| {
                this.open_settings(SettingsPage::Providers, window, cx);
            },
        ));
        if let Some(panel) = &providers {
            let select_sub = cx.subscribe_in(
                panel,
                window,
                |this, _panel, event: &providers::ModelSelected, window, cx| {
                    let target =
                        chat::ChatTarget::new(event.connection_id.clone(), event.model_id.clone())
                            .with_provider_name(event.display_name.clone());
                    if this.settings_open {
                        window.close_dialog(cx);
                        this.settings_open = false;
                    }
                    this.chat.update(cx, |chat, cx| {
                        chat.set_target(Some(target), cx);
                        chat.focus_composer(window, cx);
                    });

                    cx.notify();
                },
            );
            let models_sub = cx.subscribe(
                panel,
                |this, _panel, event: &providers::AvailableModelsUpdated, cx| {
                    let models = event.0.clone();
                    this.chat.update(cx, |chat, cx| {
                        chat.set_available_models(models, cx);
                    });
                    cx.notify();
                },
            );
            let alias_sub = cx.subscribe(
                panel,
                |this, _panel, event: &providers::AliasUpdated, cx| {
                    this.commit_alias(event.provider_id.clone(), event.alias.clone(), cx);
                },
            );
            subscriptions.push(cx.subscribe(
                &panel.read(cx).catalog().clone(),
                |this, _, _: &providers::ConnectRequested, cx| {
                    this.settings_page = SettingsPage::Connections;
                    cx.notify();
                },
            ));
            subscriptions.push(cx.subscribe(
                &panel.read(cx).catalog().clone(),
                |this, _, _: &providers::CustomConnectRequested, cx| {
                    this.settings_page = SettingsPage::Connections;
                    cx.notify();
                },
            ));
            subscriptions.push(select_sub);
            subscriptions.push(models_sub);
            subscriptions.push(alias_sub);
        }

        let host_error = host_error.map(|error| sanitize_detail(&error));
        let mut host_status = host.as_ref().map(|host| host.status()).unwrap_or_default();
        if host.is_none()
            && let Some(error) = &host_error
        {
            host_status.sidecar.state = SidecarLifecycleState::Error;
            host_status.sidecar.last_error = Some(error.clone());
        }

        let is_running = host_status.sidecar.state == SidecarLifecycleState::Running;
        if host.is_some() {
            chat.update(cx, |chat, cx| chat.set_runtime_ready(is_running, cx));
        }
        if is_running && let Some(panel) = &providers {
            panel.update(cx, |panel, cx| panel.load_all(cx));
        }

        if let Some(host) = host.clone() {
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(HOST_POLL_INTERVAL).await;

                    let next = host.status();
                    let updated = this.update(cx, |this, cx| {
                        if this.host_status != next {
                            this.host_status = next.clone();
                            let now_running = next.sidecar.state == SidecarLifecycleState::Running;
                            if now_running != this.was_sidecar_running {
                                this.was_sidecar_running = now_running;
                                this.chat.update(cx, |chat, cx| {
                                    chat.set_runtime_ready(now_running, cx);
                                });
                                if now_running && let Some(panel) = &this.providers {
                                    panel.update(cx, |panel, cx| panel.load_all(cx));
                                }
                            }
                            cx.notify();
                        }
                    });
                    if updated.is_err() {
                        // The view was released; stop polling.
                        return;
                    }
                }
            })
            .detach();
        }

        let focus_handle = cx.focus_handle();
        let focus_lost = cx.on_focus_lost(window, |this, window, cx| {
            let target = window
                .focus_lost_restore_target(cx)
                .unwrap_or_else(|| this.focus_handle.clone());
            target.focus(window, cx);
        });
        subscriptions.push(focus_lost);
        focus_handle.focus(window, cx);

        let mut view = Self {
            settings_page: SettingsPage::General,
            settings_open: false,
            sidebar_collapsed: false,
            chat,
            dark_mode: false,
            host,
            host_error,
            host_status,
            was_sidecar_running: is_running,
            providers,
            preferences_store: store,
            appearance: AppearanceMode::System,
            text_scale_percent: 100,
            reduce_motion: ReduceMotionMode::System,
            preferences_warning: None,
            focus_handle,
            settings_nav_focus: cx.focus_handle().tab_stop(true),
            _subscriptions: subscriptions,
        };

        if apply_saved_appearance {
            let saved = view.preferences_store.load();
            view.appearance = saved.appearance;
            view.dark_mode = saved.appearance == AppearanceMode::Dark;
            view.text_scale_percent = sanitize_text_scale(saved.text_scale_percent);
            view.reduce_motion = saved.reduce_motion;
            view.apply_appearance(saved.appearance, window, cx);
            view.apply_text_scale(view.text_scale_percent, cx);
            view.apply_reduce_motion(view.reduce_motion, cx);
            view.apply_aliases(saved.provider_aliases, cx);
        } else {
            // No stored preferences: the first launch still has to meet the
            // contrast contract on the theme's own defaults.
            Self::normalize_tokens(cx);
        }

        view
    }

    /// Pushes a provider alias map into every provider surface.
    fn apply_aliases(
        &mut self,
        aliases: std::collections::BTreeMap<String, String>,
        cx: &mut Context<Self>,
    ) {
        if let Some(panel) = &self.providers {
            panel.update(cx, |panel, cx| panel.set_aliases(aliases, cx));
        }
    }

    /// Persists and applies a display alias, keeping the provider surfaces in step.
    pub fn commit_alias(
        &mut self,
        provider_id: String,
        alias: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let mut preferences = self.preferences_store.load();
        match alias {
            Some(alias) => {
                preferences.provider_aliases.insert(provider_id, alias);
            }
            None => {
                preferences.provider_aliases.remove(&provider_id);
            }
        }
        self.preferences_warning = match self.preferences_store.save(&preferences) {
            Ok(()) => None,
            Err(error) => Some(error.message),
        };
        self.apply_aliases(preferences.provider_aliases, cx);
        cx.notify();
    }

    /// Applies the text zoom by scaling the theme's base font size.
    ///
    /// The Base root derives the window `rem` size from this value each frame,
    /// so every `rem`-based size on screen follows it.
    fn apply_text_scale(&mut self, percent: u16, cx: &mut App) {
        let scale = sanitize_text_scale(percent) as f32 / 100.0;
        Theme::update(cx, |theme| {
            theme.font_size = gpui_kit::px(16.0 * scale);
            theme.mono_font_size = gpui_kit::px(13.0 * scale);
        });
    }

    /// Applies the motion preference; `System` keeps the platform's own answer.
    fn apply_reduce_motion(&mut self, mode: ReduceMotionMode, cx: &mut App) {
        match mode {
            ReduceMotionMode::System => {}
            ReduceMotionMode::Reduce => cx.set_reduce_motion(true),
            ReduceMotionMode::Allow => cx.set_reduce_motion(false),
        }
    }

    /// Current text zoom percentage.
    pub fn text_scale_percent(&self) -> u16 {
        self.text_scale_percent
    }

    /// Current motion preference.
    pub fn reduce_motion_mode(&self) -> ReduceMotionMode {
        self.reduce_motion
    }

    /// The embedded chat view.
    pub fn chat(&self) -> &Entity<chat::ChatView> {
        &self.chat
    }

    /// Server run id of an active Agent run, if any (used on quit).
    pub fn active_run_id(&self, cx: &App) -> Option<String> {
        self.chat
            .read(cx)
            .session()
            .active_run_id()
            .map(str::to_owned)
    }

    /// Current appearance preference.
    pub fn appearance(&self) -> AppearanceMode {
        self.appearance
    }

    /// Last preferences write failure, if any.
    pub fn preferences_warning(&self) -> Option<&str> {
        self.preferences_warning.as_deref()
    }

    /// Applies an appearance mode to the window and global theme.
    fn apply_appearance(
        &mut self,
        mode: AppearanceMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let resolved = match mode {
            AppearanceMode::Light => ThemeMode::Light,
            AppearanceMode::Dark => ThemeMode::Dark,
            AppearanceMode::System => match window.appearance() {
                gpui_kit::WindowAppearance::Dark | gpui_kit::WindowAppearance::VibrantDark => {
                    ThemeMode::Dark
                }
                _ => ThemeMode::Light,
            },
        };
        Theme::change(resolved, None, cx);
        // Loading a theme reinstalls its typography and colours, so the
        // contrast patch and the text zoom are re-applied after it.
        Self::normalize_tokens(cx);
        self.apply_text_scale(self.text_scale_percent, cx);
    }

    /// Raises the theme's text and boundary tokens to their WCAG floors.
    fn normalize_tokens(cx: &mut App) {
        Theme::update(cx, accessibility::apply_accessible_tokens);
    }

    /// Number of messages accepted into the transcript.
    pub fn message_count(&self, cx: &App) -> usize {
        self.chat.read(cx).session().messages().len()
    }

    /// Current transcript text, in send order.
    pub fn messages<'a>(&self, cx: &'a App) -> Vec<&'a str> {
        self.chat
            .read(cx)
            .session()
            .messages()
            .iter()
            .map(|message| message.content.as_str())
            .collect()
    }

    /// Current draft text held by the composer input.
    pub fn draft_value(&self, cx: &App) -> SharedString {
        self.chat.read(cx).draft_value(cx)
    }

    /// Whether the shell is currently in dark mode.
    pub fn is_dark_mode(&self) -> bool {
        self.dark_mode
    }

    fn clear_form(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(panel) = &self.providers {
            panel
                .read(cx)
                .connections()
                .clone()
                .update(cx, |connections, cx| connections.cancel_form(window, cx));
        }
    }

    fn open_settings(&mut self, page: SettingsPage, window: &mut Window, cx: &mut Context<Self>) {
        self.settings_page = page;
        self.settings_open = true;
        if page == SettingsPage::General {
            self.settings_nav_focus.focus(window, cx);
        }
        let workspace = cx.entity();
        window.open_dialog(cx, move |dialog, window, cx| {
            let body = workspace.update(cx, |view, cx| {
                view.render_settings(window, cx).into_any_element()
            });
            let owner = workspace.clone();
            dialog
                .title("Settings")
                .centered()
                .width(
                    (window.viewport_size().width - window.rem_size() * 2.)
                        .min(window.rem_size() * 56.),
                )
                .child(body)
                .on_close(move |_, window, cx| {
                    owner.update(cx, |view, cx| {
                        view.settings_open = false;
                        view.clear_form(window, cx);
                        cx.notify();
                    });
                })
        });
        cx.notify();
    }

    fn on_toggle_settings(
        &mut self,
        _: &ToggleSettings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.settings_open {
            window.close_dialog(cx);
        } else {
            self.open_settings(SettingsPage::General, window, cx);
        }
    }

    fn on_toggle_model_picker(
        &mut self,
        _: &ToggleModelPicker,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.chat
            .update(cx, |chat, cx| chat.toggle_model_picker(window, cx));
        cx.notify();
    }

    fn on_escape(&mut self, _: &EscapeAction, window: &mut Window, cx: &mut Context<Self>) {
        self.chat.update(cx, |chat, cx| {
            let _ = chat.handle_escape(window, cx);
        });
    }

    /// Sets and persists the appearance preference.
    pub fn set_appearance(
        &mut self,
        mode: AppearanceMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.appearance = mode;
        self.dark_mode = mode == AppearanceMode::Dark;
        self.save_preferences(cx, |preferences| preferences.appearance = mode);
        self.apply_appearance(mode, window, cx);
        cx.notify();
    }

    /// Sets and persists the text zoom, then rescales the window.
    pub fn set_text_scale(&mut self, percent: u16, cx: &mut Context<Self>) {
        let percent = sanitize_text_scale(percent);
        self.text_scale_percent = percent;
        self.save_preferences(cx, |preferences| preferences.text_scale_percent = percent);
        self.apply_text_scale(percent, cx);
        cx.notify();
    }

    /// Sets and persists the motion preference.
    pub fn set_reduce_motion_mode(&mut self, mode: ReduceMotionMode, cx: &mut Context<Self>) {
        self.reduce_motion = mode;
        self.save_preferences(cx, |preferences| preferences.reduce_motion = mode);
        self.apply_reduce_motion(mode, cx);
        cx.notify();
    }

    /// Applies one change to the stored preferences and records any write failure.
    fn save_preferences(&mut self, cx: &mut Context<Self>, edit: impl FnOnce(&mut Preferences)) {
        let mut preferences = self.preferences_store.load();
        edit(&mut preferences);
        self.preferences_warning = match self.preferences_store.save(&preferences) {
            Ok(()) => None,
            Err(error) => Some(error.message),
        };
        cx.notify();
    }

    fn open_about_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.open_dialog(cx, |dialog, _, _| {
            dialog
                .title("About OpenAgent")
                .child(div().id("about-content").test_support().child(concat!(
                    "OpenAgent ",
                    env!("CARGO_PKG_VERSION"),
                    " · Native desktop for Windows"
                )))
        });
    }

    /// Stops any active chat stream, resets cached models, and asks the host to
    /// restart the sidecar.
    fn restart_sidecar(&mut self, cx: &mut Context<Self>) {
        self.chat
            .update(cx, |chat, cx| chat.stop(chat::StopReason::Restart, cx));
        if let Some(panel) = &self.providers {
            panel.update(cx, |panel, cx| panel.reset_on_restart(cx));
        }
        if let Some(host) = &self.host {
            self.was_sidecar_running = false;
            self.chat
                .update(cx, |chat, cx| chat.set_runtime_ready(false, cx));
            host.restart_sidecar();
            cx.notify();
        }
    }

    /// One motion choice in the three-way control.
    fn render_motion_button(
        &self,
        id: &'static str,
        label: &'static str,
        mode: ReduceMotionMode,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        Button::new(id)
            .label(label)
            .outline()
            .selected(self.reduce_motion == mode)
            .on_click(cx.listener(move |this, _, _, cx| this.set_reduce_motion_mode(mode, cx)))
    }

    /// One appearance choice in the three-way control.
    fn render_appearance_button(
        &self,
        id: &'static str,
        label: &'static str,
        mode: AppearanceMode,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        Button::new(id)
            .label(label)
            .outline()
            .icon(match mode {
                AppearanceMode::Light => IconName::Sun,
                AppearanceMode::Dark => IconName::Moon,
                AppearanceMode::System => IconName::Settings,
            })
            .selected(self.appearance == mode)
            .on_click(cx.listener(move |this, _, window, cx| this.set_appearance(mode, window, cx)))
    }

    fn render_sidebar(&self, narrow: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let compact = narrow || self.sidebar_collapsed;
        let theme = cx.theme();
        let running = self.host_status.sidecar.state == SidecarLifecycleState::Running;
        let status_color = tone_color(sidecar_readiness(&self.host_status.sidecar).tone, cx);
        let count = self.message_count(cx);
        let title = self
            .chat
            .read(cx)
            .session()
            .messages()
            .first()
            .map(|message| {
                message
                    .content
                    .lines()
                    .next()
                    .unwrap_or_default()
                    .chars()
                    .take(36)
                    .collect::<String>()
            })
            .unwrap_or_else(|| "Chat".to_owned());
        let nav = |id: &'static str, icon: IconName, label: &'static str| {
            Button::new(id)
                .icon(icon)
                .ghost()
                .accessibility_label(label)
                .when(compact, |button| button.tooltip(label))
                .when(!compact, |button| {
                    button
                        .w_full()
                        .child(div().flex_1().truncate().child(label))
                })
        };
        Sidebar::<SidebarMenu>::new("workspace-sidebar")
            .w(gpui_kit::rems(if compact { 4.0 } else { 14.5 }))
            .bg(theme.muted.opacity(0.42))
            .header(
                v_flex()
                    .w_full()
                    .gap_4()
                    .items_center()
                    .child(
                        h_flex()
                            .w_full()
                            .h_9()
                            .gap_2()
                            .justify_center()
                            .when(!compact || narrow, |row| {
                                row.child(providers::render_openagent_mark(cx))
                            })
                            .when(!compact, |row| {
                                row.px_2().child(
                                    div()
                                        .flex_1()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child("OpenAgent"),
                                )
                            })
                            .when(!narrow, |row| {
                                row.child(
                                    SidebarToggleButton::new()
                                        .collapsed(compact)
                                        .accessibility_label(if compact {
                                            "Expand sidebar"
                                        } else {
                                            "Collapse sidebar"
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.sidebar_collapsed = !this.sidebar_collapsed;
                                            cx.notify();
                                        })),
                                )
                            }),
                    )
                    .child(
                        nav("new-chat", IconName::Plus, "New chat")
                            .primary()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.chat.update(cx, |chat, cx| {
                                    chat.new_chat(cx);
                                    chat.clear_draft(window, cx);
                                    chat.focus_composer(window, cx);
                                });
                            })),
                    )
                    .child(
                        v_flex()
                            .w_full()
                            .gap_1()
                            .items_center()
                            .when(!compact, |column| {
                                column.child(
                                    div()
                                        .w_full()
                                        .px_2()
                                        .pb_1()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child("Workspace"),
                                )
                            })
                            .child(
                                nav("nav-chat", IconName::Bot, "Chat")
                                    .selected(true)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.chat
                                            .update(cx, |chat, cx| chat.focus_composer(window, cx))
                                    })),
                            )
                            .when(self.providers.is_some(), |column| {
                                column.child(
                                    nav("nav-providers", IconName::Cpu, "Models & providers")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.open_settings(SettingsPage::Providers, window, cx)
                                        })),
                                )
                            }),
                    )
                    .child(
                        v_flex()
                            .id("status")
                            .role(gpui_kit::Role::Status)
                            .test_support()
                            .aria_label(if count == 0 {
                                "No messages yet".into()
                            } else {
                                format!("{count} message(s) sent")
                            })
                            .w_full()
                            .px_2()
                            .gap_2()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .when(!compact && count > 0, |column| {
                                column.child("Current conversation").child(
                                    div()
                                        .truncate()
                                        .text_sm()
                                        .text_color(theme.foreground)
                                        .child(title),
                                )
                            }),
                    ),
            )
            .footer(
                v_flex()
                    .w_full()
                    .items_center()
                    .gap_1()
                    .when(!compact, |column| {
                        column.child(
                            h_flex()
                                .w_full()
                                .px_2()
                                .py_2()
                                .gap_2()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(div().size_2().rounded_full().bg(status_color))
                                .child(if running {
                                    "Sidecar online"
                                } else {
                                    "Check runtime"
                                }),
                        )
                    })
                    .child(
                        nav("nav-shortcuts", IconName::SquareTerminal, "Shortcuts").on_click(
                            cx.listener(|this, _, window, cx| {
                                this.open_settings(SettingsPage::Shortcuts, window, cx)
                            }),
                        ),
                    )
                    .child(
                        nav("nav-settings", IconName::Settings, "Settings")
                            .track_focus(&self.settings_nav_focus)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_settings(SettingsPage::General, window, cx)
                            })),
                    ),
            )
    }

    fn render_settings(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rem = window.rem_size();
        let height = (window.viewport_size().height - rem * 8.).min(rem * 27.);
        let compact = window.viewport_size().width < rem * 46.;
        let page = self.settings_page;
        let pages = [
            (
                SettingsPage::General,
                "settings-general",
                "General",
                IconName::Settings,
            ),
            (
                SettingsPage::Providers,
                "settings-providers",
                "Providers",
                IconName::Cpu,
            ),
            (
                SettingsPage::Connections,
                "settings-connections",
                "Connections",
                IconName::Network,
            ),
            (
                SettingsPage::Shortcuts,
                "settings-shortcuts",
                "Shortcuts",
                IconName::SquareTerminal,
            ),
        ];
        let menu = v_flex()
            .gap_1()
            .flex_shrink_0()
            .when(!compact, |column| column.w_40())
            .children(
                pages
                    .into_iter()
                    .filter(|(dest, ..)| {
                        self.providers.is_some()
                            || !matches!(dest, SettingsPage::Providers | SettingsPage::Connections)
                    })
                    .map(|(dest, id, label, icon)| {
                        Button::new(id)
                            .icon(icon)
                            .ghost()
                            .accessibility_label(label)
                            .selected(page == dest)
                            .when(compact, |button| button.tooltip(label))
                            .when(!compact, |button| {
                                button
                                    .w_full()
                                    .child(div().flex_1().truncate().child(label))
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if this.settings_page != dest {
                                    this.clear_form(window, cx);
                                    this.settings_page = dest;
                                    cx.notify();
                                }
                            }))
                    }),
            );
        h_flex()
            .h(height)
            .w_full()
            .items_stretch()
            .gap_3()
            .child(menu)
            .child(div().w_px().bg(cx.theme().border))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .id(page.scroll_id())
                    .child(
                        v_flex()
                            .id("settings-section")
                            .test_support()
                            .w_full()
                            .p_1()
                            .gap_4()
                            .when(page == SettingsPage::General, |column| {
                                column.child(self.render_general(cx))
                            })
                            .when_some(self.providers.clone(), |column, panel| {
                                column
                                    .when(page == SettingsPage::Providers, |column| {
                                        column.child(panel.read(cx).catalog().clone())
                                    })
                                    .when(page == SettingsPage::Connections, |column| {
                                        column.child(panel.read(cx).connections().clone())
                                    })
                            })
                            .when(page == SettingsPage::Shortcuts, |column| {
                                column.child(self.render_shortcuts(cx))
                            }),
                    ),
            )
    }

    fn render_general(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let host_row = host_readiness(self.host.is_some(), self.host_error.as_deref());
        let vault_row = vault_readiness(&self.host_status.vault);
        let sidecar_row = sidecar_readiness(&self.host_status.sidecar);
        let gateway_management_row = gateway_management_readiness(&self.host_status.gateway);
        let gateway_inference_row = gateway_inference_readiness(&self.host_status.gateway);
        let provider_connections_row = match &self.providers {
            Some(panel) => {
                provider_connections_readiness(Some(panel.read(cx).connection_health(cx)))
            }
            None => provider_connections_readiness(None),
        };
        let runtime_label = format!(
            "Host {}. Vault bridge {}. Sidecar {}. Gateway management {}. Gateway inference {}. Provider connections {}.",
            host_row.value,
            vault_row.value,
            sidecar_row.value,
            gateway_management_row.value,
            gateway_inference_row.value,
            provider_connections_row.value,
        );
        let muted = cx.theme().muted_foreground;
        let restart_enabled = self.host.is_some();
        let gateway = &self.host_status.gateway;
        let sidecar = &self.host_status.sidecar;

        v_flex()
            .gap_4()
            .w_full()
            .child(
                v_flex()
                    .gap_3()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Appearance"),
                    )
                    .child(
                        h_flex()
                            .flex_wrap()
                            .gap_2()
                            .child(div().w_20().text_sm().text_color(muted).child("Theme"))
                            .child(self.render_appearance_button(
                                "appearance-light",
                                "Light",
                                AppearanceMode::Light,
                                cx,
                            ))
                            .child(self.render_appearance_button(
                                "appearance-dark",
                                "Dark",
                                AppearanceMode::Dark,
                                cx,
                            ))
                            .child(self.render_appearance_button(
                                "appearance-system",
                                "System",
                                AppearanceMode::System,
                                cx,
                            )),
                    )
                    .when_some(self.preferences_warning.clone(), |this, warning| {
                        this.child(
                            div()
                                .id("preferences-warning")
                                .test_support()
                                .text_sm()
                                .text_color(cx.theme().danger)
                                .child(SharedString::from(format!(
                                    "Couldn't save preferences: {warning}"
                                ))),
                        )
                    }),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .id("text-scale-setting")
                    .test_support()
                    .gap_2()
                    .child(div().w_20().text_sm().text_color(muted).child("Text size"))
                    .children(ALLOWED_TEXT_SCALES.iter().map(|percent| {
                        let percent = *percent;
                        Button::new(SharedString::from(format!("text-scale:{percent}")))
                            .label(format!("{percent}%"))
                            .outline()
                            .selected(self.text_scale_percent == percent)
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.set_text_scale(percent, cx)),
                            )
                    })),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .id("motion-setting")
                    .test_support()
                    .gap_2()
                    .child(div().w_20().text_sm().text_color(muted).child("Motion"))
                    .child(self.render_motion_button(
                        "motion-system",
                        "System",
                        ReduceMotionMode::System,
                        cx,
                    ))
                    .child(self.render_motion_button(
                        "motion-reduce",
                        "Reduce motion",
                        ReduceMotionMode::Reduce,
                        cx,
                    ))
                    .child(self.render_motion_button(
                        "motion-allow",
                        "Allow motion",
                        ReduceMotionMode::Allow,
                        cx,
                    )),
            )
            .child(
                v_flex()
                    .id("runtime-status")
                    .pt_3()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .test_support()
                    .role(gpui_kit::Role::Status)
                    .aria_label(runtime_label)
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Runtime"),
                    )
                    .child(render_runtime_row(host_row, cx))
                    .child(render_runtime_row(vault_row, cx))
                    .child(render_runtime_row(sidecar_row, cx))
                    .child(render_runtime_row(gateway_management_row, cx))
                    .child(render_runtime_row(gateway_inference_row, cx))
                    .child(render_runtime_row(provider_connections_row, cx))
                    .child(
                        v_flex()
                            .id("managed-gateway-details")
                            .test_support()
                            .gap_1()
                            .pt_1()
                            .child(detail_heading("Managed gateway", cx))
                            .child(render_detail_row(
                                "runtime-gateway-mode",
                                "Mode",
                                gateway_mode_label(gateway.mode).to_owned(),
                                cx,
                            ))
                            .child(render_detail_row(
                                "runtime-gateway-id",
                                "Gateway ID",
                                gateway
                                    .gateway_id
                                    .clone()
                                    .unwrap_or_else(|| "Not assigned".to_owned()),
                                cx,
                            ))
                            .child(render_detail_row(
                                "runtime-gateway-port",
                                "Port",
                                gateway_port_label(gateway),
                                cx,
                            ))
                            .child(render_detail_row(
                                "runtime-gateway-version",
                                "Version",
                                gateway
                                    .version
                                    .clone()
                                    .unwrap_or_else(|| "Unknown".to_owned()),
                                cx,
                            )),
                    )
                    .child(
                        v_flex()
                            .id("restart-diagnostics")
                            .test_support()
                            .gap_1()
                            .child(detail_heading("Restart diagnostics", cx))
                            .child(render_detail_row(
                                "runtime-sidecar-restarts",
                                "Sidecar restarts",
                                sidecar.restart_count.to_string(),
                                cx,
                            ))
                            .child(render_detail_row(
                                "runtime-sidecar-last-error",
                                "Sidecar last error",
                                sidecar
                                    .last_error
                                    .clone()
                                    .unwrap_or_else(|| "None".to_owned()),
                                cx,
                            ))
                            .child(render_detail_row(
                                "runtime-gateway-restarts",
                                "Gateway restarts",
                                gateway.restart_count.to_string(),
                                cx,
                            ))
                            .child(render_detail_row(
                                "runtime-gateway-last-error",
                                "Gateway last error",
                                gateway
                                    .last_error
                                    .clone()
                                    .unwrap_or_else(|| "None".to_owned()),
                                cx,
                            )),
                    )
                    .child(
                        h_flex().child(
                            Button::new("restart-sidecar")
                                .icon(IconName::RefreshCw)
                                .outline()
                                .label("Restart sidecar")
                                .disabled(!restart_enabled)
                                .on_click(cx.listener(|this, _, _, cx| this.restart_sidecar(cx))),
                        ),
                    ),
            )
            .child(
                h_flex().child(
                    Button::new("about")
                        .label("About…")
                        .icon(IconName::Info)
                        .ghost()
                        .on_click(
                            cx.listener(|this, _, window, cx| this.open_about_dialog(window, cx)),
                        ),
                ),
            )
    }

    fn render_shortcuts(&self, cx: &App) -> impl IntoElement {
        v_flex()
            .id("shortcuts-setting")
            .test_support()
            .gap_4()
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Keyboard shortcuts"),
            )
            .child(shortcut_row(cx, "Open or close Settings", "Ctrl+,"))
            .child(shortcut_row(cx, "Open the model picker", "Ctrl+/"))
            .child(shortcut_row(cx, "Close a panel or stop a reply", "Esc"))
            .child(shortcut_row(cx, "Send a message", "Enter"))
            .child(shortcut_row(cx, "Insert a new line", "Shift+Enter"))
    }
}

/// One shortcut row: the action on the left, its keys on the right.
fn shortcut_row(cx: &gpui_kit::App, action: &'static str, keys: &'static str) -> impl IntoElement {
    let muted = cx.theme().muted_foreground;
    h_flex()
        .w_full()
        .justify_between()
        .gap_2()
        .text_sm()
        .child(div().text_color(muted).child(action))
        .child(div().text_color(cx.theme().foreground).child(keys))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReadinessTone {
    Neutral,
    Progress,
    Success,
    Warning,
    Danger,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct RuntimeRow {
    id: &'static str,
    label: &'static str,
    value: String,
    tone: ReadinessTone,
}

fn tone_color(tone: ReadinessTone, cx: &gpui_kit::App) -> Hsla {
    let theme = cx.theme();
    match tone {
        ReadinessTone::Neutral => theme.muted_foreground,
        ReadinessTone::Progress => theme.warning,
        ReadinessTone::Success => theme.success,
        ReadinessTone::Warning => theme.warning,
        ReadinessTone::Danger => theme.danger,
    }
}

fn host_readiness(host_present: bool, host_error: Option<&str>) -> RuntimeRow {
    let (value, tone) = if host_present {
        ("Running".to_owned(), ReadinessTone::Success)
    } else if let Some(error) = host_error {
        (format!("Failed: {error}"), ReadinessTone::Danger)
    } else {
        ("Unavailable".to_owned(), ReadinessTone::Neutral)
    };
    RuntimeRow {
        id: "runtime-host",
        label: "Host",
        value,
        tone,
    }
}

fn vault_readiness(status: &VaultStatus) -> RuntimeRow {
    let (value, tone) = match status.state {
        VaultState::Starting => ("Starting…".to_owned(), ReadinessTone::Progress),
        VaultState::Ready => match status.port {
            Some(port) => (format!("Ready on 127.0.0.1:{port}"), ReadinessTone::Success),
            None => ("Ready".to_owned(), ReadinessTone::Success),
        },
        VaultState::Stopped => ("Stopped".to_owned(), ReadinessTone::Neutral),
        VaultState::Error => match &status.last_error {
            Some(error) => (format!("Failed: {error}"), ReadinessTone::Danger),
            None => ("Failed".to_owned(), ReadinessTone::Danger),
        },
    };
    RuntimeRow {
        id: "runtime-vault",
        label: "Vault bridge",
        value,
        tone,
    }
}

fn sidecar_readiness(status: &SidecarStatus) -> RuntimeRow {
    let (value, tone) = match status.state {
        SidecarLifecycleState::Starting => ("Starting…".to_owned(), ReadinessTone::Progress),
        SidecarLifecycleState::Running => match status.port {
            Some(port) => (
                format!("Running on 127.0.0.1:{port}"),
                ReadinessTone::Success,
            ),
            None => ("Running".to_owned(), ReadinessTone::Success),
        },
        SidecarLifecycleState::Restarting => {
            if status.restart_count == 0 {
                ("Restarting".to_owned(), ReadinessTone::Progress)
            } else {
                (
                    format!("Restarting (attempt {})", status.restart_count),
                    ReadinessTone::Progress,
                )
            }
        }
        SidecarLifecycleState::Stopped => ("Stopped".to_owned(), ReadinessTone::Neutral),
        SidecarLifecycleState::Error => match &status.last_error {
            Some(error) => (format!("Failed: {error}"), ReadinessTone::Danger),
            None => ("Failed".to_owned(), ReadinessTone::Danger),
        },
    };
    RuntimeRow {
        id: "runtime-sidecar",
        label: "Sidecar",
        value,
        tone,
    }
}

fn gateway_management_readiness(status: &GatewayStatus) -> RuntimeRow {
    let row = |value: String, tone: ReadinessTone| RuntimeRow {
        id: "runtime-gateway-management",
        label: "Gateway management",
        value,
        tone,
    };
    match status.mode {
        GatewayMode::Unconfigured => row("Not configured".to_owned(), ReadinessTone::Neutral),
        GatewayMode::External => row(
            "External (operator managed)".to_owned(),
            ReadinessTone::Neutral,
        ),
        GatewayMode::Managed => match status.state {
            GatewayLifecycleState::Starting => row("Starting…".to_owned(), ReadinessTone::Progress),
            GatewayLifecycleState::Running => match (status.port, status.version.as_deref()) {
                (Some(port), Some(version)) => row(
                    format!("Running on 127.0.0.1:{port} ({version})"),
                    ReadinessTone::Success,
                ),
                (Some(port), None) => row(
                    format!("Running on 127.0.0.1:{port}"),
                    ReadinessTone::Success,
                ),
                (None, Some(version)) => {
                    row(format!("Running ({version})"), ReadinessTone::Success)
                }
                (None, None) => row("Running".to_owned(), ReadinessTone::Success),
            },
            GatewayLifecycleState::Restarting => {
                if status.restart_count == 0 {
                    row("Restarting".to_owned(), ReadinessTone::Progress)
                } else {
                    row(
                        format!("Restarting (attempt {})", status.restart_count),
                        ReadinessTone::Progress,
                    )
                }
            }
            GatewayLifecycleState::Stopped => row("Stopped".to_owned(), ReadinessTone::Neutral),
            GatewayLifecycleState::CleanupPending => row(
                match &status.last_error {
                    Some(error) => format!("Cleanup pending: {error}"),
                    None => "Cleanup pending".to_owned(),
                },
                ReadinessTone::Danger,
            ),
            GatewayLifecycleState::Error => row(
                match &status.last_error {
                    Some(error) => format!("Failed: {error}"),
                    None => "Failed".to_owned(),
                },
                ReadinessTone::Danger,
            ),
        },
    }
}

fn gateway_inference_readiness(status: &GatewayStatus) -> RuntimeRow {
    let row = |value: String, tone: ReadinessTone| RuntimeRow {
        id: "runtime-gateway-inference",
        label: "Gateway inference",
        value,
        tone,
    };
    match status.mode {
        GatewayMode::Unconfigured => row("Not configured".to_owned(), ReadinessTone::Neutral),
        GatewayMode::External => row(
            "External (operator managed)".to_owned(),
            ReadinessTone::Neutral,
        ),
        GatewayMode::Managed => match status.state {
            GatewayLifecycleState::Running if status.inference_ready => match status.port {
                Some(port) => row(
                    format!("Ready on 127.0.0.1:{port}/v1"),
                    ReadinessTone::Success,
                ),
                None => row("Ready".to_owned(), ReadinessTone::Success),
            },
            GatewayLifecycleState::Running => row("Unavailable".to_owned(), ReadinessTone::Danger),
            GatewayLifecycleState::Starting | GatewayLifecycleState::Restarting => {
                row("Waiting for gateway…".to_owned(), ReadinessTone::Progress)
            }
            GatewayLifecycleState::CleanupPending | GatewayLifecycleState::Error => {
                row("Unavailable".to_owned(), ReadinessTone::Danger)
            }
            GatewayLifecycleState::Stopped => row("Stopped".to_owned(), ReadinessTone::Neutral),
        },
    }
}

fn provider_connections_readiness(state: Option<ProviderConnectionHealth>) -> RuntimeRow {
    let row = |value: String, tone: ReadinessTone| RuntimeRow {
        id: "runtime-provider-connections",
        label: "Provider connections",
        value,
        tone,
    };
    let Some(state) = state else {
        return row("Unavailable".to_owned(), ReadinessTone::Neutral);
    };
    match state {
        ProviderConnectionHealth::NotLoaded => row("Not loaded".to_owned(), ReadinessTone::Neutral),
        ProviderConnectionHealth::Loading => row("Loading…".to_owned(), ReadinessTone::Progress),
        ProviderConnectionHealth::Failed(error) => {
            row(format!("Failed: {error}"), ReadinessTone::Danger)
        }
        ProviderConnectionHealth::Summary {
            total,
            healthy,
            stale,
            recovery,
            in_progress,
            disconnected,
        } => {
            if total == 0 {
                return row("No connections".to_owned(), ReadinessTone::Neutral);
            }
            let mut parts = Vec::new();
            if healthy > 0 {
                parts.push(format!("{healthy} connected"));
            }
            if stale > 0 {
                parts.push(format!("{stale} stale"));
            }
            if recovery > 0 {
                parts.push(format!("{recovery} need recovery"));
            }
            if in_progress > 0 {
                parts.push(format!("{in_progress} in progress"));
            }
            if disconnected > 0 {
                parts.push(format!("{disconnected} disconnected"));
            }
            let tone = if recovery > 0 {
                ReadinessTone::Danger
            } else if stale > 0 || in_progress > 0 {
                ReadinessTone::Warning
            } else if healthy > 0 {
                ReadinessTone::Success
            } else {
                ReadinessTone::Neutral
            };
            row(parts.join(", "), tone)
        }
    }
}

fn gateway_mode_label(mode: GatewayMode) -> &'static str {
    match mode {
        GatewayMode::Managed => "Managed by OpenAgent",
        GatewayMode::External => "External (operator managed)",
        GatewayMode::Unconfigured => "Not configured",
    }
}

fn gateway_port_label(status: &GatewayStatus) -> String {
    match status.port {
        Some(port) => format!("127.0.0.1:{port}"),
        None => "Not bound".to_owned(),
    }
}

fn detail_heading(label: &'static str, cx: &gpui_kit::App) -> impl IntoElement {
    div()
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(cx.theme().muted_foreground)
        .child(label)
}

fn render_runtime_row(row: RuntimeRow, cx: &gpui_kit::App) -> impl IntoElement {
    let tone = tone_color(row.tone, cx);
    h_flex()
        .id(row.id)
        .test_support()
        .aria_label(format!("{} {}", row.label, row.value))
        .gap_2()
        .child(
            div()
                .w_32()
                .flex_shrink_0()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(row.label),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_sm()
                .text_color(tone)
                .child(row.value),
        )
}

fn render_detail_row(
    id: &'static str,
    label: &'static str,
    value: String,
    cx: &gpui_kit::App,
) -> impl IntoElement {
    h_flex()
        .id(id)
        .test_support()
        .aria_label(format!("{label} {value}"))
        .items_start()
        .gap_2()
        .child(
            div()
                .w_32()
                .flex_shrink_0()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(label),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_xs()
                .text_color(cx.theme().foreground)
                .child(value),
        )
}

impl Render for WorkspaceView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let compact = window.viewport_size().width < window.rem_size() * 48.;
        h_flex()
            .key_context(WORKSPACE_CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::on_toggle_settings))
            .on_action(cx.listener(Self::on_toggle_model_picker))
            .on_action(cx.listener(Self::on_escape))
            .size_full()
            .items_stretch()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(self.render_sidebar(compact, cx))
            .child(div().flex_1().min_w_0().h_full().child(self.chat.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_vault_and_sidecar_readiness_are_distinct() {
        let host_running = host_readiness(true, None);
        assert_eq!(host_running.value, "Running");
        assert_eq!(host_running.tone, ReadinessTone::Success);

        let host_failed = host_readiness(false, Some("Bun runtime not found"));
        assert_eq!(host_failed.value, "Failed: Bun runtime not found");
        assert_eq!(host_failed.tone, ReadinessTone::Danger);

        let vault = vault_readiness(&VaultStatus {
            state: VaultState::Ready,
            port: Some(41000),
            last_error: None,
        });
        assert_eq!(vault.label, "Vault bridge");
        assert_eq!(vault.value, "Ready on 127.0.0.1:41000");
        assert_eq!(vault.tone, ReadinessTone::Success);

        let sidecar = sidecar_readiness(&SidecarStatus {
            state: SidecarLifecycleState::Error,
            port: None,
            restart_count: 2,
            last_error: Some("health probe failed".to_owned()),
        });
        assert_eq!(sidecar.value, "Failed: health probe failed");
        assert_eq!(sidecar.tone, ReadinessTone::Danger);
    }

    #[test]
    fn gateway_management_and_inference_are_reported_separately() {
        let running = GatewayStatus {
            mode: GatewayMode::Managed,
            state: GatewayLifecycleState::Running,
            port: Some(42000),
            version: Some("v2.6.0".to_owned()),
            inference_ready: true,
            gateway_id: Some("0123456789abcdef0123456789abcdef".to_owned()),
            restart_count: 1,
            last_error: None,
        };
        let management = gateway_management_readiness(&running);
        assert_eq!(management.value, "Running on 127.0.0.1:42000 (v2.6.0)");
        assert_eq!(management.tone, ReadinessTone::Success);
        let inference = gateway_inference_readiness(&running);
        assert_eq!(inference.value, "Ready on 127.0.0.1:42000/v1");
        assert_eq!(inference.tone, ReadinessTone::Success);

        let management_only = GatewayStatus {
            inference_ready: false,
            ..running.clone()
        };
        assert_eq!(
            gateway_management_readiness(&management_only).tone,
            ReadinessTone::Success
        );
        let unavailable = gateway_inference_readiness(&management_only);
        assert_eq!(unavailable.value, "Unavailable");
        assert_eq!(unavailable.tone, ReadinessTone::Danger);

        let cleanup_pending = GatewayStatus {
            state: GatewayLifecycleState::CleanupPending,
            port: None,
            version: None,
            inference_ready: true,
            last_error: Some("container removal unconfirmed".to_owned()),
            ..running.clone()
        };
        let cleanup = gateway_management_readiness(&cleanup_pending);
        assert_eq!(
            cleanup.value,
            "Cleanup pending: container removal unconfirmed"
        );
        assert_eq!(cleanup.tone, ReadinessTone::Danger);

        let unconfigured = gateway_management_readiness(&GatewayStatus::default());
        assert_eq!(unconfigured.value, "Not configured");
        assert_eq!(
            gateway_inference_readiness(&GatewayStatus::default()).value,
            "Not configured"
        );
    }

    #[test]
    fn provider_connection_health_summarizes_lifecycle_states() {
        assert_eq!(provider_connections_readiness(None).value, "Unavailable");

        let loading = provider_connections_readiness(Some(ProviderConnectionHealth::Loading));
        assert_eq!(loading.tone, ReadinessTone::Progress);

        let empty = provider_connections_readiness(Some(ProviderConnectionHealth::Summary {
            total: 0,
            healthy: 0,
            stale: 0,
            recovery: 0,
            in_progress: 0,
            disconnected: 0,
        }));
        assert_eq!(empty.value, "No connections");

        let mixed = provider_connections_readiness(Some(ProviderConnectionHealth::Summary {
            total: 5,
            healthy: 1,
            stale: 1,
            recovery: 1,
            in_progress: 1,
            disconnected: 1,
        }));
        assert_eq!(
            mixed.value,
            "1 connected, 1 stale, 1 need recovery, 1 in progress, 1 disconnected"
        );
        assert_eq!(mixed.tone, ReadinessTone::Danger);

        let healthy = provider_connections_readiness(Some(ProviderConnectionHealth::Summary {
            total: 1,
            healthy: 1,
            stale: 0,
            recovery: 0,
            in_progress: 0,
            disconnected: 0,
        }));
        assert_eq!(healthy.value, "1 connected");
        assert_eq!(healthy.tone, ReadinessTone::Success);
    }
}
