//! Conversation turn rendering.
//!
//! A user turn is a compact bubble against the trailing edge. An assistant
//! turn sits directly on the conversation canvas: its text, activity, sources,
//! and response details in the order the run produced them, separated by
//! rhythm rather than card borders. The row is stateless; open/closed state
//! lives in [`TurnOpenState`] on the owning view.

use std::collections::{HashMap, HashSet};

use gpui_kit::component::{
    ActiveTheme as _, Icon, IconName, Sizable as _,
    alert::Alert,
    attachment::{
        Attachment, AttachmentContent, AttachmentDescription, AttachmentMedia, AttachmentTitle,
    },
    bubble::{Bubble, BubbleVariant},
    button::{Button, ButtonVariants as _},
    clipboard::Clipboard,
    description_list::{DescriptionItem, DescriptionList, DescriptionText},
    h_flex,
    marker::{Marker, MarkerContent},
    message::{Message, MessageAlignment, MessageContent, MessageFooter},
    text::TextView,
    v_flex,
};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, FontWeight, IntoElement, SharedString, TestSupportExt as _, Window, div,
    relative, rems,
};

use crate::contracts::{ChatMessage, ChatRole};
use crate::features::chat::activity::{self, ActivityAction, ActivityEvent};
use crate::features::chat::markdown;
use crate::features::chat::presentation::{self, ActivityGroup, TurnBlock, error_notice, plural};
use crate::features::chat::sources;

/// Maximum reading width of the conversation column, in rem.
pub const COLUMN_MAX_WIDTH_REMS: f32 = 46.;

/// Assistant body text size, in rem: slightly under the interface base so the
/// reading column stays near a comfortable line length.
const BODY_TEXT_REMS: f32 = 0.9375;

/// Which disclosure surfaces are open, keyed by stable domain identity.
#[derive(Default, Clone)]
pub struct TurnOpenState {
    /// Explicit group open/closed choices. Absent groups use the default:
    /// open while running or when something failed, collapsed once complete.
    pub groups: HashMap<String, bool>,
    /// Tool keys whose inspection panel is open.
    pub tools: HashSet<String>,
    /// Reasoning keys whose thought-process panel is open.
    pub reasoning: HashSet<String>,
    /// Message ids whose Sources section is open.
    pub sources: HashSet<String>,
    /// Message ids whose Response details panel is open.
    pub details: HashSet<String>,
}

impl TurnOpenState {
    pub fn clear(&mut self) {
        self.groups.clear();
        self.tools.clear();
        self.reasoning.clear();
        self.sources.clear();
        self.details.clear();
    }
}

/// Renders one transcript row on the centered conversation column.
pub fn render_row(
    message: &ChatMessage,
    open: &TurnOpenState,
    action: &ActivityAction,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let content = if message.role == ChatRole::User {
        render_user_turn(message, cx)
    } else {
        render_assistant_turn(message, open, action, window, cx)
    };
    h_flex()
        .w_full()
        .justify_center()
        .px_5()
        .py_3()
        .child(
            v_flex()
                .w_full()
                .max_w(rems(COLUMN_MAX_WIDTH_REMS))
                .min_w_0()
                .child(content),
        )
        .into_any_element()
}

impl TurnOpenState {
    /// Whether a group is expanded: an explicit choice, or the default of open
    /// while running and when something failed.
    pub fn is_group_open(&self, group: &ActivityGroup<'_>) -> bool {
        self.groups
            .get(&group.key)
            .copied()
            .unwrap_or_else(|| group.is_running() || group.has_error())
    }
}

fn render_user_turn(message: &ChatMessage, cx: &App) -> AnyElement {
    let mut bubble = Bubble::new()
        .with_variant(BubbleVariant::Muted)
        .max_w(rems(34.));
    for (index, attachment) in message.attachments.iter().enumerate() {
        bubble = bubble.child(render_attachment_chip(&message.id, index, attachment, cx));
    }
    if !message.content.trim().is_empty() {
        bubble = bubble.child(SharedString::from(message.content.clone()));
    }

    Message::new()
        .alignment(MessageAlignment::End)
        .content(
            MessageContent::new().child(
                div()
                    .id(SharedString::from(format!("bubble:{}", message.id)))
                    .role(gpui_kit::Role::ListItem)
                    .aria_label("Your message")
                    .test_support()
                    .min_w_0()
                    .child(bubble),
            ),
        )
        .footer(
            MessageFooter::new().content_inset(false).child(
                Clipboard::new(SharedString::from(format!("copy-user:{}", message.id)))
                    .value(message.content.clone())
                    .accessibility_label("Copy message")
                    .tooltip("Copy message"),
            ),
        )
        .into_any_element()
}

