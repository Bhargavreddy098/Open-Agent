//! Activity rendering for agent tool execution.
//!
//! A group is one quiet summary row on the conversation canvas. Expanding it
//! reveals each call in execution order with its own status, and each call can
//! be inspected for the query, the results, or the bounded payload it ran on.
//! Nothing here starts work or reads the session; it renders the presentation
//! model and reports user intents through [`ActivityAction`].

use std::collections::HashSet;
use std::sync::Arc;

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _,
    alert::Alert,
    button::{Button, ButtonVariants as _},
    clipboard::Clipboard,
    collapsible::Collapsible,
    description_list::{DescriptionItem, DescriptionList},
    group_box::{GroupBox, GroupBoxVariant, GroupBoxVariants as _},
    h_flex,
    marker::{Marker, MarkerContent},
    spinner::Spinner,
    tag::Tag,
    v_flex,
};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, FontWeight, IntoElement, SharedString, TestSupportExt as _, Window, div,
};

use crate::features::chat::presentation::{
    ActivityGroup, ActivityItem, ActivityStep, ReasoningPresentation, ToolPresentation,
    WebResource, display_url, inspection_input, inspection_output, truncate,
};

/// What the user asked to do with an activity surface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActivityEvent {
    SetGroup { key: String, open: bool },
    ToggleTool(String),
    ToggleReasoning(String),
    ToggleSources(String),
    ToggleDetails(String),
    OpenUrl(String),
}

/// Reports an [`ActivityEvent`] to the view that owns the open state.
pub type ActivityAction = Arc<dyn Fn(ActivityEvent, &mut Window, &mut App) + Send + Sync>;

/// One activity group: a quiet collapsible summary row and a vertical-tree list of steps.
pub fn render_group(
    group: &ActivityGroup<'_>,
    open: bool,
    expanded_tools: &HashSet<String>,
    expanded_reasoning: &HashSet<String>,
    action: &ActivityAction,
    cx: &App,
) -> AnyElement {
    let summary = group.summary();
    let header = h_flex()
        .min_w_0()
        .gap_2()
        .items_center()
        .child(
            Icon::new(if open {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            })
            .small()
            .text_color(cx.theme().muted_foreground),
        )
        .when(group.is_running() || group.has_error(), |row| {
            row.child(status_icon(group.is_running(), group.has_error(), cx))
        })
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_sm()
                .font_weight(FontWeight::MEDIUM)
                .text_color(if group.is_running() {
                    cx.theme().foreground
                } else {
                    cx.theme().muted_foreground
                })
                .child(summary.clone()),
        );

    let group_key = group.key.clone();
    let next_open = !open;
    let toggle_action = action.clone();
    let toggle = Button::new(SharedString::from(format!("activity-toggle:{}", group.key)))
        .ghost()
        .small()
        .aria_expanded(open)
        .accessibility_label(summary.clone())
        .child(header)
        .on_click(move |_, window, cx| {
            toggle_action(
                ActivityEvent::SetGroup {
                    key: group_key.clone(),
                    open: next_open,
                },
                window,
                cx,
            )
        });

    v_flex()
        .id(SharedString::from(format!("activity:{}", group.key)))
        .role(gpui_kit::Role::ListItem)
        .aria_label(summary)
        .w_full()
        .min_w_0()
        .gap_1()
        .child(h_flex().w_full().justify_start().child(toggle))
        .child(
            Collapsible::new().open(open).content(
                v_flex()
                    .id(SharedString::from(format!("activity-items:{}", group.key)))
                    .w_full()
                    .min_w_0()
                    .ml_2()
                    .border_l_1()
                    .border_color(cx.theme().border)
                    .gap_1p5()
                    .py_1()
                    .children(group.steps.iter().map(|step| match step {
                        ActivityStep::Reasoning(reasoning) => render_reasoning_step(
                            reasoning,
                            expanded_reasoning.contains(&reasoning.key),
                            action,
                            cx,
                        ),
                        ActivityStep::Tool(item) => {
                            render_item(item, expanded_tools.contains(&item.key), action, cx)
                        }
                    })),
            ),
        )
        .into_any_element()
}

