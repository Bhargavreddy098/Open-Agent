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
    v_flex,
};
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Context, Entity, FocusHandle, FontWeight, Hsla, IntoElement, KeyBinding, Render,
    SharedString, Subscription, TestSupportExt as _, Window, actions, div,
};

use crate::contracts::{HostStatus, SidecarLifecycleState, VaultState, sanitize_detail};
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

/// Top-level destinations in the shell.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Chat,
    Settings,
}

impl Section {
    fn label(self) -> &'static str {
        match self {
            Section::Chat => "Chat",
            Section::Settings => "Settings",
        }
    }

    /// Stable element identity for the navigation control.
    fn element_id(self) -> &'static str {
        match self {
            Section::Chat => "nav-chat",
            Section::Settings => "nav-settings",
        }
    }
}

/// The single owner of shell navigation, preferences, host snapshot, and the
/// embedded feature views.
pub struct WorkspaceView {
    section: Section,
    chat: Entity<chat::ChatView>,
    dark_mode: bool,
    host: Option<Arc<HostRuntime>>,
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
        if let Some(panel) = &providers {
            let select_sub = cx.subscribe_in(
                panel,
                window,
                |this, _panel, event: &providers::ModelSelected, window, cx| {
                    let target =
                        chat::ChatTarget::new(event.connection_id.clone(), event.model_id.clone())
                            .with_provider_name(event.display_name.clone());
                    this.chat.update(cx, |chat, cx| {
                        chat.set_target(Some(target), cx);
                        chat.focus_composer(window, cx);
                    });
                    this.section = Section::Chat;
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
            subscriptions.push(select_sub);
            subscriptions.push(models_sub);
            subscriptions.push(alias_sub);
        }

        let mut host_status = host.as_ref().map(|host| host.status()).unwrap_or_default();
        if host.is_none()
            && let Some(error) = host_error
        {
            host_status.sidecar.state = SidecarLifecycleState::Error;
            host_status.sidecar.last_error = Some(sanitize_detail(&error));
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
            section: Section::Chat,
            chat,
            dark_mode: false,
            host,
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

    fn select_section(&mut self, section: Section, window: &mut Window, cx: &mut Context<Self>) {
        if self.section != section {
            self.section = section;
            match section {
                Section::Chat => {
                    self.chat
                        .update(cx, |chat, cx| chat.focus_composer(window, cx));
                }
                Section::Settings => {
                    // Keep focus inside the workspace key_context when Chat unmounts.
                    self.focus_handle.focus(window, cx);
                }
            }
            cx.notify();
        }
    }

    fn on_toggle_settings(
        &mut self,
        _: &ToggleSettings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let next = match self.section {
            Section::Chat => Section::Settings,
            Section::Settings => Section::Chat,
        };
        self.select_section(next, window, cx);
    }

    fn on_toggle_model_picker(
        &mut self,
        _: &ToggleModelPicker,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.section != Section::Chat {
            self.section = Section::Chat;
        }
        self.chat
            .update(cx, |chat, cx| chat.toggle_model_picker(window, cx));
        cx.notify();
    }

    fn on_escape(&mut self, _: &EscapeAction, window: &mut Window, cx: &mut Context<Self>) {
        if self.section == Section::Settings {
            self.section = Section::Chat;
            self.settings_nav_focus.focus(window, cx);
            cx.notify();
            return;
        }
        self.chat.update(cx, |chat, cx| {
            let _ = chat.handle_escape(window, cx);
        });
    }

    /// Sets and persists the appearance preference.
    pub fn set_appearance(&mut self, mode: AppearanceMode, cx: &mut Context<Self>) {
        self.appearance = mode;
        self.dark_mode = mode == AppearanceMode::Dark;
        self.save_preferences(cx, |preferences| preferences.appearance = mode);
        let resolved = match mode {
            AppearanceMode::Light => ThemeMode::Light,
            AppearanceMode::Dark => ThemeMode::Dark,
            AppearanceMode::System => ThemeMode::Light,
        };
        Theme::change(resolved, None, cx);
        Self::normalize_tokens(cx);
        self.apply_text_scale(self.text_scale_percent, cx);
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
                .child("A native GPUI Kit shell. No WebView2, Tauri, or JavaScript renderer.")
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
            .selected(self.appearance == mode)
            .on_click(cx.listener(move |this, _, _, cx| this.set_appearance(mode, cx)))
    }

    fn render_nav(&self, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .gap_1()
            .child(self.render_nav_button(Section::Chat, cx))
            .child(self.render_nav_button(Section::Settings, cx))
    }

    fn render_nav_button(&self, section: Section, cx: &mut Context<Self>) -> impl IntoElement {
        let button = Button::new(section.element_id())
            .label(section.label())
            .ghost()
            .selected(self.section == section)
            .on_click(
                cx.listener(move |this, _, window, cx| this.select_section(section, window, cx)),
            );
        if section == Section::Settings {
            button.track_focus(&self.settings_nav_focus)
        } else {
            button
        }
    }

    fn render_settings(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (vault_text, vault_color) = vault_display(&self.host_status, cx);
        let (sidecar_text, sidecar_color) = sidecar_display(&self.host_status, cx);
        let muted = cx.theme().muted_foreground;
        let restart_enabled = self.host.is_some();

        let runtime_row = move |label: &'static str, value: String, color: Hsla| {
            h_flex()
                .gap_2()
                .child(div().w_20().text_sm().text_color(muted).child(label))
                .child(div().min_w_0().text_sm().text_color(color).child(value))
        };

        // One scroll owner for the whole Settings surface: the provider list
        // and the connections panel together exceed the window height. The
        // scroll wrapper assigns its own element id, so the section identity
        // lives on the child inside it.
        v_flex()
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .id("settings-scroll")
            .child(
                v_flex()
                    .id("settings-section")
                    .test_support()
                    .w_full()
                    .gap_4()
                    .child(
                        v_flex()
                            .gap_1()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("Appearance"),
                            )
                            .child(
                                h_flex()
                                    .gap_2()
                                    .child(div().w_24().text_sm().text_color(muted).child("Theme"))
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
                            .id("text-scale-setting")
                            .test_support()
                            .gap_2()
                            .child(div().w_24().text_sm().text_color(muted).child("Text size"))
                            .children(ALLOWED_TEXT_SCALES.iter().map(|percent| {
                                let percent = *percent;
                                Button::new(SharedString::from(format!("text-scale:{percent}")))
                                    .label(format!("{percent}%"))
                                    .outline()
                                    .selected(self.text_scale_percent == percent)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.set_text_scale(percent, cx)
                                    }))
                            })),
                    )
                    .child(
                        h_flex()
                            .id("motion-setting")
                            .test_support()
                            .gap_2()
                            .child(div().w_24().text_sm().text_color(muted).child("Motion"))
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
                            .test_support()
                            .role(gpui_kit::Role::Status)
                            .aria_label(format!(
                                "Vault bridge {vault_text}. Sidecar {sidecar_text}."
                            ))
                            .gap_2()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("Runtime"),
                            )
                            .child(runtime_row("Vault bridge", vault_text, vault_color))
                            .child(runtime_row("Sidecar", sidecar_text, sidecar_color))
                            .child(
                                Button::new("restart-sidecar")
                                    .label("Restart sidecar")
                                    .disabled(!restart_enabled)
                                    .on_click(
                                        cx.listener(|this, _, _, cx| this.restart_sidecar(cx)),
                                    ),
                            ),
                    )
                    .when_some(self.providers.clone(), |this, panel| this.child(panel))
                    .child(
                        Button::new("about")
                            .label("About…")
                            .icon(IconName::Info)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_about_dialog(window, cx);
                            })),
                    )
                    .child(
                        v_flex()
                            .id("shortcuts-setting")
                            .test_support()
                            .gap_1()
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
                            .child(shortcut_row(cx, "Insert a new line", "Shift+Enter")),
                    ),
            )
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

