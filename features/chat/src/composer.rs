//! Standalone composable prompt composers (`Composer` and `ChatComposer`)
//! integrating [`ModelPicker`], context usage meters, attachment chips,
//! connected-app toggles, [`ElapsedTimer`], and [`VerbCycler`].

use crate::model_picker::{ModelPicker, ModelPickerState, ModelSelection};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Textarea, TextareaState};
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, CursorStyle, ElementId, Entity, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, RenderOnce, SharedString, StatefulInteractiveElement as _, Styled as _,
    Window, div, px, relative,
};
use openagent_protocol::{AgentExecutionState, ContextMetrics, ModelConfig};
use openagent_theme::{
    ElapsedTimer, VerbCycler, VerbPack, card_shadow, connect_app_badges, format_tokens,
};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Metadata for a file attached to a composer draft.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AttachedFile {
    path: PathBuf,
    name: SharedString,
    size_bytes: u64,
}

impl AttachedFile {
    /// Creates an attachment entry from a local filesystem path and byte length.
    pub fn from_path(path: PathBuf, size_bytes: u64) -> Self {
        let name = path.file_name().map_or_else(
            || path.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        Self {
            path,
            name: name.into(),
            size_bytes,
        }
    }

    /// Returns the attached file path.
    pub fn path(&self) -> &PathBuf {
        &self.path
    }

    /// Returns the display filename.
    pub fn name(&self) -> &SharedString {
        &self.name
    }

    /// Returns the file size in bytes.
    pub const fn size_bytes(&self) -> u64 {
        self.size_bytes
    }
}

/// Formats byte sizes concisely (`420 B`, `12.4 KB`, `3.1 MB`).
// Display-only formatting to one decimal place; u64 -> f64 precision loss is
// irrelevant for realistic file sizes.
#[allow(clippy::cast_precision_loss)]
pub fn format_bytes(bytes: u64) -> String {
    if bytes >= 1_048_576 {
        format!("{:.1} MB", bytes as f64 / 1_048_576.0)
    } else if bytes >= 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

/// Category requested from [`ChatComposer::on_attach`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum AttachmentKind {
    /// Local document or source file.
    #[default]
    File,
    /// Image or screenshot asset.
    Image,
    /// Workspace directory or folder context.
    Folder,
    /// Connected knowledge base item.
    Knowledge,
}

impl AttachmentKind {
    /// Returns the concise UI label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::File => "File",
            Self::Image => "Image",
            Self::Folder => "Folder",
            Self::Knowledge => "Knowledge",
        }
    }

    /// Returns the matching icon.
    pub const fn icon(self) -> IconName {
        match self {
            Self::File => IconName::FileText,
            Self::Image => IconName::Image,
            Self::Folder => IconName::Folder,
            Self::Knowledge => IconName::BookOpen,
        }
    }

    /// All supported attachment kinds in picker order.
    pub const ALL: &'static [Self] = &[Self::File, Self::Image, Self::Folder, Self::Knowledge];
}

/// Structured prompt submission emitted by [`Composer`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Submission {
    /// Trimmed prompt body text.
    pub text: String,
    /// Active model selection when submitted.
    pub model: ModelSelection,
    /// Attached files included with this prompt.
    pub attachments: Vec<AttachedFile>,
}

impl Submission {
    /// Creates a new prompt submission payload.
    pub fn new(
        text: impl Into<String>,
        model: ModelSelection,
        attachments: Vec<AttachedFile>,
    ) -> Self {
        Self {
            text: text.into(),
            model,
            attachments,
        }
    }

    /// Returns `true` if there is neither non-whitespace text nor any attachments.
    pub fn is_empty(&self) -> bool {
        self.text.trim().is_empty() && self.attachments.is_empty()
    }
}

type SubmitCallback = Rc<dyn Fn(Submission, &mut Window, &mut App)>;
type StopCallback = Rc<dyn Fn(&mut Window, &mut App)>;
type AttachKindCallback = Rc<dyn Fn(AttachmentKind, &mut Window, &mut App)>;
type SendTupleCallback = Rc<dyn Fn(String, ModelSelection, &mut Window, &mut App)>;
type AppsChangeCallback = Rc<dyn Fn(Vec<String>, &mut Window, &mut App)>;
type ChooseModelCallback = Rc<dyn Fn(ModelSelection, &mut Window, &mut App)>;
type RemoveAttachmentCallback = Rc<dyn Fn(&PathBuf, &mut Window, &mut App)>;
type ToggleCallback = Rc<dyn Fn(&mut Window, &mut App)>;

