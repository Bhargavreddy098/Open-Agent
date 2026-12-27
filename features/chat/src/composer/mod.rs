//! Standalone composable prompt composers (`Composer` and `ChatComposer`)
//! integrating [`ModelPicker`], context usage meters, attachment chips,
//! connected-app toggles, [`ElapsedTimer`], and [`VerbCycler`].

mod attachment_preview;
mod chat;
mod mention_chip;
mod render;
mod types;

pub use chat::ChatComposer;
pub use types::{
    AttachedFile, AttachmentKind, MentionCategory, MentionResult, Submission, format_bytes,
};

use crate::model_picker::{ModelPickerState, ModelSelection};
use gpui_kit::component::input::TextareaState;
use gpui_kit::{App, Entity, IntoElement, Window};
use openagent_protocol::{AgentExecutionState, ContextMetrics, ModelConfig};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

pub(super) type SubmitCallback = Rc<dyn Fn(Submission, &mut Window, &mut App)>;
pub(super) type StopCallback = Rc<dyn Fn(&mut Window, &mut App)>;
pub(super) type AttachKindCallback = Rc<dyn Fn(AttachmentKind, &mut Window, &mut App)>;
pub(super) type ChooseModelCallback = Rc<dyn Fn(ModelSelection, &mut Window, &mut App)>;
pub(super) type RemoveAttachmentCallback = Rc<dyn Fn(&PathBuf, &mut Window, &mut App)>;
pub(super) type RemoveMentionCallback = Rc<dyn Fn(&str, &mut Window, &mut App)>;
pub(super) type ToggleCallback = Rc<dyn Fn(&mut Window, &mut App)>;

/// Core prompt composer surface displaying agent state, elapsed time, model picker,
/// context utilization meter, attachments, and submit/stop controls.
#[derive(IntoElement)]
pub struct Composer {
    pub(super) agent: AgentExecutionState,
    pub(super) now: Instant,
    pub(super) elapsed: Duration,
    pub(super) run_seed: u64,
    pub(super) catalog: Vec<ModelConfig>,
    pub(super) model: ModelSelection,
    pub(super) picker: ModelPickerState,
    pub(super) favorites: BTreeSet<String>,
    pub(super) usage: Option<ContextMetrics>,
    pub(super) attachments: Vec<AttachedFile>,
    /// Attached `@` mention results rendered as chips and inline highlights.
    pub(super) mentions: Vec<MentionResult>,
    pub(super) input: Option<Entity<TextareaState>>,
    pub(super) draft_text: String,
    pub(super) on_submit: Option<SubmitCallback>,
    pub(super) on_stop: Option<StopCallback>,
    pub(super) on_choose_model: Option<ChooseModelCallback>,
    pub(super) on_toggle_picker: Option<ToggleCallback>,
    pub(super) on_attach: Option<AttachKindCallback>,
    pub(super) on_remove_attachment: Option<RemoveAttachmentCallback>,
    pub(super) on_remove_mention: Option<RemoveMentionCallback>,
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
            mentions: Vec::new(),
            input: None,
            draft_text: String::new(),
            on_submit: None,
            on_stop: None,
            on_choose_model: None,
            on_toggle_picker: None,
            on_attach: None,
            on_remove_attachment: None,
            on_remove_mention: None,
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

    /// Sets `@` mention results displayed as removable chips and inline highlights.
    #[must_use]
    pub fn mentions(mut self, mentions: Vec<MentionResult>) -> Self {
        self.mentions = mentions;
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

    /// Registers the mention removal callback.
    #[must_use]
    pub fn on_remove_mention(
        mut self,
        handler: impl Fn(&str, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_remove_mention = Some(Rc::new(handler));
        self
    }
}
