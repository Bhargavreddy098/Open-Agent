//! Expanded body rendering for tool call cards: syntax-tinted unified diff pane,
//! recessed terminal console well, structured parameters table, output, and error/retry.

use super::RetryCallback;
use super::format::{arg_str, format_args_compact, format_args_kv, truncate_preview};
use gpui_kit::assets::IconName;
use gpui_kit::component::clipboard::Clipboard;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, ElementId, FontWeight, Hsla, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use openagent_protocol::{ToolCallCategory, ToolCallRecord};
use openagent_theme::TypeRole;
use openagent_theme::TypographyExt;
use openagent_theme::{
    code_well_surface, diff_add_bg, diff_add_gutter_bg, diff_del_bg, diff_del_gutter_bg,
    format_duration_ms, well_header_surface,
};

const MAX_DIFF_LINES: usize = 120;

pub(super) fn render_expanded_body(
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
    let well_bg = code_well_surface(cx);
    let hdr_bg = well_header_surface(cx);
    let is_terminal = matches!(
        record.category,
        ToolCallCategory::Terminal | ToolCallCategory::Verification
    );

    v_flex()
        .w_full()
        .border_t_1()
        .border_color(border)
        .bg(muted.opacity(0.16))
        .p_2()
        .gap_2()
        // Dedicated terminal command console for Terminal & Verification calls
        .when(is_terminal, |col| {
            let cmd = arg_str(record, "command").map(str::to_owned);
            let output = record.result.clone();
            let copy_text = output.clone().unwrap_or_default();
            col.child(
                v_flex()
                    .w_full()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(border)
                    .bg(well_bg)
                    .overflow_hidden()
                    .child(
                        // Terminal header: command + exit status + duration + copy
                        h_flex()
                            .w_full()
                            .px_2p5()
                            .py_1()
                            .gap_1p5()
                            .justify_between()
                            .items_center()
                            .bg(hdr_bg)
                            .border_b_1()
                            .border_color(border)
                            .child(
                                h_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap_1p5()
                                    .items_center()
                                    .font_family(mono.clone())
                                    .typography(TypeRole::Code)
                                    .child(div().text_color(muted_fg).child("$"))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_color(fg)
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .child(cmd.unwrap_or_else(|| record.name.clone())),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .items_center()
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
                                                .typography(TypeRole::ToolOutput)
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(if ok { success } else { danger })
                                                .child(if ok { "OK" } else { "FAIL" }),
                                        )
                                    })
                                    .when_some(record.duration_ms, |row, ms| {
                                        row.child(
                                            div()
                                                .font_family(mono.clone())
                                                .typography(TypeRole::ToolOutput)
                                                .text_color(muted_fg)
                                                .child(format_duration_ms(ms)),
                                        )
                                    }),
                            )
                            .when(!copy_text.is_empty(), |row| {
                                row.child(
                                    Clipboard::new(ElementId::from(format!(
                                        "copy-term-{retry_id}"
                                    )))
                                    .value(copy_text)
                                    .tooltip("Copy output"),
                                )
                            }),
                    )
                    .child(
                        // Terminal output: bounded, scrollable, stable during incremental output
                        div()
                            .id(ElementId::from(format!("term-out-{retry_id}")))
                            .w_full()
                            .max_h(px(260.))
                            .overflow_y_scroll()
                            .overflow_x_scroll()
                            .px_3()
                            .py_2()
                            .font_family(mono.clone())
                            .typography(TypeRole::Terminal)
                            .text_color(if output.is_some() { fg } else { muted_fg })
                            .child(output.map_or_else(
                                || "No output".to_owned(),
                                |s| truncate_preview(&s, 4_000),
                            )),
                    ),
            )
        })
        // Structured parameters for non-terminal calls
        .when(!is_terminal && !record.args.is_empty(), |col| {
            col.child(render_parameters_block(record, fg, muted_fg, border, well_bg, &mono))
        })
        // Inline diff viewer with dedicated +/- gutter lane
        .when_some(record.diff.clone(), |col, diff_text| {
            col.child(render_diff_block(record, &retry_id, &diff_text, cx))
        })
        // Output block for non-terminal calls
        .when(!is_terminal, |col| {
            col.when_some(record.result.clone(), |inner, result| {
                let copy_val = result.clone();
                inner.child(
                    v_flex()
                        .w_full()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(border)
                        .bg(well_bg)
                        .overflow_hidden()
                        .child(
                            h_flex()
                                .px_2p5()
                                .py_1()
                                .justify_between()
                                .items_center()
                                .bg(hdr_bg)
                                .border_b_1()
                                .border_color(border)
                                .child(
                                    div()
                                        .typography(TypeRole::Metadata)
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(muted_fg)
                                        .child("Output"),
                                )
                                .child(
                                    Clipboard::new(ElementId::from(format!(
                                        "copy-out-{retry_id}"
                                    )))
                                    .value(copy_val)
                                    .tooltip("Copy output"),
                                ),
                        )
                        .child(
                            div()
                                .id(ElementId::from(format!("tool-out-{retry_id}")))
                                .w_full()
                                .max_h(px(240.))
                                .overflow_y_scroll()
                                .overflow_x_scroll()
                                .px_3()
                                .py_2()
                                .font_family(mono.clone())
                                .typography(TypeRole::Code)
                                .text_color(fg)
                                .child(truncate_preview(&result, 2_000)),
                        ),
                )
            })
        })
        // Error diagnostic + Retry button
        .when_some(record.error.clone(), |col, err| {
            col.child(
                v_flex()
                    .w_full()
                    .p_2p5()
                    .gap_2()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(danger.opacity(0.32))
                    .bg(danger.opacity(0.06))
                    .child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .typography(TypeRole::Compact)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(danger)
                            .child(Icon::new(IconName::CircleAlert).size(px(12.5)))
                            .child("Error"),
                    )
                    .child(
                        div()
                            .font_family(mono)
                            .typography(TypeRole::Code)
                            .text_color(fg)
                            .child(truncate_preview(&err, 900)),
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
                                    .typography(TypeRole::Compact)
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(fg)
                                    .hover(move |s| s.bg(muted))
                                    .child(Icon::new(IconName::RefreshCw).size(px(11.)))
                                    .child("Retry")
                                    .on_click(move |_, window, cx| {
                                        cb_click(&retry_id, window, cx);
                                    }),
                            ),
                        )
                    }),
            )
        })
}

