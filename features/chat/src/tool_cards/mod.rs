//! Compact timeline-style expandable UI cards for tool calls.

mod body;
mod format;
mod plan;

pub use plan::render_plan_timeline;

use body::render_expanded_body;
use format::{arg_str, format_tool_headline, format_tool_subtitle, format_tool_verb};
use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, ElementId, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use openagent_protocol::{ToolCallCategory, ToolCallRecord, ToolStatus};
use openagent_theme::TypeRole;
use openagent_theme::TypographyExt;
use openagent_theme::tokens::ICON_SM;
use openagent_theme::{
    composer_surface, file_icon_for, motion_div, motion_fade_up, pulse_dot, tool_category_icon,
    tool_status_color,
};
use std::rc::Rc;

type ToggleCallback = Rc<dyn Fn(&str, &mut gpui_kit::Window, &mut App)>;
pub(super) type RetryCallback = Rc<dyn Fn(&str, &mut gpui_kit::Window, &mut App)>;

/// Fixed tool trigger height, matching `CONTROL_MD` (28 px).
const TOOL_ROW_H: f32 = 26.0;

/// Renders a single compact expandable tool execution row tailored to its semantic category.
pub fn render_tool_card(
    record: &ToolCallRecord,
    expanded: bool,
    cx: &App,
    on_toggle: ToggleCallback,
    on_retry: Option<RetryCallback>,
) -> impl IntoElement {
    let fg = cx.theme().foreground;
    let muted_fg = cx.theme().muted_foreground;
    let muted = cx.theme().muted;
    let border = cx.theme().border;
    let card_bg = composer_surface(cx);
    let hover_bg = cx.theme().list_hover;
    let status_color = tool_status_color(record.status, cx);
    let is_running = matches!(record.status, ToolStatus::Running);
    let is_pending = matches!(record.status, ToolStatus::PendingApproval);
    let is_error = matches!(record.status, ToolStatus::Error | ToolStatus::Denied);
    let is_terminal = matches!(
        record.category,
        ToolCallCategory::Terminal | ToolCallCategory::Verification
    );

    let id_str = record.id.as_str().to_owned();
    let toggle_id = id_str.clone();
    let retry_id = id_str.clone();
    let row_id = id_str.clone();
    let id_for_body = id_str.clone();

    // Lead icon: file-type icon for file ops, category icon otherwise.
    let (lead_icon, lead_color) = match record.category {
        ToolCallCategory::FileEdit | ToolCallCategory::FileRead => {
            if let Some(p) = arg_str(record, "path") {
                let (icon, tone) = file_icon_for(p);
                (icon, tone.color(cx))
            } else {
                (tool_category_icon(record.category), muted_fg)
            }
        }
        ToolCallCategory::Verification => (
            if is_error {
                IconName::ShieldAlert
            } else if record.status == ToolStatus::Completed {
                IconName::ShieldCheck
            } else {
                IconName::Shield
            },
            if is_error {
                cx.theme().colors.danger
            } else if record.status == ToolStatus::Completed {
                cx.theme().colors.success
            } else {
                cx.theme().colors.info
            },
        ),
        ToolCallCategory::Mcp => (
            IconName::Plug,
            if is_running {
                cx.theme().colors.warning
            } else if is_error {
                cx.theme().colors.danger
            } else {
                cx.theme().colors.info
            },
        ),
        ToolCallCategory::Subagent => (
            IconName::Bot,
            if is_running {
                cx.theme().colors.info
            } else {
                status_color
            },
        ),
        _ => (tool_category_icon(record.category), muted_fg),
    };

    let verb = format_tool_verb(record);
    let headline = format_tool_headline(record);
    let subtitle = format_tool_subtitle(record);
    let chevron = if expanded {
        IconName::ChevronDown
    } else {
        IconName::ChevronRight
    };

    // Single status tint on the border only; no repeated status labels in the row.
    let border_tint = if is_error {
        cx.theme().colors.danger.opacity(0.25)
    } else if is_pending {
        cx.theme().colors.warning.opacity(0.3)
    } else if is_running {
        cx.theme().colors.info.opacity(0.25)
    } else if expanded {
        border
    } else {
        border.opacity(0.55)
    };

    let header_bg = if expanded {
        muted.opacity(0.22)
    } else {
        card_bg
    };

    let id_for_row = id_str.clone();
    // Build row content once (closure captures by reference).
    let mono = cx.theme().mono_font_family.clone();
    let build_row = move || {
        h_flex()
            .id(ElementId::from(format!("tc-hdr-{id_for_row}")))
            .w_full()
            .h(px(TOOL_ROW_H))
            .px_2p5()
            .gap_1p5()
            .items_center()
            .bg(header_bg)
            .hover(move |s| s.bg(hover_bg))
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1p5()
                    .items_center()
                    .child(
                        Icon::new(lead_icon)
                            .size(px(ICON_SM.as_f32()))
                            .flex_shrink_0()
                            .text_color(lead_color),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .typography(TypeRole::Compact)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(muted_fg.opacity(0.85))
                            .child(verb),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .font_family(mono.clone())
                            .typography(TypeRole::Code)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(fg)
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(headline.clone()),
                    )
                    .when_some(subtitle.clone(), |row, sub| {
                        row.child(
                            div()
                                .max_w(px(110.))
                                .overflow_hidden()
                                .text_ellipsis()
                                .font_family(mono.clone())
                                .typography(TypeRole::ToolOutput)
                                .text_color(muted_fg)
                                .child(sub),
                        )
                    })
                    .when_some(record.server_name.clone(), |row, srv| {
                        row.child(
                            h_flex()
                                .flex_shrink_0()
                                .gap_0p5()
                                .px_1p5()
                                .py_0p5()
                                .rounded(px(4.))
                                .bg(cx.theme().colors.info.opacity(0.1))
                                .items_center()
                                .child(pulse_dot(
                                    format!("mcp-dot-{id_for_row}"),
                                    cx.theme().colors.info,
                                    4.5,
                                    is_running,
                                ))
                                .child(
                                    div()
                                        .typography(TypeRole::Metadata)
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(cx.theme().colors.info)
                                        .child(srv),
                                ),
                        )
                    })
                    .when(is_terminal, |row| {
                        row.child(
                            div()
                                .flex_shrink_0()
                                .font_family(mono.clone())
                                .typography(TypeRole::Code)
                                .text_color(muted_fg.opacity(0.75))
                                .child("$"),
                        )
                    }),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap_1p5()
                    .items_center()
                    .child(
                        Icon::new(status_icon(record.status, cx))
                            .size(px(ICON_SM.as_f32()))
                            .text_color(status_color),
                    )
                    .child(
                        Icon::new(chevron)
                            .size(px(12.))
                            .text_color(muted_fg.opacity(0.7)),
                    ),
            )
    };

    let toggle = build_row().on_click(move |_, window, cx| {
        on_toggle(&toggle_id, window, cx);
    });

    v_flex()
        .w_full()
        .rounded(px(8.))
        .border_1()
        .border_color(border_tint)
        .bg(card_bg)
        .overflow_hidden()
        .child(motion_div(format!("tc-row-{row_id}")).child(toggle))
        .when(expanded, |col| {
            col.child(motion_fade_up(
                format!("tc-body-{id_for_body}"),
                0,
                render_expanded_body(record, retry_id, cx, on_retry),
            ))
        })
}

fn status_icon(status: ToolStatus, _cx: &App) -> IconName {
    match status {
        ToolStatus::PendingApproval => IconName::ShieldAlert,
        ToolStatus::Running => IconName::LoaderCircle,
        ToolStatus::Denied => IconName::Lock,
        ToolStatus::Error => IconName::CircleX,
        ToolStatus::Cancelled => IconName::CircleMinus,
        ToolStatus::Completed => IconName::CircleCheck,
        _ => IconName::CircleDot,
    }
}
