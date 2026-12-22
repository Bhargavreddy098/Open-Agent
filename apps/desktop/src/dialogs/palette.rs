//! Keyboard-accessible modal Command Palette (`Ctrl+K`) for switching sessions,
//! inspector views, actions, settings sections, and theme modes.

use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, CursorStyle, ElementId, Entity, FontWeight,
    InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, px,
};
use openagent_theme::subtle_shadow;
use std::rc::Rc;

/// Action identifiers dispatched by the Command Palette.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PaletteCommand {
    /// Create a new conversation session.
    NewSession,
    /// Open the Review / Git Diff inspector view.
    OpenReview,
    /// Open the Workspace Files inspector view.
    OpenFiles,
    /// Open the Integrated Terminal inspector view.
    OpenTerminal,
    /// Open the Git Worktrees inspector view.
    OpenWorktrees,
    /// Open the Session Checkpoints inspector view.
    OpenCheckpoints,
    /// Open the Automations inspector view.
    OpenAutomations,
    /// Save a quick checkpoint snapshot right now.
    SaveCheckpoint,
    /// Compact older conversation messages.
    CompactContext,
    /// Toggle between light and dark theme.
    ToggleTheme,
    /// Open Settings → Providers & Models.
    OpenProviders,
    /// Open Settings → Plugins & MCP.
    OpenMcp,
    /// Open Settings → `OpenAI` Plugins.
    OpenOpenAiPlugins,
    /// Open Settings → Skills.
    OpenSkills,
    /// Open Settings → Skills & Plugins (Catalog tab).
    OpenPluginCatalog,
    /// Rescan local and plugin skills immediately.
    RescanSkills,
    /// Re-probe all enabled MCP servers.
    ReconnectMcp,
    /// Open Settings → Hooks.
    OpenHooks,
    /// Open Settings → Memory (AGENTS.md).
    OpenMemory,
    /// Switch to an existing session by ID.
    SelectSession(String),
}

/// Single searchable row rendered inside the Command Palette.
#[derive(Clone, Debug)]
pub struct PaletteItem {
    /// Unique element ID key.
    pub id: SharedString,
    /// Primary display label.
    pub label: SharedString,
    /// Group header / trailing category tag.
    pub group: SharedString,
    /// Leading icon.
    pub icon: IconName,
    /// Dispatched command.
    pub command: PaletteCommand,
}

type SelectHandler = Rc<dyn Fn(PaletteCommand, &mut Window, &mut App)>;
type CloseHandler = Rc<dyn Fn(&mut Window, &mut App)>;

/// Stateful modal Command Palette view.
pub struct CommandPaletteView {
    search_input: Entity<InputState>,
    query: String,
    items: Vec<PaletteItem>,
    on_select: Option<SelectHandler>,
    on_close: Option<CloseHandler>,
    _subscriptions: Vec<Subscription>,
}

