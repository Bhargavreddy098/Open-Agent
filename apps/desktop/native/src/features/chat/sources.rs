//! Source attribution surface.
//!
//! Lists the pages a response actually read, and separately the search results
//! it saw but did not fetch. Each row can open the destination through the
//! application's validated external-link opener or copy its link; nothing here
//! performs a request of its own.

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IconName, Sizable as _,
    avatar::Avatar,
    button::{Button, ButtonVariants as _},
    clipboard::Clipboard,
    group_box::{GroupBox, GroupBoxVariant, GroupBoxVariants as _},
    h_flex,
    hover_card::HoverCard,
    v_flex,
};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, FontWeight, IntoElement, SharedString, TestSupportExt as _, div};

use crate::features::chat::activity::{ActivityAction, ActivityEvent};
use crate::features::chat::presentation::{SourceCollection, SourceEntry, display_url, plural};

/// Expanded Sources section for one assistant message.
pub fn render_sources(
    message_id: &str,
    collection: &SourceCollection,
    action: &ActivityAction,
    cx: &App,
) -> AnyElement {
    let mut group = GroupBox::new()
        .id(SharedString::from(format!("sources-group:{message_id}")))
        .with_variant(GroupBoxVariant::Outline)
        .gap_3();

    if !collection.read.is_empty() {
        group = group.child(
            v_flex()
                .w_full()
                .gap_2()
                .child(group_heading(
                    format!("Read {}", plural(collection.read.len(), "page", "pages")),
                    cx,
                ))
                .children(
                    collection
                        .read
                        .iter()
                        .map(|entry| render_source_row(message_id, entry, "read", action, cx)),
                ),
        );
    }
    if !collection.found.is_empty() {
        group = group.child(
            v_flex()
                .w_full()
                .gap_2()
                .child(group_heading(
                    format!("Search results · {}", collection.found.len()),
                    cx,
                ))
                .children(
                    collection
                        .found
                        .iter()
                        .map(|entry| render_source_row(message_id, entry, "found", action, cx)),
                ),
        );
    }

    div()
        .id(SharedString::from(format!("sources:{message_id}")))
        .test_support()
        .w_full()
        .min_w_0()
        .child(group)
        .into_any_element()
}

fn group_heading(label: String, cx: &App) -> AnyElement {
    div()
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(cx.theme().muted_foreground)
        .child(label)
        .into_any_element()
}

fn render_source_row(
    message_id: &str,
    entry: &SourceEntry,
    section: &'static str,
    action: &ActivityAction,
    cx: &App,
) -> AnyElement {
    let open_action = action.clone();
    let url = entry.url.clone();
    let row_key = format!("{message_id}:{section}:{}", entry.url);
    let title = entry.title.clone();
    let domain = entry.domain.clone();
    let display = display_url(&entry.url);
    let description = entry.description.clone();

    let preview_title = title.clone();
    let preview_url = display.clone();
    let preview_description = description.clone();
    let card = HoverCard::new(SharedString::from(format!("source-preview:{row_key}")))
        .trigger(
            h_flex()
                .flex_1()
                .min_w_0()
                .gap_2()
                .items_center()
                .child(Avatar::new().name(domain.clone()).small())
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_0p5()
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_sm()
                                .text_color(cx.theme().foreground)
                                .child(title),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(display),
                        ),
                ),
        )
        .content(move |_, _, cx| {
            v_flex()
                .w(gpui_kit::rems(16.))
                .max_w(gpui_kit::rems(22.))
                .min_w_0()
                .gap_1()
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(cx.theme().foreground)
                        .child(preview_title.clone()),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(preview_url.clone()),
                )
                .when_some(preview_description.clone(), |column, description| {
                    column.child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(description),
                    )
                })
        });

    v_flex()
        .id(SharedString::from(format!("source:{row_key}")))
        .test_support()
        .role(gpui_kit::Role::ListItem)
        .aria_label(entry.title.clone())
        .w_full()
        .min_w_0()
        .gap_1()
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .gap_2()
                .items_center()
                .child(card)
                .child(
                    Button::new(SharedString::from(format!("source-open:{row_key}")))
                        .ghost()
                        .xsmall()
                        .icon(IconName::ExternalLink)
                        .accessibility_label(format!("Open {}", entry.title))
                        .tooltip("Open website")
                        .disabled(!entry.url.starts_with("https://"))
                        .on_click(move |_, window, cx| {
                            open_action(ActivityEvent::OpenUrl(url.clone()), window, cx)
                        }),
                )
                .child(
                    Clipboard::new(SharedString::from(format!("source-copy:{row_key}")))
                        .tooltip("Copy link")
                        .accessibility_label("Copy link")
                        .value(entry.url.clone()),
                ),
        )
        .when_some(description, |column, description| {
            column.child(
                div()
                    .pl_9()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(description),
            )
        })
        .into_any_element()
}