fn render_parameters_block(
    record: &ToolCallRecord,
    fg: Hsla,
    muted_fg: Hsla,
    border: Hsla,
    well_bg: Hsla,
    mono: &gpui_kit::SharedString,
) -> impl IntoElement {
    let body = if let Some(pairs) = format_args_kv(record) {
        v_flex()
            .w_full()
            .gap_1()
            .children(pairs.into_iter().map(|(k, v)| {
                h_flex()
                    .gap_3()
                    .items_start()
                    .typography(TypeRole::Code)
                    .child(
                        div()
                            .w(px(96.))
                            .flex_shrink_0()
                            .font_family(mono.clone())
                            .text_color(muted_fg)
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(k),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .font_family(mono.clone())
                            .text_color(fg)
                            .child(v),
                    )
            }))
            .into_any_element()
    } else {
        div()
            .w_full()
            .font_family(mono.clone())
            .typography(TypeRole::ToolOutput)
            .text_color(muted_fg)
            .child(format_args_compact(record))
            .into_any_element()
    };

    v_flex()
        .w_full()
        .gap_1()
        .child(
            div()
                .typography(TypeRole::ToolOutput)
                .font_weight(FontWeight::MEDIUM)
                .text_color(muted_fg)
                .child("Parameters"),
        )
        .child(
            div()
                .w_full()
                .px_2p5()
                .py_2()
                .rounded(px(7.))
                .border_1()
                .border_color(border)
                .bg(well_bg)
                .child(body),
        )
}