/// One reasoning ("Thought process") step inside the tree.
fn render_reasoning_step(
    reasoning: &ReasoningPresentation<'_>,
    detail_open: bool,
    action: &ActivityAction,
    cx: &App,
) -> AnyElement {
    let label = reasoning.label();
    let has_text = !reasoning.entry.text.trim().is_empty();
    let toggle_action = action.clone();
    let key = reasoning.key.clone();

    let leading = if reasoning.is_running() {
        div()
            .size_4()
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .child(Spinner::new().small())
            .into_any_element()
    } else {
        Icon::default()
            .path("icons/brain.svg")
            .small()
            .text_color(cx.theme().muted_foreground)
            .into_any_element()
    };

    let duration = (!reasoning.is_running())
        .then(|| reasoning.duration_label())
        .flatten();
    let title_text = if reasoning.is_running() {
        "Thinking"
    } else {
        "Thought process"
    };

    let row = h_flex()
        .id(SharedString::from(format!("reasoning:{}", reasoning.key)))
        .test_support()
        .role(gpui_kit::Role::ListItem)
        .aria_label(label)
        .w_full()
        .min_w_0()
        .gap_2()
        .items_center()
        .py_0p5()
        .child(tree_branch_tick(cx))
        .child(leading)
        .child(
            div()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(title_text),
        )
        .when_some(duration, |row, duration| {
            row.child(
                Tag::new()
                    .xsmall()
                    .outline()
                    .text_color(cx.theme().muted_foreground)
                    .child(duration),
            )
        })
        .when(has_text, |row| {
            row.child(
                Button::new(SharedString::from(format!(
                    "reasoning-toggle:{}",
                    reasoning.key
                )))
                .ghost()
                .xsmall()
                .icon(if detail_open {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                })
                .accessibility_label("Inspect thought process")
                .tooltip("Inspect thought process")
                .aria_expanded(detail_open)
                .on_click(move |_, window, cx| {
                    toggle_action(ActivityEvent::ToggleReasoning(key.clone()), window, cx)
                }),
            )
        });

    v_flex()
        .w_full()
        .min_w_0()
        .gap_1()
        .child(row)
        .when(has_text, |column| {
            column.child(
                Collapsible::new().open(detail_open).content(
                    div()
                        .id(SharedString::from(format!(
                            "reasoning-detail:{}",
                            reasoning.key
                        )))
                        .test_support()
                        .ml_6()
                        .p_3()
                        .rounded(cx.theme().radius)
                        .border_1()
                        .border_color(cx.theme().border)
                        .bg(cx.theme().muted.opacity(0.5))
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(reasoning.bounded_text()),
                ),
            )
        })
        .into_any_element()
}

/// One call row inside an expanded group, with its inspection panel.
fn render_item(
    item: &ActivityItem<'_>,
    detail_open: bool,
    action: &ActivityAction,
    cx: &App,
) -> AnyElement {
    let title = item.title();
    let row_view = item.row_view();
    let error_detail = item.error_detail();
    let inspect_action = action.clone();
    let item_key = item.key.clone();

    let toggle = Button::new(SharedString::from(format!("tool-toggle:{}", item.key)))
        .ghost()
        .xsmall()
        .icon(if detail_open {
            IconName::ChevronDown
        } else {
            IconName::ChevronRight
        })
        .accessibility_label(format!("Inspect {title}"))
        .tooltip("Inspect")
        .aria_expanded(detail_open)
        .on_click(move |_, window, cx| {
            inspect_action(ActivityEvent::ToggleTool(item_key.clone()), window, cx)
        });

    let row = h_flex()
        .id(SharedString::from(format!("tool:{}", item.key)))
        .test_support()
        .role(gpui_kit::Role::ListItem)
        .aria_label(title.clone())
        .w_full()
        .min_w_0()
        .gap_2()
        .items_center()
        .py_0p5()
        .child(tree_branch_tick(cx))
        .child(tool_leading_icon(item, cx))
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .gap_2()
                .items_center()
                .child(
                    div()
                        .flex_shrink_0()
                        .text_sm()
                        .text_color(if item.is_error() {
                            cx.theme().danger
                        } else if item.is_running() {
                            cx.theme().foreground
                        } else {
                            cx.theme().muted_foreground
                        })
                        .child(row_view.verb),
                )
                .when_some(row_view.pill, |row, pill| {
                    row.child(
                        Tag::new()
                            .xsmall()
                            .child(div().min_w_0().truncate().child(pill)),
                    )
                })
                .when_some(row_view.detail, |row, detail| {
                    row.child(
                        div()
                            .flex_shrink_0()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(detail),
                    )
                }),
        )
        .child(toggle);

    let panel = detail_open.then(|| render_detail(item, action, cx));
    let show_error = !detail_open && error_detail.is_some();

    v_flex()
        .w_full()
        .min_w_0()
        .gap_1()
        .child(row)
        .when(show_error, |column| {
            column.when_some(error_detail, |column, detail| {
                column.child(
                    div().pl_6().child(
                        Alert::error(
                            SharedString::from(format!("tool-error-alert:{}", item.key)),
                            detail,
                        )
                        .small(),
                    ),
                )
            })
        })
        .child(
            Collapsible::new()
                .open(detail_open)
                .content(panel.unwrap_or_else(|| div().into_any_element())),
        )
        .into_any_element()
}

