//! Keyboard-accessible slash-command menu and Command Palette (`Ctrl+K`).
//!
//! Redesigned surface that groups commands into sections, shows descriptions
//! and shortcuts, filters with live search, highlights the active suggestion,
//! scrolls the selection into view, renders empty states, anchors the popover
//! with viewport-collision handling, and animates open with the shared motion
//! system.

use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, CursorStyle, ElementId, Entity, FontWeight,
    InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, ParentElement as _, Render,
    ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window,
    div, px,
};
use openagent_theme::TypeRole;
use openagent_theme::TypographyExt;
use openagent_theme::{menu_surface, motion_spring_in};
use std::rc::Rc;

/// Action identifiers dispatched by the Command Palette.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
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

/// Grouping for commands rendered inside the palette.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Copy)]
pub enum PaletteSection {
    /// Actions that create or modify state (session, checkpoint, compact).
    Action,
    /// Inspector views (review, files, terminal, worktrees, etc.).
    View,
    /// Appearance controls (theme toggle).
    Appearance,
    /// Settings sections (providers, MCP, skills, hooks, memory).
    Settings,
    /// Extensions (catalog, rescan, reconnect).
    Extensions,
    /// Existing conversation sessions.
    Session,
}

impl PaletteSection {
    /// Human-readable heading for the section.
    pub fn heading(self) -> &'static str {
        match self {
            PaletteSection::Action => "Actions",
            PaletteSection::View => "Views",
            PaletteSection::Appearance => "Appearance",
            PaletteSection::Settings => "Settings",
            PaletteSection::Extensions => "Extensions",
            PaletteSection::Session => "Sessions",
        }
    }

    /// Icon shown beside the section heading.
    pub fn icon(self) -> IconName {
        match self {
            PaletteSection::Action => IconName::Sparkles,
            PaletteSection::View => IconName::LayoutGrid,
            PaletteSection::Appearance => IconName::Sun,
            PaletteSection::Settings => IconName::Settings,
            PaletteSection::Extensions => IconName::Plug,
            PaletteSection::Session => IconName::Clock,
        }
    }
}

/// Single searchable row rendered inside the Command Palette.
#[derive(Clone, Debug)]
pub struct PaletteItem {
    /// Unique element ID key.
    pub id: SharedString,
    /// Primary display label.
    pub label: SharedString,
    /// Secondary description shown beneath or beside the label.
    pub description: SharedString,
    /// Group header / trailing category tag.
    pub group: SharedString,
    /// Section this item belongs to.
    pub section: PaletteSection,
    /// Leading icon.
    pub icon: IconName,
    /// Optional keyboard shortcut (e.g. `"Ctrl+K"`).
    pub shortcut: Option<SharedString>,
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
    selected_index: usize,
    list_scroll: ScrollHandle,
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
                        this.selected_index = 0;
                        this.list_scroll.scroll_to_item(0);
                        cx.notify();
                    }
                    InputEvent::PressEnter { .. } => {
                        let filtered = this.filtered_items();
                        if let Some(last) = filtered.len().checked_sub(1) {
                            let idx = this.selected_index.min(last);
                            if let Some(selected) = filtered.get(idx).cloned() {
                                this.trigger(selected.command, window, cx);
                            }
                        }
                    }
                    InputEvent::Focus | InputEvent::Blur => {}
                },
            );
        Self {
            search_input,
            query: String::new(),
            items: Vec::new(),
            selected_index: 0,
            list_scroll: ScrollHandle::new(),
            on_select: None,
            on_close: None,
            _subscriptions: vec![sub],
        }
    }

    /// Replaces the displayed items list and clamps the selection to the new bounds.
    pub fn set_items(&mut self, items: Vec<PaletteItem>, cx: &mut Context<Self>) {
        self.items = items;
        self.clamp_selection();
        cx.notify();
    }

    /// Focuses and clears the search field when opening the palette.
    pub fn prepare_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.query.clear();
        self.selected_index = 0;
        self.list_scroll.scroll_to_item(0);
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

    fn clamp_selection(&mut self) {
        self.selected_index = self
            .filtered_items()
            .len()
            .checked_sub(1)
            .map_or(0, |last| self.selected_index.min(last));
    }

    fn select_prev(&mut self, cx: &mut Context<Self>) {
        let Some(last) = self.filtered_items().len().checked_sub(1) else {
            self.selected_index = 0;
            return;
        };
        let current = self.selected_index.min(last);
        self.selected_index = current.checked_sub(1).unwrap_or(last);
        self.list_scroll.scroll_to_item(self.selected_index);
        cx.notify();
    }

    fn select_next(&mut self, cx: &mut Context<Self>) {
        let Some(last) = self.filtered_items().len().checked_sub(1) else {
            self.selected_index = 0;
            return;
        };
        let current = self.selected_index.min(last);
        self.selected_index = if current >= last { 0 } else { current + 1 };
        self.list_scroll.scroll_to_item(self.selected_index);
        cx.notify();
    }

    fn filtered_items(&self) -> Vec<PaletteItem> {
        let needle = self.query.trim().to_lowercase();
        self.items
            .iter()
            .filter(|item| {
                needle.is_empty()
                    || item.label.to_lowercase().contains(&needle)
                    || item.description.to_lowercase().contains(&needle)
                    || item.group.to_lowercase().contains(&needle)
            })
            .take(18)
            .cloned()
            .collect()
    }

    /// Groups filtered items by section, preserving section heading order.
    fn grouped_items(&self) -> Vec<(PaletteSection, Vec<PaletteItem>)> {
        use std::collections::BTreeMap;
        let mut by_section: BTreeMap<PaletteSection, Vec<PaletteItem>> = BTreeMap::new();
        for item in self.filtered_items() {
            by_section.entry(item.section).or_default().push(item);
        }
        let mut ordered: Vec<(PaletteSection, Vec<PaletteItem>)> = by_section.into_iter().collect();
        ordered.sort_by_key(|(section, _)| section_order(*section));
        ordered
    }

    /// Viewport-aware vertical anchor offset for the popover card.
    fn popover_top_offset(window: &Window) -> f32 {
        let mut top = 84.0;
        let h = window.viewport_size().height.as_f32();
        let card_h = 440.0;
        if top + card_h > h {
            top = (h - card_h - 16.0).max(16.0);
        }
        top
    }
}