/// One document chip inside a user bubble: the file's name and size summary.
fn render_attachment_chip(
    message_id: &str,
    index: usize,
    attachment: &crate::contracts::DocumentAttachment,
    cx: &App,
) -> AnyElement {
    let pages = match attachment.pages {
        0 => format!("{} characters", attachment.characters),
        1 => "1 page".to_owned(),
        count => format!("{count} pages"),
    };
    let detail = if attachment.truncated {
        format!("{pages}, part")
    } else {
        pages
    };
    let card = Attachment::new()
        .small()
        .media(
            AttachmentMedia::new().child(
                Icon::new(gpui_kit::assets::IconName::FileText)
                    .small()
                    .text_color(cx.theme().muted_foreground),
            ),
        )
        .content(
            AttachmentContent::new()
                .title(AttachmentTitle::new(attachment.name.clone()))
                .description(AttachmentDescription::new(detail)),
        );
    div()
        .id(SharedString::from(format!(
            "attachment:{message_id}:{index}"
        )))
        .test_support()
        .min_w_0()
        .child(card)
        .into_any_element()
}

fn render_assistant_turn(
    message: &ChatMessage,
    open: &TurnOpenState,
    action: &ActivityAction,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let blocks = presentation::turn_blocks(message);
    let sources_collection = presentation::collect_sources(message);
    let details = presentation::response_details(message);
    let block_count = blocks.len();

    let mut content = MessageContent::new();
    for (index, block) in blocks.into_iter().enumerate() {
        let is_last = index + 1 == block_count;
        match block {
            TurnBlock::Text(text) => {
                content = content.child(render_text_block(
                    message,
                    index,
                    text,
                    message.is_streaming && is_last,
                    action,
                    window,
                    cx,
                ));
            }
            TurnBlock::Activity(group) => {
                content = content.child(activity::render_group(
                    &group,
                    open.is_group_open(&group),
                    &open.tools,
                    &open.reasoning,
                    action,
                    cx,
                ));
            }
        }
    }

    if message.is_streaming && block_count == 0 {
        content = content.child(render_waiting_row(message, cx));
    }

    if let Some(error) = &message.error {
        content = content.child(render_error_notice(&message.id, error, cx));
    }

    let has_actions = !message.is_streaming
        && (!message.content.trim().is_empty()
            || !message.tool_calls.is_empty()
            || !sources_collection.is_empty());

    let mut message_view = Message::new()
        .alignment(MessageAlignment::Start)
        .content(content);
    if has_actions {
        message_view = message_view.footer(MessageFooter::new().content_inset(false).child(
            render_action_bar(
                message,
                sources_collection.total(),
                &details,
                open.sources.contains(&message.id),
                open.details.contains(&message.id),
                action,
                cx,
            ),
        ));
    }

    let mut column = v_flex()
        .id(SharedString::from(format!("message:{}", message.id)))
        .role(gpui_kit::Role::ListItem)
        .aria_label("Assistant message")
        .test_support()
        .w_full()
        .min_w_0()
        .gap_2()
        .child(message_view);

    let has_sources = !sources_collection.is_empty();
    if has_actions && open.sources.contains(&message.id) && has_sources {
        column = column.child(sources::render_sources(
            &message.id,
            &sources_collection,
            action,
            cx,
        ));
    }
    if has_actions && open.details.contains(&message.id) && details.has_any() {
        column = column.child(render_details_panel(&message.id, &details, cx));
    }

    column.into_any_element()
}

/// Markdown text block. Streaming text fades in through the renderer's own
/// motion policy; completed text is static.
fn render_text_block(
    message: &ChatMessage,
    index: usize,
    text: &str,
    streaming: bool,
    action: &ActivityAction,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let link_action = action.clone();
    div()
        .w_full()
        .min_w_0()
        .text_size(rems(BODY_TEXT_REMS))
        .line_height(relative(1.6))
        .text_color(cx.theme().foreground)
        .child(
            TextView::markdown(
                SharedString::from(format!("message-body:{}:{index}", message.id)),
                SharedString::from(text.to_owned()),
            )
            .style(markdown::style(window))
            .selectable(true)
            .stream_fade(streaming)
            .code_block_actions(markdown::code_block_actions())
            .on_link_click(move |url, _event, window, cx| {
                link_action(ActivityEvent::OpenUrl(url.to_string()), window, cx);
            }),
        )
        .into_any_element()
}