/// Renders the vault bridge as UI copy plus a non-color-backed accent.
fn vault_display(status: &HostStatus, cx: &gpui_kit::App) -> (String, Hsla) {
    let theme = cx.theme();
    match status.vault.state {
        VaultState::Starting => ("Starting…".to_owned(), theme.warning),
        VaultState::Ready => match status.vault.port {
            Some(port) => (format!("Ready on 127.0.0.1:{port}"), theme.success),
            None => ("Ready".to_owned(), theme.success),
        },
        VaultState::Stopped => ("Stopped".to_owned(), theme.muted_foreground),
        VaultState::Error => match &status.vault.last_error {
            Some(error) => (format!("Failed: {error}"), theme.danger),
            None => ("Failed".to_owned(), theme.danger),
        },
    }
}

/// Renders the supervised Bun child as UI copy plus a non-color-backed accent.
fn sidecar_display(status: &HostStatus, cx: &gpui_kit::App) -> (String, Hsla) {
    let theme = cx.theme();
    let sidecar = &status.sidecar;
    match sidecar.state {
        SidecarLifecycleState::Starting => ("Starting…".to_owned(), theme.warning),
        SidecarLifecycleState::Running => match sidecar.port {
            Some(port) => (format!("Running on 127.0.0.1:{port}"), theme.success),
            None => ("Running".to_owned(), theme.success),
        },
        SidecarLifecycleState::Restarting => {
            if sidecar.restart_count == 0 {
                ("Restarting".to_owned(), theme.warning)
            } else {
                (
                    format!("Restarting (attempt {})", sidecar.restart_count),
                    theme.warning,
                )
            }
        }
        SidecarLifecycleState::Stopped => ("Stopped".to_owned(), theme.muted_foreground),
        SidecarLifecycleState::Error => match &sidecar.last_error {
            Some(error) => (format!("Failed: {error}"), theme.danger),
            None => ("Failed".to_owned(), theme.danger),
        },
    }
}

impl Render for WorkspaceView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let message_count = self.message_count(cx);
        let body = match self.section {
            Section::Chat => div()
                .flex_1()
                .min_h_0()
                .w_full()
                .child(self.chat.clone())
                .into_any_element(),
            Section::Settings => self.render_settings(cx).into_any_element(),
        };

        v_flex()
            .key_context(WORKSPACE_CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::on_toggle_settings))
            .on_action(cx.listener(Self::on_toggle_model_picker))
            .on_action(cx.listener(Self::on_escape))
            .size_full()
            .gap_3()
            .p_4()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(
                h_flex()
                    .justify_between()
                    .child(
                        div()
                            .text_xl()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("OpenAgent"),
                    )
                    .child(self.render_nav(cx)),
            )
            .child(
                div()
                    .id("status")
                    .role(gpui_kit::Role::Status)
                    .test_support()
                    .aria_label(if message_count == 0 {
                        "No messages yet".into()
                    } else {
                        format!("{message_count} message(s) sent")
                    })
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(if message_count == 0 {
                        "Ready".into()
                    } else {
                        format!("{message_count} sent")
                    }),
            )
            .child(body)
    }
}