fn render_diff_block(
    record: &ToolCallRecord,
    id: &str,
    diff_text: &str,
    cx: &App,
) -> impl IntoElement {
    let fg = cx.theme().foreground;
    let muted = cx.theme().muted;
    let muted_fg = cx.theme().muted_foreground;
    let border = cx.theme().border;
    let success = cx.theme().colors.success;
    let danger = cx.theme().colors.danger;
    let mono = cx.theme().mono_font_family.clone();
    let well_bg = code_well_surface(cx);
    let hdr_bg = well_header_surface(cx);
    let add_bg = diff_add_bg(cx);
    let del_bg = diff_del_bg(cx);
    let add_gutter = diff_add_gutter_bg(cx);
    let del_gutter = diff_del_gutter_bg(cx);

    let additions = record.additions;
    let deletions = record.deletions;

    let all_lines: Vec<&str> = diff_text.lines().collect();
    let truncated = all_lines.len() > MAX_DIFF_LINES;
    let shown = all_lines.iter().copied().take(MAX_DIFF_LINES);
    let copy_diff = diff_text.to_owned();

    // Extract file path from diff header (`+++ b/path` or `--- a/path`) or args.
    let file_path = all_lines.iter().find_map(|line| {
        line.strip_prefix("+++ b/")
            .map(|p| p.trim_end().to_owned())
            .or_else(|| line.strip_prefix("--- a/").map(|p| p.trim_end().to_owned()))
    });
    let (file_icon, file_tone) = file_path.as_deref().map_or(
        (IconName::File, openagent_theme::FileIconTone::Neutral),
        |p| {
            let (icon, tone) = openagent_theme::file_icon_for(p);
            (icon, tone)
        },
    );
    let file_icon_color = file_tone.color(cx);

    v_flex()
        .w_full()
        .rounded(px(8.))
        .border_1()
        .border_color(border)
        .bg(well_bg)
        .overflow_hidden()
        .child(
            // Compact file header: icon, path, +/- counts, copy
            h_flex()
                .px_2p5()
                .py_1()
                .justify_between()
                .items_center()
                .bg(hdr_bg)
                .border_b_1()
                .border_color(border)
                .child(
                    h_flex()
                        .gap_1p5()
                        .items_center()
                        .child(
                            Icon::new(file_icon)
                                .size(px(13.))
                                .flex_shrink_0()
                                .text_color(file_icon_color),
                        )
                        .when_some(file_path.clone(), |row, path| {
                            row.child(
                                div()
                                    .typography(TypeRole::Compact)
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(fg)
                                    .flex_shrink_0()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .child(path),
                            )
                        })
                        .when(additions > 0 || deletions > 0, |row| {
                            row.child(
                                h_flex()
                                    .gap_1()
                                    .font_family(mono.clone())
                                    .typography(TypeRole::ToolOutput)
                                    .font_weight(FontWeight::MEDIUM)
                                    .when(additions > 0, |r| {
                                        r.child(
                                            div()
                                                .text_color(success)
                                                .child(format!("+{additions}")),
                                        )
                                    })
                                    .when(deletions > 0, |r| {
                                        r.child(
                                            div().text_color(danger).child(format!("-{deletions}")),
                                        )
                                    }),
                            )
                        }),
                )
                .child(
                    Clipboard::new(ElementId::from(format!("copy-diff-{id}")))
                        .value(copy_diff)
                        .tooltip("Copy diff"),
                ),
        )
        .child(
            // Diff body: line numbers, +/- gutter, semantic colors, horizontal scroll for long lines
            div()
                .id(ElementId::from(format!("diff-scroll-{id}")))
                .w_full()
                .max_h(px(300.))
                .overflow_y_scroll()
                .overflow_x_scroll()
                .py_1()
                .children(shown.enumerate().map(|(idx, line)| {
                    let line_no = idx + 1;
                    let is_add = line.starts_with('+') && !line.starts_with("+++");
                    let is_del = line.starts_with('-') && !line.starts_with("---");
                    let is_hunk = line.starts_with("@@");
                    let is_meta = line.starts_with("+++") || line.starts_with("---");
                    let (row_bg, gutter_bg, gutter_char, text_color) = if is_add {
                        (add_bg, add_gutter, "+", success)
                    } else if is_del {
                        (del_bg, del_gutter, "-", danger)
                    } else if is_hunk {
                        (muted.opacity(0.45), muted.opacity(0.65), "@", muted_fg)
                    } else if is_meta {
                        (well_bg, well_bg, " ", muted_fg)
                    } else {
                        (well_bg, well_bg, " ", fg.opacity(0.85))
                    };
                    let body = if is_add || is_del {
                        line.get(1..).unwrap_or("")
                    } else {
                        line
                    };
                    h_flex()
                        .w_full()
                        .bg(row_bg)
                        .font_family(mono.clone())
                        .typography(TypeRole::Code)
                        .child(
                            // Line-number lane
                            div()
                                .w(px(24.))
                                .flex_shrink_0()
                                .flex()
                                .justify_center()
                                .items_center()
                                .text_color(muted_fg.opacity(0.5))
                                .child(line_no.to_string()),
                        )
                        .child(
                            // +/- gutter lane
                            div()
                                .w(px(20.))
                                .flex_shrink_0()
                                .flex()
                                .justify_center()
                                .items_center()
                                .bg(gutter_bg)
                                .text_color(if is_add {
                                    success
                                } else if is_del {
                                    danger
                                } else {
                                    muted_fg
                                })
                                .child(gutter_char),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .px_2()
                                .text_color(text_color)
                                .child(if body.is_empty() {
                                    " ".to_owned()
                                } else {
                                    body.to_owned()
                                }),
                        )
                }))
                .when(truncated, |col| {
                    col.child(
                        div()
                            .px_3()
                            .py_1()
                            .typography(TypeRole::Metadata)
                            .text_color(muted_fg)
                            .child(format!("… showing first {MAX_DIFF_LINES} lines")),
                    )
                }),
        )
}