fn tree_branch_tick(cx: &App) -> AnyElement {
    div()
        .w_2p5()
        .h_px()
        .flex_shrink_0()
        .bg(cx.theme().border)
        .into_any_element()
}

fn tool_leading_icon(item: &ActivityItem<'_>, cx: &App) -> AnyElement {
    let slot = div()
        .size_4()
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center();
    if item.is_running() {
        return slot.child(Spinner::new().small()).into_any_element();
    }
    if item.is_error() {
        return slot
            .child(
                Icon::new(IconName::CircleX)
                    .small()
                    .text_color(cx.theme().danger),
            )
            .into_any_element();
    }
    let icon = match &item.presentation {
        ToolPresentation::WebSearch(_) => Icon::new(IconName::Search),
        ToolPresentation::WebFetch(_) => Icon::new(IconName::Globe),
        ToolPresentation::WebCrawl(_) => Icon::new(IconName::Globe),
        ToolPresentation::Generic(_) => {
            if item.tool.name.contains("bash") || item.tool.name.contains("command") {
                Icon::new(IconName::SquareTerminal)
            } else {
                Icon::default().path("icons/wrench.svg")
            }
        }
    };
    slot.child(icon.small().text_color(cx.theme().muted_foreground))
        .into_any_element()
}

/// The deliberate inspection view for one call.
fn render_detail(item: &ActivityItem<'_>, action: &ActivityAction, cx: &App) -> AnyElement {
    let mut rows = vec![
        detail_row("Tool", item.tool.name.clone()),
        detail_row("Status", item.tool.status.label().to_owned()),
    ];
    let mut extras: Vec<AnyElement> = Vec::new();

    match &item.presentation {
        ToolPresentation::WebSearch(search) => {
            if !search.query.is_empty() {
                rows.push(detail_row("Query", search.query.clone()));
            }
            if search.partial {
                extras.push(
                    Alert::warning(
                        SharedString::from(format!("search-partial:{}", item.key)),
                        "Only some results were returned",
                    )
                    .small()
                    .into_any_element(),
                );
            }
            if search.results.is_empty() {
                extras.push(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child("No results.")
                        .into_any_element(),
                );
            } else {
                extras.push(
                    v_flex()
                        .w_full()
                        .gap_2()
                        .children(
                            search
                                .results
                                .iter()
                                .map(|result| render_result_row(result, action, cx)),
                        )
                        .into_any_element(),
                );
            }
        }
        ToolPresentation::WebFetch(fetch) => {
            if fetch.urls.len() > 1 {
                rows.push(detail_row("URLs", fetch.urls.join("\n")));
            } else if !fetch.url.is_empty() {
                rows.push(detail_row("URL", fetch.url.clone()));
            }
            if let Some(title) = &fetch.title {
                rows.push(detail_row("Page title", title.clone()));
            }
            if let Some(focus) = &fetch.focus {
                rows.push(detail_row("Focus", focus.clone()));
            }
            if fetch.truncated {
                extras.push(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child("The page was longer than the retrieval limit.")
                        .into_any_element(),
                );
            }
            if !fetch.url.is_empty() {
                extras.push(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(open_button("open-source", &fetch.url, action, cx))
                        .child(
                            Clipboard::new("copy-fetch-url")
                                .label("Copy link")
                                .tooltip("Copy link")
                                .accessibility_label("Copy link")
                                .value(fetch.url.clone()),
                        )
                        .into_any_element(),
                );
            }
        }
        ToolPresentation::WebCrawl(crawl) => {
            if !crawl.url.is_empty() {
                rows.push(detail_row("Start URL", crawl.url.clone()));
            }
            if let Some(focus) = &crawl.focus {
                rows.push(detail_row("Focus", focus.clone()));
            }
            if crawl.truncated {
                extras.push(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child("The crawl stopped at its page, depth, or content budget.")
                        .into_any_element(),
                );
            }
            if crawl.pages.is_empty() {
                extras.push(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child("No pages were recorded.")
                        .into_any_element(),
                );
            } else {
                extras.push(
                    v_flex()
                        .w_full()
                        .gap_2()
                        .children(
                            crawl
                                .pages
                                .iter()
                                .map(|page| render_result_row(page, action, cx)),
                        )
                        .into_any_element(),
                );
            }
        }
        ToolPresentation::Generic(_) => {
            rows.push(detail_row("Input", inspection_input(item.tool)));
            rows.push(detail_row("Output", inspection_output(item.tool)));
        }
    }

    let mut content = v_flex().w_full().min_w_0().gap_2().child(
        DescriptionList::horizontal()
            .columns(1)
            .xsmall()
            .bordered(false)
            .label_width(gpui_kit::rems(5.))
            .children(rows),
    );
    for extra in extras {
        content = content.child(extra);
    }
    div()
        .id(SharedString::from(format!("tool-detail:{}", item.key)))
        .test_support()
        .ml_6()
        .w_full()
        .min_w_0()
        .child(
            GroupBox::new()
                .with_variant(GroupBoxVariant::Outline)
                .child(content),
        )
        .into_any_element()
}

