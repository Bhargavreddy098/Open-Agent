//! Embedded terminal sub-view.
//!
//! Renders command history with per-entry command, output, exit status and duration.
//! Long outputs are collapsible for stability; the running command renders inline.
//! Monospace typography with horizontal scrolling for long output lines.

use super::InspectorViewPanel;
use super::helpers::format_prompt;
use super::state::TerminalEntry;
use gpui_kit::assets::IconName;
use gpui_kit::component::clipboard::Clipboard;
use gpui_kit::component::input::Input;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, CursorStyle, ElementId, Focusable as _, FontWeight, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement as _, StatefulInteractiveElement as _, Styled as _,
    div, px,
};
use openagent_theme::TypeRole;
use openagent_theme::TypographyExt;
use openagent_theme::tokens::ICON_XS;

impl InspectorViewPanel {
    pub(super) fn render_terminal_view(&self, cx: &Context<Self>) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted;
        let muted_fg = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let cwd_label = self.terminal_cwd.display().to_string();
        let prompt_label = format_prompt(&self.terminal_cwd);
        let shell_name = if cfg!(target_os = "windows") {
            "powershell"
        } else {
            "sh"
        };
        let banner = if cfg!(target_os = "windows") {
            "Windows PowerShell"
        } else {
            "POSIX shell"
        };
        let mono = cx.theme().mono_font_family.clone();
        let term_input = self.terminal_input.clone();

        v_flex()
            .flex_1()
            .min_h_0()
            .child(
                h_flex()
                    .px_3()
                    .py_1()
                    .gap_1p5()
                    .justify_between()
                    .items_center()
                    .border_b_1()
                    .border_color(border)
                    .bg(cx.theme().background)
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_1p5()
                            .items_center()
                            .child(
                                Icon::new(IconName::SquareTerminal)
                                    .size(px(ICON_XS.as_f32()))
                                    .text_color(fg),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .typography(TypeRole::Metadata)
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(fg)
                                    .child(shell_name),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .font_family(mono.clone())
                                    .typography(TypeRole::ToolOutput)
                                    .text_color(muted_fg)
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .child(cwd_label.clone()),
                            ),
                    )
                    .when(!self.terminal_history.is_empty(), |row| {
                        row.child(
                            h_flex()
                                .gap_1p5()
                                .items_center()
                                .child(
                                    div()
                                        .id("inspector-terminal-clear")
                                        .flex_shrink_0()
                                        .typography(TypeRole::Metadata)
                                        .text_color(muted_fg)
                                        .cursor(CursorStyle::PointingHand)
                                        .hover(move |s| s.text_color(fg))
                                        .child("Clear")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.terminal_history.clear();
                                            this.terminal_expanded.clear();
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    div()
                                        .id("inspector-terminal-collapse-all")
                                        .flex_shrink_0()
                                        .typography(TypeRole::Metadata)
                                        .text_color(muted_fg)
                                        .cursor(CursorStyle::PointingHand)
                                        .hover(move |s| s.text_color(fg))
                                        .child(
                                            if self.terminal_expanded.len()
                                                == self.terminal_history.len()
                                                && !self.terminal_history.is_empty()
                                            {
                                                "Collapse all"
                                            } else {
                                                "Expand all"
                                            },
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let all = this.terminal_expanded.len()
                                                == this.terminal_history.len()
                                                && !this.terminal_history.is_empty();
                                            if all {
                                                this.terminal_expanded.clear();
                                            } else {
                                                this.terminal_expanded =
                                                    (0..this.terminal_history.len()).collect();
                                            }
                                            cx.notify();
                                        })),
                                ),
                        )
                    }),
            )
            .child(
                v_flex()
                    .id("inspector-terminal-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .bg(muted)
                    .px_3()
                    .py_2p5()
                    .gap_1p5()
                    .font_family(mono.clone())
                    .typography(TypeRole::Code)
                    .cursor(CursorStyle::IBeam)
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        if !window.default_prevented() {
                            let handle = term_input.read(cx).focus_handle(cx);
                            window.focus(&handle, cx);
                        }
                    })
                    .child(
                        v_flex()
                            .gap_0p5()
                            .pb_1()
                            .typography(TypeRole::Metadata)
                            .text_color(muted_fg)
                            .child(banner)
                            .child(format!("cwd: {cwd_label}")),
                    )
                    .children(
                        self.terminal_history
                            .iter()
                            .enumerate()
                            .map(|(idx, entry)| {
                                let is_expanded = self.terminal_expanded.contains(&idx);
                                render_terminal_entry(idx, entry, is_expanded, cx)
                            }),
                    )
                    .when_some(self.terminal_active_cmd.clone(), |col, (p, cmd)| {
                        col.child(
                            v_flex()
                                .gap_0p5()
                                .child(div().text_color(fg).child(format!("{p} {cmd}")))
                                .child(
                                    h_flex()
                                        .gap_1p5()
                                        .items_center()
                                        .typography(TypeRole::Metadata)
                                        .text_color(muted_fg)
                                        .child(Icon::new(IconName::LoaderCircle).size(px(12.)))
                                        .child("running..."),
                                ),
                        )
                    })
                    .when(!self.terminal_running, |col| {
                        col.child(
                            h_flex()
                                .w_full()
                                .items_center()
                                .gap_1p5()
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(muted_fg)
                                        .child(prompt_label),
                                )
                                .child(
                                    div().flex_1().min_w_0().child(
                                        Input::new(&self.terminal_input)
                                            .appearance(false)
                                            .bordered(false)
                                            .focus_bordered(false)
                                            .font_family(mono)
                                            .typography(TypeRole::Code),
                                    ),
                                ),
                        )
                    }),
            )
    }
}

