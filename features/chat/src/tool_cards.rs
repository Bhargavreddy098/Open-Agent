//! Dedicated expandable UI cards for every tool call, diff, search, terminal
//! command, MCP invocation, skill activation, subagent run, verification result,
//! reasoning block, and animated task timeline.

use gpui_kit::assets::IconName;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, CursorStyle, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, div, px,
};
use openagent_protocol::{
    PlanStatus, PlanStep, ToolCallCategory, ToolCallRecord, ToolStatus,
};
use openagent_theme::{
    fade_reveal, file_icon_for, format_duration_ms, pulse_dot, tool_category_icon,
    tool_status_color, tool_status_icon,
};
use serde_json::Value;
use std::rc::Rc;

type ToggleCallback = Rc<dyn Fn(&str, &mut gpui_kit::Window, &mut App)>;
type RetryCallback = Rc<dyn Fn(&str, &mut gpui_kit::Window, &mut App)>;

/// Renders a single expandable tool call card tailored to its semantic category.
pub fn render_tool_card(
    record: &ToolCallRecord,
    expanded: bool,
    cx: &App,
    on_toggle: ToggleCallback,
    on_retry: Option<RetryCallback>,
) -> impl IntoElement {
    let fg = cx.theme().foreground;
    let muted = cx.theme().muted;
    let muted_fg = cx.theme().muted_foreground;
    let border = cx.theme().border;
    let bg = cx.theme().background;
    let hover_bg = cx.theme().list_hover;
    let success = cx.theme().colors.success;
    let danger = cx.theme().colors.danger;
    let warning = cx.theme().colors.warning;
    let info = cx.theme().colors.info;
    let mono = cx.theme().mono_font_family.clone();

    let id_str = record.id.as_str().to_owned();
    let toggle_id = id_str.clone();
    let retry_id = id_str.clone();
    let status_color = tool_status_color(record.status, cx);
    let is_running = matches!(record.status, ToolStatus::Running);
    let is_pending = matches!(record.status, ToolStatus::PendingApproval);
    let is_error = matches!(record.status, ToolStatus::Error | ToolStatus::Denied);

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
                danger
            } else if record.status == ToolStatus::Completed {
                success
            } else {
                info
            },
        ),
        ToolCallCategory::Mcp => (
            IconName::Plug,
            if is_running {
                warning
            } else if is_error {
                danger
            } else {
                info
            },
        ),
        ToolCallCategory::Subagent => (
            IconName::Bot,
            if is_running { info } else { status_color },
        ),
        _ => (tool_category_icon(record.category), muted_fg),
    };

    let headline = format_tool_headline(record);
    let subtitle = format_tool_subtitle(record);
    let chevron = if expanded {
        IconName::ChevronDown
    } else {
        IconName::ChevronRight
    };

    let status_indicator = if is_running {
        Spinner::new()
            .icon(Icon::new(IconName::LoaderCircle))
            .color(info)
            .into_any_element()
    } else if is_pending {
        pulse_dot(format!("tc-pulse-{id_str}"), warning, 7., true).into_any_element()
    } else {
        Icon::new(tool_status_icon(record.status))
            .size(px(13.))
            .text_color(status_color)
            .into_any_element()
    };

    let border_tint = if is_error {
        danger.opacity(0.32)
    } else if is_pending {
        warning.opacity(0.45)
    } else if is_running {
        info.opacity(0.35)
    } else {
        border
    };

    v_flex()
        .w_full()
        .rounded(px(8.))
        .border_1()
        .border_color(border_tint)
        .bg(bg)
        .child(
            h_flex()
                .id(ElementId::from(format!("tc-hdr-{id_str}")))
                .w_full()
                .px_3()
                .py_1p5()
                .gap_2()
                .items_center()
                .justify_between()
                .cursor(CursorStyle::PointingHand)
                .hover(move |s| s.bg(hover_bg))
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_2()
                        .items_center()
                        .child(
                            Icon::new(chevron)
                                .size(px(12.))
                                .text_color(muted_fg),
                        )
                        .child(Icon::new(lead_icon).size(px(13.5)).text_color(lead_color))
                        .child(
                            div()
                                .flex_shrink_0()
                                .px_1p5()
                                .py_0p5()
                                .rounded(px(4.))
                                .bg(muted)
                                .text_size(px(10.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(muted_fg)
                                .child(record.category.label()),
                        )
                        .when_some(record.server_name.clone(), |row, srv| {
                            row.child(
                                h_flex()
                                    .flex_shrink_0()
                                    .gap_1()
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded(px(4.))
                                    .bg(info.opacity(0.1))
                                    .items_center()
                                    .child(pulse_dot(
                                        format!("mcp-dot-{id_str}"),
                                        info,
                                        5.,
                                        is_running,
                                    ))
                                    .child(
                                        div()
                                            .text_size(px(10.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(info)
                                            .child(srv),
                                    ),
                            )
                        })
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .font_family(mono.clone())
                                .text_size(px(12.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(fg)
                                .overflow_hidden()
                                .text_ellipsis()
                                .child(headline),
                        ),
                )
                .child(
                    h_flex()
                        .flex_shrink_0()
                        .gap_1p5()
                        .items_center()
                        .when(record.additions > 0 || record.deletions > 0, |row| {
                            row.child(
                                h_flex()
                                    .gap_1()
                                    .font_family(mono.clone())
                                    .text_size(px(10.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .when(record.additions > 0, |r| {
                                        r.child(
                                            div()
                                                .text_color(success)
                                                .child(format!("+{}", record.additions)),
                                        )
                                    })
                                    .when(record.deletions > 0, |r| {
                                        r.child(
                                            div()
                                                .text_color(danger)
                                                .child(format!("-{}", record.deletions)),
                                        )
                                    }),
                            )
                        })
                        .when_some(record.exit_code, |row, code| {
                            let ok = code == 0;
                            row.child(
                                div()
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded(px(4.))
                                    .bg(if ok {
                                        success.opacity(0.12)
                                    } else {
                                        danger.opacity(0.12)
                                    })
                                    .font_family(mono.clone())
                                    .text_size(px(10.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if ok { success } else { danger })
                                    .child(if record.category == ToolCallCategory::Verification {
                                        if ok { "PASS".to_owned() } else { "FAIL".to_owned() }
                                    } else {
                                        format!("exit {code}")
                                    }),
                            )
                        })
                        .when(record.retry_count > 0, |row| {
                            row.child(
                                div()
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded(px(4.))
                                    .bg(warning.opacity(0.14))
                                    .text_size(px(10.))
                                    .text_color(warning)
                                    .child(format!("retry {}", record.retry_count)),
                            )
                        })
                        .when_some(record.duration_ms, |row, ms| {
                            row.child(
                                div()
                                    .font_family(mono.clone())
                                    .text_size(px(10.5))
                                    .text_color(muted_fg)
                                    .child(format_duration_ms(ms)),
                            )
                        })
                        .when_some(subtitle, |row, sub| {
                            row.child(
                                div()
                                    .max_w(px(140.))
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .text_size(px(11.))
                                    .text_color(muted_fg)
                                    .child(sub),
                            )
                        })
                        .child(status_indicator),
                )
                .on_click(move |_, window, cx| {
                    on_toggle(&toggle_id, window, cx);
                }),
        )
        .when(expanded, |col| {
            col.child(fade_reveal(
                format!("tc-body-{id_str}"),
                render_expanded_body(record, retry_id, cx, on_retry),
            ))
        })
}

fn render_expanded_body(
    record: &ToolCallRecord,
    retry_id: String,
    cx: &App,
    on_retry: Option<RetryCallback>,
) -> impl IntoElement {
    let fg = cx.theme().foreground;
    let muted = cx.theme().muted;
    let muted_fg = cx.theme().muted_foreground;
    let border = cx.theme().border;
    let success = cx.theme().colors.success;
    let danger = cx.theme().colors.danger;
    let mono = cx.theme().mono_font_family.clone();

    v_flex()
        .w_full()
        .border_t_1()
        .border_color(border)
        .bg(muted.opacity(0.45))
        .p_2p5()
        .gap_2()
        // Arguments JSON block for structured inspection
        .when(!record.args.is_empty(), |col| {
            let args_preview = format_args_compact(record);
            col.child(
                v_flex()
                    .gap_0p5()
                    .child(
                        div()
                            .text_size(px(10.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(muted_fg)
                            .child("PARAMETERS"),
                    )
                    .child(
                        div()
                            .w_full()
                            .px_2p5()
                            .py_1p5()
                            .rounded(px(6.))
                            .border_1()
                            .border_color(border)
                            .bg(cx.theme().background)
                            .font_family(mono.clone())
                            .text_size(px(11.))
                            .text_color(muted_fg)
                            .child(args_preview),
                    ),
            )
        })
        // Inline live diff reveal for file edits/writes
        .when_some(record.diff.clone(), |col, diff_text| {
            col.child(
                v_flex()
                    .gap_0p5()
                    .child(
                        div()
                            .text_size(px(10.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(muted_fg)
                            .child("DIFF"),
                    )
                    .child(
                        v_flex()
                            .w_full()
                            .rounded(px(6.))
                            .border_1()
                            .border_color(border)
                            .bg(cx.theme().background)
                            .py_1()
                            .children(diff_text.lines().take(80).map(|line| {
                                let (line_bg, line_fg) = if line.starts_with('+')
                                    && !line.starts_with("+++")
                                {
                                    (success.opacity(0.11), success)
                                } else if line.starts_with('-') && !line.starts_with("---") {
                                    (danger.opacity(0.11), danger)
                                } else if line.starts_with("@@") {
                                    (muted.opacity(0.7), muted_fg)
                                } else {
                                    (cx.theme().background, muted_fg)
                                };
                                div()
                                    .w_full()
                                    .px_2p5()
                                    .bg(line_bg)
                                    .font_family(mono.clone())
                                    .text_size(px(11.))
                                    .text_color(line_fg)
                                    .child(if line.is_empty() {
                                        " ".to_owned()
                                    } else {
                                        line.to_owned()
                                    })
                            })),
                    ),
            )
        })
        // Output block
        .when_some(record.result.clone(), |col, result| {
            col.child(
                v_flex()
                    .gap_0p5()
                    .child(
                        div()
                            .text_size(px(10.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(muted_fg)
                            .child(if record.category == ToolCallCategory::Verification {
                                "VERIFICATION OUTPUT"
                            } else {
                                "OUTPUT"
                            }),
                    )
                    .child(
                        div()
                            .w_full()
                            .px_2p5()
                            .py_1p5()
                            .rounded(px(6.))
                            .border_1()
                            .border_color(border)
                            .bg(cx.theme().background)
                            .font_family(mono.clone())
                            .text_size(px(11.))
                            .text_color(fg)
                            .child(truncate_preview(&result, 1_400)),
                    ),
            )
        })
        // Error + Retry action
        .when_some(record.error.clone(), |col, err| {
            col.child(
                v_flex()
                    .gap_1p5()
                    .child(
                        div()
                            .w_full()
                            .px_2p5()
                            .py_2()
                            .rounded(px(6.))
                            .border_1()
                            .border_color(danger.opacity(0.35))
                            .bg(danger.opacity(0.08))
                            .font_family(mono)
                            .text_size(px(11.))
                            .text_color(danger)
                            .child(truncate_preview(&err, 800)),
                    )
                    .when_some(on_retry, |inner, cb| {
                        let cb_click = cb;
                        inner.child(
                            h_flex().justify_end().child(
                                h_flex()
                                    .id(ElementId::from(format!("tc-retry-{retry_id}")))
                                    .px_2p5()
                                    .py_1()
                                    .gap_1p5()
                                    .items_center()
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(border)
                                    .bg(cx.theme().background)
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(fg)
                                    .cursor(CursorStyle::PointingHand)
                                    .hover(move |s| s.bg(muted))
                                    .child(Icon::new(IconName::RefreshCw).size(px(11.)))
                                    .child("Retry action")
                                    .on_click(move |_, window, cx| {
                                        cb_click(&retry_id, window, cx);
                                    }),
                            ),
                        )
                    }),
            )
        })
}

/// Renders an animated, collapsible task plan timeline with progress rail.
pub fn render_plan_timeline(
    steps: &[PlanStep],
    collapsed: bool,
    cx: &App,
    on_toggle: impl Fn(&mut gpui_kit::Window, &mut App) + 'static,
) -> impl IntoElement {
    let fg = cx.theme().foreground;
    let muted = cx.theme().muted;
    let muted_fg = cx.theme().muted_foreground;
    let border = cx.theme().border;
    let success = cx.theme().colors.success;
    let info = cx.theme().colors.info;
    let danger = cx.theme().colors.danger;

    let done_count = steps
        .iter()
        .filter(|s| matches!(s.status, PlanStatus::Completed))
        .count();
    let total = steps.len().max(1);
    let pct = (done_count as f32 / total as f32 * 100.0).clamp(0.0, 100.0);

    v_flex()
        .mx_6()
        .mb_2()
        .rounded(px(8.))
        .border_1()
        .border_color(border)
        .bg(cx.theme().background)
        .child(
            h_flex()
                .id("plan-timeline-header")
                .px_3()
                .py_2()
                .gap_2()
                .justify_between()
                .items_center()
                .cursor(CursorStyle::PointingHand)
                .hover(move |s| s.bg(muted.opacity(0.5)))
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(
                            Icon::new(if collapsed {
                                IconName::ChevronRight
                            } else {
                                IconName::ChevronDown
                            })
                            .size(px(12.))
                            .text_color(muted_fg),
                        )
                        .child(
                            Icon::new(IconName::ListChecks)
                                .size(px(13.))
                                .text_color(muted_fg),
                        )
                        .child(
                            div()
                                .text_size(px(11.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(fg)
                                .child("Task Plan"),
                        )
                        .child(
                            div()
                                .px_1p5()
                                .py_0p5()
                                .rounded_full()
                                .bg(muted)
                                .text_size(px(10.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(muted_fg)
                                .child(format!("{done_count}/{}", steps.len())),
                        ),
                )
                .child(
                    div()
                        .w(px(96.))
                        .h(px(4.))
                        .rounded_full()
                        .bg(muted)
                        .child(
                            div()
                                .h_full()
                                .rounded_full()
                                .bg(if done_count == steps.len() {
                                    success
                                } else {
                                    info
                                })
                                .w(gpui_kit::relative(pct / 100.0)),
                        ),
                )
                .on_click(move |_, window, cx| on_toggle(window, cx)),
        )
        .when(!collapsed, |col| {
            let count = steps.len();
            col.child(
                v_flex()
                    .px_3()
                    .pb_2p5()
                    .pt_1()
                    .gap_1()
                    .border_t_1()
                    .border_color(border)
                    .children(steps.iter().enumerate().map(|(idx, step)| {
                        let is_last = idx + 1 == count;
                        let (dot_color, text_color, icon) = match step.status {
                            PlanStatus::Completed => (success, muted_fg, IconName::CircleCheck),
                            PlanStatus::InProgress => (info, fg, IconName::LoaderCircle),
                            PlanStatus::Failed => (danger, danger, IconName::CircleX),
                            PlanStatus::Pending | _ => (muted_fg, muted_fg, IconName::CircleDot),
                        };
                        h_flex()
                            .gap_2p5()
                            .items_start()
                            .child(
                                v_flex()
                                    .w(px(14.))
                                    .items_center()
                                    .child(if matches!(step.status, PlanStatus::InProgress) {
                                        Spinner::new()
                                            .icon(Icon::new(icon))
                                            .color(dot_color)
                                            .into_any_element()
                                    } else {
                                        Icon::new(icon)
                                            .size(px(13.))
                                            .text_color(dot_color)
                                            .into_any_element()
                                    })
                                    .when(!is_last, |rail| {
                                        rail.child(div().w_px().h(px(10.)).bg(border))
                                    }),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(px(12.))
                                    .font_weight(
                                        if matches!(step.status, PlanStatus::InProgress) {
                                            FontWeight::MEDIUM
                                        } else {
                                            FontWeight::NORMAL
                                        },
                                    )
                                    .text_color(text_color)
                                    .child(step.content.clone()),
                            )
                    })),
            )
        })
}

fn arg_str<'a>(record: &'a ToolCallRecord, key: &str) -> Option<&'a str> {
    record.args.get(key).and_then(Value::as_str)
}

fn format_tool_headline(record: &ToolCallRecord) -> String {
    match record.category {
        ToolCallCategory::FileEdit | ToolCallCategory::FileRead => {
            if let Some(p) = arg_str(record, "path") {
                return p.to_owned();
            }
            if let Some(pat) = arg_str(record, "pattern") {
                return pat.to_owned();
            }
        }
        ToolCallCategory::FileSearch => {
            if let Some(q) = arg_str(record, "query") {
                return format!("\"{q}\"");
            }
        }
        ToolCallCategory::Terminal | ToolCallCategory::Verification => {
            if let Some(cmd) = arg_str(record, "command") {
                return cmd.to_owned();
            }
        }
        ToolCallCategory::Subagent => {
            if let Some(role) = arg_str(record, "role") {
                return role.to_owned();
            }
        }
        ToolCallCategory::Mcp => {
            if let Some((_, tool)) = record.name.rsplit_once("__") {
                return tool.replace('_', " ");
            }
        }
        _ => {}
    }
    record.name.replace('_', " ")
}

fn format_tool_subtitle(record: &ToolCallRecord) -> Option<String> {
    if let (Some(s), Some(e)) = (
        record.args.get("start_line").and_then(Value::as_u64),
        record.args.get("end_line").and_then(Value::as_u64),
    ) {
        return Some(format!("L{s}–{e}"));
    }
    if record.category == ToolCallCategory::FileSearch
        && let Some(p) = arg_str(record, "path")
        && !p.is_empty()
    {
        return Some(p.to_owned());
    }
    if record.category == ToolCallCategory::Git
        && let Some(staged) = record.args.get("staged").and_then(Value::as_bool)
        && staged
    {
        return Some("staged".to_owned());
    }
    None
}

fn format_args_compact(record: &ToolCallRecord) -> String {
    serde_json::to_string_pretty(&record.args)
        .map(|s| truncate_preview(&s, 800))
        .unwrap_or_else(|_| "{}".to_owned())
}

fn truncate_preview(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        text.to_owned()
    } else {
        let head: String = text.chars().take(max_chars).collect();
        format!("{head}\n… (truncated)")
    }
}