fn render_result_row(result: &WebResource, action: &ActivityAction, cx: &App) -> AnyElement {
    let open_action = action.clone();
    let url = result.url.clone();
    v_flex()
        .w_full()
        .min_w_0()
        .gap_0p5()
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .gap_2()
                .items_center()
                .child(
                    Button::new(SharedString::from(format!("result-open:{}", result.url)))
                        .ghost()
                        .xsmall()
                        .label(SharedString::from(truncate(&result.title, 90)))
                        .accessibility_label(format!("Open {}", result.title))
                        .tooltip(display_url(&result.url))
                        .on_click(move |_, window, cx| {
                            open_action(ActivityEvent::OpenUrl(url.clone()), window, cx)
                        }),
                )
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(result.domain.clone()),
                ),
        )
        .when_some(result.snippet.clone(), |column, snippet| {
            column.child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(snippet),
            )
        })
        .into_any_element()
}

fn detail_row(label: &'static str, value: String) -> DescriptionItem {
    DescriptionItem::new(label).value(value)
}

fn open_button(id: &'static str, url: &str, action: &ActivityAction, cx: &App) -> AnyElement {
    let open_action = action.clone();
    let url = url.to_owned();
    let _ = cx;
    Button::new(id)
        .ghost()
        .xsmall()
        .icon(IconName::ExternalLink)
        .label("Open")
        .tooltip(display_url(&url))
        .accessibility_label("Open website")
        .disabled(!url.starts_with("https://"))
        .on_click(move |_, window, cx| open_action(ActivityEvent::OpenUrl(url.clone()), window, cx))
        .into_any_element()
}

/// Status mark: shape and motion carry the state, never colour alone.
fn status_icon(running: bool, error: bool, cx: &App) -> AnyElement {
    let icon = if running {
        Spinner::new().small().into_any_element()
    } else if error {
        Icon::new(IconName::CircleX)
            .small()
            .text_color(cx.theme().danger)
            .into_any_element()
    } else {
        Icon::new(IconName::CircleCheck)
            .small()
            .text_color(cx.theme().muted_foreground)
            .into_any_element()
    };
    Marker::new()
        .content(MarkerContent::new().child(icon))
        .into_any_element()
}