/// Core prompt composer surface displaying agent state, elapsed time, model picker,
/// context utilization meter, attachments, and submit/stop controls.
#[derive(IntoElement)]
pub struct Composer {
    agent: AgentExecutionState,
    now: Instant,
    elapsed: Duration,
    run_seed: u64,
    catalog: Vec<ModelConfig>,
    model: ModelSelection,
    picker: ModelPickerState,
    favorites: BTreeSet<String>,
    usage: Option<ContextMetrics>,
    attachments: Vec<AttachedFile>,
    input: Option<Entity<TextareaState>>,
    draft_text: String,
    on_submit: Option<SubmitCallback>,
    on_stop: Option<StopCallback>,
    on_choose_model: Option<ChooseModelCallback>,
    on_toggle_picker: Option<ToggleCallback>,
    on_attach: Option<AttachKindCallback>,
    on_remove_attachment: Option<RemoveAttachmentCallback>,
}

impl Composer {
    /// Creates a new composer bound to the given agent execution state and clock instant.
    pub fn new(agent: AgentExecutionState, now: Instant) -> Self {
        Self {
            agent,
            now,
            elapsed: Duration::ZERO,
            run_seed: 0,
            catalog: Vec::new(),
            model: ModelSelection::Auto,
            picker: ModelPickerState::new(),
            favorites: BTreeSet::new(),
            usage: None,
            attachments: Vec::new(),
            input: None,
            draft_text: String::new(),
            on_submit: None,
            on_stop: None,
            on_choose_model: None,
            on_toggle_picker: None,
            on_attach: None,
            on_remove_attachment: None,
        }
    }

    /// Sets the active elapsed run duration for the live timer and verb cycler.
    #[must_use]
    pub fn elapsed(mut self, elapsed: Duration) -> Self {
        self.elapsed = elapsed;
        self
    }

    /// Sets the deterministic seed for the active run's [`VerbCycler`].
    #[must_use]
    pub fn run_seed(mut self, seed: u64) -> Self {
        self.run_seed = seed;
        self
    }

    /// Sets the discovered model catalog shown in the inline [`ModelPicker`].
    #[must_use]
    pub fn catalog(mut self, catalog: Vec<ModelConfig>) -> Self {
        self.catalog = catalog;
        self
    }

    /// Sets the active [`ModelSelection`].
    #[must_use]
    pub fn model(mut self, model: ModelSelection) -> Self {
        self.model = model;
        self
    }

    /// Supplies retained [`ModelPickerState`].
    #[must_use]
    pub fn picker(mut self, picker: ModelPickerState) -> Self {
        self.picker = picker;
        self
    }

    /// Supplies pinned favorite model IDs.
    #[must_use]
    pub fn favorites(mut self, favorites: BTreeSet<String>) -> Self {
        self.favorites = favorites;
        self
    }

    /// Sets optional context window usage metrics.
    #[must_use]
    pub fn usage(mut self, usage: Option<ContextMetrics>) -> Self {
        self.usage = usage;
        self
    }

    /// Sets attached files displayed as removable chips.
    #[must_use]
    pub fn attachments(mut self, attachments: Vec<AttachedFile>) -> Self {
        self.attachments = attachments;
        self
    }

    /// Binds a retained [`TextareaState`] entity for editable prompt input.
    #[must_use]
    pub fn input(mut self, input: Entity<TextareaState>) -> Self {
        self.input = Some(input);
        self
    }

    /// Supplies the current draft text used when submitting.
    #[must_use]
    pub fn draft_text(mut self, text: impl Into<String>) -> Self {
        self.draft_text = text.into();
        self
    }