impl CommandPaletteView {
    /// Creates a new command palette bound to the given window.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Type a command, view, or session...")
        });
        let sub =
            cx.subscribe_in(
                &search_input,
                window,
                |this, state, event, window, cx| match event {
                    InputEvent::Change => {
                        this.query = state.read(cx).value().to_string();
                        cx.notify();
                    }
                    InputEvent::PressEnter { .. } => {
                        if let Some(first) = this.filtered_items().first().cloned() {
                            this.trigger(first.command, window, cx);
                        }
                    }
                    InputEvent::Focus | InputEvent::Blur => {}
                },
            );
        Self {
            search_input,
            query: String::new(),
            items: Vec::new(),
            on_select: None,
            on_close: None,
            _subscriptions: vec![sub],
        }
    }

    /// Replaces the displayed items list and clears any stale query.
    pub fn set_items(&mut self, items: Vec<PaletteItem>, cx: &mut Context<Self>) {
        self.items = items;
        cx.notify();
    }

    /// Focuses and clears the search field when opening the palette.
    pub fn prepare_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.query.clear();
        self.search_input.update(cx, |input, cx| {
            input.set_value("", window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    /// Registers callback fired when an item is selected.
    pub fn set_on_select(
        &mut self,
        handler: impl Fn(PaletteCommand, &mut Window, &mut App) + 'static,
    ) {
        self.on_select = Some(Rc::new(handler));
    }

    /// Registers callback fired when the backdrop or close button is clicked.
    pub fn set_on_close(&mut self, handler: impl Fn(&mut Window, &mut App) + 'static) {
        self.on_close = Some(Rc::new(handler));
    }

    fn trigger(&mut self, command: PaletteCommand, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(cb) = self.on_select.clone() {
            window.defer(cx, move |window, cx| {
                cb(command, window, cx);
            });
        }
    }

    fn filtered_items(&self) -> Vec<PaletteItem> {
        let needle = self.query.trim().to_lowercase();
        self.items
            .iter()
            .filter(|item| {
                needle.is_empty()
                    || item.label.to_lowercase().contains(&needle)
                    || item.group.to_lowercase().contains(&needle)
            })
            .take(18)
            .cloned()
            .collect()
    }
}

impl Render for CommandPaletteView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted;
        let muted_fg = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let bg = cx.theme().popover;
        let hover_bg = cx.theme().list_hover;
        let on_close = self.on_close.clone();
        let on_select = self.on_select.clone();
        let filtered = self.filtered_items();

        div()
            .id("command-palette-backdrop")
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .bottom_0()
            .flex()
            .justify_center()
            .items_start()
            .pt(px(84.))
            .bg(fg.opacity(0.18))
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                if let Some(cb) = &on_close {
                    cb(window, cx);
                }
            })
            .child(
                v_flex()
                    .id("command-palette-card")
                    .w(px(560.))
                    .max_h(px(440.))
                    .rounded(px(12.))
                    .border_1()
                    .border_color(border)
                    .bg(bg)
                    .shadow(subtle_shadow())
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .child(
                        h_flex()
                            .px_3p5()
                            .py_2p5()
                            .gap_2p5()
                            .items_center()
                            .border_b_1()
                            .border_color(border)
                            .child(
                                Icon::new(IconName::Search)
                                    .size(px(15.))
                                    .text_color(muted_fg),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(Input::new(&self.search_input).appearance(false)),
                            )
                            .child(
                                div()
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded(px(4.))
                                    .bg(muted)
                                    .text_size(px(10.))
                                    .text_color(muted_fg)
                                    .child("ESC"),
                            ),
                    )
                    .child(
                        v_flex()
                            .id("command-palette-list")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .p_2()
                            .gap_0p5()
                            .when(filtered.is_empty(), |col| {
                                col.child(
                                    div()
                                        .p_4()
                                        .text_center()
                                        .text_size(px(12.))
                                        .text_color(muted_fg)
                                        .child("No matching commands or sessions."),
                                )
                            })
                            .children(filtered.into_iter().map(|item| {
                                let cmd = item.command.clone();
                                let cb = on_select.clone();
                                h_flex()
                                    .id(ElementId::from(format!("pal-item-{}", item.id)))
                                    .w_full()
                                    .px_3()
                                    .py_2()
                                    .gap_2p5()
                                    .items_center()
                                    .justify_between()
                                    .rounded(px(7.))
                                    .cursor(CursorStyle::PointingHand)
                                    .hover(move |s| s.bg(hover_bg))
                                    .child(
                                        h_flex()
                                            .gap_2p5()
                                            .items_center()
                                            .min_w_0()
                                            .child(
                                                Icon::new(item.icon)
                                                    .size(px(14.))
                                                    .text_color(muted_fg),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(13.))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(fg)
                                                    .overflow_hidden()
                                                    .text_ellipsis()
                                                    .child(item.label),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .px_1p5()
                                            .py_0p5()
                                            .rounded(px(4.))
                                            .bg(muted)
                                            .text_size(px(10.))
                                            .text_color(muted_fg)
                                            .child(item.group),
                                    )
                                    .on_click(move |_, window, cx| {
                                        if let Some(handler) = &cb {
                                            handler(cmd.clone(), window, cx);
                                        }
                                    })
                            })),
                    ),
            )
    }
}