/// Quiet waiting indicator shown before a response has any visible output.
fn render_waiting_row(message: &ChatMessage, cx: &App) -> AnyElement {
    let status = presentation::live_status(message).unwrap_or_else(|| "Thinking".to_owned());
    div()
        .id(SharedString::from(format!(
            "message-waiting:{}",
            message.id
        )))
        .role(gpui_kit::Role::Status)
        .test_support()
        .aria_label(status.clone())
        .w_full()
        .min_w_0()
        .child(
            Marker::new()
                .loading(true)
                .content(MarkerContent::new().text(status))
                .text_color(cx.theme().muted_foreground),
        )
        .into_any_element()
}

fn render_error_notice(
    message_id: &str,
    error: &crate::contracts::SidecarSseError,
    cx: &App,
) -> AnyElement {
    let (title, detail) = error_notice(error);
    let alert = if detail.is_empty() {
        Alert::error(
            SharedString::from(format!("message-error-alert:{message_id}")),
            title.clone(),
        )
    } else {
        Alert::error(
            SharedString::from(format!("message-error-alert:{message_id}")),
            detail.clone(),
        )
        .title(title.clone())
    };
    let _ = cx;
    div()
        .id(SharedString::from(format!("message-error:{message_id}")))
        .test_support()
        .role(gpui_kit::Role::Status)
        .aria_label(format!("{title} {detail}"))
        .w_full()
        .min_w_0()
        .child(alert)
        .into_any_element()
}

fn render_action_bar(
    message: &ChatMessage,
    source_count: usize,
    details: &presentation::ResponseDetails,
    sources_open: bool,
    details_open: bool,
    action: &ActivityAction,
    cx: &App,
) -> AnyElement {
    let sources_action = action.clone();
    let details_action = action.clone();
    let message_id = message.id.clone();
    let sources_id = message.id.clone();

    let mut bar = h_flex()
        .id(SharedString::from(format!(
            "message-actions:{}",
            message.id
        )))
        .w_full()
        .gap_1()
        .items_center();

    if !message.content.trim().is_empty() {
        bar = bar.child(
            Clipboard::new(SharedString::from(format!("copy:{}", message.id)))
                .value(message.content.clone())
                .accessibility_label("Copy response")
                .tooltip("Copy response"),
        );
    }
    if source_count > 0 {
        bar = bar.child(
            Button::new(SharedString::from(format!("sources-toggle:{message_id}")))
                .ghost()
                .xsmall()
                .icon(IconName::BookOpen)
                .label(format!("Sources · {source_count}"))
                .aria_expanded(sources_open)
                .accessibility_label(format!(
                    "Sources, {}",
                    plural(source_count, "source", "sources")
                ))
                .on_click(move |_, window, cx| {
                    sources_action(ActivityEvent::ToggleSources(sources_id.clone()), window, cx)
                }),
        );
    }
    if details.has_any() {
        bar = bar.child(
            Button::new(SharedString::from(format!("details-toggle:{message_id}")))
                .ghost()
                .xsmall()
                .icon(IconName::Info)
                .label("Details")
                .aria_expanded(details_open)
                .accessibility_label("Response details")
                .on_click(move |_, window, cx| {
                    details_action(ActivityEvent::ToggleDetails(message_id.clone()), window, cx)
                }),
        );
    }
    let _ = cx;
    bar.into_any_element()
}

fn render_details_panel(
    message_id: &str,
    details: &presentation::ResponseDetails,
    cx: &App,
) -> AnyElement {
    let rows = details.rows();
    let items = rows.into_iter().map(|row| {
        let label = row.label.to_owned();
        let accessible = format!("{} {}", row.label, row.value);
        let id = SharedString::from(format!("detail:{}", row.id));
        let value = div()
            .id(id)
            .test_support()
            .aria_label(accessible)
            .min_w_0()
            .text_color(cx.theme().foreground)
            .child(row.value);
        DescriptionItem::new(label).value(DescriptionText::AnyElement(value.into_any_element()))
    });
    v_flex()
        .id(SharedString::from(format!("response-details:{message_id}")))
        .test_support()
        .role(gpui_kit::Role::Status)
        .aria_label("Response details")
        .w_full()
        .min_w_0()
        .gap_2()
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(cx.theme().muted_foreground)
                .child("Response details"),
        )
        .child(
            DescriptionList::horizontal()
                .columns(1)
                .label_width(rems(7.))
                .xsmall()
                .children(items),
        )
        .into_any_element()
}