    /// Registers the submit callback invoked with a [`Submission`].
    #[must_use]
    pub fn on_submit(
        mut self,
        handler: impl Fn(Submission, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_submit = Some(Rc::new(handler));
        self
    }

    /// Registers the stop callback invoked while the agent is active.
    #[must_use]
    pub fn on_stop(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_stop = Some(Rc::new(handler));
        self
    }

    /// Registers the model selection callback.
    #[must_use]
    pub fn on_choose_model(
        mut self,
        handler: impl Fn(ModelSelection, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_choose_model = Some(Rc::new(handler));
        self
    }

    /// Registers the model picker popover toggle callback.
    #[must_use]
    pub fn on_toggle_picker(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_toggle_picker = Some(Rc::new(handler));
        self
    }

    /// Registers the attachment button callback.
    #[must_use]
    pub fn on_attach(
        mut self,
        handler: impl Fn(AttachmentKind, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_attach = Some(Rc::new(handler));
        self
    }

    /// Registers the chip removal callback for attached files.
    #[must_use]
    pub fn on_remove_attachment(
        mut self,
        handler: impl Fn(&PathBuf, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_remove_attachment = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for Composer {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted;
        let muted_fg = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let bg = cx.theme().background;
        let hover_bg = cx.theme().list_hover;
        let primary = cx.theme().primary;
        let primary_fg = cx.theme().primary_foreground;
        let primary_hover = cx.theme().primary_hover;

        let is_active = self.agent.is_active();
        let can_send =
            !self.draft_text.trim().is_empty() || !self.attachments.is_empty() || is_active;
        let picker_open = self.picker.is_open();

        let picker_widget = ModelPicker::new(self.catalog, self.model.clone(), self.picker)
            .favorites(self.favorites)
            .now(self.now)
            .show_popover(false);
        let picker_widget = match self.on_toggle_picker {
            Some(cb) => picker_widget.on_toggle(move |w, cx| cb(w, cx)),
            None => picker_widget,
        };
        let picker_widget = match self.on_choose_model {
            Some(cb) => picker_widget.on_choose(move |sel, w, cx| cb(sel, w, cx)),
            None => picker_widget,
        };

        let on_submit = self.on_submit;
        let on_stop = self.on_stop;
        let on_attach = self.on_attach;
        let on_remove = self.on_remove_attachment;
        let submission = Submission::new(
            self.draft_text.clone(),
            self.model,
            self.attachments.clone(),
        );

        v_flex()
            .w_full()
            .gap_2()
            .when(is_active || self.usage.is_some(), |col| {
                col.child(
                    h_flex()
                        .w_full()
                        .px_1()
                        .justify_between()
                        .items_center()
                        .gap_2()
                        .child(h_flex().gap_2().items_center().when(is_active, |row| {
                            row.child(
                                VerbCycler::new(self.agent, self.elapsed)
                                    .pack(VerbPack::Coder)
                                    .seed(self.run_seed)
                                    .size(16.0),
                            )
                            .child(ElapsedTimer::new(self.agent, self.elapsed).size(14.0))
                        }))
                        .when_some(self.usage, |row, metrics| {
                            row.child(render_usage_pill(&metrics, cx))
                        }),
                )
            })
            .child(
                v_flex()
                    .w_full()
                    .rounded(px(16.))
                    .border_1()
                    .border_color(border)
                    .bg(bg)
                    .shadow(card_shadow())
                    .overflow_hidden()
                    .when(!self.attachments.is_empty(), |card| {
                        card.child(h_flex().flex_wrap().gap_1p5().px_3p5().pt_3().children(
                            self.attachments.iter().map(|att| {
                                let remove_cb = on_remove.clone();
                                let remove_path = att.path().clone();
                                h_flex()
                                    .id(ElementId::from(format!(
                                        "comp-att-{}",
                                        att.path().display()
                                    )))
                                    .gap_1p5()
                                    .items_center()
                                    .px_2p5()
                                    .py_1()
                                    .rounded(px(8.))
                                    .border_1()
                                    .border_color(border)
                                    .bg(muted)
                                    .text_size(px(12.))
                                    .text_color(fg)
                                    .child(Icon::new(IconName::File).size(px(13.)))
                                    .child(
                                        div()
                                            .max_w(px(160.))
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .child(att.name().clone()),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(muted_fg)
                                            .child(format_bytes(att.size_bytes())),
                                    )
                                    .when(remove_cb.is_some(), |chip| {
                                        chip.child(
                                            div()
                                                .id(ElementId::from(format!(
                                                    "comp-att-rm-{}",
                                                    att.path().display()
                                                )))
                                                .cursor(CursorStyle::PointingHand)
                                                .text_color(muted_fg)
                                                .hover(move |s| s.text_color(fg))
                                                .child(Icon::new(IconName::X).size(px(12.)))
                                                .on_click(move |_, window, cx| {
                                                    if let Some(cb) = &remove_cb {
                                                        cb(&remove_path, window, cx);
                                                    }
                                                }),
                                        )
                                    })
                            }),
                        ))
                    })
                    .child(div().px_3p5().pt_3().pb_2().min_h(px(62.)).child(
                        if let Some(input) = self.input {
                            Textarea::new(&input)
                                .appearance(false)
                                .w_full()
                                .into_any_element()
                        } else {
                            div()
                                .text_size(px(13.5))
                                .text_color(if self.draft_text.is_empty() {
                                    muted_fg
                                } else {
                                    fg
                                })
                                .child(if self.draft_text.is_empty() {
                                    "Ask anything or describe a task…".to_owned()
                                } else {
                                    self.draft_text
                                })
                                .into_any_element()
                        },
                    ))
                    .child(
                        h_flex()
                            .px_2p5()
                            .pb_2p5()
                            .pt_1()
                            .justify_between()
                            .items_center()
                            .child(h_flex().gap_1().items_center().when_some(
                                on_attach,
                                |row, cb| {
                                    row.child(
                                        div()
                                            .id("standalone-composer-attach")
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .size(px(28.))
                                            .rounded(px(7.))
                                            .cursor(CursorStyle::PointingHand)
                                            .text_color(muted_fg)
                                            .hover(move |s| s.bg(hover_bg).text_color(fg))
                                            .child(Icon::new(IconName::Plus).size(px(15.)))
                                            .on_click(move |_, window, cx| {
                                                cb(AttachmentKind::File, window, cx);
                                            }),
                                    )
                                },
                            ))
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .items_center()
                                    .child(picker_widget.render_trigger(cx))
                                    .child(
                                        div()
                                            .id("standalone-composer-submit")
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .size(px(32.))
                                            .rounded_full()
                                            .bg(if can_send { primary } else { muted })
                                            .text_color(if can_send {
                                                primary_fg
                                            } else {
                                                muted_fg
                                            })
                                            .when(can_send, |el| {
                                                el.cursor(CursorStyle::PointingHand)
                                                    .hover(move |s| s.bg(primary_hover))
                                            })
                                            .child(
                                                Icon::new(if is_active {
                                                    IconName::SquareStop
                                                } else {
                                                    IconName::ArrowUp
                                                })
                                                .size(px(15.)),
                                            )
                                            .on_click(move |_, window, cx| {
                                                if is_active {
                                                    if let Some(cb) = &on_stop {
                                                        cb(window, cx);
                                                    }
                                                } else if !submission.is_empty()
                                                    && let Some(cb) = &on_submit
                                                {
                                                    cb(submission.clone(), window, cx);
                                                }
                                            }),
                                    ),
                            ),
                    ),
            )
            .when(picker_open, |col| {
                col.child(picker_widget.render_popover(cx))
            })
    }
}

fn render_usage_pill(metrics: &ContextMetrics, cx: &App) -> impl IntoElement {
    let muted = cx.theme().muted;
    let muted_fg = cx.theme().muted_foreground;
    let info = cx.theme().colors.info;
    let warning = cx.theme().colors.warning;
    let danger = cx.theme().colors.danger;
    let util = metrics.utilization();
    let pct = (metrics.total_tokens().saturating_mul(100) / metrics.limit_tokens.max(1)).min(100);
    let accent = if pct >= 90 {
        danger
    } else if pct >= 65 {
        warning
    } else {
        info
    };

    h_flex()
        .gap_1p5()
        .items_center()
        .text_size(px(11.))
        .text_color(if pct >= 65 { accent } else { muted_fg })
        .child(
            div()
                .w(px(44.))
                .h(px(4.))
                .rounded_full()
                .bg(muted)
                .child(div().h_full().rounded_full().bg(accent).w(relative(util))),
        )
        .child(format!(
            "{} / {} ({pct}%)",
            format_tokens(metrics.total_tokens()),
            format_tokens(metrics.limit_tokens.max(1))
        ))
}

/// High-level chat prompt composer adding typed attachment triggers and
/// connected app toggles on top of [`Composer`].
#[derive(IntoElement)]
pub struct ChatComposer {
    now: Instant,
    agent: AgentExecutionState,
    catalog: Vec<ModelConfig>,
    model: ModelSelection,
    picker: ModelPickerState,
    usage: Option<ContextMetrics>,
    attachments: Vec<AttachedFile>,
    connected_apps: Vec<String>,
    available_apps: Vec<(String, SharedString)>,
    input: Option<Entity<TextareaState>>,
    draft_text: String,
    on_send: Option<SendTupleCallback>,
    on_stop: Option<StopCallback>,
    on_attach: Option<AttachKindCallback>,
    on_apps_change: Option<AppsChangeCallback>,
}

impl ChatComposer {
    /// Creates a new high-level chat composer at `now`.
    pub fn new(now: Instant) -> Self {
        Self {
            now,
            agent: AgentExecutionState::Idle,
            catalog: Vec::new(),
            model: ModelSelection::Auto,
            picker: ModelPickerState::new(),
            usage: None,
            attachments: Vec::new(),
            connected_apps: Vec::new(),
            available_apps: Vec::new(),
            input: None,
            draft_text: String::new(),
            on_send: None,
            on_stop: None,
            on_attach: None,
            on_apps_change: None,
        }
    }

    /// Sets the active execution state.
    #[must_use]
    pub fn agent(mut self, agent: AgentExecutionState) -> Self {
        self.agent = agent;
        self
    }

    /// Sets the available model catalog.
    #[must_use]
    pub fn catalog(mut self, catalog: Vec<ModelConfig>) -> Self {
        self.catalog = catalog;
        self
    }

    /// Sets the active model selection.
    #[must_use]
    pub fn model(mut self, model: ModelSelection) -> Self {
        self.model = model;
        self
    }

    /// Supplies retained [`ModelPickerState`].
    #[must_use]
    pub fn picker(mut self, picker: ModelPickerState) -> Self {
        self.picker = picker;
        self
    }

    /// Supplies optional context usage metrics.
    #[must_use]
    pub fn usage(mut self, usage: Option<ContextMetrics>) -> Self {
        self.usage = usage;
        self
    }

    /// Supplies attached files.
    #[must_use]
    pub fn attachments(mut self, attachments: Vec<AttachedFile>) -> Self {
        self.attachments = attachments;
        self
    }

    /// Sets currently connected app identifiers.
    #[must_use]
    pub fn connected_apps(mut self, ids: Vec<String>) -> Self {
        self.connected_apps = ids;
        self
    }

    /// Sets toggleable app choices `(id, label)` displayed in the bottom tray.
    #[must_use]
    pub fn available_apps(mut self, apps: Vec<(String, SharedString)>) -> Self {
        self.available_apps = apps;
        self
    }

    /// Binds a retained [`TextareaState`].
    #[must_use]
    pub fn input(mut self, input: Entity<TextareaState>) -> Self {
        self.input = Some(input);
        self
    }

    /// Sets draft prompt text.
    #[must_use]
    pub fn draft_text(mut self, text: impl Into<String>) -> Self {
        self.draft_text = text.into();
        self
    }

    /// Registers the send callback receiving `(text, model)`.
    #[must_use]
    pub fn on_send(
        mut self,
        handler: impl Fn(String, ModelSelection, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_send = Some(Rc::new(handler));
        self
    }

    /// Registers the stop callback.
    #[must_use]
    pub fn on_stop(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_stop = Some(Rc::new(handler));
        self
    }

    /// Registers the attachment-kind picker callback.
    #[must_use]
    pub fn on_attach(
        mut self,
        handler: impl Fn(AttachmentKind, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_attach = Some(Rc::new(handler));
        self
    }

    /// Registers the connected-apps change callback receiving the updated ID list.
    #[must_use]
    pub fn on_apps_change(
        mut self,
        handler: impl Fn(Vec<String>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_apps_change = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for ChatComposer {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted;
        let muted_fg = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let hover_bg = cx.theme().list_hover;
        let tray_bg = cx.theme().sidebar;
        let info = cx.theme().colors.info;

        let on_send = self.on_send;
        let on_attach_bar = self.on_attach.clone();
        let on_attach_core = self.on_attach;
        let on_stop = self.on_stop;
        let on_apps = self.on_apps_change;
        let connected = self.connected_apps;

        let mut core = Composer::new(self.agent, self.now)
            .catalog(self.catalog)
            .model(self.model)
            .picker(self.picker)
            .usage(self.usage)
            .attachments(self.attachments)
            .draft_text(self.draft_text);
        if let Some(input) = self.input {
            core = core.input(input);
        }
        if let Some(cb) = on_send {
            core = core.on_submit(move |sub, w, cx| cb(sub.text, sub.model, w, cx));
        }
        if let Some(cb) = on_stop {
            core = core.on_stop(move |w, cx| cb(w, cx));
        }
        if let Some(cb) = on_attach_core {
            core = core.on_attach(move |kind, w, cx| cb(kind, w, cx));
        }

        v_flex().w_full().gap_1p5().child(core).child(
            h_flex()
                .w_full()
                .px_3()
                .py_1p5()
                .rounded(px(10.))
                .border_1()
                .border_color(border)
                .bg(tray_bg)
                .justify_between()
                .items_center()
                .gap_2()
                .child(h_flex().gap_1().items_center().flex_wrap().children(
                    AttachmentKind::ALL.iter().copied().map(|kind| {
                        let cb = on_attach_bar.clone();
                        h_flex()
                            .id(ElementId::from(format!(
                                "chat-comp-attach-{}",
                                kind.label()
                            )))
                            .gap_1()
                            .px_2()
                            .py_0p5()
                            .rounded(px(6.))
                            .items_center()
                            .text_size(px(11.5))
                            .text_color(muted_fg)
                            .cursor(CursorStyle::PointingHand)
                            .hover(move |s| s.bg(hover_bg).text_color(fg))
                            .child(Icon::new(kind.icon()).size(px(12.5)))
                            .child(kind.label())
                            .on_click(move |_, window, cx| {
                                if let Some(handler) = &cb {
                                    handler(kind, window, cx);
                                }
                            })
                    }),
                ))
                .child(
                    h_flex()
                        .gap_1p5()
                        .items_center()
                        .children(self.available_apps.into_iter().map(|(id, label)| {
                            let active = connected.iter().any(|c| c == &id);
                            let next_ids = toggled_ids(&connected, &id);
                            let cb = on_apps.clone();
                            h_flex()
                                .id(ElementId::from(format!("chat-comp-app-{id}")))
                                .gap_1()
                                .px_2()
                                .py_0p5()
                                .rounded_full()
                                .border_1()
                                .border_color(if active { info.opacity(0.45) } else { border })
                                .bg(if active { info.opacity(0.10) } else { muted })
                                .text_size(px(11.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(if active { info } else { muted_fg })
                                .cursor(CursorStyle::PointingHand)
                                .child(label)
                                .on_click(move |_, window, cx| {
                                    if let Some(handler) = &cb {
                                        handler(next_ids.clone(), window, cx);
                                    }
                                })
                        }))
                        .child(connect_app_badges()),
                ),
        )
    }
}

fn toggled_ids(current: &[String], target: &str) -> Vec<String> {
    let mut next: Vec<String> = current.to_vec();
    if let Some(pos) = next.iter().position(|item| item == target) {
        next.remove(pos);
    } else {
        next.push(target.to_owned());
    }
    next
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggled_ids_adds_and_removes_entries() {
        let initial = vec!["gmail".to_owned(), "slack".to_owned()];
        let removed = toggled_ids(&initial, "gmail");
        assert_eq!(removed, vec!["slack".to_owned()]);
        let added = toggled_ids(&removed, "linear");
        assert_eq!(added, vec!["slack".to_owned(), "linear".to_owned()]);
    }

    #[test]
    fn submission_empty_check_respects_attachments() {
        let empty = Submission::new("   ", ModelSelection::Auto, Vec::new());
        assert!(empty.is_empty());

        let with_file = Submission::new(
            "",
            ModelSelection::model("ember/swift-2"),
            vec![AttachedFile::from_path(PathBuf::from("notes.md"), 42)],
        );
        assert!(!with_file.is_empty());
    }
}
