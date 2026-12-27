//! High-level chat prompt composer adding typed attachment triggers and
//! connected app toggles on top of [`Composer`].

use super::{AttachKindCallback, AttachedFile, AttachmentKind, Composer, StopCallback};
use crate::model_picker::{ModelPickerState, ModelSelection};
use gpui_kit::component::input::TextareaState;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::{
    App, ElementId, Entity, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    RenderOnce, SharedString, StatefulInteractiveElement as _, Styled as _, Window, px,
};
use openagent_protocol::{AgentExecutionState, ContextMetrics, ModelConfig};
use openagent_theme::TypeRole;
use openagent_theme::TypographyExt;
use openagent_theme::{connect_app_badges, well_header_surface};
use std::rc::Rc;
use std::time::Instant;

type SendTupleCallback = Rc<dyn Fn(String, ModelSelection, &mut Window, &mut App)>;
type AppsChangeCallback = Rc<dyn Fn(Vec<String>, &mut Window, &mut App)>;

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
        let tray_bg = well_header_surface(cx);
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
                            .typography(TypeRole::Compact)
                            .text_color(muted_fg)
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
                                .typography(TypeRole::Metadata)
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(if active { info } else { muted_fg })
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
}
