//! Workspace shell: navigation, shortcuts, appearance, runtime status,
//! provider settings, and the embedded conversation view.

pub mod accessibility;
mod runtime;
mod settings;
mod sidebar;

use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::{
    ActiveTheme as _, IndexPath, Sizable as _, Theme, ThemeMode, WindowExt as _,
    alert::Alert,
    button::{Button, ButtonVariants as _},
    description_list::{DescriptionItem, DescriptionList},
    h_flex,
    searchable_list::SearchableVec,
    select::{SelectEvent, SelectState},
    v_flex,
};
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Context, Entity, FocusHandle, IntoElement, KeyBinding, Render, SharedString, Subscription,
    TestSupportExt as _, Window, actions, div,
};

use crate::contracts::{
    ApprovalChoice, ApprovalRequest, HostStatus, SidecarLifecycleState, WebCapabilityStatus,
    sanitize_detail,
};
use crate::features::{chat, providers};
use crate::platform::host::HostRuntime;
use crate::platform::preferences::{
    ALLOWED_TEXT_SCALES, AppearanceMode, Preferences, PreferencesStore, ReduceMotionMode,
    sanitize_text_scale,
};
use crate::transport;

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
    Web,
    Shortcuts,
}

impl SettingsPage {
    fn scroll_id(self) -> &'static str {
        match self {
            Self::General => "general-scroll",
            Self::Providers => "catalog-scroll",
            Self::Connections => "connections-scroll",
            Self::Web => "web-scroll",
            Self::Shortcuts => "shortcuts-scroll",
        }
    }
}