/// Renders a single terminal history entry: command line + collapsible output.
fn render_terminal_entry(
    idx: usize,
    entry: &TerminalEntry,
    is_expanded: bool,
    cx: &Context<InspectorViewPanel>,
) -> impl IntoElement {
    let mono = cx.theme().mono_font_family.clone();
    let fg = cx.theme().foreground;
    let muted_fg = cx.theme().muted_foreground;
    let success = cx.theme().colors.success;
    let danger = cx.theme().colors.danger;
    let output_long = entry.output.lines().count() > 8;
    let ok = entry.exit_code.unwrap_or(0) == 0;
    let status_label = if ok { "OK" } else { "FAIL" };
    let status_color = if ok { success } else { danger };
    let status_bg = if ok {
        success.opacity(0.12)
    } else {
        danger.opacity(0.12)
    };

    let output_elements: Vec<_> = if is_expanded {
        entry
            .output
            .lines()
            .map(|line| {
                div()
                    .w_full()
                    .child(if line.is_empty() { " " } else { line }.to_owned())
            })
            .collect()
    } else {
        entry
            .output
            .lines()
            .take(8)
            .map(|line| if line.is_empty() { " " } else { line })
            .chain(if output_long { Some("…") } else { None })
            .map(|line| div().w_full().child(line.to_owned()))
            .collect()
    };

    v_flex()
        .gap_0p5()
        .child(
            // Command line
            h_flex()
                .gap_1p5()
                .items_center()
                .child(div().flex_shrink_0().text_color(muted_fg).child("$"))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .font_family(mono.clone())
                        .typography(TypeRole::Terminal)
                        .text_color(fg)
                        .overflow_hidden()
                        .text_ellipsis()
                        .child(format!("{} {}", entry.cwd, entry.command)),
                )
                .child(
                    h_flex().gap_1p5().items_center().child(
                        div()
                            .px_1p5()
                            .py_0p5()
                            .rounded(px(4.))
                            .bg(status_bg)
                            .font_family(mono.clone())
                            .typography(TypeRole::ToolOutput)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(status_color)
                            .child(status_label),
                    ),
                ),
        )
        .when(!entry.output.trim().is_empty(), |block| {
            block.child(
                v_flex()
                    .gap_0p5()
                    .child(
                        // Output area: collapsed shows first lines, expanded shows all + copy
                        div()
                            .id(ElementId::from(format!("inspector-terminal-out-{idx}")))
                            .w_full()
                            .max_h(if is_expanded { px(400.) } else { px(120.) })
                            .overflow_y_scroll()
                            .overflow_x_scroll()
                            .px_3()
                            .py_2()
                            .font_family(mono.clone())
                            .typography(TypeRole::Terminal)
                            .text_color(fg)
                            .children(output_elements),
                    )
                    .when(output_long || is_expanded, |row| {
                        row.child(
                            h_flex()
                                .justify_end()
                                .gap_1p5()
                                .items_center()
                                .child(
                                    div()
                                        .cursor(CursorStyle::PointingHand)
                                        .typography(TypeRole::Metadata)
                                        .text_color(muted_fg)
                                        .hover(move |s| s.text_color(fg))
                                        .child(if is_expanded { "Collapse" } else { "Expand" })
                                        .id(ElementId::from(format!(
                                            "inspector-terminal-toggle-{idx}"
                                        )))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if is_expanded {
                                                this.terminal_expanded.remove(&idx);
                                            } else {
                                                this.terminal_expanded.insert(idx);
                                            }
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    Clipboard::new(ElementId::from(format!(
                                        "inspector-copy-term-{idx}"
                                    )))
                                    .value(entry.output.clone())
                                    .tooltip("Copy output"),
                                ),
                        )
                    }),
            )
        })
        .when(
            matches!(entry.exit_code, Some(code) if code != 0),
            |block| {
                block.child(
                    div()
                        .typography(TypeRole::Metadata)
                        .text_color(muted_fg)
                        .child(format!("[exit {}]", entry.exit_code.unwrap_or(-1))),
                )
            },
        )
}