fn section_order(section: PaletteSection) -> u8 {
    match section {
        PaletteSection::Action => 0,
        PaletteSection::View => 1,
        PaletteSection::Appearance => 2,
        PaletteSection::Settings => 3,
        PaletteSection::Extensions => 4,
        PaletteSection::Session => 5,
    }
}

impl Render for CommandPaletteView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let on_close = self.on_close.clone();
        let grouped = self.grouped_items();

        let top = Self::popover_top_offset(window);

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
            .pt(px(top))
            .bg(fg.opacity(0.18))
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                if let Some(cb) = &on_close {
                    cb(window, cx);
                }
            })
            .child(motion_spring_in(
                "command-palette-enter",
                -12.0,
                palette_card(
                    &grouped,
                    self.selected_index,
                    &self.search_input,
                    &self.list_scroll,
                    self.on_select.as_ref(),
                    cx,
                ),
            ))
    }
}

/// Renders the anchored popover card with search bar, sectioned list, and states.
fn palette_card(
    grouped: &[(PaletteSection, Vec<PaletteItem>)],
    selected_index: usize,
    search_input: &Entity<InputState>,
    list_scroll: &ScrollHandle,
    on_select: Option<&SelectHandler>,
    cx: &mut Context<CommandPaletteView>,
) -> impl IntoElement {
    let surface = cx.theme().popover;
    let border = cx.theme().border;
    let fg = cx.theme().foreground;
    let muted = cx.theme().muted;
    let muted_fg = cx.theme().muted_foreground;
    let items_total: usize = grouped.iter().map(|(_, items)| items.len()).sum();
    let has_items = items_total > 0;

    menu_surface(cx)
        .id("command-palette-card")
        .w(px(560.))
        .max_h(px(440.))
        .bg(surface)
        .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
            if event.keystroke.modifiers.modified() {
                return;
            }
            match event.keystroke.key.as_str() {
                "up" => {
                    this.select_prev(cx);
                    window.prevent_default();
                    cx.stop_propagation();
                }
                "down" => {
                    this.select_next(cx);
                    window.prevent_default();
                    cx.stop_propagation();
                }
                _ => {}
            }
        }))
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
                        .child(Input::new(search_input).appearance(false)),
                )
                .child(
                    div()
                        .px_1p5()
                        .py_0p5()
                        .rounded(px(4.))
                        .bg(muted)
                        .typography(TypeRole::Micro)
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
                .track_scroll(list_scroll)
                .p_2()
                .gap_0p5()
                .when(!has_items, |col| col.child(empty_state(muted_fg, fg)))
                .when(has_items, |col| {
                    let mut global_ix = 0usize;
                    col.children(grouped.iter().flat_map(|(section, items)| {
                        let mut out: Vec<gpui_kit::AnyElement> = Vec::new();
                        out.push(section_header(*section, muted_fg));
                        for item in items {
                            let ix = global_ix;
                            global_ix += 1;
                            out.push(
                                palette_row(item, ix, selected_index, on_select, cx)
                                    .into_any_element(),
                            );
                        }
                        out
                    }))
                }),
        )
}