/// Load state of the Web & Research capability snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WebCapabilitiesLoad {
    Idle,
    Loading,
    Loaded(WebCapabilityStatus),
    Failed(String),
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
    web_capabilities: WebCapabilitiesLoad,
    web_capabilities_revision: u64,
    approval_dialog_open: bool,
    text_scale_select: Entity<SelectState<SearchableVec<String>>>,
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
        subscriptions.push(cx.subscribe_in(
            &chat,
            window,
            |this, _, _: &chat::ApprovalPrompt, window, cx| {
                this.open_approval_dialog(window, cx);
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &chat,
            window,
            |this, _, _: &chat::ApprovalResolved, window, cx| {
                if this.approval_dialog_open {
                    window.close_dialog(cx);
                    this.approval_dialog_open = false;
                    cx.notify();
                }
            },
        ));
        if let Some(panel) = &providers {
            let select_sub = cx.subscribe_in(
                panel,
                window,
                |this, _panel, event: &providers::ModelSelected, window, cx| {
                    let target =
                        chat::ChatTarget::new(event.connection_id.clone(), event.model_id.clone())
                            .with_provider_id(event.provider_id.clone())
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

        let initial_scale = if apply_saved_appearance {
            sanitize_text_scale(store.load().text_scale_percent)
        } else {
            100
        };
        let scale_labels: Vec<String> = ALLOWED_TEXT_SCALES
            .iter()
            .map(|percent| format!("{percent}%"))
            .collect();
        let selected_scale = ALLOWED_TEXT_SCALES
            .iter()
            .position(|percent| *percent == initial_scale)
            .map(IndexPath::new);
        let text_scale_select = cx.new(|cx| {
            SelectState::new(SearchableVec::new(scale_labels), selected_scale, window, cx)
                .searchable(false)
        });
        subscriptions.push(cx.subscribe(
            &text_scale_select,
            |this, _state, event: &SelectEvent<SearchableVec<String>>, cx| {
                if let SelectEvent::Confirm(Some(label)) = event
                    && let Ok(percent) = label.trim_end_matches('%').parse::<u16>()
                {
                    this.set_text_scale(percent, cx);
                }
            },
        ));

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
            web_capabilities: WebCapabilitiesLoad::Idle,
            web_capabilities_revision: 0,
            approval_dialog_open: false,
            text_scale_select,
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

    /// Loads the capability snapshot once per settings visit; Refresh reloads it.
    fn load_web_capabilities(&mut self, cx: &mut Context<Self>) {
        let Some(host) = self.host.clone() else {
            self.web_capabilities =
                WebCapabilitiesLoad::Failed("The background host is not running".to_owned());
            cx.notify();
            return;
        };
        self.web_capabilities_revision = self.web_capabilities_revision.wrapping_add(1);
        let revision = self.web_capabilities_revision;
        self.web_capabilities = WebCapabilitiesLoad::Loading;
        cx.notify();

        let task_host = host.clone();
        let receiver = host
            .spawn_task(async move { transport::fetch_web_capabilities(task_host.as_ref()).await });
        cx.spawn(async move |this, cx| {
            let result = receiver.await;
            let _ = this.update(cx, |this, cx| {
                if this.web_capabilities_revision != revision {
                    return;
                }
                this.web_capabilities = match result {
                    Ok(Ok(status)) => WebCapabilitiesLoad::Loaded(status),
                    Ok(Err(error)) => WebCapabilitiesLoad::Failed(sanitize_detail(&error.message)),
                    Err(_) => WebCapabilitiesLoad::Failed(
                        "The capability request was cancelled before it finished".to_owned(),
                    ),
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn open_settings(&mut self, page: SettingsPage, window: &mut Window, cx: &mut Context<Self>) {
        self.settings_page = page;
        self.settings_open = true;
        let selected = ALLOWED_TEXT_SCALES
            .iter()
            .position(|percent| *percent == self.text_scale_percent)
            .map(IndexPath::new);
        self.text_scale_select.update(cx, |state, cx| {
            state.set_selected_index(selected, window, cx)
        });
        if page == SettingsPage::Web && self.web_capabilities == WebCapabilitiesLoad::Idle {
            self.load_web_capabilities(cx);
        }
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

    /// Opens the approval dialog for the run's pending tool approval.
    fn open_approval_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(request) = self.chat.read(cx).pending_approval() else {
            return;
        };
        let owner = cx.entity();
        self.approval_dialog_open = true;
        window.open_dialog(cx, move |dialog, _, cx| {
            let body = owner.update(cx, |view, cx| {
                view.render_approval(&request, cx).into_any_element()
            });
            dialog.title("Approve tool action").centered().child(body)
        });
    }

    fn render_approval(
        &mut self,
        request: &ApprovalRequest,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let deny = Button::new("approval-deny")
            .outline()
            .label("Deny")
            .on_click(cx.listener(|this, _, window, cx| {
                this.finish_approval(ApprovalChoice::Deny, window, cx);
            }));
        let approve_session = Button::new("approval-approve-session")
            .outline()
            .label("Approve for session")
            .on_click(cx.listener(|this, _, window, cx| {
                this.finish_approval(ApprovalChoice::ApproveScoped, window, cx);
            }));
        let approve_once = Button::new("approval-approve-once")
            .primary()
            .label("Approve once")
            .on_click(cx.listener(|this, _, window, cx| {
                this.finish_approval(ApprovalChoice::ApproveOnce, window, cx);
            }));

        let mut items = vec![
            DescriptionItem::new("Tool").value(request.tool_name.clone()),
            DescriptionItem::new("Risk").value(request.risk_level.label()),
            DescriptionItem::new("Action").value(request.action_preview.clone()),
        ];
        if let Some(expires_at) = request.expires_at {
            items.push(DescriptionItem::new("Expires").value(format!("at {expires_at}")));
        }

        v_flex()
            .id("approval-request")
            .test_support()
            .gap_3()
            .w_full()
            .child(
                Alert::warning(
                    "approval-risk-alert",
                    SharedString::from(format!(
                        "{} needs your approval before it can run.",
                        request.tool_name
                    )),
                )
                .small(),
            )
            .child(
                DescriptionList::horizontal()
                    .columns(1)
                    .xsmall()
                    .label_width(gpui_kit::rems(8.))
                    .children(items),
            )
            .child(
                h_flex()
                    .gap_2()
                    .justify_end()
                    .child(deny)
                    .child(approve_session)
                    .child(approve_once),
            )
    }

    fn finish_approval(
        &mut self,
        choice: ApprovalChoice,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.close_dialog(cx);
        self.approval_dialog_open = false;
        self.chat
            .update(cx, |chat, cx| chat.decide_approval(choice, cx));
        cx.notify();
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