fn empty_state(muted_fg: gpui_kit::Hsla, fg: gpui_kit::Hsla) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .p_4()
        .text_center()
        .child(
            Icon::new(IconName::Search)
                .size(px(24.))
                .text_color(muted_fg),
        )
        .child(
            div()
                .typography(TypeRole::Compact)
                .text_color(fg)
                .font_weight(FontWeight::MEDIUM)
                .child("No matching commands"),
        )
        .child(
            div()
                .typography(TypeRole::Micro)
                .text_color(muted_fg)
                .child("Try a different keyword or press Esc to close."),
        )
}

fn section_header(section: PaletteSection, muted_fg: gpui_kit::Hsla) -> gpui_kit::AnyElement {
    h_flex()
        .px_3()
        .py_1p5()
        .items_center()
        .gap_2p5()
        .child(Icon::new(section.icon()).size(px(13.)).text_color(muted_fg))
        .child(
            div()
                .typography(TypeRole::Micro)
                .font_weight(FontWeight::MEDIUM)
                .text_color(muted_fg)
                .child(section.heading()),
        )
        .into_any_element()
}

fn palette_row(
    item: &PaletteItem,
    ix: usize,
    selected_index: usize,
    on_select: Option<&SelectHandler>,
    cx: &mut Context<CommandPaletteView>,
) -> impl IntoElement {
    let surface = cx.theme().popover;
    let hover_bg = cx.theme().list_hover;
    let active_bg = cx.theme().list_active;
    let fg = cx.theme().foreground;
    let muted_fg = cx.theme().muted_foreground;
    let is_selected = ix == selected_index;
    let cmd = item.command.clone();
    let cb = on_select.cloned();

    h_flex()
        .id(ElementId::from(format!("pal-item-{}", item.id)))
        .w_full()
        .px_3()
        .py_2()
        .gap_2p5()
        .items_center()
        .justify_between()
        .rounded(px(6.))
        .cursor(CursorStyle::PointingHand)
        .bg(if is_selected { active_bg } else { surface })
        .border_1()
        .border_color(if is_selected {
            cx.theme().colors.list_active_border
        } else {
            gpui_kit::transparent_black()
        })
        .when(!is_selected, |el| el.hover(move |s| s.bg(hover_bg)))
        .child(
            h_flex()
                .gap_2p5()
                .items_center()
                .min_w_0()
                .flex_1()
                .child(
                    Icon::new(item.icon)
                        .size(px(14.))
                        .text_color(if is_selected { fg } else { muted_fg }),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_0p5()
                        .child(
                            div()
                                .typography(TypeRole::ChatMessage)
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(fg)
                                .overflow_hidden()
                                .text_ellipsis()
                                .child(item.label.clone()),
                        )
                        .when(!item.description.is_empty(), |col| {
                            col.child(
                                div()
                                    .typography(TypeRole::Micro)
                                    .text_color(muted_fg)
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .child(item.description.clone()),
                            )
                        }),
                ),
        )
        .when_some(item.shortcut.clone(), |row, shortcut| {
            row.child(
                div()
                    .flex_shrink_0()
                    .px_1p5()
                    .py_0p5()
                    .rounded(px(4.))
                    .bg(muted_fg.opacity(0.12))
                    .typography(TypeRole::Micro)
                    .text_color(muted_fg)
                    .child(shortcut),
            )
        })
        .on_click(move |_, window, cx| {
            if let Some(cb) = &cb {
                cb(cmd.clone(), window, cx);
            }
        })
}
